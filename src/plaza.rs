//! 免费在线壁纸广场模块（基于 Windows 原生 WinHTTP）。
//!
//! 集成两个免 API Key、合法免费的高清壁纸源：
//! 1. **Bing 每日壁纸**（国内直连稳定，官方高清摄影）；
//! 2. **Wallhaven 4K 广场**（海量高清摄影与二次元插画，支持搜索、排序与分页）。
//!
//! 使用 Windows 原生 WinHTTP 接口发起 HTTPS 请求，自动继承系统代理与 TLS 配置，
//! 无需引入额外 OpenSSL / rustls / tokio 依赖。

use crate::config::AppConfig;
use crate::desktop::to_wide_null;
use serde::Deserialize;
use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime};
use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTP_PORT, INTERNET_DEFAULT_HTTPS_PORT, URL_COMPONENTS,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, WINHTTP_PROTOCOL_FLAG_HTTP2,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts,
};
use windows::core::{PCWSTR, PWSTR, w};

/// Bing 每日壁纸接口地址（中文区域，取最近 8 张）。
const BING_API_URL: &str = "https://www.bing.com/HPImageArchive.aspx?format=js&idx=0&n=8&mkt=zh-CN";
/// Bing 资源域名。
const BING_BASE_URL: &str = "https://www.bing.com";
/// Wallhaven 公共搜索接口地址（仅 SFW 安全内容）。
const WALLHAVEN_API_BASE: &str = "https://wallhaven.cc/api/v1/search";
/// HTTP 请求 User-Agent。
const HTTP_USER_AGENT: &str = "WallpaperRs/0.2 (Windows Desktop Wallpaper Client)";
/// 网络超时常量（毫秒）。
const HTTP_TIMEOUT_RESOLVE_MS: i32 = 6_000;
const HTTP_TIMEOUT_CONNECT_MS: i32 = 8_000;
const HTTP_TIMEOUT_SEND_MS: i32 = 10_000;
const HTTP_TIMEOUT_RECEIVE_MS: i32 = 15_000;
/// 缩略图下载最大重试次数（应对限流 429 或瞬时丢包）。
const THUMB_MAX_RETRIES: u32 = 3;
/// 缩略图重试基础退避时长（毫秒）。
const THUMB_RETRY_BASE_MS: u64 = 450;
/// 在线广场缩略图本地磁盘缓存目录名。
const PLAZA_THUMB_CACHE_DIR: &str = "plaza_thumbs";
/// 在线广场缩略图磁盘缓存最大总容量（100 MB）。
const PLAZA_THUMB_CACHE_MAX_BYTES: u64 = 100 * 1024 * 1024;
/// URL 分解缓冲区长度。
const URL_HOST_BUF_LEN: usize = 256;
const URL_PATH_BUF_LEN: usize = 2048;
/// HTTP 成功状态码区间。
const HTTP_STATUS_OK_MIN: u32 = 200;
const HTTP_STATUS_OK_MAX: u32 = 299;

/// 在线壁纸源枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlazaSource {
    /// Bing 每日壁纸（国内直连稳定）。
    #[default]
    Bing,
    /// Wallhaven 4K 高清广场。
    Wallhaven,
}

impl PlazaSource {
    /// 所有可用壁纸源。
    pub const ALL: [Self; 2] = [Self::Bing, Self::Wallhaven];

    /// 获取中文展示名称。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Bing => "Bing 每日壁纸",
            Self::Wallhaven => "Wallhaven 4K 广场",
        }
    }
}

/// Wallhaven 排序方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WallhavenSort {
    /// 热门榜单。
    #[default]
    Toplist,
    /// 最多收藏。
    Favorites,
    /// 最新上传。
    DateAdded,
    /// 随机发现。
    Random,
}

impl WallhavenSort {
    /// 所有可选排序方式。
    pub const ALL: [Self; 4] = [
        Self::Toplist,
        Self::Favorites,
        Self::DateAdded,
        Self::Random,
    ];

    /// 获取中文标签。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Toplist => "热门",
            Self::Favorites => "收藏榜",
            Self::DateAdded => "最新",
            Self::Random => "随机",
        }
    }

    /// 对应的 API `sorting` 参数值。
    pub const fn api_value(self) -> &'static str {
        match self {
            Self::Toplist => "toplist",
            Self::Favorites => "favorites",
            Self::DateAdded => "date_added",
            Self::Random => "random",
        }
    }
}

/// Wallhaven 分类过滤。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WallhavenCategory {
    /// 全部分类（含通用与二次元，排除人物）。
    #[default]
    All,
    /// 通用摄影与插画。
    General,
    /// 二次元动漫。
    Anime,
}

impl WallhavenCategory {
    /// 所有分类选项。
    pub const ALL: [Self; 3] = [Self::All, Self::General, Self::Anime];

    /// 获取中文标签。
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::General => "风景/摄影",
            Self::Anime => "二次元",
        }
    }

    /// 对应的 API `categories` 位掩码字符串。
    pub const fn api_value(self) -> &'static str {
        match self {
            Self::All => "110",
            Self::General => "100",
            Self::Anime => "010",
        }
    }
}

/// 全局复用的 WinHTTP 会话句柄（支持 DNS 缓存与 TCP/TLS Keep-Alive 连接复用）。
struct SharedHttpSession(*mut c_void);

// WinHTTP 会话句柄本身支持多线程并发复用。
unsafe impl Send for SharedHttpSession {}
unsafe impl Sync for SharedHttpSession {}

static SHARED_HTTP_SESSION: OnceLock<Option<SharedHttpSession>> = OnceLock::new();

fn shared_http_session() -> Result<*mut c_void, String> {
    let opt = SHARED_HTTP_SESSION.get_or_init(|| {
        let wide_ua = to_wide_null(HTTP_USER_AGENT);
        let session = unsafe {
            WinHttpOpen(
                PCWSTR(wide_ua.as_ptr()),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                None,
                None,
                0,
            )
        };
        if session.is_null() {
            return None;
        }
        unsafe {
            let _ = WinHttpSetTimeouts(
                session,
                HTTP_TIMEOUT_RESOLVE_MS,
                HTTP_TIMEOUT_CONNECT_MS,
                HTTP_TIMEOUT_SEND_MS,
                HTTP_TIMEOUT_RECEIVE_MS,
            );
            // 启用 HTTP/2 多路复用，在单条 TLS 连接上并发拉取缩略图。
            let http_proto: u32 = WINHTTP_PROTOCOL_FLAG_HTTP2;
            let _ = WinHttpSetOption(
                Some(session),
                WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL,
                Some(&http_proto.to_ne_bytes()),
            );
        }
        Some(SharedHttpSession(session))
    });
    opt.as_ref()
        .map(|s| s.0)
        .ok_or_else(|| "初始化 WinHTTP 会话失败".to_owned())
}

/// 在线广场缩略图磁盘缓存目录并确保存在。
pub fn plaza_thumb_cache_dir() -> PathBuf {
    let dir = AppConfig::data_dir().join(PLAZA_THUMB_CACHE_DIR);
    let _ = fs::create_dir_all(&dir);
    dir
}

/// 返回指定广场条目缩略图的本地缓存路径。
pub fn plaza_thumb_cache_path(id: &str) -> PathBuf {
    let safe_id: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    plaza_thumb_cache_dir().join(format!("{safe_id}.img"))
}

/// 在线广场中的单条壁纸元数据。
#[derive(Debug, Clone)]
pub struct PlazaItem {
    /// 唯一标识（带源前缀）。
    pub id: String,
    /// 标题或版权说明。
    pub title: String,
    /// 主缩略图下载 URL。
    pub thumb_url: String,
    /// 备用小尺寸缩略图 URL（主地址失败时自动降级）。
    pub thumb_fallback_url: Option<String>,
    /// 原图下载 URL。
    pub full_url: String,
    /// 分辨率文本（如 `3840×2160`）。
    pub resolution: String,
    /// 文件扩展名（不含点，默认 jpg）。
    pub ext: String,
    /// 所属壁纸源。
    pub source: PlazaSource,
}

impl PlazaItem {
    /// 计算本地下载保存路径。
    pub fn local_download_path(&self) -> PathBuf {
        let safe_id: String = self
            .id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
            .collect();
        AppConfig::downloads_dir().join(format!("{safe_id}.{}", self.ext))
    }
}

/// 拉取指定在线广场壁纸列表。
pub fn fetch_plaza_list(
    source: PlazaSource,
    query: &str,
    sort: WallhavenSort,
    category: WallhavenCategory,
    page: u32,
) -> Result<Vec<PlazaItem>, String> {
    match source {
        PlazaSource::Bing => fetch_bing_wallpapers(),
        PlazaSource::Wallhaven => fetch_wallhaven_wallpapers(query, sort, category, page),
    }
}

/// 下载在线壁纸原图到本地缓存目录，返回本地路径。
pub fn download_plaza_wallpaper(item: &PlazaItem) -> Result<PathBuf, String> {
    let dest = item.local_download_path();
    if dest.exists() && fs::metadata(&dest).map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(dest);
    }

    let bytes = http_get_bytes(&item.full_url)?;
    if bytes.is_empty() {
        return Err("下载内容为空".to_owned());
    }
    fs::write(&dest, bytes).map_err(|e| format!("保存下载壁纸失败: {e}"))?;
    Ok(dest)
}

/// 清理超容量的在线广场缩略图缓存（按修改时间从旧到新淘汰至上限以内）。
pub fn prune_plaza_thumb_cache(max_bytes: u64) {
    let dir = plaza_thumb_cache_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, SystemTime)> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let meta = fs::metadata(&path).ok()?;
            if !meta.is_file() {
                return None;
            }
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            Some((path, meta.len(), mtime))
        })
        .collect();

    let mut total: u64 = files.iter().map(|(_, len, _)| *len).sum();
    if total <= max_bytes {
        return;
    }
    files.sort_by_key(|(_, _, mtime)| *mtime);
    for (path, len, _) in files {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

/// 带本地磁盘缓存、自动退避重试、降级小图与代际取消的缩略图加载函数。
pub fn fetch_thumbnail_cached(
    id: &str,
    primary_url: &str,
    fallback_url: Option<&str>,
    expected_gen: u64,
    active_gen: &AtomicU64,
) -> Result<Vec<u8>, String> {
    if active_gen.load(Ordering::Acquire) != expected_gen {
        return Err("请求已取消".to_owned());
    }

    let cache_path = plaza_thumb_cache_path(id);
    if cache_path.exists()
        && let Ok(bytes) = fs::read(&cache_path)
        && !bytes.is_empty()
    {
        return Ok(bytes);
    }

    let mut last_err = String::new();
    let urls: Vec<&str> = match fallback_url {
        Some(fb) if !fb.is_empty() && fb != primary_url => vec![primary_url, fb],
        _ => vec![primary_url],
    };

    for attempt in 0..THUMB_MAX_RETRIES {
        if active_gen.load(Ordering::Acquire) != expected_gen {
            return Err("请求已取消".to_owned());
        }
        let url = urls[(attempt as usize).min(urls.len() - 1)];
        match http_get_bytes(url) {
            Ok(bytes) if !bytes.is_empty() => {
                let _ = fs::write(&cache_path, &bytes);
                prune_plaza_thumb_cache(PLAZA_THUMB_CACHE_MAX_BYTES);
                return Ok(bytes);
            }
            Ok(_) => {
                last_err = "缩略图响应为空".to_owned();
            }
            Err(err) => {
                last_err = err;
            }
        }
        if attempt + 1 < THUMB_MAX_RETRIES {
            let backoff_ms = THUMB_RETRY_BASE_MS * (attempt as u64 + 1);
            thread::sleep(Duration::from_millis(backoff_ms));
        }
    }

    Err(last_err)
}

#[derive(Deserialize)]
struct BingResponse {
    #[serde(default)]
    images: Vec<BingImage>,
}

#[derive(Deserialize)]
struct BingImage {
    #[serde(default)]
    startdate: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    urlbase: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    copyright: String,
}

/// 请求 Bing 每日壁纸列表。
fn fetch_bing_wallpapers() -> Result<Vec<PlazaItem>, String> {
    let bytes = http_get_bytes(BING_API_URL)?;
    let parsed: BingResponse =
        serde_json::from_slice(&bytes).map_err(|e| format!("解析 Bing 接口响应失败: {e}"))?;

    let items = parsed
        .images
        .into_iter()
        .map(|img| {
            let full_url = if !img.urlbase.is_empty() {
                format!("{BING_BASE_URL}{}_UHD.jpg", img.urlbase)
            } else {
                format!("{BING_BASE_URL}{}", img.url)
            };
            let thumb_url = if !img.urlbase.is_empty() {
                format!("{BING_BASE_URL}{}_640x360.jpg", img.urlbase)
            } else {
                format!("{BING_BASE_URL}{}", img.url)
            };
            let display_title = if !img.title.trim().is_empty() {
                img.title.trim().to_owned()
            } else {
                img.copyright
                    .split('(')
                    .next()
                    .unwrap_or("Bing 每日壁纸")
                    .trim()
                    .to_owned()
            };

            PlazaItem {
                id: format!("bing_{}", img.startdate),
                title: display_title,
                thumb_url,
                thumb_fallback_url: None,
                full_url,
                resolution: "4K UHD".to_owned(),
                ext: "jpg".to_owned(),
                source: PlazaSource::Bing,
            }
        })
        .collect();

    Ok(items)
}

#[derive(Deserialize)]
struct WallhavenResponse {
    #[serde(default)]
    data: Vec<WallhavenItem>,
}

#[derive(Deserialize)]
struct WallhavenItem {
    id: String,
    path: String,
    #[serde(default)]
    resolution: String,
    #[serde(default)]
    thumbs: WallhavenThumbs,
}

#[derive(Deserialize, Default)]
struct WallhavenThumbs {
    #[serde(default)]
    large: String,
    #[serde(default)]
    small: String,
}

/// 请求 Wallhaven 公共 API 列表。
fn fetch_wallhaven_wallpapers(
    query: &str,
    sort: WallhavenSort,
    category: WallhavenCategory,
    page: u32,
) -> Result<Vec<PlazaItem>, String> {
    let mut url = format!(
        "{WALLHAVEN_API_BASE}?purity=100&categories={}&sorting={}&atleast=1920x1080&page={}",
        category.api_value(),
        sort.api_value(),
        page.max(1)
    );
    let trimmed = query.trim();
    if !trimmed.is_empty() {
        url.push_str("&q=");
        url.push_str(&percent_encode_query(trimmed));
    }

    let bytes = http_get_bytes(&url)?;
    let parsed: WallhavenResponse =
        serde_json::from_slice(&bytes).map_err(|e| format!("解析 Wallhaven 接口响应失败: {e}"))?;

    let items = parsed
        .data
        .into_iter()
        .map(|entry| {
            let ext = entry
                .path
                .rsplit('.')
                .next()
                .map(|s| s.to_ascii_lowercase())
                .filter(|s| matches!(s.as_str(), "jpg" | "jpeg" | "png" | "webp"))
                .unwrap_or_else(|| "jpg".to_owned());
            let thumb = if !entry.thumbs.large.is_empty() {
                entry.thumbs.large.clone()
            } else {
                entry.thumbs.small.clone()
            };
            let thumb_fallback_url = if !entry.thumbs.small.is_empty() && entry.thumbs.small != thumb
            {
                Some(entry.thumbs.small)
            } else {
                None
            };
            PlazaItem {
                id: format!("wh_{}", entry.id),
                title: format!("Wallhaven #{}", entry.id),
                thumb_url: thumb,
                thumb_fallback_url,
                full_url: entry.path,
                resolution: if entry.resolution.is_empty() {
                    "HD".to_owned()
                } else {
                    entry.resolution.replace('x', "×")
                },
                ext,
                source: PlazaSource::Wallhaven,
            }
        })
        .collect();

    Ok(items)
}

/// 简单查询参数 URL 编码。
fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// 使用 Windows 原生 WinHTTP 执行 HTTPS/HTTP GET 请求并返回响应体字节。
pub fn http_get_bytes(url: &str) -> Result<Vec<u8>, String> {
    let wide_url = to_wide_null(url);
    let mut host_buf = vec![0u16; URL_HOST_BUF_LEN];
    let mut path_buf = vec![0u16; URL_PATH_BUF_LEN];

    let mut comps = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: URL_HOST_BUF_LEN as u32,
        lpszUrlPath: PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: URL_PATH_BUF_LEN as u32,
        ..Default::default()
    };

    unsafe {
        WinHttpCrackUrl(&wide_url[..wide_url.len() - 1], 0, &mut comps)
            .map_err(|e| format!("解析 URL 失败 ({url}): {e}"))?;
    }

    let host = String::from_utf16_lossy(&host_buf[..comps.dwHostNameLength as usize]);
    let mut path = String::from_utf16_lossy(&path_buf[..comps.dwUrlPathLength as usize]);
    if path.is_empty() {
        path.push('/');
    }
    let is_https = comps.nScheme.0 == 2; // INTERNET_SCHEME_HTTPS
    let port = if comps.nPort != 0 {
        comps.nPort
    } else if is_https {
        INTERNET_DEFAULT_HTTPS_PORT
    } else {
        INTERNET_DEFAULT_HTTP_PORT
    };

    let session = shared_http_session()?;

    // 统一在作用域结束时关闭请求与连接句柄（会话句柄全局复用不关闭）。
    struct HandleGuard(*mut c_void);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let wide_host = to_wide_null(&host);
    let connect = unsafe { WinHttpConnect(session, PCWSTR(wide_host.as_ptr()), port, 0) };
    if connect.is_null() {
        return Err(format!("连接服务器失败: {host}"));
    }
    let _connect_guard = HandleGuard(connect);

    let wide_path = to_wide_null(&path);
    let flags = if is_https { WINHTTP_FLAG_SECURE } else { Default::default() };
    let request = unsafe {
        WinHttpOpenRequest(
            connect,
            w!("GET"),
            PCWSTR(wide_path.as_ptr()),
            None,
            None,
            std::ptr::null(),
            flags,
        )
    };
    if request.is_null() {
        return Err(format!("创建 HTTP 请求失败: {host}{path}"));
    }
    let _request_guard = HandleGuard(request);

    unsafe {
        WinHttpSendRequest(request, None, None, 0, 0, 0)
            .map_err(|e| format!("发送请求失败: {e}"))?;
        WinHttpReceiveResponse(request, std::ptr::null_mut())
            .map_err(|e| format!("接收响应失败: {e}"))?;
    }

    // 检查 HTTP 状态码。
    let mut status_code: u32 = 0;
    let mut status_size = std::mem::size_of::<u32>() as u32;
    let status_ok = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some(&mut status_code as *mut _ as *mut c_void),
            &mut status_size,
            std::ptr::null_mut(),
        )
    };
    if status_ok.is_ok() && !(HTTP_STATUS_OK_MIN..=HTTP_STATUS_OK_MAX).contains(&status_code) {
        return Err(format!("服务器返回异常状态码: HTTP {status_code}"));
    }

    // 循环读取响应体。
    let mut body = Vec::new();
    loop {
        let mut available: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request, &mut available) }.is_err() {
            break;
        }
        if available == 0 {
            break;
        }
        let mut chunk = vec![0u8; available as usize];
        let mut downloaded: u32 = 0;
        unsafe {
            WinHttpReadData(
                request,
                chunk.as_mut_ptr() as *mut c_void,
                available,
                &mut downloaded,
            )
            .map_err(|e| format!("读取响应数据失败: {e}"))?;
        }
        if downloaded == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..downloaded as usize]);
    }

    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encode_handles_spaces_and_symbols() {
        assert_eq!(percent_encode_query("cyber punk 4k"), "cyber+punk+4k");
        assert_eq!(percent_encode_query("sky&sea"), "sky%26sea");
    }

    #[test]
    fn plaza_item_download_path_is_sanitized() {
        let item = PlazaItem {
            id: "bing/2026:12".to_owned(),
            title: "Test".to_owned(),
            thumb_url: String::new(),
            thumb_fallback_url: None,
            full_url: String::new(),
            resolution: "4K".to_owned(),
            ext: "jpg".to_owned(),
            source: PlazaSource::Bing,
        };
        let name = item
            .local_download_path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(name, "bing_2026_12.jpg");
    }

    #[test]
    fn live_bing_plaza_fetch_returns_items() {
        let items = fetch_bing_wallpapers().expect("Bing API should return daily wallpapers");
        assert!(!items.is_empty(), "Bing wallpaper list should not be empty");
        assert!(items[0].full_url.starts_with("https://"));
    }

    #[test]
    fn thumb_cache_hit_returns_local_bytes_without_network() {
        let id = format!("test_cache_{}", std::process::id());
        let path = plaza_thumb_cache_path(&id);
        let payload = b"fake-jpeg-bytes".to_vec();
        fs::write(&path, &payload).expect("write cache");
        let gen_counter = AtomicU64::new(1);

        let got = fetch_thumbnail_cached(&id, "https://invalid.local/404.jpg", None, 1, &gen_counter)
            .expect("should read from disk cache");
        assert_eq!(got, payload);

        // 验证代际号不一致时立即取消。
        gen_counter.store(2, Ordering::Release);
        assert!(fetch_thumbnail_cached(&id, "https://invalid.local/404.jpg", None, 1, &gen_counter).is_err());

        let _ = fs::remove_file(path);
    }
}
