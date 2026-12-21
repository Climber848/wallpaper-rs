//! 免费在线壁纸广场页面与异步请求调度。

use super::layout::{CARD_SPACING, compute_cover_uv, compute_grid_metrics};
use super::theme::{ACCENT_FAV, ACCENT_PRIMARY, BG_CARD, BORDER_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY};
use super::{MAX_CONCURRENT_THUMB_DOWNLOADS, PlazaEvent, WallpaperApp};
use crate::plaza::{
    PlazaItem, PlazaSource, WallhavenCategory, WallhavenSort, download_plaza_wallpaper,
    fetch_plaza_list, fetch_thumbnail_cached,
};
use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, RichText, Sense, Stroke, Vec2};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;

impl WallpaperApp {
    /// 后台发起在线壁纸广场列表请求。
    pub(super) fn start_plaza_fetch(&mut self) {
        self.plaza_loading = true;
        self.plaza_loaded_once = true;
        self.plaza_error = None;
        self.plaza_thumb_in_flight = 0;
        self.plaza_generation.fetch_add(1, Ordering::Release);
        let source = self.plaza_source;
        let query = self.plaza_query.clone();
        let sort = self.plaza_sort;
        let category = self.plaza_category;
        let page = self.plaza_page;
        let tx = self.plaza_tx.clone();

        thread::spawn(move || match fetch_plaza_list(source, &query, sort, category, page) {
            Ok(items) => {
                let _ = tx.send(PlazaEvent::ListLoaded { items });
            }
            Err(err) => {
                let _ = tx.send(PlazaEvent::ListError(err));
            }
        });
    }

    /// 后台下载在线壁纸原图，并可选立即设为桌面壁纸。
    pub(super) fn start_plaza_download(&mut self, item: PlazaItem, apply_immediately: bool) {
        if self.plaza_downloading.contains(&item.id) {
            return;
        }
        self.plaza_downloading.insert(item.id.clone());
        self.set_status(format!("正在下载：{}...", item.title));
        let tx = self.plaza_tx.clone();

        thread::spawn(move || match download_plaza_wallpaper(&item) {
            Ok(local_path) => {
                let _ = tx.send(PlazaEvent::DownloadFinished {
                    item,
                    local_path,
                    apply_immediately,
                });
            }
            Err(err) => {
                let _ = tx.send(PlazaEvent::DownloadError { id: item.id, err });
            }
        });
    }

    /// 渲染免费在线壁纸广场页面。
    pub(super) fn render_plaza(&mut self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        // 顶部源切换与筛选栏
        ui.horizontal_wrapped(|ui| {
            ui.add_space(20.0);
            for src in PlazaSource::ALL {
                let selected = self.plaza_source == src;
                let btn = egui::Button::new(
                    RichText::new(src.label())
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
                if ui.add(btn).clicked() && !selected {
                    self.plaza_source = src;
                    self.plaza_page = 1;
                    self.start_plaza_fetch();
                }
            }

            if self.plaza_source == PlazaSource::Wallhaven {
                ui.add_space(10.0);
                for cat in WallhavenCategory::ALL {
                    if ui
                        .selectable_label(self.plaza_category == cat, cat.label())
                        .clicked()
                    {
                        self.plaza_category = cat;
                        self.plaza_page = 1;
                        self.start_plaza_fetch();
                    }
                }

                ui.add_space(8.0);
                for sort in WallhavenSort::ALL {
                    if ui
                        .selectable_label(self.plaza_sort == sort, sort.label())
                        .clicked()
                    {
                        self.plaza_sort = sort;
                        self.plaza_page = 1;
                        self.start_plaza_fetch();
                    }
                }

                ui.add_space(8.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.plaza_query)
                        .hint_text("英文关键词搜索 (如 nature/cyberpunk)")
                        .desired_width(210.0)
                        .margin(Margin::symmetric(8, 5)),
                );
                if (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    || ui.button("搜索").clicked()
                {
                    self.plaza_page = 1;
                    self.start_plaza_fetch();
                }
            }

            if ui.button("刷新").clicked() {
                self.start_plaza_fetch();
            }
        });
        ui.add_space(12.0);

        if self.plaza_loading {
            ui.vertical_centered(|ui| {
                ui.add_space(110.0);
                ui.spinner();
                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!("正在加载 {} ...", self.plaza_source.label()))
                        .color(TEXT_SECONDARY),
                );
            });
            return;
        }

        if let Some(err) = self.plaza_error.clone() {
            ui.vertical_centered(|ui| {
                ui.add_space(100.0);
                ui.label(RichText::new("加载在线广场失败").size(17.0).color(TEXT_PRIMARY));
                ui.add_space(6.0);
                ui.label(RichText::new(err).size(12.5).color(TEXT_SECONDARY));
                ui.add_space(14.0);
                if ui.button("重试").clicked() {
                    self.start_plaza_fetch();
                }
                if self.plaza_source == PlazaSource::Wallhaven
                    && ui.button("切换到 Bing 每日壁纸（国内直连）").clicked()
                {
                    self.plaza_source = PlazaSource::Bing;
                    self.start_plaza_fetch();
                }
            });
            return;
        }

        let items = self.plaza_items.clone();
        let mut download_action: Option<(PlazaItem, bool)> = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let (cols, inner_w, thumb_h, side_pad) = compute_grid_metrics(ui.available_width());

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(side_pad);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = CARD_SPACING;
                        for row in items.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = CARD_SPACING;
                                for item in row {
                                    // 限流并发队列加载缩略图（最多 4 并发 + 本地缓存 + 自动重试与降级小图）。
                                    if !self.plaza_textures.contains_key(&item.id)
                                        && !self.plaza_thumb_failed.contains(&item.id)
                                        && !self.plaza_thumb_requested.contains(&item.id)
                                        && self.plaza_thumb_in_flight
                                            < MAX_CONCURRENT_THUMB_DOWNLOADS
                                    {
                                        self.plaza_thumb_requested.insert(item.id.clone());
                                        self.plaza_thumb_in_flight += 1;
                                        let id = item.id.clone();
                                        let url = item.thumb_url.clone();
                                        let fb = item.thumb_fallback_url.clone();
                                        let expected_gen =
                                            self.plaza_generation.load(Ordering::Acquire);
                                        let gen_counter = Arc::clone(&self.plaza_generation);
                                        let tx = self.plaza_tx.clone();
                                        thread::spawn(move || {
                                            match fetch_thumbnail_cached(
                                                &id,
                                                &url,
                                                fb.as_deref(),
                                                expected_gen,
                                                &gen_counter,
                                            ) {
                                                Ok(bytes) => {
                                                    let _ = tx
                                                        .send(PlazaEvent::ThumbLoaded { id, bytes });
                                                }
                                                Err(_) => {
                                                    let _ = tx.send(PlazaEvent::ThumbFailed { id });
                                                }
                                            }
                                        });
                                    }

                                    let is_downloading = self.plaza_downloading.contains(&item.id);
                                    let is_saved = item.local_download_path().exists();
                                    let is_thumb_failed =
                                        self.plaza_thumb_failed.contains(&item.id);

                                    Frame::NONE
                                        .fill(BG_CARD)
                                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::same(8))
                                        .show(ui, |ui| {
                                            ui.vertical(|ui| {
                                                ui.set_width(inner_w);
                                                ui.set_max_width(inner_w);

                                                let (img_rect, img_resp) = ui.allocate_exact_size(
                                                    Vec2::new(inner_w, thumb_h),
                                                    if is_thumb_failed {
                                                        Sense::click()
                                                    } else {
                                                        Sense::hover()
                                                    },
                                                );
                                                if let Some(tex) = self.plaza_textures.get(&item.id)
                                                {
                                                    let uv =
                                                        compute_cover_uv(tex.resolution_vec2(), img_rect);
                                                    ui.painter().image(
                                                        tex.id(),
                                                        img_rect,
                                                        uv,
                                                        Color32::WHITE,
                                                    );
                                                } else if is_thumb_failed {
                                                    ui.painter().rect_filled(
                                                        img_rect,
                                                        CornerRadius::same(6),
                                                        Color32::from_rgb(32, 24, 28),
                                                    );
                                                    ui.painter().text(
                                                        img_rect.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        "加载失败 · 点击重试",
                                                        egui::FontId::proportional(12.0),
                                                        ACCENT_FAV,
                                                    );
                                                    if img_resp.clicked() {
                                                        self.plaza_thumb_failed.remove(&item.id);
                                                        self.plaza_thumb_requested.remove(&item.id);
                                                    }
                                                } else {
                                                    ui.painter().rect_filled(
                                                        img_rect,
                                                        CornerRadius::same(6),
                                                        Color32::from_rgb(20, 23, 30),
                                                    );
                                                    ui.painter().text(
                                                        img_rect.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        "加载预览中...",
                                                        egui::FontId::proportional(12.0),
                                                        TEXT_SECONDARY,
                                                    );
                                                }

                                                // 分辨率角标
                                                let badge_rect = egui::Rect::from_min_size(
                                                    img_rect.min + Vec2::new(8.0, 8.0),
                                                    Vec2::new(74.0, 20.0),
                                                );
                                                ui.painter().rect_filled(
                                                    badge_rect,
                                                    CornerRadius::same(4),
                                                    Color32::from_black_alpha(170),
                                                );
                                                ui.painter().text(
                                                    badge_rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    &item.resolution,
                                                    egui::FontId::proportional(10.0),
                                                    Color32::WHITE,
                                                );

                                                ui.add_space(8.0);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&item.title)
                                                            .size(13.0)
                                                            .strong()
                                                            .color(TEXT_PRIMARY),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&item.title);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(item.source.label())
                                                            .size(11.0)
                                                            .color(TEXT_SECONDARY),
                                                    )
                                                    .truncate(),
                                                );
                                                ui.add_space(6.0);

                                                ui.horizontal(|ui| {
                                                    let apply_label = if is_downloading {
                                                        "下载中..."
                                                    } else if is_saved {
                                                        "设为壁纸"
                                                    } else {
                                                        "下载并应用"
                                                    };
                                                    if ui
                                                        .add_enabled(
                                                            !is_downloading,
                                                            egui::Button::new(
                                                                RichText::new(apply_label)
                                                                    .size(12.0)
                                                                    .color(Color32::WHITE),
                                                            )
                                                            .fill(ACCENT_PRIMARY)
                                                            .corner_radius(CornerRadius::same(6)),
                                                        )
                                                        .clicked()
                                                    {
                                                        download_action =
                                                            Some((item.clone(), true));
                                                    }

                                                    if !is_saved
                                                        && ui
                                                            .add_enabled(
                                                                !is_downloading,
                                                                egui::Button::new(
                                                                    RichText::new("仅收藏下载")
                                                                        .size(11.5)
                                                                        .color(TEXT_SECONDARY),
                                                                )
                                                                .fill(Color32::TRANSPARENT),
                                                            )
                                                            .clicked()
                                                    {
                                                        download_action =
                                                            Some((item.clone(), false));
                                                    }
                                                });
                                            });
                                        });
                                }
                            });
                            ui.add_space(CARD_SPACING);
                        }

                        if self.plaza_source == PlazaSource::Wallhaven {
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        self.plaza_page > 1,
                                        egui::Button::new("上一页"),
                                    )
                                    .clicked()
                                {
                                    self.plaza_page = self.plaza_page.saturating_sub(1);
                                    self.start_plaza_fetch();
                                }
                                ui.label(
                                    RichText::new(format!("第 {} 页", self.plaza_page))
                                        .color(TEXT_SECONDARY),
                                );
                                if ui.button("下一页").clicked() {
                                    self.plaza_page += 1;
                                    self.start_plaza_fetch();
                                }
                            });
                        }
                        ui.add_space(20.0);
                    });
                });
            });

        if let Some((item, apply)) = download_action {
            self.start_plaza_download(item, apply);
        }
    }

}
