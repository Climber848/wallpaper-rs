//! 跨平台抽象层（Architecture Reservation）。
//!
//! 定义桌面壁纸、视频播放、系统托盘与图标整理 Dock 的统一契约，
//! 当前已完整实现 Windows 10 / 11 原生后端（`#[cfg(windows)]`）；
//! 后续可在 macOS（`NSWindow` + `AVPlayerLayer`）或 Linux（X11/Wayland + `libmpv`）
//! 上新增对应后端模块而不改动业务与 UI 层。

/// 桌面窗口与系统环境能力契约。
#[allow(dead_code)] // @Keep: 跨平台抽象预留契约，供后续 macOS / Linux 后端实现
pub trait DesktopBackend {
    /// 获取主显示器可用工作区矩形 `(left, top, right, bottom)`（物理像素）。
    fn primary_work_area(&self) -> (i32, i32, i32, i32);
    /// 判断当前会话是否处于锁屏状态。
    fn is_session_locked(&self) -> bool;
    /// 设置或取消开机自启。
    fn set_autostart(&self, enabled: bool) -> Result<(), String>;
}

/// 动态视频与静态壁纸渲染能力契约。
#[allow(dead_code)] // @Keep: 跨平台抽象预留契约，供后续 macOS / Linux 后端实现
pub trait WallpaperBackend {
    /// 播放指定本地视频路径。
    fn play_video(&self, path: &std::path::Path) -> Result<(), String>;
    /// 停止动态视频播放。
    fn stop_video(&self);
    /// 暂停或恢复播放。
    fn set_paused(&self, paused: bool);
    /// 设置静音状态。
    fn set_muted(&self, muted: bool);
    /// 设置音量（0.0 ~ 1.0）。
    fn set_volume(&self, volume: f32);
}

/// 桌面图标整理与原生图标显隐能力契约。
#[allow(dead_code)] // @Keep: 跨平台抽象预留契约，供后续 macOS / Linux 后端实现
pub trait DockBackend {
    /// 查询原生桌面图标当前是否可见。
    fn icons_visible(&self) -> bool;
    /// 切换原生桌面图标可见状态。
    fn toggle_icons(&self) -> Result<bool, String>;
    /// 使用系统默认方式打开指定路径。
    fn launch_path(&self, path: &std::path::Path) -> Result<(), String>;
}
