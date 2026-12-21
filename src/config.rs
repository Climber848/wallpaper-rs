//! 应用配置、数据模型与常量定义模块。
//!
//! 统一收拢所有业务常量、状态枚举与持久化配置结构，杜绝魔法值硬编码。

use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// 应用名称标识。
pub const APP_NAME: &str = "哲风本地壁纸";
/// 应用数据目录名。
pub const APP_DATA_DIR_NAME: &str = "wallpaper-rs";
/// 配置文件名。
pub const CONFIG_FILE_NAME: &str = "config.json";
/// 缩略图缓存子目录名。
pub const THUMB_CACHE_DIR_NAME: &str = "thumbs";
/// 静态壁纸转码缓存子目录名。
pub const WALLPAPER_CACHE_DIR_NAME: &str = "wallpapers";
/// 在线广场下载壁纸存放子目录名。
pub const DOWNLOADS_DIR_NAME: &str = "downloads";
/// Windows 开机自启注册表路径。
pub const RUN_REGISTRY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Windows 开机自启注册表键名。
pub const RUN_REGISTRY_VALUE_NAME: &str = "WallpaperRs";

/// 支持的静态图片扩展名（小写，不含点）。
pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "bmp", "webp", "tif", "tiff"];
/// 支持的动态视频扩展名（小写，不含点）。
pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mov", "wmv", "avi", "mkv", "m4v", "webm"];

/// 默认音量（0.0 ~ 1.0）。
pub const DEFAULT_VOLUME: f32 = 0.0;
/// 默认播放倍速。
pub const DEFAULT_PLAYBACK_RATE: f32 = 1.0;
/// 默认缩略图最大边长（像素，适配 4K 200% 高分屏卡片清晰度）。
pub const THUMB_MAX_SIZE_PX: u32 = 720;
/// 默认轮换间隔（分钟，0 表示关闭）。
pub const DEFAULT_ROTATE_INTERVAL_MINUTES: u32 = 0;

/// 媒体类型枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    /// 动态视频壁纸。
    Video,
    /// 静态图片壁纸。
    Image,
}

impl MediaKind {
    /// 获取中文展示名称。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Video => "动态视频",
            Self::Image => "静态图片",
        }
    }

    /// 获取角标短文本。
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Video => "VIDEO",
            Self::Image => "IMAGE",
        }
    }

    /// 根据文件扩展名识别媒体类型。
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if VIDEO_EXTENSIONS.contains(&ext.as_str()) {
            Some(Self::Video)
        } else if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
            Some(Self::Image)
        } else {
            None
        }
    }
}

/// 画面缩放模式枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ScaleMode {
    /// 等比裁剪填满屏幕（Cover）。
    #[default]
    Fill,
    /// 等比完整显示（Contain）。
    Fit,
    /// 强制拉伸铺满屏幕（Stretch）。
    Stretch,
}

impl ScaleMode {
    /// 所有可选缩放模式列表。
    pub const ALL: [Self; 3] = [Self::Fill, Self::Fit, Self::Stretch];

    /// 获取中文展示名称。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fill => "填充 (Cover)",
            Self::Fit => "适应 (Fit)",
            Self::Stretch => "拉伸 (Stretch)",
        }
    }

    /// 转换为 Windows 桌面注册表 WallpaperStyle 数值字符串。
    pub const fn windows_wallpaper_style(self) -> &'static str {
        match self {
            Self::Fill => "10",
            Self::Fit => "6",
            Self::Stretch => "2",
        }
    }
}

/// 壁纸库筛选模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilterMode {
    /// 全部壁纸。
    #[default]
    All,
    /// 仅动态视频。
    Video,
    /// 仅静态图片。
    Image,
    /// 仅收藏项。
    Favorites,
}

impl FilterMode {
    /// 所有筛选项。
    pub const ALL: [Self; 4] = [Self::All, Self::Video, Self::Image, Self::Favorites];

    /// 获取筛选项中文标签。
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "全部壁纸",
            Self::Video => "动态视频",
            Self::Image => "静态图片",
            Self::Favorites => "我的收藏",
        }
    }
}

/// 主界面导航页签。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveTab {
    /// 壁纸库画廊。
    #[default]
    Gallery,
    /// 在线免费壁纸广场。
    Plaza,
    /// 软件设置。
    Settings,
}

/// 多显示器目标选择模式。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MonitorTarget {
    /// 主显示器。
    #[default]
    Primary,
    /// 跨所有显示器平铺。
    SpanAll,
    /// 指定显示器设备名。
    Device(String),
}

/// 单条壁纸库记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WallpaperItem {
    /// 唯一 ID（基于路径哈希/时间戳生成）。
    pub id: String,
    /// 展示标题（默认取文件名去扩展名）。
    pub title: String,
    /// 原始媒体文件绝对路径。
    pub path: PathBuf,
    /// 媒体类型（视频 / 图片）。
    pub kind: MediaKind,
    /// 是否已收藏。
    #[serde(default)]
    pub favorite: bool,
    /// 图片/视频宽度（像素，未知时为 None）。
    #[serde(default)]
    pub width: Option<u32>,
    /// 图片/视频高度（像素，未知时为 None）。
    #[serde(default)]
    pub height: Option<u32>,
    /// 文件大小（字节）。
    #[serde(default)]
    pub file_size_bytes: u64,
    /// 缩略图缓存路径。
    #[serde(default)]
    pub thumbnail_path: Option<PathBuf>,
    /// 导入时间戳（Unix 秒）。
    #[serde(default)]
    pub added_at: i64,
}

impl WallpaperItem {
    /// 生成基于路径的稳定 ID。
    pub fn make_id(path: &Path) -> String {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut hasher = DefaultHasher::new();
        path.to_string_lossy().to_ascii_lowercase().hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }

    /// 构造新的壁纸记录。
    pub fn new(path: PathBuf, kind: MediaKind) -> Self {
        let title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名壁纸".to_owned());
        let file_size_bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let id = Self::make_id(&path);

        Self {
            id,
            title,
            path,
            kind,
            favorite: false,
            width: None,
            height: None,
            file_size_bytes,
            thumbnail_path: None,
            added_at: Utc::now().timestamp(),
        }
    }

    /// 格式化文件大小为易读字符串。
    pub fn formatted_size(&self) -> String {
        const KB: f64 = 1024.0;
        const MB: f64 = KB * 1024.0;
        const GB: f64 = MB * 1024.0;
        let bytes = self.file_size_bytes as f64;
        if bytes >= GB {
            format!("{:.1} GB", bytes / GB)
        } else if bytes >= MB {
            format!("{:.1} MB", bytes / MB)
        } else if bytes >= KB {
            format!("{:.0} KB", bytes / KB)
        } else {
            format!("{} B", self.file_size_bytes)
        }
    }

    /// 格式化分辨率文本。
    pub fn formatted_resolution(&self) -> Option<String> {
        match (self.width, self.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Some(format!("{w}×{h}")),
            _ => None,
        }
    }
}

/// 应用全局设置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    /// 视频音量（0.0 ~ 1.0）。
    #[serde(default = "default_volume")]
    pub volume: f32,
    /// 是否静音。
    #[serde(default = "default_true")]
    pub muted: bool,
    /// 播放倍速。
    #[serde(default = "default_playback_rate")]
    pub playback_rate: f32,
    /// 缩放填充模式。
    #[serde(default)]
    pub scale_mode: ScaleMode,
    /// 显示器目标。
    #[serde(default)]
    pub monitor_target: MonitorTarget,
    /// 全屏应用时自动暂停视频。
    #[serde(default = "default_true")]
    pub pause_on_fullscreen: bool,
    /// 自动轮换间隔（分钟，0 为关闭）。
    #[serde(default = "default_rotate_interval")]
    pub rotate_interval_minutes: u32,
    /// 关闭主窗口时最小化到系统托盘。
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    /// 启动时自动恢复上次应用的壁纸。
    #[serde(default = "default_true")]
    pub restore_on_start: bool,
    /// 是否开启开机自启。
    #[serde(default)]
    pub autostart: bool,
    /// 是否显示桌面左侧 macOS 风格图标整理 Dock。
    #[serde(default = "default_true")]
    pub show_left_dock: bool,
    /// 左侧 Dock 置顶的桌面条目 ID 列表。
    #[serde(default)]
    pub dock_pinned_ids: Vec<String>,
    /// 当其他应用最大化或全屏时，自动避让隐藏悬浮胶囊并收起左侧 Dock。
    #[serde(default = "default_true")]
    pub smart_hide_overlays: bool,
}

const fn default_volume() -> f32 {
    DEFAULT_VOLUME
}

const fn default_playback_rate() -> f32 {
    DEFAULT_PLAYBACK_RATE
}

const fn default_true() -> bool {
    true
}

const fn default_rotate_interval() -> u32 {
    DEFAULT_ROTATE_INTERVAL_MINUTES
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            volume: DEFAULT_VOLUME,
            muted: true,
            playback_rate: DEFAULT_PLAYBACK_RATE,
            scale_mode: ScaleMode::Fill,
            monitor_target: MonitorTarget::Primary,
            pause_on_fullscreen: true,
            rotate_interval_minutes: DEFAULT_ROTATE_INTERVAL_MINUTES,
            minimize_to_tray: true,
            restore_on_start: true,
            autostart: false,
            show_left_dock: true,
            dock_pinned_ids: Vec::new(),
            smart_hide_overlays: true,
        }
    }
}

/// 持久化配置文件根结构。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    /// 已导入的壁纸库列表。
    #[serde(default)]
    pub items: Vec<WallpaperItem>,
    /// 当前正在应用的壁纸 ID。
    #[serde(default)]
    pub active_id: Option<String>,
    /// 全局偏好设置。
    #[serde(default)]
    pub settings: AppSettings,
}

impl AppConfig {
    /// 获取应用数据根目录并确保其存在。
    pub fn data_dir() -> PathBuf {
        let base = dirs::data_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let dir = base.join(APP_DATA_DIR_NAME);
        let _ = fs::create_dir_all(&dir);
        dir
    }

    /// 获取缩略图缓存目录并确保其存在。
    pub fn thumb_cache_dir() -> PathBuf {
        let dir = Self::data_dir().join(THUMB_CACHE_DIR_NAME);
        let _ = fs::create_dir_all(&dir);
        dir
    }

    /// 获取静态壁纸转码缓存目录并确保其存在。
    pub fn wallpaper_cache_dir() -> PathBuf {
        let dir = Self::data_dir().join(WALLPAPER_CACHE_DIR_NAME);
        let _ = fs::create_dir_all(&dir);
        dir
    }

    /// 获取在线广场下载目录并确保其存在。
    pub fn downloads_dir() -> PathBuf {
        let dir = Self::data_dir().join(DOWNLOADS_DIR_NAME);
        let _ = fs::create_dir_all(&dir);
        dir
    }

    /// 获取配置文件路径。
    pub fn config_path() -> PathBuf {
        Self::data_dir().join(CONFIG_FILE_NAME)
    }

    /// 从磁盘加载配置；若文件不存在或解析失败则返回默认配置。
    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(&path)
            && let Ok(cfg) = serde_json::from_str::<Self>(&raw)
        {
            return cfg;
        }
        Self::default()
    }

    /// 保存当前配置到磁盘。
    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        let json =
            serde_json::to_string_pretty(self).map_err(|e| format!("序列化配置失败: {e}"))?;
        fs::write(&path, json).map_err(|e| format!("写入配置文件失败: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_kind_detects_supported_extensions() {
        assert_eq!(
            MediaKind::from_path(Path::new("demo.MP4")),
            Some(MediaKind::Video)
        );
        assert_eq!(
            MediaKind::from_path(Path::new("clip.mkv")),
            Some(MediaKind::Video)
        );
        assert_eq!(
            MediaKind::from_path(Path::new("photo.WebP")),
            Some(MediaKind::Image)
        );
        assert_eq!(
            MediaKind::from_path(Path::new("bg.jpg")),
            Some(MediaKind::Image)
        );
        assert_eq!(MediaKind::from_path(Path::new("notes.txt")), None);
    }

    #[test]
    fn wallpaper_item_id_is_case_insensitive_and_stable() {
        let a = WallpaperItem::make_id(Path::new(r"C:\Walls\Sky.MP4"));
        let b = WallpaperItem::make_id(Path::new(r"c:\walls\sky.mp4"));
        assert_eq!(a, b);
        assert_eq!(a.len(), 16);
    }

    #[test]
    fn app_config_roundtrip_json() {
        let mut cfg = AppConfig::default();
        cfg.settings.scale_mode = ScaleMode::Fit;
        cfg.settings.volume = 0.45;
        cfg.items
            .push(WallpaperItem::new(PathBuf::from("test.mp4"), MediaKind::Video));

        let json = serde_json::to_string(&cfg).expect("serialize");
        let parsed: AppConfig = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.settings.scale_mode, ScaleMode::Fit);
        assert!((parsed.settings.volume - 0.45).abs() < 1e-4);
    }

    #[test]
    fn scale_mode_maps_to_windows_registry_style() {
        assert_eq!(ScaleMode::Fill.windows_wallpaper_style(), "10");
        assert_eq!(ScaleMode::Fit.windows_wallpaper_style(), "6");
        assert_eq!(ScaleMode::Stretch.windows_wallpaper_style(), "2");
    }
}
