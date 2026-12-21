//! 「哲风本地壁纸」Rust 原生 Windows 桌面壁纸软件入口。
//!
//! 支持本地 4K 动态视频（Windows Media Foundation 硬件解码挂接桌面 `WorkerW`）
//! 与静态图片（原生系统壁纸接口 + 自动格式转码），内置画廊管理与系统托盘。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod desktop;
mod dock;
mod library;
mod platform;
mod player;
mod plaza;
mod tray;
mod ui;

use config::APP_NAME;
use eframe::egui;
use ui::WallpaperApp;

/// 主窗口默认初始宽度（像素）。
const DEFAULT_WINDOW_WIDTH: f32 = 1120.0;
/// 主窗口默认初始高度（像素）。
const DEFAULT_WINDOW_HEIGHT: f32 = 720.0;
/// 主窗口最小宽度（像素）。
const MIN_WINDOW_WIDTH: f32 = 780.0;
/// 主窗口最小高度（像素）。
const MIN_WINDOW_HEIGHT: f32 = 520.0;

/// 加载内嵌应用图标，供主窗口标题栏与任务栏显示。
fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/app.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

/// 安装全局 Panic 捕获钩子，将崩溃信息写入 `%APPDATA%\wallpaper-rs\crash.log`，
/// 若本软件此前隐藏了原生桌面图标，崩溃时自动尝试恢复显示。
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        if dock::has_icons_hidden_flag() {
            dock::ensure_desktop_icons_visible();
        }
        let log_path = config::AppConfig::data_dir().join("crash.log");
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let bt = std::backtrace::Backtrace::force_capture();
        let content = format!("[{ts}] PANIC: {info}\n{bt}\n---\n");
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, content.as_bytes()));
    }));
}

fn main() -> eframe::Result<()> {
    // 守护子进程模式：不初始化 GUI / 单实例锁，仅内核阻塞等待主进程结束并兜底恢复桌面图标。
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3
        && args[1] == dock::WATCHDOG_ARG
        && let Ok(parent_pid) = args[2].parse::<u32>()
    {
        dock::run_exit_watchdog(parent_pid);
        return Ok(());
    }

    install_panic_hook();

    // 单实例保护：若已有实例在运行，唤醒现有窗口并立即退出。
    let Some(_instance_guard) = desktop::acquire_single_instance() else {
        return Ok(());
    };

    // 若上次因断电等异常退出遗留了隐藏图标标记，启动时立刻兜底恢复。
    if dock::has_icons_hidden_flag() {
        dock::ensure_desktop_icons_visible();
    }
    // 启动极轻量退出守护进程，防任务管理器强杀 / Stop-Process -Force。
    dock::spawn_exit_watchdog();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(APP_NAME)
        .with_inner_size([DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT])
        .with_min_inner_size([MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT]);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        APP_NAME,
        options,
        Box::new(|cc| Ok(Box::new(WallpaperApp::new(cc)))),
    )
}
