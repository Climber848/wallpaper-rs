//! Windows 桌面底层窗口挂接、显示器枚举、全屏检测与静态壁纸设置模块。
//!
//! 同时兼容传统 Windows（顶层兄弟 `WorkerW`）与 Windows 11 24H2/25H2/26H2
//! （`Progman` 子窗口 `WorkerW`）桌面窗口层级。

use crate::config::{
    MonitorTarget, RUN_REGISTRY_PATH, RUN_REGISTRY_VALUE_NAME, ScaleMode,
};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW, ScreenToClient,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_ACCESS_FLAGS, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GW_HWNDNEXT, GetClassNameW, GetCursorPos,
    GetForegroundWindow, GetSystemMetrics, GetWindow, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, IsZoomed, PostMessageW, RegisterWindowMessageW, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SMTO_NORMAL, SPI_GETWORKAREA,
    SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SendMessageTimeoutW,
    SystemParametersInfoW,
};
use windows::core::{BOOL, PCWSTR, w};

/// 通知 `Progman` 拆分壁纸层的未公开消息号。
const WM_SPAWN_WORKERW: u32 = 0x052C;
/// 发送消息到 `Progman` 的超时时间（毫秒）。
const PROGMAN_MSG_TIMEOUT_MS: u32 = 1000;
/// `GetMonitorInfoW` 中标识主显示器的标志位。
const MONITORINFOF_PRIMARY_FLAG: u32 = 1;
/// Windows 静态壁纸注册表路径。
const DESKTOP_REGISTRY_PATH: &str = r"Control Panel\Desktop";
/// 全屏检测容差（像素）。
const FULLSCREEN_TOLERANCE_PX: i32 = 2;

/// 桌面显示器信息。
#[derive(Debug, Clone)]
pub struct MonitorInfo {
    /// GDI 设备名（例如 `\\.\DISPLAY1`）。
    pub device_name: String,
    /// 显示器在虚拟桌面坐标系下的矩形。
    pub rect: RECT,
    /// 是否为主显示器。
    pub is_primary: bool,
}

impl MonitorInfo {
    /// 返回面向用户的中文显示标签。
    pub fn display_label(&self) -> String {
        let w = self.rect.right - self.rect.left;
        let h = self.rect.bottom - self.rect.top;
        let role = if self.is_primary { "主屏" } else { "副屏" };
        format!("{} ({}×{}, {role})", self.device_name, w, h)
    }
}

/// 将 Rust 字符串转换为以 null 结尾的 UTF-16 缓冲区。
pub fn to_wide_null(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// 获取指定窗口的类名。
fn get_window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

/// 通知已运行实例恢复显示主窗口的全局唯一消息名。
pub const SHOW_EXISTING_MESSAGE_NAME: &str = "WallpaperRs_ShowExistingWindow";
/// 单实例命名互斥量名称。
const SINGLE_INSTANCE_MUTEX_NAME: &str = r"Local\WallpaperRs_SingleInstance_Mutex";
/// 托盘隐藏窗口类名（与 `tray.rs` 保持一致）。
pub const TRAY_WINDOW_CLASS_NAME: &str = "WallpaperRsTrayWindow";

/// 进程级单实例互斥锁守卫，析构时自动释放句柄。
pub struct SingleInstanceGuard(HANDLE);

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

/// 获取用于跨进程唤醒已有实例的自定义窗口消息号。
pub fn register_show_existing_message() -> u32 {
    let wide = to_wide_null(SHOW_EXISTING_MESSAGE_NAME);
    unsafe { RegisterWindowMessageW(PCWSTR(wide.as_ptr())) }
}

/// 尝试获取单实例锁；若已有实例在运行，向其托盘窗口发消息唤醒并返回 `None`。
pub fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    let guard = acquire_named_mutex(SINGLE_INSTANCE_MUTEX_NAME);
    if guard.is_none() {
        // 唤醒已在后台/托盘运行的实例窗口。
        let tray_cls = to_wide_null(TRAY_WINDOW_CLASS_NAME);
        if let Ok(tray_hwnd) = unsafe { FindWindowW(PCWSTR(tray_cls.as_ptr()), None) }
            && !tray_hwnd.is_invalid()
        {
            let msg = register_show_existing_message();
            if msg != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(tray_hwnd),
                        msg,
                        windows::Win32::Foundation::WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }
    guard
}

/// 尝试创建/独占指定名称的 Windows 命名互斥量（已存在则返回 `None`）。
fn acquire_named_mutex(name: &str) -> Option<SingleInstanceGuard> {
    let wide_name = to_wide_null(name);
    let handle = unsafe { CreateMutexW(None, false, PCWSTR(wide_name.as_ptr())) }.ok()?;
    let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if already_exists {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(handle);
        }
        return None;
    }
    Some(SingleInstanceGuard(handle))
}

/// 获取鼠标光标当前在虚拟桌面坐标系下的物理像素位置。
pub fn get_cursor_screen_pos() -> Option<(i32, i32)> {
    let mut pt = windows::Win32::Foundation::POINT::default();
    if unsafe { GetCursorPos(&mut pt).is_ok() } {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

/// 获取主显示器的可用工作区矩形（物理像素，排除 Windows 底部任务栏）。
pub fn get_primary_work_area() -> RECT {
    let mut work = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut _ as *mut _),
            Default::default(),
        )
        .is_ok()
    };
    if ok && work.right > work.left && work.bottom > work.top {
        work
    } else {
        resolve_target_screen_rect(&MonitorTarget::Primary)
    }
}

/// 枚举所有桌面显示器。
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    unsafe extern "system" fn callback(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let list = unsafe { &mut *(data.0 as *mut Vec<MonitorInfo>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hmonitor, &mut info.monitorInfo as *mut _ as *mut _).as_bool() }
        {
            let name_len = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let device_name = String::from_utf16_lossy(&info.szDevice[..name_len]);
            list.push(MonitorInfo {
                device_name,
                rect: info.monitorInfo.rcMonitor,
                is_primary: (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY_FLAG) != 0,
            });
        }
        BOOL(1)
    }

    let mut list: Vec<MonitorInfo> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(callback),
            LPARAM(&mut list as *mut _ as isize),
        );
    }
    list.sort_by_key(|m| (!m.is_primary, m.device_name.clone()));
    list
}

/// 计算目标显示器在虚拟桌面坐标系下的矩形。
pub fn resolve_target_screen_rect(target: &MonitorTarget) -> RECT {
    let monitors = enumerate_monitors();
    match target {
        MonitorTarget::SpanAll => unsafe {
            let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            }
        },
        MonitorTarget::Device(name) => monitors
            .iter()
            .find(|m| m.device_name == *name)
            .or_else(|| monitors.iter().find(|m| m.is_primary))
            .or_else(|| monitors.first())
            .map(|m| m.rect)
            .unwrap_or(RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }),
        MonitorTarget::Primary => monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| monitors.first())
            .map(|m| m.rect)
            .unwrap_or(RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }),
    }
}

/// 将虚拟桌面屏幕坐标矩形转换为指定父窗口的客户区坐标矩形。
pub fn screen_rect_to_client_rect(parent: HWND, screen_rect: RECT) -> RECT {
    let mut tl = windows::Win32::Foundation::POINT {
        x: screen_rect.left,
        y: screen_rect.top,
    };
    let mut br = windows::Win32::Foundation::POINT {
        x: screen_rect.right,
        y: screen_rect.bottom,
    };
    unsafe {
        let _ = ScreenToClient(parent, &mut tl);
        let _ = ScreenToClient(parent, &mut br);
    }
    RECT {
        left: tl.x,
        top: tl.y,
        right: br.x,
        bottom: br.y,
    }
}

/// 定位或触发创建 Windows 桌面图标层背后的 `WorkerW` 容器窗口。
///
/// 兼容逻辑：
/// 1. 向 `Progman` 发送 `0x052C` 消息；
/// 2. 传统 Windows：`WorkerW` 是包含 `SHELLDLL_DefView` 的顶层 `WorkerW` 的下一个兄弟窗口；
/// 3. Windows 11 24H2/25H2/26H2：`SHELLDLL_DefView` 与 `WorkerW` 可能都挂在 `Progman` 子级，
///    优先查找 `Progman` 下位于 `SHELLDLL_DefView` 之后的 `WorkerW`；
/// 4. 兜底回退到 `Progman` 本身。
pub fn find_desktop_workerw() -> Result<HWND, String> {
    let progman = unsafe { FindWindowW(w!("Progman"), None) }
        .map_err(|e| format!("无法找到 Progman 桌面窗口: {e}"))?;

    // 发送未公开消息请求资源管理器在桌面图标层后拆分出 WorkerW。
    let mut result = 0usize;
    unsafe {
        let _ = SendMessageTimeoutW(
            progman,
            WM_SPAWN_WORKERW,
            windows::Win32::Foundation::WPARAM(0x0D),
            LPARAM(0x01),
            SMTO_NORMAL,
            PROGMAN_MSG_TIMEOUT_MS,
            Some(&mut result),
        );
        let _ = SendMessageTimeoutW(
            progman,
            WM_SPAWN_WORKERW,
            windows::Win32::Foundation::WPARAM(0),
            LPARAM(0),
            SMTO_NORMAL,
            PROGMAN_MSG_TIMEOUT_MS,
            Some(&mut result),
        );
    }

    // 优先检查 Windows 11 24H2+ 层级：Progman -> SHELLDLL_DefView / WorkerW。
    if let Ok(def_view) = unsafe { FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None) }
        && !def_view.is_invalid()
    {
        // 在 Progman 子级中查找 SHELLDLL_DefView 后面的 WorkerW。
        if let Ok(child_worker) =
            unsafe { FindWindowExW(Some(progman), Some(def_view), w!("WorkerW"), None) }
            && !child_worker.is_invalid()
        {
            return Ok(child_worker);
        }
        // 或者任意 Progman 直属 WorkerW。
        if let Ok(child_worker) =
            unsafe { FindWindowExW(Some(progman), None, w!("WorkerW"), None) }
            && !child_worker.is_invalid()
        {
            return Ok(child_worker);
        }
    }

    // 传统层级：枚举顶层窗口，找到拥有 SHELLDLL_DefView 的窗口，取其后的 WorkerW 兄弟窗口。
    struct SearchState {
        workerw: Option<HWND>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut SearchState) };
        let def_view = unsafe { FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None) };
        if let Ok(view) = def_view
            && !view.is_invalid()
        {
            // 先查顶层兄弟 WorkerW。
            if let Ok(next_worker) = unsafe { FindWindowExW(None, Some(hwnd), w!("WorkerW"), None) }
                && !next_worker.is_invalid()
            {
                state.workerw = Some(next_worker);
                return BOOL(0);
            }
            // 再查下一个兄弟窗口。
            if let Ok(sibling) = unsafe { GetWindow(hwnd, GW_HWNDNEXT) }
                && !sibling.is_invalid()
                && get_window_class_name(sibling) == "WorkerW"
            {
                state.workerw = Some(sibling);
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut state = SearchState { workerw: None };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut state as *mut _ as isize));
    }

    Ok(state.workerw.unwrap_or(progman))
}

/// 判断当前前台窗口是否正全屏覆盖目标显示器（跳过桌面及壳窗口）。
pub fn is_foreground_fullscreen(target_rect: RECT, self_hwnd: Option<HWND>) -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() {
        return false;
    }
    if let Some(mine) = self_hwnd
        && fg == mine
    {
        return false;
    }
    // 忽略当前壁纸管理进程自身窗口（如全屏/最大化浏览壁纸库时）。
    let mut fg_pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
    }
    if fg_pid != 0 && fg_pid == unsafe { GetCurrentProcessId() } {
        return false;
    }
    if unsafe { IsIconic(fg).as_bool() || !IsWindowVisible(fg).as_bool() } {
        return false;
    }

    let cls = get_window_class_name(fg);
    if matches!(
        cls.as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "XamlExplorerHostIslandWindow"
            | "TopLevelWindowForOverflowXamlIsland"
    ) {
        return false;
    }

    let mut fg_rect = RECT::default();
    if unsafe { GetWindowRect(fg, &mut fg_rect).is_err() } {
        return false;
    }

    fg_rect.left <= target_rect.left + FULLSCREEN_TOLERANCE_PX
        && fg_rect.top <= target_rect.top + FULLSCREEN_TOLERANCE_PX
        && fg_rect.right >= target_rect.right - FULLSCREEN_TOLERANCE_PX
        && fg_rect.bottom >= target_rect.bottom - FULLSCREEN_TOLERANCE_PX
}

/// 判断当前前台窗口是否正全屏或最大化（忽略桌面壳窗口及本进程自身窗口），
/// 用于在办公/游戏时智能避让左侧 Dock 与灵动胶囊。
pub fn is_foreground_maximized_or_fullscreen(target_rect: RECT) -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() {
        return false;
    }
    let mut fg_pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
    }
    if fg_pid != 0 && fg_pid == unsafe { GetCurrentProcessId() } {
        return false;
    }
    if unsafe { IsIconic(fg).as_bool() || !IsWindowVisible(fg).as_bool() } {
        return false;
    }
    let cls = get_window_class_name(fg);
    if matches!(
        cls.as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "XamlExplorerHostIslandWindow"
            | "TopLevelWindowForOverflowXamlIsland"
    ) {
        return false;
    }
    if unsafe { IsZoomed(fg).as_bool() } {
        return true;
    }
    is_foreground_fullscreen(target_rect, None)
}

/// 判断当前 Windows 会话是否处于锁屏/安全桌面状态（如 `Win+L` 或 UAC）。
///
/// 通过 `OpenInputDesktop` 检查当前输入桌面名称是否为 `"Default"`，
/// 锁屏期间暂停动态壁纸可显著降低后台 GPU/CPU 功耗。
pub fn is_session_locked() -> bool {
    let Ok(hdesk) = (unsafe { OpenInputDesktop(Default::default(), false, DESKTOP_ACCESS_FLAGS(0x0001)) }) else {
        // 无法打开输入桌面（典型为锁屏或安全桌面 Winlogon）。
        return true;
    };
    let mut buf = [0u16; 128];
    let mut needed = 0u32;
    let ok = unsafe {
        GetUserObjectInformationW(
            windows::Win32::Foundation::HANDLE(hdesk.0),
            UOI_NAME,
            Some(buf.as_mut_ptr() as *mut _),
            (buf.len() * 2) as u32,
            Some(&mut needed),
        )
        .is_ok()
    };
    unsafe {
        let _ = CloseDesktop(hdesk);
    }
    if !ok {
        return true;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let name = String::from_utf16_lossy(&buf[..len]);
    !name.eq_ignore_ascii_case("Default")
}

/// 写入 `HKCU\Control Panel\Desktop` 中的缩放模式并调用系统 API 应用静态图片壁纸。
pub fn set_static_wallpaper(image_path: &Path, scale_mode: ScaleMode) -> Result<(), String> {
    if !image_path.exists() {
        return Err(format!("壁纸文件不存在: {}", image_path.display()));
    }

    // 写入 WallpaperStyle / TileWallpaper。
    let subkey = to_wide_null(DESKTOP_REGISTRY_PATH);
    let mut hkey = windows::Win32::System::Registry::HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if status.is_ok() {
        let style_name = to_wide_null("WallpaperStyle");
        let style_val = to_wide_null(scale_mode.windows_wallpaper_style());
        let tile_name = to_wide_null("TileWallpaper");
        let tile_val = to_wide_null("0");

        unsafe {
            let _ = RegSetValueExW(
                hkey,
                PCWSTR(style_name.as_ptr()),
                Some(0),
                REG_SZ,
                Some(std::slice::from_raw_parts(
                    style_val.as_ptr() as *const u8,
                    style_val.len() * 2,
                )),
            );
            let _ = RegSetValueExW(
                hkey,
                PCWSTR(tile_name.as_ptr()),
                Some(0),
                REG_SZ,
                Some(std::slice::from_raw_parts(
                    tile_val.as_ptr() as *const u8,
                    tile_val.len() * 2,
                )),
            );
            let _ = RegCloseKey(hkey);
        }
    }

    let wide_path = to_wide_null(image_path);
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(wide_path.as_ptr() as *mut _),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
        .map_err(|e| format!("设置系统壁纸失败: {e}"))
    }
}

/// 设置或取消当前可执行文件的 Windows 开机自启。
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let subkey = to_wide_null(RUN_REGISTRY_PATH);
    let val_name = to_wide_null(RUN_REGISTRY_VALUE_NAME);
    let mut hkey = windows::Win32::System::Registry::HKEY::default();

    unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        )
        .ok()
        .map_err(|e| format!("打开开机自启注册表失败: {e}"))?;
    }

    let res = if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("获取程序路径失败: {e}"))?;
        let quoted = format!("\"{}\"", exe.display());
        let wide_val = to_wide_null(quoted);
        unsafe {
            RegSetValueExW(
                hkey,
                PCWSTR(val_name.as_ptr()),
                Some(0),
                REG_SZ,
                Some(std::slice::from_raw_parts(
                    wide_val.as_ptr() as *const u8,
                    wide_val.len() * 2,
                )),
            )
            .ok()
            .map_err(|e| format!("写入开机自启项失败: {e}"))
        }
    } else {
        unsafe {
            let _ = RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
        }
        Ok(())
    };

    unsafe {
        let _ = RegCloseKey(hkey);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumerate_monitors_finds_primary_with_valid_size() {
        let monitors = enumerate_monitors();
        assert!(!monitors.is_empty(), "应至少检测到一台显示器");
        assert!(monitors.iter().any(|m| m.is_primary), "应存在主显示器");
        for m in &monitors {
            assert!(m.rect.right > m.rect.left, "显示器宽度必须大于 0");
            assert!(m.rect.bottom > m.rect.top, "显示器高度必须大于 0");
            assert!(!m.display_label().is_empty());
        }
    }

    #[test]
    fn find_desktop_workerw_succeeds_and_is_repeatable() {
        let first = find_desktop_workerw().expect("首次查找 WorkerW 应成功");
        let second = find_desktop_workerw().expect("重复查找 WorkerW 应成功");
        assert!(!first.is_invalid());
        assert!(!second.is_invalid());
    }

    #[test]
    fn resolve_target_screen_rect_and_client_mapping_work() {
        let rect = resolve_target_screen_rect(&MonitorTarget::Primary);
        assert!(rect.right > rect.left);
        assert!(rect.bottom > rect.top);

        let workerw = find_desktop_workerw().expect("WorkerW 句柄有效");
        let client = screen_rect_to_client_rect(workerw, rect);
        assert_eq!(client.right - client.left, rect.right - rect.left);
        assert_eq!(client.bottom - client.top, rect.bottom - rect.top);
    }

    #[test]
    fn is_session_locked_does_not_panic() {
        let _locked = is_session_locked();
    }

    #[test]
    fn get_primary_work_area_returns_valid_rect() {
        let wa = get_primary_work_area();
        assert!(wa.right > wa.left);
        assert!(wa.bottom > wa.top);
    }

    #[test]
    fn single_instance_guard_blocks_second_acquire() {
        let name = format!(r"Local\WallpaperRs_Test_Mutex_{}", std::process::id());
        let first = acquire_named_mutex(&name).expect("首次获取测试互斥锁应成功");
        let second = acquire_named_mutex(&name);
        assert!(second.is_none(), "重复获取测试互斥锁应返回 None");
        drop(first);
    }
}
