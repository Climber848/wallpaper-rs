//! macOS 风格左侧桌面图标整理 Dock 视口。
//!
//! 视觉与动效设计：
//! - 零闪烁滑入/滑出：打开或展开时一次性调整透明画布尺寸，内部毛玻璃面板通过
//!   60fps 指数阻尼插值完成位移、宽度变形与透明度淡入淡出，避免 Win32 窗口逐帧
//!   resize 造成的撕裂与闪烁；
//! - 分层玻璃质感：柔和环境阴影 + 深色半透明磨砂本体 + 顶部高光渐变 + 1px 内高光描边；
//! - 液态波浪放大：紧凑态基于光标 Y 距离使用余弦波函数联动放大相邻图标，接近原生 macOS Dock。

use super::theme::{
    ACCENT_FAV, ACCENT_PRIMARY, TEXT_PRIMARY, TEXT_SECONDARY, VectorIcon, dock_tool_btn,
    draw_vector_icon, pill_button,
};
use super::{
    DOCK_COMPACT_W, DOCK_EDGE_GAP, DOCK_EXPANDED_MIN_H, DOCK_EXPANDED_W, DOCK_ICON_BASE,
    DOCK_ICON_SLOT, DOCK_RETRACT_DEBOUNCE_MS, DOCK_SLIM_EDGE_W, DOCK_TRANSITION_GRACE_MS,
    WallpaperApp,
};
use crate::desktop::{get_cursor_screen_pos, get_primary_work_area};
use crate::dock::{
    DockFilter, DockItem, DockItemKind, extract_shell_icon_to_png, launch_dock_item,
    open_shell_target, reveal_in_explorer, scan_desktop_items, toggle_desktop_icons_visibility,
};
use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke,
    TextureHandle, TextureOptions, Vec2, ViewportBuilder, ViewportCommand, ViewportId,
};
use std::collections::{HashMap, HashSet};
use std::f32::consts::PI;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

/// 动画收敛阈值（低于/高于此值直接吸附到端点，停止高频重绘省电）。
const ANIM_EPSILON: f32 = 0.004;
/// 单帧最大 dt 限幅（秒），防止切后台或卡顿回来后动画瞬间跳变。
const MAX_FRAME_DT_SEC: f32 = 0.05;
/// Dock 滑入动画阻尼速率（越大越跟手利落）。
const REVEAL_SPEED_OPEN: f32 = 16.0;
/// Dock 滑出动画阻尼速率。
const REVEAL_SPEED_CLOSE: f32 = 14.0;
/// Dock 宽度在紧凑态与整理抽屉之间变形的阻尼速率。
const EXPAND_SPEED: f32 = 14.5;
/// 动画进行期间的目标重绘周期（毫秒，约 60fps）。
const ANIM_FRAME_MS: u64 = 16;
/// 静止展开态下的重绘周期（毫秒）。
const IDLE_VISIBLE_FRAME_MS: u64 = 50;
/// 贴边细条静止态的重绘周期（毫秒）。
const IDLE_SLIM_FRAME_MS: u64 = 80;
/// 玻璃面板周围预留的透明阴影绘制边距（逻辑像素）。
const DOCK_SHADOW_PAD: f32 = 12.0;
/// 贴边细条高度（逻辑像素）。
const DOCK_SLIM_H: f32 = 124.0;
/// 波浪放大影响半径（逻辑像素）。
const WAVE_ZOOM_RADIUS: f32 = 92.0;
/// 波浪放大最大增量（如 0.30 表示最大放大到 1.30x）。
const WAVE_ZOOM_MAX_ADD: f32 = 0.30;
/// 放大图标向右轻微浮动的位移系数（避免裁切左边缘）。
const WAVE_NUDGE_PX: f32 = 10.0;
/// 面板圆角半径（逻辑像素）。
const PANEL_CORNER_RADIUS: u8 = 20;
/// 抽屉宽度变形期间开始显示展开态内容的阈值。
const EXPAND_CONTENT_SHOW_AT: f32 = 0.35;
/// 抽屉宽度变形期间保留紧凑态内容的阈值。
const COMPACT_CONTENT_HIDE_AT: f32 = 0.45;
/// Dock 主体深色磨砂玻璃透明度（0..255）。
const GLASS_FILL_ALPHA: u8 = 216;
/// 玻璃边框高光透明度（0..255）。
const GLASS_HIGHLIGHT_ALPHA: u8 = 48;

/// 计算左侧 Dock 紧凑态与展开态的高度（逻辑像素）。
///
/// 展开态高度始终不小于紧凑态高度（且不超过 `max_dock_h`），确保从紧凑态顶部
/// 点击“展开搜索”后，`expanded_rect` 完整覆盖原 `compact_rect`，不会因窗口突然变矮
/// 下移而把未移动的鼠标光标甩出保持区导致误收起。
pub(super) fn compute_dock_panel_height(
    item_count: usize,
    expanded: bool,
    max_dock_h: f32,
) -> f32 {
    let icon_area = (item_count.max(1) as f32) * DOCK_ICON_SLOT;
    let compact_h = (226.0 + icon_area).clamp(280.0, max_dock_h);
    if expanded {
        compact_h.max(DOCK_EXPANDED_MIN_H).min(max_dock_h)
    } else {
        compact_h
    }
}

/// 余弦缓出曲线，将线性动画进度 `t ∈ [0, 1]` 映射为更柔和的视觉进度。
pub(super) fn ease_out_cubic(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(3)
}

/// 计算 macOS 风格图标波浪放大倍率。
///
/// 光标距离图标中心越近倍率越高，在 `radius` 外平滑归于 `1.0`。
pub(super) fn compute_wave_scale(
    cursor_y: Option<f32>,
    icon_center_y: f32,
    radius: f32,
    max_add: f32,
) -> f32 {
    let Some(cy) = cursor_y else {
        return 1.0;
    };
    let dist = (cy - icon_center_y).abs();
    if dist >= radius || radius <= 0.0 {
        return 1.0;
    }
    let norm = dist / radius;
    let bell = 0.5 * (1.0 + (PI * norm).cos());
    1.0 + max_add * bell
}

/// 按给定透明度倍率缩放颜色的 Alpha 通道。
fn scale_alpha(color: Color32, factor: f32) -> Color32 {
    let a = ((color.a() as f32) * factor.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a)
}

/// 绘制多层柔和环境阴影、磨砂玻璃本体与顶部高光描边。
fn paint_glass_panel(painter: &egui::Painter, rect: egui::Rect, alpha: f32) {
    let rounding = CornerRadius::same(PANEL_CORNER_RADIUS);
    // 三层柔和环境阴影，取代生硬的蓝色荧光框，营造悬浮玻璃纵深。
    for (expand, a) in [(8.0_f32, 16_u8), (4.5, 24), (1.8, 34)] {
        painter.rect_filled(
            rect.translate(Vec2::new(2.0, 3.0)).expand(expand),
            CornerRadius::same(PANEL_CORNER_RADIUS.saturating_add(expand as u8)),
            scale_alpha(Color32::from_rgba_unmultiplied(0, 0, 0, a), alpha),
        );
    }

    // 深色曜石磨砂玻璃本体。
    painter.rect_filled(
        rect,
        rounding,
        scale_alpha(
            Color32::from_rgba_unmultiplied(18, 22, 32, GLASS_FILL_ALPHA),
            alpha,
        ),
    );

    // 顶部微弱玻璃反光带，模拟环境光打在倒角玻璃上。
    let sheen_rect = egui::Rect::from_min_max(
        rect.min,
        egui::pos2(rect.right(), (rect.top() + rect.height() * 0.24).min(rect.bottom())),
    );
    painter.rect_filled(
        sheen_rect,
        CornerRadius {
            nw: PANEL_CORNER_RADIUS,
            ne: PANEL_CORNER_RADIUS,
            sw: 0,
            se: 0,
        },
        scale_alpha(Color32::from_rgba_unmultiplied(255, 255, 255, 9), alpha),
    );

    // 外层极细深边 + 内层高光倒角描边。
    painter.rect_stroke(
        rect.expand(0.5),
        CornerRadius::same(PANEL_CORNER_RADIUS.saturating_add(1)),
        Stroke::new(
            1.0,
            scale_alpha(Color32::from_rgba_unmultiplied(0, 0, 0, 96), alpha),
        ),
        egui::StrokeKind::Outside,
    );
    painter.rect_stroke(
        rect,
        rounding,
        Stroke::new(
            1.0,
            scale_alpha(
                Color32::from_rgba_unmultiplied(255, 255, 255, GLASS_HIGHLIGHT_ALPHA),
                alpha,
            ),
        ),
        egui::StrokeKind::Inside,
    );

    // 顶部 1px 精致高光细线。
    let top_inset = 18.0_f32.min(rect.width() * 0.28);
    if rect.width() > top_inset * 2.0 + 4.0 {
        painter.line_segment(
            [
                egui::pos2(rect.left() + top_inset, rect.top() + 1.0),
                egui::pos2(rect.right() - top_inset, rect.top() + 1.0),
            ],
            Stroke::new(
                1.0,
                scale_alpha(Color32::from_rgba_unmultiplied(255, 255, 255, 76), alpha),
            ),
        );
    }
}

/// 推进一个值向目标值做指数阻尼逼近，并在接近目标时直接吸附。
fn step_damped(current: &mut f32, target: f32, speed: f32, dt: f32) -> bool {
    let diff = target - *current;
    if diff.abs() <= ANIM_EPSILON {
        *current = target;
        return false;
    }
    let k = 1.0 - (-speed * dt).exp();
    *current += diff * k;
    if (target - *current).abs() <= ANIM_EPSILON {
        *current = target;
        false
    } else {
        true
    }
}

impl WallpaperApp {
    /// 后台扫描桌面图标并异步提取高清透明图标 PNG 缓存。
    pub(super) fn refresh_dock_items(&mut self) {
        let items = scan_desktop_items(&self.config.settings.dock_pinned_ids);
        self.dock_textures.clear();
        self.dock_icon_failed.clear();
        for item in &items {
            if item.icon_path.is_none() {
                let id = item.id.clone();
                let path = item.path.clone();
                let tx = self.dock_tx.clone();
                thread::spawn(move || {
                    let res = extract_shell_icon_to_png(&path, &id).ok();
                    let _ = tx.send((id, res));
                });
            }
        }
        self.dock_items = items;
    }

    /// 懒加载左侧 Dock 图标纹理。
    pub(super) fn ensure_dock_texture(
        &mut self,
        ctx: &egui::Context,
        item: &DockItem,
    ) -> Option<TextureHandle> {
        if let Some(tex) = self.dock_textures.get(&item.id) {
            return Some(tex.clone());
        }
        if self.dock_icon_failed.contains(&item.id) {
            return None;
        }
        let icon_path = item.icon_path.as_ref()?;
        if !icon_path.exists() {
            return None;
        }
        let Ok(img) = image::open(icon_path) else {
            self.dock_icon_failed.insert(item.id.clone());
            return None;
        };
        let rgba = img.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
        let handle = ctx.load_texture(
            format!("dock_icon_{}", item.id),
            color_image,
            TextureOptions::LINEAR,
        );
        self.dock_textures.insert(item.id.clone(), handle.clone());
        Some(handle)
    }

    /// 切换桌面条目置顶状态并持久化排序。
    pub(super) fn toggle_dock_pin(&mut self, id: &str) {
        if let Some(pos) = self
            .config
            .settings
            .dock_pinned_ids
            .iter()
            .position(|x| x == id)
        {
            self.config.settings.dock_pinned_ids.remove(pos);
        } else {
            self.config.settings.dock_pinned_ids.push(id.to_owned());
        }
        let _ = self.config.save();
        self.refresh_dock_items();
    }

    /// 渲染常驻于屏幕最左侧的 macOS 风格毛玻璃图标整理 Dock。
    pub(super) fn render_left_dock(&mut self, root_ctx: &egui::Context) {
        let now = Instant::now();
        let dt = self
            .dock_anim_last_frame
            .map(|prev| (now - prev).as_secs_f32().clamp(0.001, MAX_FRAME_DT_SEC))
            .unwrap_or(0.016);
        self.dock_anim_last_frame = Some(now);

        let ppp = root_ctx.pixels_per_point().max(1.0);
        let work = get_primary_work_area();
        let work_h = (work.bottom - work.top) as f32 / ppp;
        let work_x = work.left as f32 / ppp;
        let work_y = work.top as f32 / ppp;

        let max_dock_h = (work_h - 48.0).max(260.0);
        let target_panel_w = if self.dock_expanded {
            DOCK_EXPANDED_W
        } else {
            DOCK_COMPACT_W
        };
        let full_dock_h =
            compute_dock_panel_height(self.dock_items.len(), self.dock_expanded, max_dock_h);
        let slim_y = work_y + (work_h - DOCK_SLIM_H) * 0.5;
        let full_x = work_x + DOCK_EDGE_GAP;
        let full_y = work_y + (work_h - full_dock_h) * 0.5;

        // 开启自动隐藏（macOS 模式）时：无论是否在桌面或应用最大化，
        // 只要鼠标离开左侧 Dock 区域超过防抖阈值就丝滑缩回贴边细条。
        // 例外：展开/收起切换宽限期内，或搜索框处于输入焦点时，不主动收起。
        let auto_hide_enabled = self.config.settings.smart_hide_overlays;
        if auto_hide_enabled {
            let in_grace = self
                .dock_transition_until
                .map(|until| now < until)
                .unwrap_or(false);
            if !in_grace {
                self.dock_transition_until = None;
            }
            let keep_for_search = self.dock_expanded && self.dock_search_focused;
            let in_zone = if in_grace || keep_for_search {
                true
            } else if let Some((cx_px, cy_px)) = get_cursor_screen_pos() {
                let cx = cx_px as f32 / ppp;
                let cy = cy_px as f32 / ppp;
                if self.dock_edge_hovered {
                    cx >= work_x - 2.0
                        && cx <= full_x + target_panel_w + 16.0
                        && cy >= full_y - 12.0
                        && cy <= full_y + full_dock_h + 12.0
                } else {
                    cx >= work_x - 2.0
                        && cx <= work_x + DOCK_SLIM_EDGE_W + 8.0
                        && cy >= slim_y - 40.0
                        && cy <= slim_y + DOCK_SLIM_H + 40.0
                }
            } else {
                false
            };

            if in_zone {
                self.dock_edge_hovered = true;
                self.dock_leave_at = None;
            } else if self.dock_edge_hovered {
                match self.dock_leave_at {
                    None => self.dock_leave_at = Some(now),
                    Some(at) if at.elapsed() >= Duration::from_millis(DOCK_RETRACT_DEBOUNCE_MS) => {
                        self.dock_edge_hovered = false;
                        self.dock_leave_at = None;
                        self.dock_expanded = false;
                        self.dock_search_focused = false;
                        self.dock_search_focus_pending = false;
                    }
                    Some(_) => {}
                }
            }
        } else {
            self.dock_edge_hovered = true;
            self.dock_leave_at = None;
            self.dock_transition_until = None;
        }

        // 推进滑入/滑出与宽度变形两套独立阻尼动画。
        let reveal_target = if !auto_hide_enabled || self.dock_edge_hovered {
            1.0
        } else {
            0.0
        };
        let reveal_speed = if reveal_target > self.dock_reveal_anim {
            REVEAL_SPEED_OPEN
        } else {
            REVEAL_SPEED_CLOSE
        };
        let reveal_moving = step_damped(&mut self.dock_reveal_anim, reveal_target, reveal_speed, dt);

        let expand_target = if self.dock_expanded { 1.0 } else { 0.0 };
        let expand_moving = step_damped(&mut self.dock_expand_anim, expand_target, EXPAND_SPEED, dt);
        let is_animating = reveal_moving || expand_moving;

        let reveal_eased = ease_out_cubic(self.dock_reveal_anim);
        let expand_eased = ease_out_cubic(self.dock_expand_anim);

        // 仅在动画完全回到 0.0 时才把 Win32 视口收缩成贴边细条，彻底避免逐帧 resize 撕裂。
        let slim_mode = auto_hide_enabled && reveal_target < 0.5 && self.dock_reveal_anim <= ANIM_EPSILON;
        let canvas_w = if slim_mode {
            DOCK_SLIM_EDGE_W + 4.0
        } else {
            let max_w = if self.dock_expanded || self.dock_expand_anim > ANIM_EPSILON {
                DOCK_EXPANDED_W
            } else {
                DOCK_COMPACT_W
            };
            DOCK_EDGE_GAP + max_w + DOCK_SHADOW_PAD
        };
        let canvas_h = if slim_mode {
            DOCK_SLIM_H + 16.0
        } else {
            full_dock_h + DOCK_SHADOW_PAD * 2.0
        };
        let pos_x = work_x;
        let pos_y = if slim_mode {
            slim_y - 8.0
        } else {
            full_y - DOCK_SHADOW_PAD
        };

        // 计算滑入位移与平滑变形后的玻璃面板宽度。
        let current_panel_w =
            DOCK_COMPACT_W + (DOCK_EXPANDED_W - DOCK_COMPACT_W) * expand_eased;
        let panel_slide_x =
            -(current_panel_w + DOCK_EDGE_GAP * 0.5) * (1.0 - reveal_eased) + DOCK_EDGE_GAP * reveal_eased;

        let pinned_set: HashSet<String> = self
            .config
            .settings
            .dock_pinned_ids
            .iter()
            .cloned()
            .collect();
        let query = self.dock_search.trim().to_ascii_lowercase();
        let filtered_items: Vec<DockItem> = self
            .dock_items
            .iter()
            .filter(|it| {
                if !self.dock_expanded {
                    return true;
                }
                match self.dock_filter {
                    DockFilter::All => true,
                    DockFilter::Pinned => pinned_set.contains(&it.id),
                    DockFilter::Apps => it.kind == DockItemKind::App,
                    DockFilter::Folders => it.kind == DockItemKind::Folder,
                    DockFilter::Files => it.kind == DockItemKind::File,
                }
            })
            .filter(|it| {
                if !self.dock_expanded || query.is_empty() {
                    true
                } else {
                    it.name.to_ascii_lowercase().contains(&query)
                }
            })
            .cloned()
            .collect();

        // 预先准备纹理句柄。
        let mut tex_map: HashMap<String, TextureHandle> = HashMap::new();
        for item in &filtered_items {
            if let Some(tex) = self.ensure_dock_texture(root_ctx, item) {
                tex_map.insert(item.id.clone(), tex);
            }
        }

        let dock_id = ViewportId::from_hash_of("aurapaper_left_dock");
        let builder = ViewportBuilder::default()
            .with_title("AuraPaper Dock")
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_position([pos_x, pos_y])
            .with_inner_size([canvas_w, canvas_h]);

        let mut req_launch: Option<PathBuf> = None;
        let mut req_reveal: Option<PathBuf> = None;
        let mut req_toggle_pin: Option<String> = None;
        let mut req_refresh = false;
        let mut req_toggle_expand = false;
        let mut req_toggle_native_icons = false;
        let mut req_shell_target: Option<&'static str> = None;
        let mut search_has_focus = false;
        let mut consumed_search_focus_req = false;
        let search_focus_pending = self.dock_search_focus_pending;
        let desktop_icons_vis = self.desktop_icons_visible;
        let show_expanded_content = expand_eased >= EXPAND_CONTENT_SHOW_AT;
        let show_compact_content = expand_eased < COMPACT_CONTENT_HIDE_AT;
        let item_count_total = self.dock_items.len();

        // 仅当视口实际目标矩形变化时下发 OS 窗口指令，杜绝每帧抖动。
        let next_bounds = (pos_x, pos_y, canvas_w, canvas_h);
        let bounds_changed = self
            .last_dock_bounds
            .map(|(x, y, w, h)| {
                (x - pos_x).abs() > 0.5
                    || (y - pos_y).abs() > 0.5
                    || (w - canvas_w).abs() > 0.5
                    || (h - canvas_h).abs() > 0.5
            })
            .unwrap_or(true);
        if bounds_changed {
            self.last_dock_bounds = Some(next_bounds);
            root_ctx.send_viewport_cmd_to(
                dock_id,
                ViewportCommand::InnerSize(Vec2::new(canvas_w, canvas_h)),
            );
            root_ctx.send_viewport_cmd_to(
                dock_id,
                ViewportCommand::OuterPosition(egui::pos2(pos_x, pos_y)),
            );
        }

        root_ctx.show_viewport_immediate(dock_id, builder, |ui, _class| {
            let dock_ctx = ui.ctx().clone();
            let full_rect = dock_ctx.content_rect();
            let painter = ui.painter();
            painter.rect_filled(full_rect, CornerRadius::ZERO, Color32::TRANSPARENT);

            // 自动隐藏贴边态：柔和毛玻璃呼吸胶囊滑柄，轻触即滑出。
            if slim_mode {
                let time = dock_ctx.input(|i| i.time) as f32;
                let pulse = 0.5 + 0.5 * (time * 1.9).sin();
                let bar = egui::Rect::from_center_size(
                    egui::pos2(full_rect.left() + 4.0, full_rect.center().y),
                    Vec2::new(4.5, 88.0),
                );
                painter.rect_filled(
                    bar.expand(2.0),
                    CornerRadius::same(6),
                    Color32::from_rgba_unmultiplied(255, 255, 255, (18.0 + 18.0 * pulse) as u8),
                );
                painter.rect_filled(
                    bar,
                    CornerRadius::same(4),
                    Color32::from_rgba_unmultiplied(228, 236, 250, (175.0 + 55.0 * pulse) as u8),
                );
                dock_ctx.request_repaint_after(Duration::from_millis(IDLE_SLIM_FRAME_MS));
                return;
            }

            let panel_rect = egui::Rect::from_min_size(
                egui::pos2(full_rect.left() + panel_slide_x, full_rect.top() + DOCK_SHADOW_PAD),
                Vec2::new(current_panel_w, full_dock_h),
            );
            paint_glass_panel(painter, panel_rect, reveal_eased);

            // 透明度过低时只画玻璃壳体，节省排版计算并避免文字闪现。
            if reveal_eased < 0.08 {
                dock_ctx.request_repaint_after(Duration::from_millis(ANIM_FRAME_MS));
                return;
            }

            let content_alpha = ((reveal_eased - 0.12) / 0.88).clamp(0.0, 1.0);
            let mut cursor_hovering_dock = false;

            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(panel_rect.shrink2(Vec2::new(8.0, 12.0)))
                    .layout(Layout::top_down(Align::Center)),
                |ui| {
                    ui.multiply_opacity(content_alpha);

                    if show_compact_content && !show_expanded_content {
                        let compact_opacity =
                            ((COMPACT_CONTENT_HIDE_AT - expand_eased) / COMPACT_CONTENT_HIDE_AT)
                                .clamp(0.0, 1.0);
                        ui.multiply_opacity(compact_opacity);

                        // 顶部紧凑矢量工具栏：搜索展开 / 隐藏原生图标 / 刷新桌面。
                        if dock_tool_btn(ui, VectorIcon::Search, "展开搜索与整理面板", false)
                            .clicked()
                        {
                            req_toggle_expand = true;
                        }
                        ui.add_space(4.0);
                        let eye_icon = if desktop_icons_vis {
                            VectorIcon::Eye
                        } else {
                            VectorIcon::EyeOff
                        };
                        let eye_tip = if desktop_icons_vis {
                            "隐藏 Windows 原生桌面图标"
                        } else {
                            "恢复 Windows 原生桌面图标"
                        };
                        if dock_tool_btn(ui, eye_icon, eye_tip, !desktop_icons_vis).clicked() {
                            req_toggle_native_icons = true;
                        }
                        ui.add_space(4.0);
                        if dock_tool_btn(ui, VectorIcon::Refresh, "重新扫描桌面图标", false)
                            .clicked()
                        {
                            req_refresh = true;
                        }

                        ui.add_space(8.0);
                        let (sep, _) =
                            ui.allocate_exact_size(Vec2::new(30.0, 1.0), Sense::hover());
                        ui.painter().rect_filled(
                            sep,
                            CornerRadius::ZERO,
                            Color32::from_white_alpha(34),
                        );
                        ui.add_space(8.0);

                        // 读取当前指针 Y 坐标以驱动 macOS 液态波浪放大。
                        let pointer_y = dock_ctx.input(|i| i.pointer.hover_pos().map(|p| p.y));
                        cursor_hovering_dock = pointer_y.is_some();

                        let scroll_h = (ui.available_height() - 82.0).max(60.0);
                        egui::ScrollArea::vertical()
                            .id_salt("dock_compact_scroll")
                            .max_height(scroll_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.vertical_centered(|ui| {
                                    ui.spacing_mut().item_spacing.y = 6.0;
                                    for item in &filtered_items {
                                        let is_pinned = pinned_set.contains(&item.id);
                                        let (slot, resp) = ui.allocate_exact_size(
                                            Vec2::splat(DOCK_ICON_SLOT - 4.0),
                                            Sense::click(),
                                        );

                                        let wave_scale = compute_wave_scale(
                                            pointer_y,
                                            slot.center().y,
                                            WAVE_ZOOM_RADIUS,
                                            WAVE_ZOOM_MAX_ADD,
                                        );
                                        let icon_size = DOCK_ICON_BASE * wave_scale;
                                        let nudge_x = (wave_scale - 1.0) * WAVE_NUDGE_PX;
                                        let icon_center =
                                            egui::pos2(slot.center().x + nudge_x, slot.center().y);
                                        let icon_rect = egui::Rect::from_center_size(
                                            icon_center,
                                            Vec2::splat(icon_size),
                                        );

                                        if resp.hovered() {
                                            ui.painter().rect_filled(
                                                slot.expand(1.0),
                                                CornerRadius::same(12),
                                                Color32::from_white_alpha(24),
                                            );
                                            ui.painter().rect_stroke(
                                                slot.expand(1.0),
                                                CornerRadius::same(12),
                                                Stroke::new(1.0, Color32::from_white_alpha(36)),
                                                egui::StrokeKind::Inside,
                                            );
                                        }
                                        if let Some(tex) = tex_map.get(&item.id) {
                                            ui.painter().image(
                                                tex.id(),
                                                icon_rect,
                                                egui::Rect::from_min_max(
                                                    egui::pos2(0.0, 0.0),
                                                    egui::pos2(1.0, 1.0),
                                                ),
                                                Color32::WHITE,
                                            );
                                        } else {
                                            let badge = match item.kind {
                                                DockItemKind::App => "A",
                                                DockItemKind::Folder => "F",
                                                DockItemKind::File => "D",
                                            };
                                            ui.painter().rect_filled(
                                                icon_rect,
                                                CornerRadius::same(10),
                                                Color32::from_rgb(48, 56, 76),
                                            );
                                            ui.painter().text(
                                                icon_rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                badge,
                                                egui::FontId::proportional(14.0),
                                                TEXT_PRIMARY,
                                            );
                                        }

                                        // 置顶小指示条（macOS 活跃指示灯风格）。
                                        if is_pinned {
                                            let pill = egui::Rect::from_center_size(
                                                egui::pos2(slot.left() - 0.5, slot.center().y),
                                                Vec2::new(3.0, 10.0),
                                            );
                                            ui.painter().rect_filled(
                                                pill,
                                                CornerRadius::same(2),
                                                ACCENT_PRIMARY,
                                            );
                                        }

                                        let resp = resp.on_hover_text(&item.name);
                                        if resp.clicked() {
                                            req_launch = Some(item.path.clone());
                                        }
                                        resp.context_menu(|ui| {
                                            if ui.button("打开").clicked() {
                                                req_launch = Some(item.path.clone());
                                                ui.close();
                                            }
                                            let pin_text = if is_pinned {
                                                "取消置顶"
                                            } else {
                                                "置顶到顶部"
                                            };
                                            if ui.button(pin_text).clicked() {
                                                req_toggle_pin = Some(item.id.clone());
                                                ui.close();
                                            }
                                            if ui.button("打开所在位置").clicked() {
                                                req_reveal = Some(item.path.clone());
                                                ui.close();
                                            }
                                        });
                                    }
                                });
                            });

                        // 底部系统快捷区：分割线 + 此电脑 + 回收站。
                        ui.add_space(6.0);
                        let (sep2, _) =
                            ui.allocate_exact_size(Vec2::new(30.0, 1.0), Sense::hover());
                        ui.painter().rect_filled(
                            sep2,
                            CornerRadius::ZERO,
                            Color32::from_white_alpha(34),
                        );
                        ui.add_space(6.0);
                        if dock_tool_btn(ui, VectorIcon::Computer, "此电脑", false).clicked() {
                            req_shell_target = Some("shell:MyComputerFolder");
                        }
                        ui.add_space(4.0);
                        if dock_tool_btn(ui, VectorIcon::Trash, "回收站", false).clicked() {
                            req_shell_target = Some("shell:RecycleBinFolder");
                        }
                    } else if show_expanded_content {
                        let expand_opacity = ((expand_eased - EXPAND_CONTENT_SHOW_AT)
                            / (1.0 - EXPAND_CONTENT_SHOW_AT))
                            .clamp(0.0, 1.0);
                        ui.multiply_opacity(expand_opacity);

                        // 展开态标题栏：标题 + 项目计数徽标 + 操作按钮。
                        ui.horizontal(|ui| {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("桌面整理")
                                    .size(15.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            Frame::NONE
                                .fill(Color32::from_white_alpha(18))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(6, 1))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!("{item_count_total}"))
                                            .size(11.0)
                                            .color(TEXT_SECONDARY),
                                    );
                                });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if dock_tool_btn(
                                    ui,
                                    VectorIcon::Collapse,
                                    "收起为窄 Dock",
                                    false,
                                )
                                .clicked()
                                {
                                    req_toggle_expand = true;
                                }
                                if dock_tool_btn(ui, VectorIcon::Refresh, "重新扫描桌面", false)
                                    .clicked()
                                {
                                    req_refresh = true;
                                }
                                let eye_icon = if desktop_icons_vis {
                                    VectorIcon::Eye
                                } else {
                                    VectorIcon::EyeOff
                                };
                                if dock_tool_btn(
                                    ui,
                                    eye_icon,
                                    "隐藏/恢复原生桌面图标",
                                    !desktop_icons_vis,
                                )
                                .clicked()
                                {
                                    req_toggle_native_icons = true;
                                }
                            });
                        });

                        ui.add_space(8.0);
                        // 精致胶囊搜索框（带矢量放大镜与一键清空按钮）。
                        let mut clear_search = false;
                        Frame::NONE
                            .fill(Color32::from_rgba_unmultiplied(10, 13, 20, 175))
                            .stroke(Stroke::new(1.0, Color32::from_white_alpha(26)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (icon_rect, _) = ui.allocate_exact_size(
                                        Vec2::splat(16.0),
                                        Sense::hover(),
                                    );
                                    draw_vector_icon(
                                        ui.painter(),
                                        icon_rect,
                                        VectorIcon::Search,
                                        TEXT_SECONDARY,
                                    );
                                    let input_w = (ui.available_width()
                                        - if self.dock_search.is_empty() { 4.0 } else { 24.0 })
                                    .max(60.0);
                                    let search_resp = ui.add(
                                        egui::TextEdit::singleline(&mut self.dock_search)
                                            .hint_text("搜索软件、文件夹或文件...")
                                            .frame(Frame::NONE)
                                            .desired_width(input_w),
                                    );
                                    if search_focus_pending {
                                        search_resp.request_focus();
                                        consumed_search_focus_req = true;
                                    }
                                    search_has_focus = search_resp.has_focus();

                                    if !self.dock_search.is_empty()
                                        && ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("×")
                                                        .size(14.0)
                                                        .color(TEXT_SECONDARY),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .min_size(Vec2::splat(18.0)),
                                            )
                                            .on_hover_text("清空搜索")
                                            .clicked()
                                    {
                                        clear_search = true;
                                    }
                                });
                            });
                        if clear_search {
                            self.dock_search.clear();
                        }

                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                            for filter in DockFilter::ALL {
                                let active = self.dock_filter == filter;
                                if ui.add(pill_button(filter.label(), active)).clicked() {
                                    self.dock_filter = filter;
                                }
                            }
                        });
                        ui.add_space(8.0);

                        let list_h = (ui.available_height() - 42.0).max(80.0);
                        egui::ScrollArea::vertical()
                            .id_salt("dock_expanded_scroll")
                            .max_height(list_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                if filtered_items.is_empty() {
                                    ui.add_space(40.0);
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new("没有匹配的桌面项")
                                                .size(12.5)
                                                .color(TEXT_SECONDARY),
                                        );
                                    });
                                }
                                for item in &filtered_items {
                                    let is_pinned = pinned_set.contains(&item.id);
                                    let row_id = ui.make_persistent_id(("dock_row_hover", &item.id));
                                    let was_hovered = ui
                                        .ctx()
                                        .data(|d| d.get_temp::<bool>(row_id).unwrap_or(false));
                                    let row_bg = if was_hovered {
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 22)
                                    } else {
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                    };
                                    let row_stroke = if was_hovered {
                                        Stroke::new(1.0, Color32::from_white_alpha(30))
                                    } else {
                                        Stroke::new(1.0, Color32::from_white_alpha(10))
                                    };

                                    let row_resp = Frame::NONE
                                        .fill(row_bg)
                                        .stroke(row_stroke)
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(8, 6))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                let (icon_rect, _) = ui.allocate_exact_size(
                                                    Vec2::splat(30.0),
                                                    Sense::hover(),
                                                );
                                                if let Some(tex) = tex_map.get(&item.id) {
                                                    ui.painter().image(
                                                        tex.id(),
                                                        icon_rect,
                                                        egui::Rect::from_min_max(
                                                            egui::pos2(0.0, 0.0),
                                                            egui::pos2(1.0, 1.0),
                                                        ),
                                                        Color32::WHITE,
                                                    );
                                                }
                                                let text_w = (ui.available_width() - 32.0).max(60.0);
                                                ui.scope_builder(
                                                    egui::UiBuilder::new().layout(
                                                        Layout::top_down(Align::Min),
                                                    ),
                                                    |ui| {
                                                        ui.set_max_width(text_w);
                                                        if ui
                                                            .add(
                                                                egui::Label::new(
                                                                    RichText::new(&item.name)
                                                                        .size(12.5)
                                                                        .color(TEXT_PRIMARY),
                                                                )
                                                                .truncate()
                                                                .sense(Sense::click()),
                                                            )
                                                            .clicked()
                                                        {
                                                            req_launch = Some(item.path.clone());
                                                        }
                                                        ui.label(
                                                            RichText::new(item.kind.label())
                                                                .size(10.0)
                                                                .color(TEXT_SECONDARY),
                                                        );
                                                    },
                                                );
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        let star = if is_pinned {
                                                            "★"
                                                        } else {
                                                            "☆"
                                                        };
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    RichText::new(star)
                                                                        .size(13.0)
                                                                        .color(if is_pinned {
                                                                            ACCENT_FAV
                                                                        } else {
                                                                            TEXT_SECONDARY
                                                                        }),
                                                                )
                                                                .fill(Color32::TRANSPARENT),
                                                            )
                                                            .clicked()
                                                        {
                                                            req_toggle_pin =
                                                                Some(item.id.clone());
                                                        }
                                                    },
                                                );
                                            });
                                        })
                                        .response;
                                    ui.ctx()
                                        .data_mut(|d| d.insert_temp(row_id, row_resp.hovered()));
                                    if row_resp.clicked() {
                                        req_launch = Some(item.path.clone());
                                    }
                                    row_resp.context_menu(|ui| {
                                        if ui.button("打开").clicked() {
                                            req_launch = Some(item.path.clone());
                                            ui.close();
                                        }
                                        if ui.button("打开所在位置").clicked() {
                                            req_reveal = Some(item.path.clone());
                                            ui.close();
                                        }
                                    });
                                    ui.add_space(5.0);
                                }
                            });

                        // 底部快捷栏：此电脑 / 回收站。
                        ui.add_space(4.0);
                        let (sep, _) =
                            ui.allocate_exact_size(Vec2::new(ui.available_width() - 8.0, 1.0), Sense::hover());
                        ui.painter().rect_filled(
                            sep,
                            CornerRadius::ZERO,
                            Color32::from_white_alpha(26),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("此电脑").size(12.0).color(TEXT_SECONDARY),
                                    )
                                    .fill(Color32::from_white_alpha(12))
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                req_shell_target = Some("shell:MyComputerFolder");
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("回收站").size(12.0).color(TEXT_SECONDARY),
                                    )
                                    .fill(Color32::from_white_alpha(12))
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                req_shell_target = Some("shell:RecycleBinFolder");
                            }
                        });
                    }
                },
            );

            // 动画中或鼠标悬浮波浪放大期间保持 60fps；静止时降频省电。
            let next_ms = if is_animating || cursor_hovering_dock {
                ANIM_FRAME_MS
            } else {
                IDLE_VISIBLE_FRAME_MS
            };
            dock_ctx.request_repaint_after(Duration::from_millis(next_ms));
        });

        if consumed_search_focus_req {
            self.dock_search_focus_pending = false;
        }
        self.dock_search_focused = self.dock_expanded && search_has_focus;

        if let Some(target) = req_shell_target {
            open_shell_target(target);
        }
        if req_toggle_expand {
            self.dock_expanded = !self.dock_expanded;
            self.dock_leave_at = None;
            self.dock_edge_hovered = true;
            self.dock_transition_until =
                Some(Instant::now() + Duration::from_millis(DOCK_TRANSITION_GRACE_MS));
            if self.dock_expanded {
                self.dock_search_focus_pending = true;
            } else {
                self.dock_search_focus_pending = false;
                self.dock_search_focused = false;
            }
        }
        if req_refresh {
            self.refresh_dock_items();
            self.set_status("已重新扫描桌面图标");
        }
        if req_toggle_native_icons {
            match toggle_desktop_icons_visibility() {
                Ok(vis) => {
                    self.desktop_icons_visible = vis;
                    self.set_status(if vis {
                        "已恢复显示 Windows 原生桌面图标"
                    } else {
                        "已隐藏原生桌面图标（仅在左侧 Dock 整理展示）"
                    });
                }
                Err(err) => self.set_status(err),
            }
        }
        if let Some(id) = req_toggle_pin {
            self.toggle_dock_pin(&id);
        }
        if let Some(path) = req_launch
            && let Err(err) = launch_dock_item(&path)
        {
            self.set_status(err);
        }
        if let Some(path) = req_reveal {
            reveal_in_explorer(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_dock_panel_height, compute_wave_scale, ease_out_cubic};

    /// 展开态高度在任何桌面图标数量下都必须不小于紧凑态高度，避免点击顶部按钮后窗口变矮把光标甩出保持区。
    #[test]
    fn expanded_dock_height_never_shrinks_below_compact() {
        let max_dock_h = 1000.0;
        for item_count in [0_usize, 1, 5, 10, 15, 20, 40] {
            let compact_h = compute_dock_panel_height(item_count, false, max_dock_h);
            let expanded_h = compute_dock_panel_height(item_count, true, max_dock_h);
            assert!(
                expanded_h >= compact_h,
                "item_count={item_count}: expanded_h ({expanded_h}) < compact_h ({compact_h})"
            );
            assert!(expanded_h <= max_dock_h);
        }
    }

    /// 波浪放大倍率应以光标位置为峰值并平滑衰减至 1.0。
    #[test]
    fn wave_scale_peaks_at_cursor_and_decays_smoothly() {
        assert!((compute_wave_scale(None, 100.0, 90.0, 0.3) - 1.0).abs() < 1e-5);
        let peak = compute_wave_scale(Some(100.0), 100.0, 90.0, 0.3);
        let mid = compute_wave_scale(Some(100.0), 145.0, 90.0, 0.3);
        let far = compute_wave_scale(Some(100.0), 220.0, 90.0, 0.3);
        assert!((peak - 1.3).abs() < 1e-5);
        assert!(mid > 1.0 && mid < peak);
        assert!((far - 1.0).abs() < 1e-5);
    }

    /// 缓出曲线在端点与单调性上应符合预期。
    #[test]
    fn ease_out_cubic_bounds_are_exact() {
        assert!((ease_out_cubic(0.0) - 0.0).abs() < 1e-5);
        assert!((ease_out_cubic(1.0) - 1.0).abs() < 1e-5);
        assert!(ease_out_cubic(0.5) > 0.5);
    }
}
