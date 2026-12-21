//! 壁纸库画廊页面渲染。

use super::layout::{CARD_SPACING, compute_cover_uv, compute_grid_metrics};
use super::theme::{
    ACCENT_FAV, ACCENT_IMAGE, ACCENT_PRIMARY, ACCENT_VIDEO, BG_CARD, BG_CARD_HOVER, BORDER_SUBTLE,
    TEXT_PRIMARY, TEXT_SECONDARY,
};
use super::WallpaperApp;
use crate::config::{FilterMode, MediaKind};
use crate::player::PlayerCommand;
use eframe::egui::{self, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, Vec2};

impl WallpaperApp {
    /// 渲染画廊页筛选栏与网格卡片。
    pub(super) fn render_gallery(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        // 筛选条
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            for mode in FilterMode::ALL {
                let selected = self.filter_mode == mode;
                let btn = egui::Button::new(
                    RichText::new(mode.label())
                        .size(13.0)
                        .color(if selected {
                            Color32::WHITE
                        } else {
                            TEXT_SECONDARY
                        }),
                )
                .fill(if selected {
                    Color32::from_rgb(44, 110, 190)
                } else {
                    BG_CARD
                })
                .stroke(Stroke::new(
                    1.0,
                    if selected {
                        ACCENT_PRIMARY
                    } else {
                        BORDER_SUBTLE
                    },
                ))
                .corner_radius(CornerRadius::same(16));
                if ui.add(btn).clicked() {
                    self.filter_mode = mode;
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(20.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.search_query)
                        .hint_text("搜索壁纸名称...")
                        .desired_width(220.0)
                        .margin(Margin::symmetric(10, 6)),
                );
            });
        });
        ui.add_space(12.0);

        let filtered_ids = self.filtered_item_ids();
        if filtered_ids.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(110.0);
                ui.label(
                    RichText::new("这里还没有壁纸素材")
                        .size(18.0)
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new("点击右上角「+ 导入视频/图片」或「+ 导入文件夹」开始打造你的专属桌面")
                        .size(13.0)
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(18.0);
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("立即导入本地素材")
                                .color(Color32::WHITE)
                                .size(14.0),
                        )
                        .fill(ACCENT_PRIMARY)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(160.0, 38.0)),
                    )
                    .clicked()
                {
                    self.import_files_dialog();
                }
            });
            return;
        }

        let mut action_apply: Option<String> = None;
        let mut action_fav: Option<String> = None;
        let mut action_remove: Option<String> = None;

        let active_id = self.config.active_id.clone();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let (cols, inner_w, thumb_h, side_pad) = compute_grid_metrics(ui.available_width());

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(side_pad);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = CARD_SPACING;
                        for row_ids in filtered_ids.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = CARD_SPACING;
                                for id in row_ids {
                                    let Some(item) =
                                        self.config.items.iter().find(|i| i.id == *id).cloned()
                                    else {
                                        continue;
                                    };
                                    let texture = self.ensure_texture(ctx, &item);
                                    let is_active = active_id.as_deref() == Some(item.id.as_str());

                                    let card_resp = Frame::NONE
                                        .fill(if is_active { BG_CARD_HOVER } else { BG_CARD })
                                        .stroke(Stroke::new(
                                            if is_active { 1.8 } else { 1.0 },
                                            if is_active {
                                                ACCENT_PRIMARY
                                            } else {
                                                BORDER_SUBTLE
                                            },
                                        ))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::same(8))
                                        .show(ui, |ui| {
                                            ui.vertical(|ui| {
                                                ui.set_width(inner_w);
                                                ui.set_max_width(inner_w);

                                                // 缩略图区域
                                                let (img_rect, img_resp) = ui.allocate_exact_size(
                                                    Vec2::new(inner_w, thumb_h),
                                                    Sense::click(),
                                                );
                                                if let Some(tex) = texture {
                                                    let uv =
                                                        compute_cover_uv(tex.resolution_vec2(), img_rect);
                                                    ui.painter().image(
                                                        tex.id(),
                                                        img_rect,
                                                        uv,
                                                        Color32::WHITE,
                                                    );
                                                } else {
                                                    ui.painter().rect_filled(
                                                        img_rect,
                                                        CornerRadius::same(6),
                                                        Color32::from_rgb(20, 23, 30),
                                                    );
                                                    ui.painter().text(
                                                        img_rect.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        if item.kind == MediaKind::Video {
                                                            "▶ 动态视频"
                                                        } else {
                                                            "🖼 静态图片"
                                                        },
                                                        egui::FontId::proportional(13.0),
                                                        TEXT_SECONDARY,
                                                    );
                                                }

                                                // 左上角类型角标
                                                let badge_rect = egui::Rect::from_min_size(
                                                    img_rect.min + Vec2::new(8.0, 8.0),
                                                    Vec2::new(48.0, 20.0),
                                                );
                                                ui.painter().rect_filled(
                                                    badge_rect,
                                                    CornerRadius::same(4),
                                                    if item.kind == MediaKind::Video {
                                                        ACCENT_VIDEO
                                                    } else {
                                                        ACCENT_IMAGE
                                                    },
                                                );
                                                ui.painter().text(
                                                    badge_rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    item.kind.badge(),
                                                    egui::FontId::proportional(10.0),
                                                    Color32::WHITE,
                                                );

                                                if is_active {
                                                    let active_badge = egui::Rect::from_min_size(
                                                        egui::pos2(
                                                            img_rect.right() - 56.0,
                                                            img_rect.top() + 8.0,
                                                        ),
                                                        Vec2::new(48.0, 20.0),
                                                    );
                                                    ui.painter().rect_filled(
                                                        active_badge,
                                                        CornerRadius::same(4),
                                                        ACCENT_PRIMARY,
                                                    );
                                                    ui.painter().text(
                                                        active_badge.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        "使用中",
                                                        egui::FontId::proportional(10.0),
                                                        Color32::WHITE,
                                                    );
                                                }

                                                if img_resp.double_clicked() {
                                                    action_apply = Some(item.id.clone());
                                                }

                                                ui.add_space(8.0);

                                                // 标题（超长省略）
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&item.title)
                                                            .size(13.5)
                                                            .strong()
                                                            .color(TEXT_PRIMARY),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&item.title);

                                                // 元信息（分辨率 + 大小）
                                                let meta = match item.formatted_resolution() {
                                                    Some(res) => format!(
                                                        "{} · {res} · {}",
                                                        item.kind.label(),
                                                        item.formatted_size()
                                                    ),
                                                    None => format!(
                                                        "{} · {}",
                                                        item.kind.label(),
                                                        item.formatted_size()
                                                    ),
                                                };
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(meta)
                                                            .size(11.0)
                                                            .color(TEXT_SECONDARY),
                                                    )
                                                    .truncate(),
                                                );

                                                ui.add_space(6.0);

                                                // 操作行
                                                ui.horizontal(|ui| {
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new(if is_active {
                                                                    "重新应用"
                                                                } else {
                                                                    "设为壁纸"
                                                                })
                                                                .size(12.0)
                                                                .color(Color32::WHITE),
                                                            )
                                                            .fill(if is_active {
                                                                Color32::from_rgb(44, 110, 190)
                                                            } else {
                                                                ACCENT_PRIMARY
                                                            })
                                                            .corner_radius(CornerRadius::same(6)),
                                                        )
                                                        .clicked()
                                                    {
                                                        action_apply = Some(item.id.clone());
                                                    }

                                                    let fav_label = if item.favorite {
                                                        "★"
                                                    } else {
                                                        "☆"
                                                    };
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new(fav_label)
                                                                    .size(13.0)
                                                                    .color(if item.favorite {
                                                                        ACCENT_FAV
                                                                    } else {
                                                                        TEXT_SECONDARY
                                                                    }),
                                                            )
                                                            .fill(Color32::TRANSPARENT),
                                                        )
                                                        .on_hover_text("收藏 / 取消收藏")
                                                        .clicked()
                                                    {
                                                        action_fav = Some(item.id.clone());
                                                    }

                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new("移除")
                                                                            .size(11.5)
                                                                            .color(TEXT_SECONDARY),
                                                                    )
                                                                    .fill(Color32::TRANSPARENT),
                                                                )
                                                                .on_hover_text(
                                                                    "仅从壁纸库移除，不删除原文件",
                                                                )
                                                                .clicked()
                                                            {
                                                                action_remove =
                                                                    Some(item.id.clone());
                                                            }
                                                        },
                                                    );
                                                });
                                            });
                                        });
                                    let _ = card_resp;
                                }
                            });
                            ui.add_space(CARD_SPACING);
                        }
                        ui.add_space(20.0);
                    });
                });
            });

        if let Some(id) = action_apply {
            self.apply_wallpaper_by_id(&id);
        }
        if let Some(id) = action_fav
            && let Some(item) = self.config.items.iter_mut().find(|i| i.id == id)
        {
            item.favorite = !item.favorite;
            let _ = self.config.save();
        }
        if let Some(id) = action_remove {
            if self.config.active_id.as_deref() == Some(id.as_str()) {
                self.player.send(PlayerCommand::StopVideo);
                self.config.active_id = None;
            }
            self.config.items.retain(|i| i.id != id);
            self.textures.remove(&id);
            let _ = self.config.save();
            self.set_status("已从壁纸库移除（未删除源文件）");
        }
    }

}
