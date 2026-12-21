//! Windows Media Foundation (`IMFMediaEngine`) 动态视频壁纸播放引擎。
//!
//! 在独立线程中创建挂载于桌面 `WorkerW` 之下的无边框子窗口，
//! 并使用 Media Foundation 硬件解码模式实现低占用无缝循环播放。

use crate::config::{MonitorTarget, ScaleMode};
use crate::desktop::{
    find_desktop_workerw, is_session_locked, resolve_target_screen_rect,
    screen_rect_to_client_rect, to_wide_null,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows::Win32::Media::MediaFoundation::{
    CLSID_MFMediaEngineClassFactory, IMFMediaEngine, IMFMediaEngineClassFactory,
    IMFMediaEngineEx, IMFMediaEngineNotify, IMFMediaEngineNotify_Impl, MF_MEDIA_ENGINE_CALLBACK,
    MF_MEDIA_ENGINE_EVENT, MF_MEDIA_ENGINE_EVENT_CANPLAY, MF_MEDIA_ENGINE_EVENT_ENDED,
    MF_MEDIA_ENGINE_EVENT_ERROR, MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY,
    MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA, MF_MEDIA_ENGINE_PLAYBACK_HWND,
    MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, MF_VERSION, MFARGB, MFCreateAttributes, MFShutdown,
    MFStartup, MFSTARTUP_FULL, MFVideoNormalizedRect,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_TOP, IsWindow, MSG,
    PM_REMOVE, PeekMessageW, RegisterClassW, SW_SHOWNA, SWP_NOACTIVATE, SetParent, SetWindowPos,
    ShowWindow, TranslateMessage, WM_DESTROY, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};
use windows::core::{BSTR, Interface, PCWSTR, implement, w};

/// 视频宿主窗口类名。
const VIDEO_HOST_CLASS_NAME: &str = "WallpaperRsVideoHost";
/// 播放线程事件轮询休眠间隔（毫秒）。
const PLAYER_LOOP_SLEEP_MS: u64 = 16;
/// 宿主窗口、WorkerW、显示器拓扑与锁屏状态巡检周期（毫秒）。
const WATCHDOG_INTERVAL_MS: u64 = 1500;

/// 判断两个 RECT 是否完全一致。
const fn rects_equal(a: RECT, b: RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

/// 发送给视频播放线程的控制命令。
#[derive(Debug, Clone)]
pub enum PlayerCommand {
    /// 加载并播放指定视频文件。
    PlayVideo {
        path: PathBuf,
        muted: bool,
        volume: f32,
        rate: f32,
        scale_mode: ScaleMode,
        monitor_target: MonitorTarget,
    },
    /// 停止并隐藏视频宿主窗口（切换为静态壁纸时调用）。
    StopVideo,
    /// 设置暂停或恢复播放。
    SetPaused(bool),
    /// 设置静音状态。
    SetMuted(bool),
    /// 设置音量（0.0 ~ 1.0）。
    SetVolume(f32),
    /// 设置播放倍速。
    SetRate(f32),
    /// 更新画面缩放模式。
    SetScaleMode(ScaleMode),
    /// 更新目标显示器区域。
    SetMonitorTarget(MonitorTarget),
    /// 关闭播放线程并清理资源。
    Shutdown,
}

/// 播放线程上报给 UI 线程的状态消息。
#[derive(Debug, Clone)]
pub enum PlayerEvent {
    /// 视频元数据已加载（含原生分辨率）。
    VideoReady { path: PathBuf, width: u32, height: u32 },
    /// 播放出错提示。
    Error(String),
}

/// 控制后台 Media Foundation 视频播放线程的句柄。
pub struct VideoPlayerHandle {
    tx: Sender<PlayerCommand>,
    event_rx: Receiver<PlayerEvent>,
    join: Option<thread::JoinHandle<()>>,
}

impl VideoPlayerHandle {
    /// 启动后台播放线程并返回控制句柄。
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<PlayerCommand>();
        let (event_tx, event_rx) = mpsc::channel::<PlayerEvent>();

        let join = thread::Builder::new()
            .name("wallpaper-mf-player".to_owned())
            .spawn(move || run_player_thread(rx, event_tx))
            .ok();

        Self { tx, event_rx, join }
    }

    /// 发送控制命令到播放线程。
    pub fn send(&self, cmd: PlayerCommand) {
        let _ = self.tx.send(cmd);
    }

    /// 非阻塞拉取一条来自播放线程的状态事件。
    pub fn try_recv_event(&self) -> Option<PlayerEvent> {
        self.event_rx.try_recv().ok()
    }
}

impl Drop for VideoPlayerHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(PlayerCommand::Shutdown);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

/// Media Foundation 回调内部事件（带代际号，丢弃已销毁旧引擎的滞后回调）。
enum NotifySignal {
    CanPlay {
        generation: u64,
    },
    MetadataLoaded {
        generation: u64,
    },
    Ended {
        generation: u64,
    },
    Error {
        generation: u64,
        code: u32,
        hresult: u32,
    },
}

/// 实现 `IMFMediaEngineNotify` 接收播放引擎异步事件。
#[implement(IMFMediaEngineNotify)]
struct EngineNotify {
    generation: u64,
    tx: Sender<NotifySignal>,
}

impl IMFMediaEngineNotify_Impl for EngineNotify_Impl {
    fn EventNotify(&self, event: u32, param1: usize, param2: u32) -> windows::core::Result<()> {
        let evt = MF_MEDIA_ENGINE_EVENT(event as i32);
        if evt == MF_MEDIA_ENGINE_EVENT_CANPLAY || evt == MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY {
            let _ = self.tx.send(NotifySignal::CanPlay {
                generation: self.generation,
            });
        } else if evt == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA {
            let _ = self.tx.send(NotifySignal::MetadataLoaded {
                generation: self.generation,
            });
        } else if evt == MF_MEDIA_ENGINE_EVENT_ENDED {
            let _ = self.tx.send(NotifySignal::Ended {
                generation: self.generation,
            });
        } else if evt == MF_MEDIA_ENGINE_EVENT_ERROR {
            let _ = self.tx.send(NotifySignal::Error {
                generation: self.generation,
                code: param1 as u32,
                hresult: param2,
            });
        }
        Ok(())
    }
}

/// 宿主窗口默认过程。
unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DESTROY {
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// 创建并挂接到 `WorkerW` 下的视频宿主子窗口，返回 `(host_hwnd, workerw_hwnd, screen_rect, client_dst_rect)`。
fn create_host_window(monitor_target: &MonitorTarget) -> Result<(HWND, HWND, RECT, RECT), String> {
    let workerw = find_desktop_workerw()?;
    let screen_rect = resolve_target_screen_rect(monitor_target);
    let client_rect = screen_rect_to_client_rect(workerw, screen_rect);
    let width = (client_rect.right - client_rect.left).max(1);
    let height = (client_rect.bottom - client_rect.top).max(1);

    let class_name = to_wide_null(VIDEO_HOST_CLASS_NAME);
    let hinstance = unsafe { GetModuleHandleW(None) }
        .map_err(|e| format!("获取模块句柄失败: {e}"))?;

    let wc = WNDCLASSW {
        lpfnWndProc: Some(host_wnd_proc),
        hInstance: hinstance.into(),
        hbrBackground: unsafe { HBRUSH(GetStockObject(BLACK_BRUSH).0) },
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    // 重复注册时系统会返回错误，此处安全忽略。
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    // 使用 WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT 防止抢焦点、
    // 避免出现在 Alt+Tab 并确保鼠标点击穿透到桌面图标层。
    let ex_style = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT;
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(class_name.as_ptr()),
            w!("WallpaperRsVideo"),
            WS_POPUP | WS_CLIPSIBLINGS,
            client_rect.left,
            client_rect.top,
            width,
            height,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .map_err(|e| format!("创建视频宿主窗口失败: {e}"))?;

    unsafe {
        let _ = SetParent(hwnd, Some(workerw));
        let style = WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS;
        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowLongW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWL_STYLE,
            style.0 as i32,
        );
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            client_rect.left,
            client_rect.top,
            width,
            height,
            SWP_NOACTIVATE,
        );
        let _ = ShowWindow(hwnd, SW_SHOWNA);
    }

    Ok((
        hwnd,
        workerw,
        screen_rect,
        RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        },
    ))
}

/// 更新宿主窗口在桌面上的位置与尺寸（仅在 `workerw` 句柄变化时才调用 `SetParent`）。
fn reposition_host_window(
    hwnd: HWND,
    current_workerw: Option<HWND>,
    monitor_target: &MonitorTarget,
) -> Result<(HWND, RECT, RECT), String> {
    let workerw = find_desktop_workerw()?;
    let screen_rect = resolve_target_screen_rect(monitor_target);
    let client_rect = screen_rect_to_client_rect(workerw, screen_rect);
    let width = (client_rect.right - client_rect.left).max(1);
    let height = (client_rect.bottom - client_rect.top).max(1);

    unsafe {
        if current_workerw != Some(workerw) {
            let _ = SetParent(hwnd, Some(workerw));
        }
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            client_rect.left,
            client_rect.top,
            width,
            height,
            SWP_NOACTIVATE,
        );
    }

    Ok((
        workerw,
        screen_rect,
        RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        },
    ))
}

/// 计算并应用 Media Foundation 视频画面缩放与裁剪矩形。
fn apply_video_layout(
    engine: &IMFMediaEngine,
    dst_rect: RECT,
    scale_mode: ScaleMode,
) {
    // 媒体尚未就绪（HAVE_NOTHING）时不调用 UpdateVideoStream，防止切换期崩溃。
    if unsafe { engine.GetReadyState() } == 0 {
        return;
    }
    let Ok(engine_ex) = engine.cast::<IMFMediaEngineEx>() else {
        return;
    };

    let dst_w = (dst_rect.right - dst_rect.left).max(1) as f32;
    let dst_h = (dst_rect.bottom - dst_rect.top).max(1) as f32;

    let mut vid_w = 0u32;
    let mut vid_h = 0u32;
    let has_size = unsafe { engine.GetNativeVideoSize(Some(&mut vid_w), Some(&mut vid_h)) }.is_ok()
        && vid_w > 0
        && vid_h > 0;

    let border = MFARGB {
        rgbBlue: 0,
        rgbGreen: 0,
        rgbRed: 0,
        rgbAlpha: 255,
    };

    if !has_size || scale_mode == ScaleMode::Stretch {
        let src = MFVideoNormalizedRect {
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
        };
        unsafe {
            let _ = engine_ex.UpdateVideoStream(Some(&src), Some(&dst_rect), Some(&border));
        }
        return;
    }

    let vid_aspect = vid_w as f32 / vid_h as f32;
    let dst_aspect = dst_w / dst_h;

    match scale_mode {
        ScaleMode::Fill => {
            // 等比裁剪居中填满屏幕。
            let (left, top, right, bottom) = if vid_aspect > dst_aspect {
                let visible_w = dst_aspect / vid_aspect;
                let margin = (1.0 - visible_w) * 0.5;
                (margin, 0.0, 1.0 - margin, 1.0)
            } else {
                let visible_h = vid_aspect / dst_aspect;
                let margin = (1.0 - visible_h) * 0.5;
                (0.0, margin, 1.0, 1.0 - margin)
            };
            let src = MFVideoNormalizedRect {
                left,
                top,
                right,
                bottom,
            };
            unsafe {
                let _ = engine_ex.UpdateVideoStream(Some(&src), Some(&dst_rect), Some(&border));
            }
        }
        ScaleMode::Fit => {
            // 等比缩放完整显示，两侧留黑边。
            let src = MFVideoNormalizedRect {
                left: 0.0,
                top: 0.0,
                right: 1.0,
                bottom: 1.0,
            };
            let (target_w, target_h) = if vid_aspect > dst_aspect {
                (dst_w, dst_w / vid_aspect)
            } else {
                (dst_h * vid_aspect, dst_h)
            };
            let offset_x = ((dst_w - target_w) * 0.5) as i32;
            let offset_y = ((dst_h - target_h) * 0.5) as i32;
            let fitted = RECT {
                left: dst_rect.left + offset_x,
                top: dst_rect.top + offset_y,
                right: dst_rect.left + offset_x + target_w as i32,
                bottom: dst_rect.top + offset_y + target_h as i32,
            };
            unsafe {
                let _ = engine_ex.UpdateVideoStream(Some(&src), Some(&fitted), Some(&border));
            }
        }
        ScaleMode::Stretch => {}
    }
}

/// 将本地路径转换为 Media Foundation 可靠识别的 `file:///` URI。
///
/// 重要：Windows `IMFMediaEngine::SetSource` 对中文及全角字符的 UTF-8 百分号编码兼容性较差，
/// 会触发错误码 `4`（`MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED`）。因此此处保留原始 Unicode 字符，
/// 仅对 URI 保留分隔符（`%`、`#`、`?`、空格）进行转义。
fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let stripped = raw.strip_prefix("//?/").unwrap_or(&raw);
    let mut encoded = String::with_capacity(stripped.len() + 16);
    encoded.push_str("file:///");
    for ch in stripped.chars() {
        match ch {
            '%' => encoded.push_str("%25"),
            ' ' => encoded.push_str("%20"),
            '#' => encoded.push_str("%23"),
            '?' => encoded.push_str("%3F"),
            _ => encoded.push(ch),
        }
    }
    encoded
}

/// 创建 Media Foundation `IMFMediaEngine` 实例。
fn create_media_engine(
    hwnd: HWND,
    generation: u64,
    notify_tx: Sender<NotifySignal>,
) -> Result<IMFMediaEngine, String> {
    let factory: IMFMediaEngineClassFactory = unsafe {
        CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)
    }
    .map_err(|e| format!("创建 MediaEngine 工厂失败: {e}"))?;

    let mut attrs = None;
    unsafe { MFCreateAttributes(&mut attrs, 3) }
        .map_err(|e| format!("创建 MediaFoundation 属性集失败: {e}"))?;
    let attrs = attrs.ok_or_else(|| "MediaFoundation 属性集为空".to_owned())?;

    let callback: IMFMediaEngineNotify = EngineNotify {
        generation,
        tx: notify_tx,
    }
    .into();
    unsafe {
        attrs
            .SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &callback)
            .map_err(|e| format!("设置回调失败: {e}"))?;
        attrs
            .SetUINT32(
                &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
                DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
            )
            .map_err(|e| format!("设置视频输出格式失败: {e}"))?;
        attrs
            .SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, hwnd.0 as u64)
            .map_err(|e| format!("绑定播放窗口句柄失败: {e}"))?;
    }

    let _ = COLORREF(0);
    unsafe { factory.CreateInstance(0, &attrs) }
        .map_err(|e| format!("实例化 IMFMediaEngine 失败: {e}"))
}

/// 安全销毁当前视频宿主窗口（若窗口仍有效）。
fn destroy_host_window(host_hwnd: &mut Option<HWND>) {
    if let Some(hwnd) = host_hwnd.take()
        && unsafe { IsWindow(Some(hwnd)).as_bool() }
    {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

/// 安全销毁当前 `IMFMediaEngine` 实例。
fn shutdown_engine(engine: &mut Option<IMFMediaEngine>) {
    if let Some(eng) = engine.take() {
        unsafe {
            let _ = eng.Pause();
            let _ = eng.Shutdown();
        }
    }
}

/// 播放线程主循环。
fn run_player_thread(rx: Receiver<PlayerCommand>, event_tx: Sender<PlayerEvent>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
            let _ = event_tx.send(PlayerEvent::Error(format!("初始化 MediaFoundation 失败: {e}")));
            CoUninitialize();
            return;
        }
    }

    let (notify_tx, notify_rx) = mpsc::channel::<NotifySignal>();
    let mut host_hwnd: Option<HWND> = None;
    let mut current_workerw: Option<HWND> = None;
    let mut current_monitor: Option<MonitorTarget> = None;
    let mut last_screen_rect: Option<RECT> = None;
    let mut engine: Option<IMFMediaEngine> = None;
    let mut active_gen: u64 = 0;
    let mut dst_rect = RECT::default();
    let mut current_scale = ScaleMode::Fill;
    let mut current_muted = true;
    let mut current_volume: f32 = 0.0;
    let mut current_rate: f32 = 1.0;
    let mut current_video_path: Option<PathBuf> = None;
    let mut is_video_active = false;
    let mut desired_paused = false;
    let mut session_locked = false;
    let mut last_watchdog = Instant::now();

    'main: loop {
        // 1. 泵取 Win32 窗口消息。
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // 2. 处理 Media Foundation 回调事件（忽略已销毁旧引擎的滞后事件）。
        while let Ok(sig) = notify_rx.try_recv() {
            if let Some(ref eng) = engine {
                match sig {
                    NotifySignal::MetadataLoaded { generation } if generation == active_gen => {
                        apply_video_layout(eng, dst_rect, current_scale);
                        let mut vw = 0u32;
                        let mut vh = 0u32;
                        if unsafe { eng.GetNativeVideoSize(Some(&mut vw), Some(&mut vh)) }.is_ok()
                            && let Some(ref path) = current_video_path
                        {
                            let _ = event_tx.send(PlayerEvent::VideoReady {
                                path: path.clone(),
                                width: vw,
                                height: vh,
                            });
                        }
                    }
                    NotifySignal::CanPlay { generation } if generation == active_gen => {
                        apply_video_layout(eng, dst_rect, current_scale);
                        if !desired_paused && !session_locked {
                            let _ = unsafe { eng.Play() };
                        }
                    }
                    NotifySignal::Ended { generation } if generation == active_gen => {
                        if !desired_paused && !session_locked {
                            let _ = unsafe { eng.Play() };
                        }
                    }
                    NotifySignal::Error {
                        generation,
                        code,
                        hresult,
                    } if generation == active_gen => {
                        let detail = match code {
                            1 => "加载被中止（ABORTED）",
                            2 => "网络或读取错误（NETWORK）",
                            3 => "视频解码失败（DECODE）",
                            4 => "源不支持或窗口/路径异常（SRC_NOT_SUPPORTED）",
                            _ => "未知错误",
                        };
                        let _ = event_tx.send(PlayerEvent::Error(format!(
                            "视频解码或播放失败（错误码: {code} - {detail}, HRESULT: 0x{hresult:08X}）"
                        )));
                    }
                    _ => {}
                }
            }
        }

        // 3. 处理 UI 控制命令（批量拉取并合并连续的 PlayVideo 指令，避免连点切源抖动）。
        let mut pending_cmds = Vec::new();
        loop {
            match rx.try_recv() {
                Ok(cmd) => pending_cmds.push(cmd),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break 'main,
            }
        }

        let last_play_idx = pending_cmds
            .iter()
            .rposition(|c| matches!(c, PlayerCommand::PlayVideo { .. }));
        let last_stop_idx = pending_cmds
            .iter()
            .rposition(|c| matches!(c, PlayerCommand::StopVideo));

        for (idx, cmd) in pending_cmds.into_iter().enumerate() {
            // 若队列后面还有更新的 PlayVideo / StopVideo，则跳过中间过时的 PlayVideo。
            if matches!(cmd, PlayerCommand::PlayVideo { .. }) {
                let newer_play = last_play_idx.map(|l| l > idx).unwrap_or(false);
                let newer_stop = last_stop_idx.map(|l| l > idx).unwrap_or(false);
                if newer_play || newer_stop {
                    continue;
                }
            }

            match cmd {
                PlayerCommand::PlayVideo {
                    path,
                    muted,
                    volume,
                    rate,
                    scale_mode,
                    monitor_target,
                } => {
                    current_scale = scale_mode;
                    current_muted = muted;
                    current_volume = volume;
                    current_rate = rate;
                    current_video_path = Some(path.clone());
                    is_video_active = true;
                    desired_paused = false;

                    // 先安全销毁旧的 MediaEngine 实例，彻底避免切源时 mfmediaengine.dll 闪退。
                    active_gen = active_gen.wrapping_add(1);
                    shutdown_engine(&mut engine);

                    // 关键修复：切换静态壁纸（SPI_SETDESKWALLPAPER）时 Windows 11 会销毁并重建 WorkerW，
                    // 导致原宿主子窗口失效（ERROR_INVALID_WINDOW_HANDLE 0x80070578）。
                    // 每次播放前必须校验 IsWindow 以及 WorkerW 是否变更，失效时重建宿主窗口。
                    let latest_workerw = find_desktop_workerw().ok();
                    let hwnd_alive = host_hwnd
                        .map(|h| unsafe { IsWindow(Some(h)).as_bool() })
                        .unwrap_or(false);
                    let workerw_changed = match (current_workerw, latest_workerw) {
                        (Some(old), Some(new)) => old != new,
                        _ => true,
                    };

                    if !hwnd_alive || workerw_changed {
                        destroy_host_window(&mut host_hwnd);
                        current_workerw = None;
                        current_monitor = None;
                        last_screen_rect = None;
                        match create_host_window(&monitor_target) {
                            Ok((hwnd, workerw, screen_rect, rect)) => {
                                host_hwnd = Some(hwnd);
                                current_workerw = Some(workerw);
                                current_monitor = Some(monitor_target.clone());
                                last_screen_rect = Some(screen_rect);
                                dst_rect = rect;
                            }
                            Err(e) => {
                                let _ = event_tx.send(PlayerEvent::Error(e));
                                continue;
                            }
                        }
                    } else if let Some(hwnd) = host_hwnd {
                        if current_monitor.as_ref() != Some(&monitor_target)
                            && let Ok((workerw, screen_rect, rect)) =
                                reposition_host_window(hwnd, current_workerw, &monitor_target)
                        {
                            current_workerw = Some(workerw);
                            current_monitor = Some(monitor_target.clone());
                            last_screen_rect = Some(screen_rect);
                            dst_rect = rect;
                        }
                        unsafe {
                            let _ = ShowWindow(hwnd, SW_SHOWNA);
                        }
                    }

                    if let Some(hwnd) = host_hwnd {
                        match create_media_engine(hwnd, active_gen, notify_tx.clone()) {
                            Ok(eng) => {
                                let uri = path_to_file_uri(&path);
                                let bstr = BSTR::from(uri);
                                unsafe {
                                    let _ = eng.SetLoop(true);
                                    let _ = eng.SetMuted(muted);
                                    let _ = eng.SetVolume(volume.clamp(0.0, 1.0) as f64);
                                    let _ = eng.SetPlaybackRate(rate.clamp(0.25, 4.0) as f64);
                                    let _ = eng.SetAutoPlay(true);
                                    if let Err(e) = eng.SetSource(&bstr) {
                                        let _ = event_tx.send(PlayerEvent::Error(format!(
                                            "加载视频源失败: {e}"
                                        )));
                                    } else {
                                        let _ = eng.Load();
                                    }
                                }
                                engine = Some(eng);
                            }
                            Err(e) => {
                                let _ = event_tx.send(PlayerEvent::Error(e));
                            }
                        }
                    }
                }
                PlayerCommand::StopVideo => {
                    is_video_active = false;
                    desired_paused = true;
                    active_gen = active_gen.wrapping_add(1);
                    shutdown_engine(&mut engine);
                    // 切换静态壁纸时彻底销毁宿主窗口，下次播视频时挂接到最新的 WorkerW。
                    destroy_host_window(&mut host_hwnd);
                    current_workerw = None;
                    current_monitor = None;
                    last_screen_rect = None;
                }
                PlayerCommand::SetPaused(paused) => {
                    desired_paused = paused;
                    if let Some(ref eng) = engine {
                        unsafe {
                            if paused || session_locked {
                                let _ = eng.Pause();
                            } else {
                                let _ = eng.Play();
                            }
                        }
                    }
                }
                PlayerCommand::SetMuted(muted) => {
                    current_muted = muted;
                    if let Some(ref eng) = engine {
                        unsafe {
                            let _ = eng.SetMuted(muted);
                        }
                    }
                }
                PlayerCommand::SetVolume(volume) => {
                    current_volume = volume;
                    if let Some(ref eng) = engine {
                        unsafe {
                            let _ = eng.SetVolume(volume.clamp(0.0, 1.0) as f64);
                        }
                    }
                }
                PlayerCommand::SetRate(rate) => {
                    current_rate = rate;
                    if let Some(ref eng) = engine {
                        unsafe {
                            let _ = eng.SetPlaybackRate(rate.clamp(0.25, 4.0) as f64);
                        }
                    }
                }
                PlayerCommand::SetScaleMode(mode) => {
                    current_scale = mode;
                    if let Some(ref eng) = engine {
                        apply_video_layout(eng, dst_rect, current_scale);
                    }
                }
                PlayerCommand::SetMonitorTarget(target) => {
                    let latest_workerw = find_desktop_workerw().ok();
                    let hwnd_alive = host_hwnd
                        .map(|h| unsafe { IsWindow(Some(h)).as_bool() })
                        .unwrap_or(false);
                    if hwnd_alive
                        && current_workerw == latest_workerw
                        && let Some(hwnd) = host_hwnd
                        && let Ok((workerw, screen_rect, rect)) =
                            reposition_host_window(hwnd, current_workerw, &target)
                    {
                        current_workerw = Some(workerw);
                        current_monitor = Some(target);
                        last_screen_rect = Some(screen_rect);
                        dst_rect = rect;
                        if let Some(ref eng) = engine {
                            apply_video_layout(eng, dst_rect, current_scale);
                        }
                    } else {
                        current_monitor = Some(target);
                    }
                }
                PlayerCommand::Shutdown => {
                    break 'main;
                }
            }
        }

        // 4. 后台巡检：锁屏节能、explorer.exe 重启自愈、显示器分辨率/热插拔自动重定位。
        if is_video_active && last_watchdog.elapsed() >= Duration::from_millis(WATCHDOG_INTERVAL_MS)
        {
            last_watchdog = Instant::now();

            // 4a. 锁屏/安全桌面自动暂停与恢复。
            let now_locked = is_session_locked();
            if now_locked != session_locked {
                session_locked = now_locked;
                if let Some(ref eng) = engine {
                    unsafe {
                        if session_locked || desired_paused {
                            let _ = eng.Pause();
                        } else {
                            let _ = eng.Play();
                        }
                    }
                }
            }

            // 4b. explorer.exe 重启或 WorkerW 变更自愈。
            if !session_locked
                && let Some(ref target) = current_monitor.clone()
                && let Some(ref path) = current_video_path.clone()
            {
                let latest_workerw = find_desktop_workerw().ok();
                let hwnd_alive = host_hwnd
                    .map(|h| unsafe { IsWindow(Some(h)).as_bool() })
                    .unwrap_or(false);
                let workerw_changed = match (current_workerw, latest_workerw) {
                    (Some(old), Some(new)) => old != new,
                    (None, Some(_)) => true,
                    _ => false,
                };

                if !hwnd_alive || workerw_changed {
                    active_gen = active_gen.wrapping_add(1);
                    shutdown_engine(&mut engine);
                    destroy_host_window(&mut host_hwnd);
                    current_workerw = None;
                    last_screen_rect = None;

                    if let Ok((hwnd, workerw, screen_rect, rect)) = create_host_window(target) {
                        host_hwnd = Some(hwnd);
                        current_workerw = Some(workerw);
                        last_screen_rect = Some(screen_rect);
                        dst_rect = rect;
                        if let Ok(eng) = create_media_engine(hwnd, active_gen, notify_tx.clone()) {
                            let uri = path_to_file_uri(path);
                            let bstr = BSTR::from(uri);
                            unsafe {
                                let _ = eng.SetLoop(true);
                                let _ = eng.SetMuted(current_muted);
                                let _ = eng.SetVolume(current_volume.clamp(0.0, 1.0) as f64);
                                let _ = eng.SetPlaybackRate(current_rate.clamp(0.25, 4.0) as f64);
                                let _ = eng.SetAutoPlay(!desired_paused);
                                if eng.SetSource(&bstr).is_ok() {
                                    let _ = eng.Load();
                                }
                            }
                            engine = Some(eng);
                        }
                    }
                } else {
                    // 4c. 显示器热插拔 / 分辨率或 DPI 变更自动重定位。
                    let latest_rect = resolve_target_screen_rect(target);
                    if last_screen_rect.map(|r| !rects_equal(r, latest_rect)).unwrap_or(true)
                        && let Some(hwnd) = host_hwnd
                        && let Ok((workerw, screen_rect, rect)) =
                            reposition_host_window(hwnd, current_workerw, target)
                    {
                        current_workerw = Some(workerw);
                        last_screen_rect = Some(screen_rect);
                        dst_rect = rect;
                        if let Some(ref eng) = engine {
                            apply_video_layout(eng, dst_rect, current_scale);
                        }
                    }
                }
            }
        }

        thread::sleep(Duration::from_millis(PLAYER_LOOP_SLEEP_MS));
    }

    // 清理资源。
    active_gen = active_gen.wrapping_add(1);
    let _ = active_gen;
    shutdown_engine(&mut engine);
    destroy_host_window(&mut host_hwnd);
    unsafe {
        let _ = MFShutdown();
        CoUninitialize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_to_file_uri_preserves_unicode_and_escapes_delimiters() {
        let uri = path_to_file_uri(Path::new(
            r"D:\壁纸\【哲风壁纸】人物剪影-开阔-旷野 2560x1440 #1.mp4",
        ));
        assert!(uri.starts_with("file:///D:/"));
        assert!(uri.contains("【哲风壁纸】"));
        assert!(uri.contains("%20"));
        assert!(uri.contains("%23"));
        assert!(!uri.contains(' '));
        assert!(uri.ends_with(".mp4"));
    }

    #[test]
    fn rapid_video_switch_and_error_recovery_scenario() {
        let player = VideoPlayerHandle::spawn();

        // 连续快速切源（含不存在的文件与中文括号文件名），验证不会闪退并正确合并指令。
        for name in [
            r"C:\nonexistent\【哲风壁纸】视频A.mp4",
            r"C:\nonexistent\【哲风壁纸】视频B.mp4",
            r"C:\nonexistent\视频C #1.mp4",
        ] {
            player.send(PlayerCommand::PlayVideo {
                path: PathBuf::from(name),
                muted: true,
                volume: 0.0,
                rate: 1.0,
                scale_mode: ScaleMode::Fill,
                monitor_target: MonitorTarget::Primary,
            });
        }

        // 叠加缩放、暂停、恢复、静音、倍速、停止指令压力测试。
        player.send(PlayerCommand::SetScaleMode(ScaleMode::Fit));
        player.send(PlayerCommand::SetPaused(true));
        player.send(PlayerCommand::SetPaused(false));
        player.send(PlayerCommand::SetMuted(false));
        player.send(PlayerCommand::SetVolume(0.3));
        player.send(PlayerCommand::SetRate(1.5));
        thread::sleep(Duration::from_millis(600));

        // 再切换一次并停止。
        player.send(PlayerCommand::PlayVideo {
            path: PathBuf::from(r"C:\nonexistent\视频D.mp4"),
            muted: true,
            volume: 0.0,
            rate: 1.0,
            scale_mode: ScaleMode::Stretch,
            monitor_target: MonitorTarget::Primary,
        });
        thread::sleep(Duration::from_millis(400));
        player.send(PlayerCommand::StopVideo);
        thread::sleep(Duration::from_millis(200));

        // 收集并验证播放线程存活（即使报错也不崩溃）。
        while let Some(_ev) = player.try_recv_event() {}
        // Drop 时会自动发送 Shutdown 并 join 播放线程。
        drop(player);
    }

    #[test]
    fn real_video_switch_after_stop_succeeds() {
        let video = PathBuf::from(r"C:\Users\18780\Videos\【哲风壁纸】人物剪影-开阔-旷野_2560x1440.mp4");
        if !video.exists() {
            return;
        }
        let player = VideoPlayerHandle::spawn();

        for round in 1..=2 {
            player.send(PlayerCommand::PlayVideo {
                path: video.clone(),
                muted: true,
                volume: 0.0,
                rate: 1.0,
                scale_mode: ScaleMode::Fill,
                monitor_target: MonitorTarget::Primary,
            });
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut ready = false;
            while std::time::Instant::now() < deadline {
                if let Some(ev) = player.try_recv_event() {
                    match ev {
                        PlayerEvent::VideoReady { width, height, .. } => {
                            assert_eq!(width, 2560);
                            assert_eq!(height, 1440);
                            ready = true;
                            break;
                        }
                        PlayerEvent::Error(e) => panic!("round {round} unexpected error: {e}"),
                    }
                }
                thread::sleep(Duration::from_millis(20));
            }
            assert!(ready, "round {round} did not become ready in time");
            player.send(PlayerCommand::StopVideo);
            thread::sleep(Duration::from_millis(200));
        }
    }
}
