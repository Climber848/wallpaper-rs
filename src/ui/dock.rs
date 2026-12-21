//! macOS 风格左侧桌面图标整理 Dock 视口。

use super::theme::{
    ACCENT_FAV, ACCENT_PRIMARY, TEXT_PRIMARY, TEXT_SECONDARY, VectorIcon, dock_tool_btn,
    pill_button,
};
use super::{
    DOCK_COMPACT_W, DOCK_EDGE_GAP, DOCK_EXPANDED_W, DOCK_ICON_BASE, DOCK_ICON_SLOT,
    DOCK_RETRACT_DEBOUNCE_MS, DOCK_SLIM_EDGE_W, WallpaperApp,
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
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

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
    pub(super) fn ensure_dock_texture(&mut self, ctx: &egui::Context, item: &DockItem) -> Option<TextureHandle> {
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
        let ppp = root_ctx.pixels_per_point().max(1.0);
        let work = get_primary_work_area();
        let work_h = (work.bottom - work.top) as f32 / ppp;
        let work_x = work.left as f32 / ppp;
        let work_y = work.top as f32 / ppp;

        let max_dock_h = (work_h - 48.0).max(260.0);
        let full_dock_w = if self.dock_expanded {
            DOCK_EXPANDED_W
        } else {
            DOCK_COMPACT_W
        };
        let full_dock_h = if self.dock_expanded {
            max_dock_h.min(620.0)
        } else {
            let icon_area = (self.dock_items.len().max(1) as f32) * DOCK_ICON_SLOT;
            (226.0 + icon_area).clamp(280.0, max_dock_h)
        };
        let slim_h = 128.0_f32;
        let slim_y = work_y + (work_h - slim_h) * 0.5;
        let full_x = work_x + DOCK_EDGE_GAP;
        let full_y = work_y + (work_h - full_dock_h) * 0.5;

        // 开启自动隐藏（macOS 模式）时：无论是否在桌面或应用最大化，
        // 只要鼠标离开左侧 Dock 区域超过 280ms 就自动缩回贴边细条。
        let auto_hide_enabled = self.config.settings.smart_hide_overlays;
        if auto_hide_enabled {
            let in_zone = if let Some((cx_px, cy_px)) = get_cursor_screen_pos() {
                let cx = cx_px as f32 / ppp;
                let cy = cy_px as f32 / ppp;
                if self.dock_edge_hovered {
                    // 展开保持区：包含 0..left 间隙 + 整个 Dock + 右/上下小缓冲。
                    cx >= work_x - 2.0
                        && cx <= full_x + full_dock_w + 14.0
                        && cy >= full_y - 12.0
                        && cy <= full_y + full_dock_h + 12.0
                } else {
                    // 收起触发区：屏幕最左边缘细条周围（上下略放宽更好触发）。
                    cx >= work_x - 2.0
                        && cx <= work_x + DOCK_SLIM_EDGE_W + 6.0
                        && cy >= slim_y - 36.0
                        && cy <= slim_y + slim_h + 36.0
                }
            } else {
                false
            };

            if in_zone {
                self.dock_edge_hovered = true;
                self.dock_leave_at = None;
            } else if self.dock_edge_hovered {
                match self.dock_leave_at {
                    None => self.dock_leave_at = Some(Instant::now()),
                    Some(at) if at.elapsed() >= Duration::from_millis(DOCK_RETRACT_DEBOUNCE_MS) => {
                        self.dock_edge_hovered = false;
                        self.dock_leave_at = None;
                        self.dock_expanded = false;
                    }
                    Some(_) => {}
                }
            }
        } else {
            self.dock_edge_hovered = false;
            self.dock_leave_at = None;
        }

        let slim_retracted = auto_hide_enabled && !self.dock_edge_hovered;
        let dock_w = if slim_retracted {
            DOCK_SLIM_EDGE_W
        } else {
            full_dock_w
        };
        let content_est_h = if slim_retracted { slim_h } else { full_dock_h };
        let pos_x = if slim_retracted { work_x } else { full_x };
        let pos_y = if slim_retracted { slim_y } else { full_y };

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
            .with_inner_size([dock_w, content_est_h]);

        let mut req_launch: Option<PathBuf> = None;
        let mut req_reveal: Option<PathBuf> = None;
        let mut req_toggle_pin: Option<String> = None;
        let mut req_refresh = false;
        let mut req_toggle_expand = false;
        let mut req_toggle_native_icons = false;
        let mut req_shell_target: Option<&'static str> = None;
        let desktop_icons_vis = self.desktop_icons_visible;
        let dock_expanded = self.dock_expanded;

        // 仅当位置或尺寸实际变化时才下发窗口命令，避免每帧抖动。
        let next_bounds = (pos_x, pos_y, dock_w, content_est_h);
        let bounds_changed = self
            .last_dock_bounds
            .map(|(x, y, w, h)| {
                (x - pos_x).abs() > 0.5
                    || (y - pos_y).abs() > 0.5
                    || (w - dock_w).abs() > 0.5
                    || (h - content_est_h).abs() > 0.5
            })
            .unwrap_or(true);
        if bounds_changed {
            self.last_dock_bounds = Some(next_bounds);
            root_ctx.send_viewport_cmd_to(
                dock_id,
                ViewportCommand::InnerSize(Vec2::new(dock_w, content_est_h)),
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

            // 全屏/最大化避让态：只显示一条极简发光贴边滑柄，鼠标碰左边缘立刻展开。
            if slim_retracted {
                let bar = egui::Rect::from_center_size(
                    egui::pos2(full_rect.left() + 3.5, full_rect.center().y),
                    Vec2::new(4.5, 92.0),
                );
                let time = dock_ctx.input(|i| i.time) as f32;
                let pulse = 0.5 + 0.5 * (time * 2.2).sin();
                painter.rect_filled(
                    bar.expand(1.2),
                    CornerRadius::same(4),
                    Color32::from_rgba_unmultiplied(64, 169, 255, (48.0 + 48.0 * pulse) as u8),
                );
                painter.rect_filled(
                    bar,
                    CornerRadius::same(3),
                    Color32::from_rgba_unmultiplied(210, 232, 255, 220),
                );
                dock_ctx.request_repaint_after(Duration::from_millis(80));
                return;
            }

            let panel_rect = full_rect.shrink(2.0);
            let rounding = CornerRadius::same(18);
            // 外层柔和极光边晕。
            painter.rect_stroke(
                panel_rect.expand(0.6),
                CornerRadius::same(19),
                Stroke::new(1.2, Color32::from_rgba_unmultiplied(64, 169, 255, 62)),
                egui::StrokeKind::Outside,
            );
            // 深色磨砂毛玻璃底板。
            painter.rect_filled(
                panel_rect,
                rounding,
                Color32::from_rgba_unmultiplied(15, 18, 28, 228),
            );
            painter.rect_stroke(
                panel_rect,
                rounding,
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 38)),
                egui::StrokeKind::Inside,
            );

            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(panel_rect.shrink2(Vec2::new(8.0, 10.0)))
                    .layout(Layout::top_down(Align::Center)),
                |ui| {
                    if !dock_expanded {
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

                        ui.add_space(6.0);
                        let (sep, _) =
                            ui.allocate_exact_size(Vec2::new(32.0, 1.0), Sense::hover());
                        ui.painter().rect_filled(
                            sep,
                            CornerRadius::ZERO,
                            Color32::from_white_alpha(38),
                        );
                        ui.add_space(6.0);

                        let scroll_h = (ui.available_height() - 78.0).max(60.0);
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
                                        let zoom = ui.ctx().animate_bool_responsive(
                                            resp.id,
                                            resp.hovered(),
                                        );
                                        let icon_size = DOCK_ICON_BASE + 7.0 * zoom;
                                        let icon_rect = egui::Rect::from_center_size(
                                            slot.center(),
                                            Vec2::splat(icon_size),
                                        );

                                        if resp.hovered() {
                                            ui.painter().rect_filled(
                                                slot,
                                                CornerRadius::same(11),
                                                Color32::from_white_alpha(26),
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
                                                CornerRadius::same(9),
                                                Color32::from_rgb(44, 52, 72),
                                            );
                                            ui.painter().text(
                                                icon_rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                badge,
                                                egui::FontId::proportional(14.0),
                                                TEXT_PRIMARY,
                                            );
                                        }
                                        // 置顶小指示点（macOS 左侧活跃点风格）。
                                        if is_pinned {
                                            ui.painter().circle_filled(
                                                egui::pos2(slot.left() + 1.5, slot.center().y),
                                                2.4,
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

                        // 底部 macOS 系统快捷区：分割线 + 此电脑 + 回收站。
                        ui.add_space(6.0);
                        let (sep2, _) =
                            ui.allocate_exact_size(Vec2::new(32.0, 1.0), Sense::hover());
                        ui.painter().rect_filled(
                            sep2,
                            CornerRadius::ZERO,
                            Color32::from_white_alpha(38),
                        );
                        ui.add_space(6.0);
                        if dock_tool_btn(ui, VectorIcon::Computer, "此电脑", false).clicked() {
                            req_shell_target = Some("shell:MyComputerFolder");
                        }
                        ui.add_space(4.0);
                        if dock_tool_btn(ui, VectorIcon::Trash, "回收站", false).clicked() {
                            req_shell_target = Some("shell:RecycleBinFolder");
                        }
                    } else {
                        // 展开态：桌面图标整理抽屉（搜索 + 分类 + 置顶 + 列表）。
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("桌面整理")
                                    .size(14.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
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

                        ui.add_space(6.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.dock_search)
                                .hint_text("搜索桌面软件、文件夹或文件...")
                                .desired_width(ui.available_width())
                                .margin(Margin::symmetric(8, 5)),
                        );
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                            for filter in DockFilter::ALL {
                                let active = self.dock_filter == filter;
                                if ui.add(pill_button(filter.label(), active)).clicked() {
                                    self.dock_filter = filter;
                                }
                            }
                        });
                        ui.add_space(6.0);

                        egui::ScrollArea::vertical()
                            .id_salt("dock_expanded_scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                for item in &filtered_items {
                                    let is_pinned = pinned_set.contains(&item.id);
                                    let row_resp = Frame::NONE
                                        .fill(Color32::from_rgba_unmultiplied(30, 35, 48, 170))
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::symmetric(8, 6))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                let (icon_rect, _) = ui.allocate_exact_size(
                                                    Vec2::splat(28.0),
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
                                    ui.add_space(4.0);
                                }
                            });
                    }
                },
            );

            dock_ctx.request_repaint_after(Duration::from_millis(120));
        });

        if let Some(target) = req_shell_target {
            open_shell_target(target);
        }
        if req_toggle_expand {
            self.dock_expanded = !self.dock_expanded;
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

