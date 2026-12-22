//! 基于 eframe / egui 的深色现代风桌面壁纸管理界面。
//!
//! 模块组织：
//! - mod.rs：WallpaperApp 状态编排、后台事件轮询、顶栏/底栏与主入口；
//! - 	heme.rs：配色、中文字体、统一矢量图标与通用设置控件；
//! - layout.rs：自适应卡片网格与 Cover 等比裁剪 UV 计算；
//! - gallery.rs：本地壁纸库画廊页面；
//! - plaza.rs：免费在线壁纸广场页面与异步请求调度；
//! - settings.rs：偏好设置页面；
//! - dock.rs：左侧 macOS 风格桌面图标整理 Dock 视口。

mod dock;
mod gallery;
mod layout;
mod plaza;
mod settings;
mod theme;

use self::theme::{
    ACCENT_FAV, ACCENT_IMAGE, ACCENT_PRIMARY, ACCENT_VIDEO, BG_CARD_HOVER, BG_PANEL, BG_WINDOW,
    BORDER_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY, VectorIcon, apply_dark_theme, dock_tool_btn,
    install_chinese_font,
};
use crate::config::{
    APP_NAME, ActiveTab, AppConfig, FilterMode, IMAGE_EXTENSIONS, MediaKind, MonitorTarget,
    VIDEO_EXTENSIONS, WallpaperItem,
};
use crate::desktop::{
    MonitorInfo, enumerate_monitors, is_foreground_fullscreen,
    is_foreground_maximized_or_fullscreen, resolve_target_screen_rect, set_static_wallpaper,
};
use crate::dock::{
    DockFilter, DockItem, are_desktop_icons_visible, desktop_dir_signature,
    ensure_desktop_icons_visible, has_icons_hidden_flag, toggle_desktop_icons_visibility,
};
use crate::library::{
    ensure_thumbnail_and_metadata, prepare_static_wallpaper_path, scan_media_files_in_dir,
};
use crate::player::{PlayerCommand, PlayerEvent, VideoPlayerHandle};
use crate::plaza::{PlazaItem, PlazaSource, WallhavenCategory, WallhavenSort};
use crate::tray::{TrayCommand, TrayHandle};
use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, TextureHandle,
    TextureOptions, ViewportCommand,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

/// 左侧 macOS 风格图标整理 Dock 尺寸常量（逻辑像素）。
pub(super) const DOCK_COMPACT_W: f32 = 66.0;
pub(super) const DOCK_SLIM_EDGE_W: f32 = 10.0;
pub(super) const DOCK_EXPANDED_W: f32 = 290.0;
pub(super) const DOCK_EDGE_GAP: f32 = 8.0;
pub(super) const DOCK_ICON_BASE: f32 = 38.0;
pub(super) const DOCK_ICON_SLOT: f32 = 48.0;
/// 桌面目录变更自动监测周期（毫秒）。
const DOCK_WATCH_INTERVAL_MS: u64 = 3000;
/// 左侧 Dock 鼠标离开后的收起防抖延迟（毫秒），避免边缘反复闪烁。
pub(super) const DOCK_RETRACT_DEBOUNCE_MS: u64 = 280;
/// 左侧 Dock 展开/收起切换后的保护宽限期（毫秒），避免刚点击切换按钮就因尺寸变化误收起。
pub(super) const DOCK_TRANSITION_GRACE_MS: u64 = 650;
/// 左侧 Dock 展开抽屉时的目标最小高度（逻辑像素）。
pub(super) const DOCK_EXPANDED_MIN_H: f32 = 620.0;
/// 在线广场缩略图最大并发下载数（避免瞬时突发连接触发 Wallhaven CDN 限流/丢包）。
pub(super) const MAX_CONCURRENT_THUMB_DOWNLOADS: usize = 4;

/// 全屏检测周期（毫秒）。
const FULLSCREEN_CHECK_INTERVAL_MS: u64 = 1200;
/// 播放倍速选项。
pub(super) const PLAYBACK_RATES: [f32; 5] = [0.5, 0.75, 1.0, 1.5, 2.0];
/// 自动轮换间隔选项（分钟）。
pub(super) const ROTATE_OPTIONS: [u32; 5] = [0, 5, 15, 30, 60];

/// 后台缩略图生成任务结果。
struct ImportResult {
    item: WallpaperItem,
}

/// 在线广场后台任务结果。
enum PlazaEvent {
    ListLoaded {
        items: Vec<PlazaItem>,
    },
    ListError(String),
    ThumbLoaded {
        id: String,
        bytes: Vec<u8>,
    },
    ThumbFailed {
        id: String,
    },
    DownloadFinished {
        item: PlazaItem,
        local_path: PathBuf,
        apply_immediately: bool,
    },
    DownloadError {
        id: String,
        err: String,
    },
}

/// 主应用状态结构。
pub struct WallpaperApp {
    config: AppConfig,
    player: VideoPlayerHandle,
    tray: TrayHandle,
    monitors: Vec<MonitorInfo>,

    // 界面状态
    active_tab: ActiveTab,
    filter_mode: FilterMode,
    search_query: String,
    user_paused: bool,
    auto_paused_by_fullscreen: bool,
    hidden_to_tray: bool,
    allow_exit: bool,
    status_message: Option<(String, Instant)>,

    // 在线广场状态
    plaza_source: PlazaSource,
    plaza_sort: WallhavenSort,
    plaza_category: WallhavenCategory,
    plaza_query: String,
    plaza_page: u32,
    plaza_loading: bool,
    plaza_loaded_once: bool,
    plaza_error: Option<String>,
    plaza_items: Vec<PlazaItem>,
    plaza_textures: HashMap<String, TextureHandle>,
    plaza_thumb_requested: HashSet<String>,
    plaza_thumb_failed: HashSet<String>,
    plaza_thumb_in_flight: usize,
    plaza_generation: Arc<AtomicU64>,
    plaza_downloading: HashSet<String>,
    plaza_tx: Sender<PlazaEvent>,
    plaza_rx: Receiver<PlazaEvent>,

    // 异步缩略图与纹理缓存
    import_tx: Sender<ImportResult>,
    import_rx: Receiver<ImportResult>,
    textures: HashMap<String, TextureHandle>,
    pending_texture_failures: HashSet<String>,

    // 左侧 macOS 风格桌面图标 Dock 状态
    dock_items: Vec<DockItem>,
    dock_textures: HashMap<String, TextureHandle>,
    dock_icon_failed: HashSet<String>,
    dock_expanded: bool,
    dock_search_focus_pending: bool,
    dock_search_focused: bool,
    dock_filter: DockFilter,
    dock_search: String,
    dock_tx: Sender<(String, Option<PathBuf>)>,
    dock_rx: Receiver<(String, Option<PathBuf>)>,
    desktop_icons_visible: bool,
    last_dock_sig: u64,
    last_dock_watch: Instant,
    overlays_auto_hidden: bool,
    dock_edge_hovered: bool,
    dock_leave_at: Option<Instant>,
    dock_transition_until: Option<Instant>,
    dock_reveal_anim: f32,
    dock_expand_anim: f32,
    dock_anim_last_frame: Option<Instant>,
    last_dock_bounds: Option<(f32, f32, f32, f32)>,

    // 定时任务计时器
    last_fullscreen_check: Instant,
    last_rotate_at: Instant,
}

impl WallpaperApp {
    /// 创建应用实例并加载中文字体、持久化配置与后台播放/托盘线程。
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_chinese_font(&cc.egui_ctx);
        apply_dark_theme(&cc.egui_ctx);

        let config = AppConfig::load();
        let player = VideoPlayerHandle::spawn();
        let tray = TrayHandle::spawn();
        let monitors = enumerate_monitors();
        let (import_tx, import_rx) = mpsc::channel();
        let (plaza_tx, plaza_rx) = mpsc::channel();
        let (dock_tx, dock_rx) = mpsc::channel();
        let desktop_icons_visible = are_desktop_icons_visible();

        let mut app = Self {
            config,
            player,
            tray,
            monitors,
            active_tab: ActiveTab::Gallery,
            filter_mode: FilterMode::All,
            search_query: String::new(),
            user_paused: false,
            auto_paused_by_fullscreen: false,
            hidden_to_tray: false,
            allow_exit: false,
            status_message: None,
            plaza_source: PlazaSource::Bing,
            plaza_sort: WallhavenSort::Toplist,
            plaza_category: WallhavenCategory::All,
            plaza_query: String::new(),
            plaza_page: 1,
            plaza_loading: false,
            plaza_loaded_once: false,
            plaza_error: None,
            plaza_items: Vec::new(),
            plaza_textures: HashMap::new(),
            plaza_thumb_requested: HashSet::new(),
            plaza_thumb_failed: HashSet::new(),
            plaza_thumb_in_flight: 0,
            plaza_generation: Arc::new(AtomicU64::new(0)),
            plaza_downloading: HashSet::new(),
            plaza_tx,
            plaza_rx,
            import_tx,
            import_rx,
            textures: HashMap::new(),
            pending_texture_failures: HashSet::new(),
            dock_items: Vec::new(),
            dock_textures: HashMap::new(),
            dock_icon_failed: HashSet::new(),
            dock_expanded: false,
            dock_search_focus_pending: false,
            dock_search_focused: false,
            dock_filter: DockFilter::All,
            dock_search: String::new(),
            dock_tx,
            dock_rx,
            desktop_icons_visible,
            last_dock_sig: desktop_dir_signature(),
            last_dock_watch: Instant::now(),
            overlays_auto_hidden: false,
            dock_edge_hovered: false,
            dock_leave_at: None,
            dock_transition_until: None,
            dock_reveal_anim: 0.0,
            dock_expand_anim: 0.0,
            dock_anim_last_frame: None,
            last_dock_bounds: None,
            last_fullscreen_check: Instant::now(),
            last_rotate_at: Instant::now(),
        };

        // 为已有但缺失缩略图的条目补发异步生成任务。
        app.queue_missing_thumbnails();
        // 扫描桌面图标供左侧 macOS 风格 Dock 展示。
        app.refresh_dock_items();

        // 若开启了启动时恢复上次壁纸，自动应用。
        if app.config.settings.restore_on_start
            && let Some(active_id) = app.config.active_id.clone()
        {
            app.apply_wallpaper_by_id(&active_id);
        }

        app
    }

    /// 提示底部状态栏消息。
    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = Some((msg.into(), Instant::now()));
    }

    /// 为缺失缩略图缓存的条目派发后台生成任务。
    fn queue_missing_thumbnails(&self) {
        for item in &self.config.items {
            let needs_thumb = item
                .thumbnail_path
                .as_ref()
                .map(|p| !p.exists())
                .unwrap_or(true);
            if needs_thumb && item.path.exists() {
                let mut cloned = item.clone();
                let tx = self.import_tx.clone();
                thread::spawn(move || {
                    ensure_thumbnail_and_metadata(&mut cloned);
                    let _ = tx.send(ImportResult { item: cloned });
                });
            }
        }
    }

    /// 导入多选本地媒体文件。
    fn import_files_dialog(&mut self) {
        let mut exts = Vec::with_capacity(VIDEO_EXTENSIONS.len() + IMAGE_EXTENSIONS.len());
        exts.extend_from_slice(VIDEO_EXTENSIONS);
        exts.extend_from_slice(IMAGE_EXTENSIONS);

        let files = rfd::FileDialog::new()
            .set_title("选择视频或图片作为壁纸")
            .add_filter("视频与图片", &exts)
            .add_filter("动态视频", VIDEO_EXTENSIONS)
            .add_filter("静态图片", IMAGE_EXTENSIONS)
            .pick_files();

        if let Some(paths) = files {
            let count = self.import_paths(paths);
            if count > 0 {
                self.set_status(format!("已导入 {count} 个壁纸素材，正在后台生成缩略图..."));
            }
        }
    }

    /// 扫描并导入整个文件夹中的媒体文件。
    fn import_folder_dialog(&mut self) {
        let Some(folder) = rfd::FileDialog::new()
            .set_title("选择包含壁纸视频/图片的文件夹")
            .pick_folder()
        else {
            return;
        };

        let found = scan_media_files_in_dir(&folder);
        let paths: Vec<PathBuf> = found.into_iter().map(|(p, _)| p).collect();
        let count = self.import_paths(paths);
        if count > 0 {
            self.set_status(format!("从文件夹导入 {count} 个壁纸素材"));
        } else {
            self.set_status("该文件夹中未找到新增的支持格式文件");
        }
    }

    /// 将路径列表去重后加入壁纸库并后台生成缩略图。
    fn import_paths(&mut self, paths: Vec<PathBuf>) -> usize {
        let mut existing: HashSet<String> =
            self.config.items.iter().map(|i| i.id.clone()).collect();
        let mut added = 0usize;

        for path in paths {
            let Some(kind) = MediaKind::from_path(&path) else {
                continue;
            };
            let id = WallpaperItem::make_id(&path);
            if !existing.insert(id) {
                continue;
            }
            let item = WallpaperItem::new(path, kind);
            let mut bg_item = item.clone();
            let tx = self.import_tx.clone();
            thread::spawn(move || {
                ensure_thumbnail_and_metadata(&mut bg_item);
                let _ = tx.send(ImportResult { item: bg_item });
            });
            self.config.items.push(item);
            added += 1;
        }

        if added > 0 {
            let _ = self.config.save();
        }
        added
    }

    /// 按 ID 应用壁纸（自动区分视频动态壁纸与静态图片壁纸）。
    fn apply_wallpaper_by_id(&mut self, id: &str) {
        let Some(item) = self.config.items.iter().find(|i| i.id == id).cloned() else {
            return;
        };
        if !item.path.exists() {
            self.set_status(format!("文件不存在或已移动: {}", item.title));
            return;
        }

        match item.kind {
            MediaKind::Video => {
                self.user_paused = false;
                self.auto_paused_by_fullscreen = false;
                self.player.send(PlayerCommand::PlayVideo {
                    path: item.path.clone(),
                    muted: self.config.settings.muted,
                    volume: self.config.settings.volume,
                    rate: self.config.settings.playback_rate,
                    scale_mode: self.config.settings.scale_mode,
                    monitor_target: self.config.settings.monitor_target.clone(),
                });
                self.config.active_id = Some(item.id.clone());
                self.last_rotate_at = Instant::now();
                let _ = self.config.save();
                self.set_status(format!("已应用动态壁纸：{}", item.title));
            }
            MediaKind::Image => {
                // 切换为静态壁纸时停止并隐藏视频宿主窗口。
                self.player.send(PlayerCommand::StopVideo);
                match prepare_static_wallpaper_path(&item)
                    .and_then(|p| set_static_wallpaper(&p, self.config.settings.scale_mode))
                {
                    Ok(()) => {
                        self.config.active_id = Some(item.id.clone());
                        self.last_rotate_at = Instant::now();
                        let _ = self.config.save();
                        self.set_status(format!("已应用静态壁纸：{}", item.title));
                    }
                    Err(err) => {
                        self.set_status(err);
                    }
                }
            }
        }
    }

    /// 切换下一张壁纸（优先在当前筛选结果中循环）。
    fn apply_next_wallpaper(&mut self) {
        let list = self.filtered_item_ids();
        let candidates = if list.is_empty() {
            self.config.items.iter().map(|i| i.id.clone()).collect()
        } else {
            list
        };
        if candidates.is_empty() {
            return;
        }

        let next_idx = self
            .config
            .active_id
            .as_ref()
            .and_then(|active| candidates.iter().position(|id| id == active))
            .map(|i| (i + 1) % candidates.len())
            .unwrap_or(0);
        let next_id = candidates[next_idx].clone();
        self.apply_wallpaper_by_id(&next_id);
    }

    /// 获取符合当前筛选和搜索关键字的壁纸 ID 列表。
    fn filtered_item_ids(&self) -> Vec<String> {
        let query = self.search_query.trim().to_ascii_lowercase();
        self.config
            .items
            .iter()
            .filter(|item| match self.filter_mode {
                FilterMode::All => true,
                FilterMode::Video => item.kind == MediaKind::Video,
                FilterMode::Image => item.kind == MediaKind::Image,
                FilterMode::Favorites => item.favorite,
            })
            .filter(|item| {
                if query.is_empty() {
                    true
                } else {
                    item.title.to_ascii_lowercase().contains(&query)
                }
            })
            .map(|item| item.id.clone())
            .collect()
    }

    /// 返回当前激活的壁纸对象引用。
    fn active_item(&self) -> Option<&WallpaperItem> {
        let id = self.config.active_id.as_deref()?;
        self.config.items.iter().find(|i| i.id == id)
    }

    /// 切换播放暂停状态。
    fn toggle_pause(&mut self) {
        self.user_paused = !self.user_paused;
        let effective_pause = self.user_paused || self.auto_paused_by_fullscreen;
        self.player.send(PlayerCommand::SetPaused(effective_pause));
        self.set_status(if self.user_paused {
            "已暂停动态壁纸"
        } else {
            "已恢复播放动态壁纸"
        });
    }

    /// 切换静音状态。
    fn toggle_mute(&mut self) {
        self.config.settings.muted = !self.config.settings.muted;
        self.player
            .send(PlayerCommand::SetMuted(self.config.settings.muted));
        let _ = self.config.save();
    }

    /// 拉取后台缩略图结果、播放器事件和托盘指令。
    fn poll_background_events(&mut self, ctx: &egui::Context) {
        let mut config_dirty = false;

        // 1. 后台缩略图生成完成回写。
        while let Ok(res) = self.import_rx.try_recv() {
            if let Some(target) = self.config.items.iter_mut().find(|i| i.id == res.item.id) {
                target.thumbnail_path = res.item.thumbnail_path;
                if res.item.width.is_some() {
                    target.width = res.item.width;
                }
                if res.item.height.is_some() {
                    target.height = res.item.height;
                }
                self.pending_texture_failures.remove(&target.id);
                config_dirty = true;
            }
        }

        // 2. 播放器回调事件。
        while let Some(ev) = self.player.try_recv_event() {
            match ev {
                PlayerEvent::VideoReady {
                    path,
                    width,
                    height,
                } => {
                    if let Some(item) = self.config.items.iter_mut().find(|i| i.path == path)
                        && width > 0
                        && height > 0
                    {
                        item.width = Some(width);
                        item.height = Some(height);
                        config_dirty = true;
                    }
                }
                PlayerEvent::Error(err) => {
                    self.set_status(err);
                }
            }
        }

        // 2.5. 在线广场异步事件。
        while let Ok(ev) = self.plaza_rx.try_recv() {
            match ev {
                PlazaEvent::ListLoaded { items } => {
                    self.plaza_loading = false;
                    self.plaza_error = None;
                    self.plaza_items = items;
                    self.plaza_textures.clear();
                    self.plaza_thumb_requested.clear();
                    self.plaza_thumb_failed.clear();
                    self.plaza_thumb_in_flight = 0;
                    self.plaza_generation.fetch_add(1, Ordering::Release);
                }
                PlazaEvent::ListError(err) => {
                    self.plaza_loading = false;
                    self.plaza_error = Some(err.clone());
                    self.set_status(err);
                }
                PlazaEvent::ThumbLoaded { id, bytes } => {
                    self.plaza_thumb_in_flight = self.plaza_thumb_in_flight.saturating_sub(1);
                    self.plaza_thumb_failed.remove(&id);
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let rgba = img.to_rgba8();
                        let size = [rgba.width() as usize, rgba.height() as usize];
                        let color_image =
                            egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                        let handle = ctx.load_texture(
                            format!("plaza_thumb_{id}"),
                            color_image,
                            TextureOptions::LINEAR,
                        );
                        self.plaza_textures.insert(id, handle);
                    } else {
                        self.plaza_thumb_failed.insert(id);
                    }
                }
                PlazaEvent::ThumbFailed { id } => {
                    self.plaza_thumb_in_flight = self.plaza_thumb_in_flight.saturating_sub(1);
                    self.plaza_thumb_failed.insert(id);
                }
                PlazaEvent::DownloadFinished {
                    item,
                    local_path,
                    apply_immediately,
                } => {
                    self.plaza_downloading.remove(&item.id);
                    let id = WallpaperItem::make_id(&local_path);
                    if !self.config.items.iter().any(|i| i.id == id) {
                        let mut wp = WallpaperItem::new(local_path.clone(), MediaKind::Image);
                        wp.title = item.title.clone();
                        let mut bg = wp.clone();
                        let tx = self.import_tx.clone();
                        thread::spawn(move || {
                            ensure_thumbnail_and_metadata(&mut bg);
                            let _ = tx.send(ImportResult { item: bg });
                        });
                        self.config.items.push(wp);
                        config_dirty = true;
                    }
                    if apply_immediately {
                        self.apply_wallpaper_by_id(&id);
                    } else {
                        self.set_status(format!("已下载到壁纸库：{}", item.title));
                    }
                }
                PlazaEvent::DownloadError { id, err } => {
                    self.plaza_downloading.remove(&id);
                    self.set_status(format!("下载失败：{err}"));
                }
            }
        }

        // 2.6. 左侧 Dock 异步图标提取结果。
        while let Ok((id, icon_path)) = self.dock_rx.try_recv() {
            match icon_path {
                Some(path) => {
                    if let Some(item) = self.dock_items.iter_mut().find(|i| i.id == id) {
                        item.icon_path = Some(path);
                        self.dock_icon_failed.remove(&id);
                    }
                }
                None => {
                    self.dock_icon_failed.insert(id);
                }
            }
        }

        // 3. 系统托盘菜单指令。
        while let Some(cmd) = self.tray.try_recv() {
            match cmd {
                TrayCommand::ShowWindow => {
                    self.hidden_to_tray = false;
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                TrayCommand::TogglePause => self.toggle_pause(),
                TrayCommand::ToggleMute => self.toggle_mute(),
                TrayCommand::NextWallpaper => self.apply_next_wallpaper(),
                TrayCommand::ToggleDock => {
                    self.config.settings.show_left_dock = !self.config.settings.show_left_dock;
                    let _ = self.config.save();
                }
                TrayCommand::ToggleDesktopIcons => match toggle_desktop_icons_visibility() {
                    Ok(visible) => {
                        self.desktop_icons_visible = visible;
                        self.set_status(if visible {
                            "已恢复显示 Windows 原生桌面图标"
                        } else {
                            "已隐藏原生桌面图标（仅在左侧 Dock 整理展示）"
                        });
                    }
                    Err(err) => self.set_status(err),
                },
                TrayCommand::Quit => {
                    if has_icons_hidden_flag() {
                        ensure_desktop_icons_visible();
                    }
                    self.allow_exit = true;
                    self.player.send(PlayerCommand::Shutdown);
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }

        // 4. 全屏检测自动暂停视频 + 智能避让悬浮组件。
        if self.last_fullscreen_check.elapsed()
            >= Duration::from_millis(FULLSCREEN_CHECK_INTERVAL_MS)
        {
            self.last_fullscreen_check = Instant::now();
            let target_rect = resolve_target_screen_rect(&self.config.settings.monitor_target);
            let is_video_active = self
                .active_item()
                .map(|i| i.kind == MediaKind::Video)
                .unwrap_or(false);

            if is_video_active && self.config.settings.pause_on_fullscreen {
                let should_auto_pause = is_foreground_fullscreen(target_rect, None);
                if should_auto_pause != self.auto_paused_by_fullscreen {
                    self.auto_paused_by_fullscreen = should_auto_pause;
                    let effective = self.user_paused || self.auto_paused_by_fullscreen;
                    self.player.send(PlayerCommand::SetPaused(effective));
                }
            } else if self.auto_paused_by_fullscreen {
                self.auto_paused_by_fullscreen = false;
                self.player
                    .send(PlayerCommand::SetPaused(self.user_paused));
            }

            // 前台有最大化/全屏应用时自动隐藏胶囊并收起左侧 Dock 为微光细条。
            if self.config.settings.smart_hide_overlays {
                let primary_rect = resolve_target_screen_rect(&MonitorTarget::Primary);
                self.overlays_auto_hidden = is_foreground_maximized_or_fullscreen(primary_rect);
            } else {
                self.overlays_auto_hidden = false;
            }
        }

        // 4.5. 自动监测桌面目录增删并热刷新左侧 Dock。
        if self.last_dock_watch.elapsed() >= Duration::from_millis(DOCK_WATCH_INTERVAL_MS) {
            self.last_dock_watch = Instant::now();
            let sig = desktop_dir_signature();
            if sig != self.last_dock_sig {
                self.last_dock_sig = sig;
                self.refresh_dock_items();
            }
        }

        // 5. 自动轮换壁纸定时器。
        let interval_min = self.config.settings.rotate_interval_minutes;
        if interval_min > 0
            && self.config.items.len() > 1
            && self.last_rotate_at.elapsed() >= Duration::from_secs(interval_min as u64 * 60)
        {
            self.apply_next_wallpaper();
        }

        if config_dirty {
            let _ = self.config.save();
        }
    }

    /// 懒加载指定壁纸缩略图纹理到 GPU。
    fn ensure_texture(&mut self, ctx: &egui::Context, item: &WallpaperItem) -> Option<TextureHandle> {
        if let Some(tex) = self.textures.get(&item.id) {
            return Some(tex.clone());
        }
        if self.pending_texture_failures.contains(&item.id) {
            return None;
        }
        let thumb_path = item.thumbnail_path.as_ref()?;
        if !thumb_path.exists() {
            return None;
        }

        let Ok(img) = image::open(thumb_path) else {
            self.pending_texture_failures.insert(item.id.clone());
            return None;
        };
        let rgba = img.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
        let handle = ctx.load_texture(
            format!("thumb_{}", item.id),
            color_image,
            TextureOptions::LINEAR,
        );
        self.textures.insert(item.id.clone(), handle.clone());
        Some(handle)
    }

    /// 渲染顶部导航与导入栏。
    fn render_top_bar(&mut self, ui: &mut egui::Ui) {
        Frame::NONE
            .fill(BG_PANEL)
            .inner_margin(Margin::symmetric(20, 12))
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // 品牌标识
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(APP_NAME)
                                .size(19.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new("本地 4K 视频 / 图片动态壁纸引擎 · Rust 原生")
                                .size(11.0)
                                .color(TEXT_SECONDARY),
                        );
                    });

                    ui.add_space(24.0);

                    // 导航标签
                    let gallery_btn = egui::Button::new(
                        RichText::new("壁纸库")
                            .size(13.5)
                            .color(if self.active_tab == ActiveTab::Gallery {
                                Color32::WHITE
                            } else {
                                TEXT_SECONDARY
                            }),
                    )
                    .fill(if self.active_tab == ActiveTab::Gallery {
                        ACCENT_PRIMARY
                    } else {
                        Color32::TRANSPARENT
                    })
                    .corner_radius(CornerRadius::same(8));
                    if ui.add(gallery_btn).clicked() {
                        self.active_tab = ActiveTab::Gallery;
                    }

                    let plaza_btn = egui::Button::new(
                        RichText::new("在线广场")
                            .size(13.5)
                            .color(if self.active_tab == ActiveTab::Plaza {
                                Color32::WHITE
                            } else {
                                TEXT_SECONDARY
                            }),
                    )
                    .fill(if self.active_tab == ActiveTab::Plaza {
                        ACCENT_PRIMARY
                    } else {
                        Color32::TRANSPARENT
                    })
                    .corner_radius(CornerRadius::same(8));
                    if ui.add(plaza_btn).clicked() {
                        self.active_tab = ActiveTab::Plaza;
                        if !self.plaza_loaded_once && !self.plaza_loading {
                            self.start_plaza_fetch();
                        }
                    }

                    let settings_btn = egui::Button::new(
                        RichText::new("设置")
                            .size(13.5)
                            .color(if self.active_tab == ActiveTab::Settings {
                                Color32::WHITE
                            } else {
                                TEXT_SECONDARY
                            }),
                    )
                    .fill(if self.active_tab == ActiveTab::Settings {
                        ACCENT_PRIMARY
                    } else {
                        Color32::TRANSPARENT
                    })
                    .corner_radius(CornerRadius::same(8));
                    if ui.add(settings_btn).clicked() {
                        self.monitors = enumerate_monitors();
                        self.active_tab = ActiveTab::Settings;
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("+ 导入文件夹").color(TEXT_PRIMARY).size(13.0),
                                )
                                .fill(BG_CARD_HOVER)
                                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                                .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            self.import_folder_dialog();
                        }

                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("+ 导入视频/图片")
                                        .color(Color32::WHITE)
                                        .size(13.0),
                                )
                                .fill(ACCENT_PRIMARY)
                                .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            self.import_files_dialog();
                        }
                    });
                });
            });
    }


        fn render_bottom_bar(&mut self, ui: &mut egui::Ui) {
        Frame::NONE
            .fill(BG_PANEL)
            .inner_margin(Margin::symmetric(20, 10))
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let active_info = self.active_item().map(|i| (i.title.clone(), i.kind));
                    match active_info {
                        Some((title, kind)) => {
                            let dot_color = if kind == MediaKind::Video {
                                ACCENT_VIDEO
                            } else {
                                ACCENT_IMAGE
                            };
                            ui.label(RichText::new("●").color(dot_color).size(12.0));
                            ui.label(
                                RichText::new(title)
                                    .size(13.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            if kind == MediaKind::Video && self.auto_paused_by_fullscreen {
                                ui.label(
                                    RichText::new("[全屏自动暂停中]")
                                        .size(11.5)
                                        .color(ACCENT_FAV),
                                );
                            }
                        }
                        None => {
                            ui.label(
                                RichText::new("尚未应用壁纸")
                                    .size(12.5)
                                    .color(TEXT_SECONDARY),
                            );
                        }
                    }

                    // 临时状态提示
                    if let Some((msg, at)) = &self.status_message {
                        if at.elapsed() < Duration::from_secs(5) {
                            ui.add_space(14.0);
                            ui.label(RichText::new(msg).size(11.5).color(ACCENT_PRIMARY));
                        } else {
                            self.status_message = None;
                        }
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if dock_tool_btn(ui, VectorIcon::Next, "切换下一张壁纸", false).clicked() {
                            self.apply_next_wallpaper();
                        }

                        // 倍速选择
                        egui::ComboBox::from_id_salt("playback_rate_combo")
                            .width(66.0)
                            .selected_text(format!("{:.2}x", self.config.settings.playback_rate))
                            .show_ui(ui, |ui| {
                                for rate in PLAYBACK_RATES {
                                    if ui
                                        .selectable_value(
                                            &mut self.config.settings.playback_rate,
                                            rate,
                                            format!("{rate:.2}x"),
                                        )
                                        .clicked()
                                    {
                                        self.player.send(PlayerCommand::SetRate(rate));
                                        let _ = self.config.save();
                                    }
                                }
                            });

                        // 音量滑块
                        let mut vol = self.config.settings.volume;
                        if ui
                            .add(egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false))
                            .changed()
                        {
                            self.config.settings.volume = vol;
                            if vol > 0.0 && self.config.settings.muted {
                                self.config.settings.muted = false;
                                self.player.send(PlayerCommand::SetMuted(false));
                            }
                            self.player.send(PlayerCommand::SetVolume(vol));
                            let _ = self.config.save();
                        }

                        // 静音按钮
                        let mute_icon = if self.config.settings.muted {
                            VectorIcon::VolumeOff
                        } else {
                            VectorIcon::VolumeOn
                        };
                        if dock_tool_btn(ui, mute_icon, "静音 / 开启声音", false).clicked() {
                            self.toggle_mute();
                        }

                        // 播放 / 暂停按钮
                        let pause_icon = if self.user_paused {
                            VectorIcon::Play
                        } else {
                            VectorIcon::Pause
                        };
                        let pause_tip = if self.user_paused {
                            "恢复播放动态壁纸"
                        } else {
                            "暂停播放动态壁纸"
                        };
                        if dock_tool_btn(ui, pause_icon, pause_tip, !self.user_paused).clicked() {
                            self.toggle_pause();
                        }
                    });
                });
            });
    }
}

impl eframe::App for WallpaperApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_background_events(&ctx);

        // 拦截关闭窗口请求，根据设置最小化到系统托盘。
        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_exit
            && self.config.settings.minimize_to_tray
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            self.hidden_to_tray = true;
            return;
        }

        // 若开启了左侧 macOS 风格图标 Dock，渲染屏幕左侧毛玻璃缩略栏。
        if self.config.settings.show_left_dock {
            self.render_left_dock(&ctx);
        }

        // 若当前隐藏在托盘中，按 Dock 是否活跃/动画中动态调整帧率：
        // 动画或展开交互中保持 60fps 丝滑，静止隐藏时降至极低轮询省电。
        if self.hidden_to_tray {
            let dock_animating = self.config.settings.show_left_dock
                && (self.dock_edge_hovered
                    || self.dock_reveal_anim > 0.005
                    || self.dock_expand_anim > 0.005);
            let sleep_ms = if dock_animating {
                16
            } else if self.config.settings.show_left_dock {
                45
            } else {
                500
            };
            ctx.request_repaint_after(Duration::from_millis(sleep_ms));
            return;
        }

        egui::Panel::top("top_bar")
            .frame(Frame::NONE)
            .show(ui, |ui| self.render_top_bar(ui));

        egui::Panel::bottom("bottom_bar")
            .frame(Frame::NONE)
            .show(ui, |ui| self.render_bottom_bar(ui));

        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(BG_WINDOW))
            .show(ui, |ui| match self.active_tab {
                ActiveTab::Gallery => self.render_gallery(&ctx, ui),
                ActiveTab::Plaza => self.render_plaza(ui),
                ActiveTab::Settings => self.render_settings(ui),
            });

        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

