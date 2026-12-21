//! 壁纸卡片网格自适应布局与 Cover 等比裁剪 UV 计算。

use eframe::egui::{self, Vec2};

/// 卡片布局常量。
pub(super) const CARD_MIN_WIDTH: f32 = 250.0;
pub(super) const CARD_SPACING: f32 = 16.0;
pub(super) const CARD_ASPECT_RATIO: f32 = 16.0 / 9.0;
/// 卡片边框与内边距占用的额外总宽度（margin 8×2 + max stroke 2×2）。
pub(super) const CARD_FRAME_EXTRA_W: f32 = 20.0;
/// 网格外侧预留的垂直滚动条宽度（像素）。
pub(super) const GRID_SCROLLBAR_RESERVE_W: f32 = 14.0;
/// 网格左右对称边距（像素）。
pub(super) const GRID_SIDE_PAD: f32 = 20.0;

/// 计算自适应卡片网格布局参数：`(列数, 单卡内容宽度, 缩略图高度, 左边距)`。
pub(super) fn compute_grid_metrics(viewport_w: f32) -> (usize, f32, f32, f32) {
    let usable_w = (viewport_w - GRID_SIDE_PAD * 2.0 - GRID_SCROLLBAR_RESERVE_W).max(CARD_MIN_WIDTH);
    let cols = ((usable_w + CARD_SPACING) / (CARD_MIN_WIDTH + CARD_SPACING))
        .floor()
        .max(1.0) as usize;
    let card_outer_w = (usable_w - CARD_SPACING * (cols as f32 - 1.0)) / cols as f32;
    let inner_w = (card_outer_w - CARD_FRAME_EXTRA_W).max(120.0);
    let thumb_h = inner_w / CARD_ASPECT_RATIO;
    (cols, inner_w, thumb_h, GRID_SIDE_PAD)
}

/// 按 Cover（等比居中裁剪）计算缩略图 UV 矩形，避免竖图或超宽图变形拉伸。
pub(super) fn compute_cover_uv(tex_size: Vec2, target_rect: egui::Rect) -> egui::Rect {
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 || target_rect.width() <= 0.0 || target_rect.height() <= 0.0 {
        return egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    }
    let tex_aspect = tex_size.x / tex_size.y;
    let dst_aspect = target_rect.width() / target_rect.height();
    if tex_aspect > dst_aspect {
        let visible_w = dst_aspect / tex_aspect;
        let margin = (1.0 - visible_w) * 0.5;
        egui::Rect::from_min_max(egui::pos2(margin, 0.0), egui::pos2(1.0 - margin, 1.0))
    } else {
        let visible_h = tex_aspect / dst_aspect;
        let margin = (1.0 - visible_h) * 0.5;
        egui::Rect::from_min_max(egui::pos2(0.0, margin), egui::pos2(1.0, 1.0 - margin))
    }
}

/// 在 Windows 文件资源管理器中打开指定目录。

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_metrics_never_overflow_viewport_width() {
        for w in [780.0_f32, 960.0, 1120.0, 1280.0, 1440.0, 1920.0, 2560.0, 3840.0] {
            let (cols, inner_w, thumb_h, side_pad) = compute_grid_metrics(w);
            let total = side_pad * 2.0
                + GRID_SCROLLBAR_RESERVE_W
                + cols as f32 * (inner_w + CARD_FRAME_EXTRA_W)
                + (cols.saturating_sub(1)) as f32 * CARD_SPACING;
            assert!(
                total <= w + 0.1,
                "width={w}: total={total} overflows viewport!"
            );
            assert!(cols >= 1 && inner_w >= 120.0 && thumb_h > 0.0);
        }
    }

    #[test]
    fn cover_uv_crops_portrait_without_distortion() {
        let dst = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(320.0, 180.0));
        let uv = compute_cover_uv(Vec2::new(1000.0, 2000.0), dst);
        assert!((uv.left() - 0.0).abs() < 1e-4);
        assert!((uv.right() - 1.0).abs() < 1e-4);
        assert!(uv.top() > 0.0 && uv.bottom() < 1.0);
    }
}
