//! 壁纸库文件扫描、缩略图缓存生成与静态壁纸格式转换模块。
//!
//! 图片缩略图使用 `image` crate 生成；视频缩略图调用 Windows Shell
//! `IShellItemImageFactory` 原生接口提取，无需依赖 ffmpeg。

use crate::config::{AppConfig, MediaKind, THUMB_MAX_SIZE_PX, WallpaperItem};
use crate::desktop::to_wide_null;
use image::{ImageBuffer, Rgba, RgbaImage};
use std::fs;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BITMAP, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, ReleaseDC,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY};
use windows::core::PCWSTR;

/// 递归扫描目录中所有支持的视频与图片文件。
pub fn scan_media_files_in_dir(dir: &Path) -> Vec<(PathBuf, MediaKind)> {
    let mut results = Vec::new();
    scan_recursive(dir, &mut results);
    results.sort_by(|a, b| a.0.cmp(&b.0));
    results
}

fn scan_recursive(dir: &Path, out: &mut Vec<(PathBuf, MediaKind)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_recursive(&path, out);
        } else if let Some(kind) = MediaKind::from_path(&path) {
            out.push((path, kind));
        }
    }
}

/// 为单条壁纸生成或复用缩略图缓存，并补全图片尺寸元数据。
pub fn ensure_thumbnail_and_metadata(item: &mut WallpaperItem) {
    let thumb_path = AppConfig::thumb_cache_dir().join(format!("{}.png", item.id));
    if thumb_path.exists() {
        item.thumbnail_path = Some(thumb_path);
    } else {
        let generated = match item.kind {
            MediaKind::Image => generate_image_thumbnail(&item.path, &thumb_path)
                .map(|(w, h)| {
                    item.width = Some(w);
                    item.height = Some(h);
                })
                .is_ok(),
            MediaKind::Video => generate_video_thumbnail_shell(&item.path, &thumb_path).is_ok(),
        };
        if generated {
            item.thumbnail_path = Some(thumb_path);
        }
    }

    // 若图片仍缺少尺寸信息，轻量读取元数据。
    if item.kind == MediaKind::Image
        && (item.width.is_none() || item.height.is_none())
        && let Ok((w, h)) = image::image_dimensions(&item.path)
    {
        item.width = Some(w);
        item.height = Some(h);
    }
}

/// 使用 `image` 生成图片缩略图并返回原始宽高。
fn generate_image_thumbnail(src: &Path, dst: &Path) -> Result<(u32, u32), String> {
    let img = image::open(src).map_err(|e| format!("读取图片失败: {e}"))?;
    let w = img.width();
    let h = img.height();
    let thumb = img.thumbnail(THUMB_MAX_SIZE_PX, THUMB_MAX_SIZE_PX);
    thumb
        .save(dst)
        .map_err(|e| format!("保存图片缩略图失败: {e}"))?;
    Ok((w, h))
}

/// 调用 Windows Shell `IShellItemImageFactory` 提取视频封面缩略图。
fn generate_video_thumbnail_shell(src: &Path, dst: &Path) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let wide = to_wide_null(src);
    let factory: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }
            .map_err(|e| format!("创建 Shell 缩略图工厂失败: {e}"))?;

    let size = SIZE {
        cx: THUMB_MAX_SIZE_PX as i32,
        cy: THUMB_MAX_SIZE_PX as i32,
    };

    let hbitmap = unsafe { factory.GetImage(size, SIIGBF_THUMBNAILONLY) }
        .map_err(|e| format!("提取视频封面缩略图失败: {e}"))?;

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
        return Err("视频缩略图位图信息无效".to_owned());
    }

    let width = bm.bmWidth as u32;
    let height = bm.bmHeight as u32;
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bm.bmWidth,
            biHeight: -bm.bmHeight, // 负值表示自顶向下像素排列
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bgra = vec![0u8; (width * height * 4) as usize];
    let hdc = unsafe { GetDC(None) };
    let scan_lines = unsafe {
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

    if scan_lines == 0 {
        return Err("读取视频缩略图像素数据失败".to_owned());
    }

    // BGRA 转 RGBA。
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
        if px[3] == 0 {
            px[3] = 255;
        }
    }

    let rgba: RgbaImage = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width, height, bgra)
        .ok_or_else(|| "构造缩略图 RGBA 缓冲失败".to_owned())?;
    rgba.save(dst)
        .map_err(|e| format!("保存视频缩略图失败: {e}"))
}

/// 确保静态壁纸路径为 Windows `SystemParametersInfoW` 直接兼容的格式（必要时转码为 PNG 缓存）。
pub fn prepare_static_wallpaper_path(item: &WallpaperItem) -> Result<PathBuf, String> {
    let ext = item
        .path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    // Windows 桌面原生稳定支持 jpg/jpeg/png/bmp。
    if matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "bmp") {
        return Ok(item.path.clone());
    }

    let cache_path = AppConfig::wallpaper_cache_dir().join(format!("{}.png", item.id));
    if cache_path.exists() {
        return Ok(cache_path);
    }

    let img = image::open(&item.path).map_err(|e| format!("解码图片失败: {e}"))?;
    img.save(&cache_path)
        .map_err(|e| format!("转换壁纸缓存失败: {e}"))?;
    Ok(cache_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    fn make_temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wallpaper_rs_test_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn scan_and_thumbnail_and_webp_conversion_scenario() {
        let root = make_temp_dir("library");
        let nested = root.join("风景");
        fs::create_dir_all(&nested).unwrap();

        let png_path = root.join("alpha.png");
        let webp_path = nested.join("beta.webp");
        let fake_txt = nested.join("readme.txt");

        let img: RgbaImage = ImageBuffer::from_pixel(640, 360, Rgba([40, 140, 220, 255]));
        img.save(&png_path).expect("save png");
        img.save(&webp_path).expect("save webp");
        fs::write(&fake_txt, "ignore me").unwrap();

        let scanned = scan_media_files_in_dir(&root);
        assert_eq!(scanned.len(), 2, "应递归扫描出 2 张图片并忽略 txt");

        let mut png_item = WallpaperItem::new(png_path.clone(), MediaKind::Image);
        ensure_thumbnail_and_metadata(&mut png_item);
        assert_eq!(png_item.width, Some(640));
        assert_eq!(png_item.height, Some(360));
        assert!(png_item.thumbnail_path.as_ref().is_some_and(|p| p.exists()));

        let webp_item = WallpaperItem::new(webp_path, MediaKind::Image);
        let prepared = prepare_static_wallpaper_path(&webp_item).expect("WebP 应成功转码 PNG");
        assert_eq!(prepared.extension().and_then(|s| s.to_str()), Some("png"));
        assert!(prepared.exists());

        // 清理测试临时文件与生成的缓存
        let _ = fs::remove_dir_all(&root);
        if let Some(t) = png_item.thumbnail_path {
            let _ = fs::remove_file(t);
        }
        let _ = fs::remove_file(prepared);
    }
}
