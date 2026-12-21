//! macOS 风格左侧桌面图标 Dock 数据采集、真实图标提取、启动与桌面原生图标显隐模块。
//!
//! 自动扫描当前用户桌面与公共桌面快捷方式/文件夹/文件，
//! 通过 Windows Shell `IShellItemImageFactory` 提取高清透明图标并缓存为 PNG。

use crate::config::{AppConfig, WallpaperItem};
use crate::desktop::to_wide_null;
use image::{ImageBuffer, Rgba, RgbaImage};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{HWND, LPARAM, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BITMAP, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, ReleaseDC,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
    SIIGBF_RESIZETOFIT, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, IsWindowVisible, SendMessageW, SW_SHOWNORMAL,
    WM_COMMAND,
};
use windows::core::{BOOL, PCWSTR, w};

/// 记录「原生桌面图标由本软件隐藏」的状态标记文件名（用于异常退出/断电兜底恢复）。
const ICONS_HIDDEN_FLAG_FILE: &str = "icons_hidden.flag";
/// 守护进程命令行参数标识。
pub const WATCHDOG_ARG: &str = "--watchdog";
/// 提取的桌面图标像素尺寸（适配高 DPI 与悬停放大）。
const DOCK_ICON_SIZE_PX: i32 = 96;
/// Windows 资源管理器切换桌面原生图标显示/隐藏的 `WM_COMMAND` ID。
const CMD_TOGGLE_DESKTOP_ICONS: usize = 0x7402;

/// 桌面图标条目分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockItemKind {
    /// 可执行程序或快捷方式（`.lnk` / `.url` / `.exe`）。
    App,
    /// 文件夹。
    Folder,
    /// 普通文档或媒体文件。
    File,
}

impl DockItemKind {
    /// 获取中文分类名。
    pub const fn label(self) -> &'static str {
        match self {
            Self::App => "应用",
            Self::Folder => "文件夹",
            Self::File => "文件",
        }
    }
}

/// 左侧 Dock 筛选分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DockFilter {
    /// 全部条目。
    #[default]
    All,
    /// 仅置顶项。
    Pinned,
    /// 仅应用与快捷方式。
    Apps,
    /// 仅文件夹。
    Folders,
    /// 仅文件。
    Files,
}

impl DockFilter {
    /// 所有可选分类。
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Pinned,
        Self::Apps,
        Self::Folders,
        Self::Files,
    ];

    /// 中文标签。
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Pinned => "置顶",
            Self::Apps => "应用",
            Self::Folders => "文件夹",
            Self::Files => "文件",
        }
    }
}

/// 左侧 Dock 中的单个桌面图标条目。
#[derive(Debug, Clone)]
pub struct DockItem {
    /// 基于路径哈希生成的稳定唯一 ID。
    pub id: String,
    /// 显示名称（去除 `.lnk` / `.url` 扩展名）。
    pub name: String,
    /// 文件或文件夹完整路径。
    pub path: PathBuf,
    /// 条目分类。
    pub kind: DockItemKind,
    /// 缓存的高清图标 PNG 路径。
    pub icon_path: Option<PathBuf>,
}

/// 图标缓存子目录名。
const DOCK_ICON_CACHE_DIR: &str = "dock_icons";

/// 返回「图标已被本软件隐藏」状态标记文件路径。
pub fn icons_hidden_flag_path() -> PathBuf {
    AppConfig::data_dir().join(ICONS_HIDDEN_FLAG_FILE)
}

/// 标记当前是否由本软件隐藏了原生桌面图标。
pub fn set_icons_hidden_flag(hidden: bool) {
    let path = icons_hidden_flag_path();
    if hidden {
        let _ = fs::write(&path, "1");
    } else {
        let _ = fs::remove_file(&path);
    }
}

/// 检查是否存在「上次退出未恢复桌面图标」的标记。
pub fn has_icons_hidden_flag() -> bool {
    icons_hidden_flag_path().exists()
}

/// 强制确保 Windows 原生桌面图标处于显示状态，并清除隐藏标记。
pub fn ensure_desktop_icons_visible() {
    if !are_desktop_icons_visible() {
        let _ = toggle_desktop_icons_visibility();
    }
    set_icons_hidden_flag(false);
}

/// 启动极轻量守护子进程（`--watchdog <pid>`）：
/// 使用内核级 `WaitForSingleObject(INFINITE)` 阻塞等待主进程（0% CPU），
/// 即使主进程被任务管理器强杀或崩溃，也能瞬间唤醒并恢复原生桌面图标。
pub fn spawn_exit_watchdog() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let pid = std::process::id();
    let _ = std::process::Command::new(exe)
        .args([WATCHDOG_ARG, &pid.to_string()])
        .spawn();
}

/// 守护进程入口：阻塞等待父进程结束，若检测到图标隐藏标记则立即恢复桌面图标。
pub fn run_exit_watchdog(parent_pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    if let Ok(handle) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) } {
        unsafe {
            let _ = WaitForSingleObject(handle, INFINITE);
            let _ = CloseHandle(handle);
        }
    }
    if has_icons_hidden_flag() {
        ensure_desktop_icons_visible();
    }
}

/// 返回 Dock 图标缓存目录并确保存在。
pub fn dock_icon_cache_dir() -> PathBuf {
    let dir = AppConfig::data_dir().join(DOCK_ICON_CACHE_DIR);
    let _ = fs::create_dir_all(&dir);
    dir
}

/// 识别桌面条目类别。
fn classify_path(path: &Path) -> DockItemKind {
    if path.is_dir() {
        return DockItemKind::Folder;
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "lnk" | "url" | "exe" | "appref-ms" | "bat" | "cmd") {
        DockItemKind::App
    } else {
        DockItemKind::File
    }
}

/// 格式化桌面条目显示名称（去掉 `.lnk`、`.url` 后缀）。
fn display_name_for_path(path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "lnk" | "url" | "appref-ms") {
        path.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned())
    } else {
        path.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned())
    }
}

/// 判断是否应忽略桌面系统/临时文件。
fn should_ignore_desktop_entry(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    name.is_empty() || name == "desktop.ini" || name == "thumbs.db" || name.starts_with("~$")
}

/// 扫描当前用户桌面与公共桌面中的所有条目，并按置顶/类别/名称排序。
pub fn scan_desktop_items(pinned_ids: &[String]) -> Vec<DockItem> {
    let mut dirs = Vec::new();
    if let Some(desktop) = dirs::desktop_dir() {
        dirs.push(desktop);
    }
    if let Ok(public_dir) = std::env::var("PUBLIC") {
        let public_desktop = PathBuf::from(public_dir).join("Desktop");
        if public_desktop.exists() {
            dirs.push(public_desktop);
        }
    }

    let mut seen_ids = HashSet::new();
    let mut items = Vec::new();
    let icon_dir = dock_icon_cache_dir();

    for dir in dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if should_ignore_desktop_entry(&path) {
                continue;
            }
            let id = WallpaperItem::make_id(&path);
            if !seen_ids.insert(id.clone()) {
                continue;
            }
            let kind = classify_path(&path);
            let name = display_name_for_path(&path);
            let cached = icon_dir.join(format!("{id}.png"));
            let icon_path = if cached.exists() {
                Some(cached)
            } else {
                None
            };
            items.push(DockItem {
                id,
                name,
                path,
                kind,
                icon_path,
            });
        }
    }

    let pinned_set: HashSet<&str> = pinned_ids.iter().map(|s| s.as_str()).collect();
    items.sort_by(|a, b| {
        let ap = !pinned_set.contains(a.id.as_str());
        let bp = !pinned_set.contains(b.id.as_str());
        let ak = match a.kind {
            DockItemKind::App => 0u8,
            DockItemKind::Folder => 1u8,
            DockItemKind::File => 2u8,
        };
        let bk = match b.kind {
            DockItemKind::App => 0u8,
            DockItemKind::Folder => 1u8,
            DockItemKind::File => 2u8,
        };
        (ap, ak, a.name.to_ascii_lowercase()).cmp(&(bp, bk, b.name.to_ascii_lowercase()))
    });

    items
}

/// 为指定桌面条目提取真实系统图标并保存为 PNG 缓存。
pub fn extract_shell_icon_to_png(path: &Path, id: &str) -> Result<PathBuf, String> {
    let dst = dock_icon_cache_dir().join(format!("{id}.png"));
    if dst.exists() {
        return Ok(dst);
    }

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let wide = to_wide_null(path);
    let factory: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }
            .map_err(|e| format!("无法读取图标对象: {e}"))?;

    let size = SIZE {
        cx: DOCK_ICON_SIZE_PX,
        cy: DOCK_ICON_SIZE_PX,
    };

    let hbitmap = unsafe { factory.GetImage(size, SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY) }
        .or_else(|_| unsafe { factory.GetImage(size, SIIGBF_RESIZETOFIT) })
        .map_err(|e| format!("提取系统图标失败: {e}"))?;

    let mut bm = BITMAP::default();
    let obj_ok = unsafe {
        GetObjectW(
            hbitmap.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut _),
        )
    };
    if obj_ok == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
        unsafe {
            let _ = DeleteObject(hbitmap.into());
        }
        return Err("图标位图尺寸无效".to_owned());
    }

    let width = bm.bmWidth as u32;
    let height = bm.bmHeight as u32;
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bm.bmWidth,
            biHeight: -bm.bmHeight,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bgra = vec![0u8; (width * height * 4) as usize];
    let hdc = unsafe { GetDC(None) };
    let lines = unsafe {
        GetDIBits(
            hdc,
            hbitmap,
            0,
            height,
            Some(bgra.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        )
    };
    unsafe {
        let _ = ReleaseDC(None, hdc);
        let _ = DeleteObject(hbitmap.into());
    }

    if lines == 0 {
        return Err("读取图标位图像素失败".to_owned());
    }

    // BGRA -> RGBA（保留 Alpha 透明通道，防止圆角图标带黑底）。
    let any_alpha = bgra.chunks_exact(4).any(|px| px[3] != 0);
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
        if !any_alpha {
            px[3] = 255;
        }
    }

    let rgba: RgbaImage = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width, height, bgra)
        .ok_or_else(|| "构造图标 RGBA 缓冲失败".to_owned())?;
    rgba.save(&dst)
        .map_err(|e| format!("保存图标缓存失败: {e}"))?;
    Ok(dst)
}

/// 通过 Windows `ShellExecuteW` 打开桌面快捷方式、软件、文件夹或文档。
pub fn launch_dock_item(path: &Path) -> Result<(), String> {
    let wide_path = to_wide_null(path);
    let ret = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide_path.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if (ret.0 as isize) <= 32 {
        Err(format!("无法打开：{}", path.display()))
    } else {
        Ok(())
    }
}

/// 在文件资源管理器中定位并选中指定条目。
pub fn reveal_in_explorer(path: &Path) {
    let arg = format!("/select,\"{}\"", path.display());
    let _ = std::process::Command::new("explorer.exe").arg(arg).spawn();
}

/// 打开 Windows 虚拟系统位置（如「此电脑」`shell:MyComputerFolder` 或「回收站」`shell:RecycleBinFolder`）。
pub fn open_shell_target(target: &str) {
    let _ = std::process::Command::new("explorer.exe")
        .arg(target)
        .spawn();
}

/// 计算桌面目录（含公共桌面）的轻量变更签名，用于自动热刷新左侧 Dock。
pub fn desktop_dir_signature() -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut names = Vec::new();
    let mut dirs = Vec::new();
    if let Some(desktop) = dirs::desktop_dir() {
        dirs.push(desktop);
    }
    if let Ok(public_dir) = std::env::var("PUBLIC") {
        let public_desktop = PathBuf::from(public_dir).join("Desktop");
        if public_desktop.exists() {
            dirs.push(public_desktop);
        }
    }

    for dir in dirs {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !should_ignore_desktop_entry(&p) {
                    names.push(p.to_string_lossy().into_owned());
                }
            }
        }
    }
    names.sort();
    let mut hasher = DefaultHasher::new();
    names.hash(&mut hasher);
    hasher.finish()
}

/// 查找包含桌面图标列表视图（`SysListView32`）的 `SHELLDLL_DefView` 容器窗口。
fn find_shelldll_defview() -> Option<HWND> {
    if let Ok(progman) = unsafe { FindWindowW(w!("Progman"), None) }
        && let Ok(def_view) =
            unsafe { FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None) }
        && !def_view.is_invalid()
    {
        return Some(def_view);
    }

    struct State {
        found: Option<HWND>,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut State) };
        if let Ok(def_view) =
            unsafe { FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None) }
            && !def_view.is_invalid()
        {
            state.found = Some(def_view);
            return BOOL(0);
        }
        BOOL(1)
    }

    let mut state = State { found: None };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut state as *mut _ as isize));
    }
    state.found
}

/// 查询当前 Windows 原生桌面图标是否处于显示状态。
pub fn are_desktop_icons_visible() -> bool {
    let Some(def_view) = find_shelldll_defview() else {
        return true;
    };
    let list_view = unsafe { FindWindowExW(Some(def_view), None, w!("SysListView32"), w!("FolderView")) }
        .or_else(|_| unsafe { FindWindowExW(Some(def_view), None, w!("SysListView32"), None) });
    let Ok(lv) = list_view else {
        return true;
    };
    if lv.is_invalid() {
        return true;
    }
    unsafe { IsWindowVisible(lv).as_bool() }
}

/// 切换 Windows 原生桌面图标的显示 / 隐藏状态（等价于桌面右键「查看 → 显示桌面图标」）。
pub fn toggle_desktop_icons_visibility() -> Result<bool, String> {
    let def_view = find_shelldll_defview().ok_or_else(|| "未找到桌面图标容器窗口".to_owned())?;
    unsafe {
        SendMessageW(
            def_view,
            WM_COMMAND,
            Some(WPARAM(CMD_TOGGLE_DESKTOP_ICONS)),
            Some(LPARAM(0)),
        );
    }
    let visible = are_desktop_icons_visible();
    set_icons_hidden_flag(!visible);
    Ok(visible)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_and_display_name_work_correctly() {
        assert_eq!(classify_path(Path::new("Chrome.lnk")), DockItemKind::App);
        assert_eq!(classify_path(Path::new("game.URL")), DockItemKind::App);
        assert_eq!(classify_path(Path::new("notes.txt")), DockItemKind::File);
        assert_eq!(
            display_name_for_path(Path::new(r"C:\Desktop\Google Chrome.lnk")),
            "Google Chrome"
        );
        assert_eq!(
            display_name_for_path(Path::new(r"C:\Desktop\readme.txt")),
            "readme.txt"
        );
    }

    #[test]
    fn scan_desktop_items_ignores_system_files_and_runs_cleanly() {
        assert!(should_ignore_desktop_entry(Path::new("desktop.ini")));
        assert!(should_ignore_desktop_entry(Path::new("~$temp.docx")));
        assert!(!should_ignore_desktop_entry(Path::new("MyApp.lnk")));
        let _items = scan_desktop_items(&[]);
    }

    #[test]
    fn are_desktop_icons_visible_does_not_panic() {
        let _vis = are_desktop_icons_visible();
    }

    #[test]
    fn icons_hidden_flag_roundtrip_works() {
        let prev = has_icons_hidden_flag();
        set_icons_hidden_flag(true);
        assert!(has_icons_hidden_flag());
        set_icons_hidden_flag(false);
        assert!(!has_icons_hidden_flag());
        if prev {
            set_icons_hidden_flag(true);
        }
    }
}
