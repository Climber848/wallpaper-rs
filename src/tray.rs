//! 原生 Win32 系统托盘图标与右键菜单模块。
//!
//! 无需引入额外第三方托盘库，在独立消息循环线程中维护系统托盘图标并向主界面派发指令。

use crate::config::APP_NAME;
use crate::desktop::{
    TRAY_WINDOW_CLASS_NAME, register_show_existing_message, to_wide_null,
};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, IDI_APPLICATION, LoadIconW, MF_SEPARATOR,
    MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TrackPopupMenu, TranslateMessage, WM_APP, WM_COMMAND,
    WM_DESTROY, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WNDCLASSW,
};
use windows::core::{PCWSTR, w};

/// 托盘回调自定义消息号。
const WM_TRAY_CALLBACK: u32 = WM_APP + 101;
/// 托盘图标唯一 ID。
const TRAY_ICON_ID: u32 = 1;

static SHOW_EXISTING_MSG: OnceLock<u32> = OnceLock::new();

/// 托盘右键菜单命令 ID 常量。
const CMD_SHOW: usize = 1001;
const CMD_TOGGLE_PAUSE: usize = 1002;
const CMD_TOGGLE_MUTE: usize = 1003;
const CMD_NEXT: usize = 1004;
const CMD_TOGGLE_DOCK: usize = 1005;
const CMD_TOGGLE_DESKTOP_ICONS: usize = 1006;
const CMD_QUIT: usize = 1007;

static TRAY_SENDER: OnceLock<Sender<TrayCommand>> = OnceLock::new();

/// 托盘发送给主界面线程的操作指令。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    /// 显示并置顶主窗口。
    ShowWindow,
    /// 切换视频暂停/恢复。
    TogglePause,
    /// 切换静音状态。
    ToggleMute,
    /// 切换到下一张壁纸。
    NextWallpaper,
    /// 显示或隐藏左侧 macOS 风格桌面图标 Dock。
    ToggleDock,
    /// 切换 Windows 原生桌面图标显示/隐藏。
    ToggleDesktopIcons,
    /// 完全退出程序。
    Quit,
}

/// 系统托盘句柄。
pub struct TrayHandle {
    rx: Receiver<TrayCommand>,
    hwnd_raw: usize,
}

impl TrayHandle {
    /// 启动托盘线程并返回事件接收句柄。
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<TrayCommand>();
        let _ = TRAY_SENDER.set(tx);
        let (hwnd_tx, hwnd_rx) = mpsc::channel::<usize>();

        let _ = thread::Builder::new()
            .name("wallpaper-tray".to_owned())
            .spawn(move || run_tray_thread(hwnd_tx));

        let hwnd_raw = hwnd_rx.recv().unwrap_or(0);
        Self { rx, hwnd_raw }
    }

    /// 非阻塞拉取一条托盘操作指令。
    pub fn try_recv(&self) -> Option<TrayCommand> {
        self.rx.try_recv().ok()
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut _);
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_DESTROY, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// 弹出托盘右键菜单。
fn show_context_menu(hwnd: HWND) {
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };

    unsafe {
        let _ = AppendMenuW(menu, MF_STRING, CMD_SHOW, w!("打开主界面"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_PAUSE, w!("暂停 / 恢复播放"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_MUTE, w!("静音 / 开启声音"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_NEXT, w!("切换下一张壁纸"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_DOCK, w!("显示/隐藏左侧 Dock"));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_TOGGLE_DESKTOP_ICONS,
            w!("隐藏/显示原生桌面图标"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("退出软件"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
    }
}

/// 发送指令到主界面。
fn emit_command(cmd: TrayCommand) {
    if let Some(tx) = TRAY_SENDER.get() {
        let _ = tx.send(cmd);
    }
}

/// 托盘隐藏窗口过程。
unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(&show_msg) = SHOW_EXISTING_MSG.get()
        && show_msg != 0
        && msg == show_msg
    {
        emit_command(TrayCommand::ShowWindow);
        return LRESULT(0);
    }

    match msg {
        WM_TRAY_CALLBACK => {
            let mouse_msg = (lparam.0 & 0xFFFF) as u32;
            match mouse_msg {
                WM_LBUTTONDBLCLK => emit_command(TrayCommand::ShowWindow),
                WM_RBUTTONUP => show_context_menu(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd_id = wparam.0 & 0xFFFF;
            match cmd_id {
                CMD_SHOW => emit_command(TrayCommand::ShowWindow),
                CMD_TOGGLE_PAUSE => emit_command(TrayCommand::TogglePause),
                CMD_TOGGLE_MUTE => emit_command(TrayCommand::ToggleMute),
                CMD_NEXT => emit_command(TrayCommand::NextWallpaper),
                CMD_TOGGLE_DOCK => emit_command(TrayCommand::ToggleDock),
                CMD_TOGGLE_DESKTOP_ICONS => emit_command(TrayCommand::ToggleDesktopIcons),
                CMD_QUIT => emit_command(TrayCommand::Quit),
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: TRAY_ICON_ID,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                let _ = DestroyWindow(hwnd);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// 托盘消息循环线程入口。
fn run_tray_thread(hwnd_tx: Sender<usize>) {
    let _ = SHOW_EXISTING_MSG.set(register_show_existing_message());
    let class_name = to_wide_null(TRAY_WINDOW_CLASS_NAME);
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        let _ = hwnd_tx.send(0);
        return;
    };

    let wc = WNDCLASSW {
        lpfnWndProc: Some(tray_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            w!("WallpaperRsTray"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }) else {
        let _ = hwnd_tx.send(0);
        return;
    };

    // 添加系统托盘图标（优先使用内嵌 EXE 图标资源 ID 1，失败回退默认图标）。
    let hicon = unsafe {
        LoadIconW(Some(hinstance.into()), PCWSTR(1usize as *const u16))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default()
    };
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY_CALLBACK,
        hIcon: hicon,
        ..Default::default()
    };

    let tip = to_wide_null(APP_NAME);
    let copy_len = tip.len().min(nid.szTip.len());
    nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);

    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }

    let _ = hwnd_tx.send(hwnd.0 as usize);

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0).as_bool() } {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
