//! 深色主题配色、中文字体加载、统一矢量图标与通用设置控件。

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Frame, Layout,
    Margin, RichText, Sense, Stroke, Vec2,
};
use std::fs;

/// 主题色常量。
pub(super) const BG_WINDOW: Color32 = Color32::from_rgb(18, 20, 26);
pub(super) const BG_PANEL: Color32 = Color32::from_rgb(24, 27, 35);
pub(super) const BG_CARD: Color32 = Color32::from_rgb(30, 34, 44);
pub(super) const BG_CARD_HOVER: Color32 = Color32::from_rgb(38, 43, 56);
pub(super) const ACCENT_PRIMARY: Color32 = Color32::from_rgb(64, 169, 255);
pub(super) const ACCENT_VIDEO: Color32 = Color32::from_rgb(114, 101, 255);
pub(super) const ACCENT_IMAGE: Color32 = Color32::from_rgb(46, 204, 113);
pub(super) const ACCENT_FAV: Color32 = Color32::from_rgb(250, 173, 20);
pub(super) const TEXT_PRIMARY: Color32 = Color32::from_rgb(240, 243, 248);
pub(super) const TEXT_SECONDARY: Color32 = Color32::from_rgb(154, 163, 178);
pub(super) const BORDER_SUBTLE: Color32 = Color32::from_rgb(48, 54, 68);

/// 中文字体回退路径列表。
const SYSTEM_FONT_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\msyhbd.ttc",
    r"C:\Windows\Fonts\simhei.ttf",
];

/// 统一极简矢量线框图标枚举（消除系统 Emoji 锯齿与偏移问题）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum VectorIcon {
    Play,
    Pause,
    Next,
    VolumeOn,
    VolumeOff,
    Search,
    Eye,
    EyeOff,
    Refresh,
    Collapse,
    Computer,
    Trash,
}

/// 在给定矩形居中绘制高 DPI 清晰的矢量线框图标。
pub(super) fn draw_vector_icon(painter: &egui::Painter, rect: egui::Rect, icon: VectorIcon, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.34;
    let stroke = Stroke::new(1.6, color);

    match icon {
        VectorIcon::Play => {
            let pts = vec![
                egui::pos2(c.x - s * 0.55, c.y - s * 0.8),
                egui::pos2(c.x + s * 0.8, c.y),
                egui::pos2(c.x - s * 0.55, c.y + s * 0.8),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        VectorIcon::Pause => {
            let bar_w = s * 0.34;
            let bar_h = s * 1.45;
            painter.rect_filled(
                egui::Rect::from_center_size(egui::pos2(c.x - s * 0.38, c.y), Vec2::new(bar_w, bar_h)),
                CornerRadius::same(1),
                color,
            );
            painter.rect_filled(
                egui::Rect::from_center_size(egui::pos2(c.x + s * 0.38, c.y), Vec2::new(bar_w, bar_h)),
                CornerRadius::same(1),
                color,
            );
        }
        VectorIcon::Next => {
            painter.line_segment(
                [egui::pos2(c.x + s * 0.65, c.y - s * 0.68), egui::pos2(c.x + s * 0.65, c.y + s * 0.68)],
                stroke,
            );
            let pts = vec![
                egui::pos2(c.x - s * 0.65, c.y - s * 0.72),
                egui::pos2(c.x + s * 0.35, c.y),
                egui::pos2(c.x - s * 0.65, c.y + s * 0.72),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        VectorIcon::VolumeOn => {
            let pts = vec![
                egui::pos2(c.x - s * 0.8, c.y - s * 0.35),
                egui::pos2(c.x - s * 0.35, c.y - s * 0.35),
                egui::pos2(c.x + s * 0.15, c.y - s * 0.78),
                egui::pos2(c.x + s * 0.15, c.y + s * 0.78),
                egui::pos2(c.x - s * 0.35, c.y + s * 0.35),
                egui::pos2(c.x - s * 0.8, c.y + s * 0.35),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
            painter.line_segment(
                [egui::pos2(c.x + s * 0.45, c.y - s * 0.35), egui::pos2(c.x + s * 0.45, c.y + s * 0.35)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x + s * 0.78, c.y - s * 0.62), egui::pos2(c.x + s * 0.78, c.y + s * 0.62)],
                stroke,
            );
        }
        VectorIcon::VolumeOff => {
            let pts = vec![
                egui::pos2(c.x - s * 0.8, c.y - s * 0.35),
                egui::pos2(c.x - s * 0.35, c.y - s * 0.35),
                egui::pos2(c.x + s * 0.1, c.y - s * 0.75),
                egui::pos2(c.x + s * 0.1, c.y + s * 0.75),
                egui::pos2(c.x - s * 0.35, c.y + s * 0.35),
                egui::pos2(c.x - s * 0.8, c.y + s * 0.35),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
            painter.line_segment(
                [egui::pos2(c.x + s * 0.35, c.y - s * 0.38), egui::pos2(c.x + s * 0.9, c.y + s * 0.38)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x + s * 0.9, c.y - s * 0.38), egui::pos2(c.x + s * 0.35, c.y + s * 0.38)],
                stroke,
            );
        }
        VectorIcon::Search => {
            let lc = egui::pos2(c.x - s * 0.16, c.y - s * 0.16);
            painter.circle_stroke(lc, s * 0.56, stroke);
            painter.line_segment(
                [egui::pos2(lc.x + s * 0.4, lc.y + s * 0.4), egui::pos2(c.x + s * 0.78, c.y + s * 0.78)],
                stroke,
            );
        }
        VectorIcon::Eye | VectorIcon::EyeOff => {
            painter.line_segment(
                [egui::pos2(c.x - s * 0.85, c.y), egui::pos2(c.x, c.y - s * 0.58)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x, c.y - s * 0.58), egui::pos2(c.x + s * 0.85, c.y)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x - s * 0.85, c.y), egui::pos2(c.x, c.y + s * 0.58)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x, c.y + s * 0.58), egui::pos2(c.x + s * 0.85, c.y)],
                stroke,
            );
            painter.circle_filled(c, s * 0.25, color);
            if icon == VectorIcon::EyeOff {
                painter.line_segment(
                    [egui::pos2(c.x - s * 0.75, c.y + s * 0.75), egui::pos2(c.x + s * 0.75, c.y - s * 0.75)],
                    Stroke::new(1.8, color),
                );
            }
        }
        VectorIcon::Refresh => {
            painter.circle_stroke(c, s * 0.62, stroke);
            let pts = vec![
                egui::pos2(c.x + s * 0.3, c.y - s * 0.85),
                egui::pos2(c.x + s * 0.85, c.y - s * 0.32),
                egui::pos2(c.x + s * 0.22, c.y - s * 0.22),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        VectorIcon::Collapse => {
            for dx in [-s * 0.28, s * 0.28] {
                painter.line_segment(
                    [egui::pos2(c.x + dx + s * 0.22, c.y - s * 0.55), egui::pos2(c.x + dx - s * 0.28, c.y)],
                    stroke,
                );
                painter.line_segment(
                    [egui::pos2(c.x + dx - s * 0.28, c.y), egui::pos2(c.x + dx + s * 0.22, c.y + s * 0.55)],
                    stroke,
                );
            }
        }
        VectorIcon::Computer => {
            let screen = egui::Rect::from_center_size(
                egui::pos2(c.x, c.y - s * 0.14),
                Vec2::new(s * 1.55, s * 1.05),
            );
            painter.rect_stroke(screen, CornerRadius::same(2), stroke, egui::StrokeKind::Middle);
            painter.line_segment(
                [egui::pos2(c.x, c.y + s * 0.4), egui::pos2(c.x, c.y + s * 0.72)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x - s * 0.45, c.y + s * 0.72), egui::pos2(c.x + s * 0.45, c.y + s * 0.72)],
                stroke,
            );
        }
        VectorIcon::Trash => {
            painter.line_segment(
                [egui::pos2(c.x - s * 0.68, c.y - s * 0.45), egui::pos2(c.x + s * 0.68, c.y - s * 0.45)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x - s * 0.26, c.y - s * 0.72), egui::pos2(c.x + s * 0.26, c.y - s * 0.72)],
                stroke,
            );
            let body = egui::Rect::from_min_max(
                egui::pos2(c.x - s * 0.5, c.y - s * 0.35),
                egui::pos2(c.x + s * 0.5, c.y + s * 0.72),
            );
            painter.rect_stroke(body, CornerRadius::same(2), stroke, egui::StrokeKind::Middle);
        }
    }
}

/// 绘制左侧 Dock 顶部/底部小工具矢量按钮。
pub(super) fn dock_tool_btn(
    ui: &mut egui::Ui,
    icon: VectorIcon,
    tooltip: &str,
    active: bool,
) -> egui::Response {
    let size = Vec2::splat(30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if active {
        ACCENT_PRIMARY
    } else if resp.hovered() {
        Color32::from_white_alpha(38)
    } else {
        Color32::from_white_alpha(16)
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(9), bg);
    draw_vector_icon(ui.painter(), rect, icon, Color32::WHITE);
    resp.on_hover_text(tooltip)
}

/// 加载 Windows 系统自带中文字体，避免中文字符显示为方块。
pub(super) fn install_chinese_font(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for path in SYSTEM_FONT_CANDIDATES {
        if let Ok(bytes) = fs::read(path) {
            fonts
                .font_data
                .insert("msyh".to_owned(), FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "msyh".to_owned());
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .push("msyh".to_owned());
            break;
        }
    }
    ctx.set_fonts(fonts);
}

/// 应用深色现代视觉风格。
pub(super) fn apply_dark_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_WINDOW;
    visuals.window_fill = BG_PANEL;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.widgets.inactive.bg_fill = BG_CARD;
    visuals.widgets.hovered.bg_fill = BG_CARD_HOVER;
    visuals.widgets.active.bg_fill = ACCENT_PRIMARY;
    visuals.selection.bg_fill = Color32::from_rgb(44, 110, 190);
    ctx.set_visuals(visuals);
}

/// 绘制设置页分组卡片容器（带左侧强调色竖条）。
pub(super) fn settings_card(
    ui: &mut egui::Ui,
    accent: Color32,
    title: &str,
    subtitle: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let card_w = ui.available_width();
    Frame::NONE
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(20, 14))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width((card_w - 40.0).max(280.0));
                ui.horizontal(|ui| {
                    let (bar, _) = ui.allocate_exact_size(Vec2::new(3.5, 16.0), Sense::hover());
                    ui.painter()
                        .rect_filled(bar, CornerRadius::same(2), accent);
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(title)
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    ui.label(RichText::new(subtitle).size(11.5).color(TEXT_SECONDARY));
                });
                ui.add_space(10.0);
                let (sep, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter()
                    .rect_filled(sep, CornerRadius::ZERO, Color32::from_rgb(44, 50, 64));
                ui.add_space(10.0);
                add_contents(ui);
            });
        });
}

/// 绘制左右双栏对齐的单条设置项（左侧固定比例标题说明，右侧自然从左向右排列控件并靠右对齐）。
pub(super) fn setting_row(
    ui: &mut egui::Ui,
    label: &str,
    description: &str,
    control: impl FnOnce(&mut egui::Ui),
) {
    let total_w = ui.available_width();
    let left_w = (total_w * 0.44).clamp(180.0, 360.0);
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, 0.0),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_max_width(left_w);
                ui.label(RichText::new(label).size(13.5).strong().color(TEXT_PRIMARY));
                ui.add(
                    egui::Label::new(
                        RichText::new(description)
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                    )
                    .wrap(),
                );
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                control(ui);
            });
        });
    });
}

/// 绘制设置项之间的细分割线。
pub(super) fn setting_divider(ui: &mut egui::Ui) {
    ui.add_space(8.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(40, 45, 58));
    ui.add_space(8.0);
}

/// 构造分段胶囊选择按钮。
pub(super) fn pill_button<'a>(text: &'a str, active: bool) -> egui::Button<'a> {
    egui::Button::new(
        RichText::new(text).size(12.0).color(if active {
            Color32::WHITE
        } else {
            TEXT_SECONDARY
        }),
    )
    .fill(if active {
        ACCENT_PRIMARY
    } else {
        BG_CARD_HOVER
    })
    .stroke(Stroke::new(
        1.0,
        if active {
            ACCENT_PRIMARY
        } else {
            BORDER_SUBTLE
        },
    ))
    .corner_radius(CornerRadius::same(14))
}

/// 绘制 Win11 风格胶囊拨动开关。
pub(super) fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired_size = Vec2::new(40.0, 22.0);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let bg_color = if *on {
            ACCENT_PRIMARY
        } else {
            Color32::from_rgb(56, 62, 78)
        };
        let radius = rect.height() * 0.5;
        ui.painter()
            .rect_filled(rect, CornerRadius::same(radius as u8), bg_color);
        let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let center = egui::pos2(knob_x, rect.center().y);
        ui.painter()
            .circle_filled(center, radius - 3.0, Color32::WHITE);
    }
    response
}

/// 统计目录下所有文件总字节数。
pub(super) fn dir_size_bytes(dir: &std::path::Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| {
            let path = entry.path();
            if path.is_dir() {
                dir_size_bytes(&path)
            } else {
                fs::metadata(&path).map(|m| m.len()).unwrap_or(0)
            }
        })
        .sum()
}

/// 格式化字节数为人类易读文本。
pub(super) fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// 卡片边框与内边距占用的额外总宽度（margin 8×2 + max stroke 2×2）。

/// 在 Windows 文件资源管理器中打开指定目录。
pub(super) fn open_in_explorer(dir: &std::path::Path) {
    let _ = std::process::Command::new("explorer.exe")
        .arg(dir)
        .spawn();
}

