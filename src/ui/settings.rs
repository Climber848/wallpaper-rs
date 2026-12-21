//! 偏好设置页面渲染。

use super::theme::{
    ACCENT_FAV, ACCENT_IMAGE, ACCENT_PRIMARY, ACCENT_VIDEO, BG_CARD_HOVER, BORDER_SUBTLE,
    TEXT_PRIMARY, TEXT_SECONDARY, dir_size_bytes, format_bytes, open_in_explorer, pill_button,
    setting_divider, setting_row, settings_card, toggle_switch,
};
use super::{PLAYBACK_RATES, ROTATE_OPTIONS, WallpaperApp};
use crate::config::{APP_NAME, AppConfig, MediaKind, MonitorTarget, ScaleMode};
use crate::desktop::{enumerate_monitors, set_autostart};
use crate::dock::toggle_desktop_icons_visibility;
use crate::player::PlayerCommand;
use crate::plaza::plaza_thumb_cache_dir;
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};
use std::fs;
use std::sync::atomic::Ordering;
use std::time::Instant;

impl WallpaperApp {
    /// 渲染设置页（现代化分组卡片 + 左右双栏对齐 + 胶囊开关）。
    pub(super) fn render_settings(&mut self, ui: &mut egui::Ui) {
        let thumb_bytes = dir_size_bytes(&AppConfig::thumb_cache_dir());
        let plaza_thumb_bytes = dir_size_bytes(&plaza_thumb_cache_dir());
        let download_bytes = dir_size_bytes(&AppConfig::downloads_dir());
        let total_items = self.config.items.len();
        let video_count = self
            .config
            .items
            .iter()
            .filter(|i| i.kind == MediaKind::Video)
            .count();
        let image_count = total_items.saturating_sub(video_count);

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let avail_w = ui.available_width();
                let content_w = avail_w.min(920.0).max(520.0) - 48.0;
                let side_pad = ((avail_w - content_w) * 0.5).max(24.0);

                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.add_space(side_pad);
                    ui.vertical(|ui| {
                        ui.set_width(content_w);
                        ui.set_max_width(content_w);

                        // 页头
                        ui.label(
                            RichText::new("偏好设置")
                                .size(22.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new("调整桌面显示、视频播放性能、自动化行为与本地存储")
                                .size(12.5)
                                .color(TEXT_SECONDARY),
                        );
                        ui.add_space(14.0);

                        // 1. 显示与画面
                        settings_card(ui, ACCENT_PRIMARY, "显示与画面", "配置多显示器输出目标与壁纸裁剪填充方式", |ui| {
                        // 目标显示器
                        setting_row(
                            ui,
                            "目标显示器",
                            "选择动态视频壁纸投射的屏幕范围",
                            |ui| {
                                let selected_label = match &self.config.settings.monitor_target {
                                    MonitorTarget::Primary => "主显示器".to_owned(),
                                    MonitorTarget::SpanAll => "跨所有显示器".to_owned(),
                                    MonitorTarget::Device(name) => self
                                        .monitors
                                        .iter()
                                        .find(|m| m.device_name == *name)
                                        .map(|m| m.display_label())
                                        .unwrap_or_else(|| name.clone()),
                                };
                                if ui.button("↻ 刷新").on_hover_text("重新检测已连接显示器").clicked()
                                {
                                    self.monitors = enumerate_monitors();
                                    self.set_status(format!(
                                        "已检测到 {} 台显示器",
                                        self.monitors.len()
                                    ));
                                }
                                egui::ComboBox::from_id_salt("settings_monitor_combo")
                                    .width(210.0)
                                    .selected_text(selected_label)
                                    .show_ui(ui, |ui| {
                                        if ui
                                            .selectable_label(
                                                self.config.settings.monitor_target
                                                    == MonitorTarget::Primary,
                                                "主显示器",
                                            )
                                            .clicked()
                                        {
                                            self.config.settings.monitor_target =
                                                MonitorTarget::Primary;
                                            self.player.send(PlayerCommand::SetMonitorTarget(
                                                MonitorTarget::Primary,
                                            ));
                                            let _ = self.config.save();
                                        }
                                        if ui
                                            .selectable_label(
                                                self.config.settings.monitor_target
                                                    == MonitorTarget::SpanAll,
                                                "跨所有显示器",
                                            )
                                            .clicked()
                                        {
                                            self.config.settings.monitor_target =
                                                MonitorTarget::SpanAll;
                                            self.player.send(PlayerCommand::SetMonitorTarget(
                                                MonitorTarget::SpanAll,
                                            ));
                                            let _ = self.config.save();
                                        }
                                        for m in &self.monitors {
                                            let dev = MonitorTarget::Device(m.device_name.clone());
                                            if ui
                                                .selectable_label(
                                                    self.config.settings.monitor_target == dev,
                                                    m.display_label(),
                                                )
                                                .clicked()
                                            {
                                                self.config.settings.monitor_target = dev.clone();
                                                self.player
                                                    .send(PlayerCommand::SetMonitorTarget(dev));
                                                let _ = self.config.save();
                                            }
                                        }
                                    });
                            },
                        );

                        setting_divider(ui);

                        // 画面缩放模式
                        setting_row(
                            ui,
                            "画面缩放模式",
                            "填充铺满全屏；适应保留完整比例；拉伸强制适配窗口",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    for mode in ScaleMode::ALL {
                                        let active = self.config.settings.scale_mode == mode;
                                        if ui.add(pill_button(mode.label(), active)).clicked() {
                                            self.config.settings.scale_mode = mode;
                                            self.player.send(PlayerCommand::SetScaleMode(mode));
                                            let _ = self.config.save();
                                        }
                                    }
                                });
                            },
                        );
                    });

                    ui.add_space(12.0);

                    // 2. 播放与性能
                    settings_card(ui, ACCENT_VIDEO, "播放与性能", "控制视频声音、倍速与全屏节能策略", |ui| {
                        // 默认音量
                        setting_row(
                            ui,
                            "视频音量",
                            "调节动态视频壁纸的背景音大小",
                            |ui| {
                                let pct = (self.config.settings.volume * 100.0).round() as u32;
                                ui.label(
                                    RichText::new(format!("{pct}%"))
                                        .size(12.5)
                                        .color(TEXT_SECONDARY),
                                );
                                let mut vol = self.config.settings.volume;
                                if ui
                                    .add_sized(
                                        [160.0, 20.0],
                                        egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false),
                                    )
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
                            },
                        );

                        setting_divider(ui);

                        // 静音开关
                        setting_row(
                            ui,
                            "静音播放",
                            "推荐开启，避免动态壁纸音频干扰日常工作或游戏",
                            |ui| {
                                if toggle_switch(ui, &mut self.config.settings.muted).changed() {
                                    self.player
                                        .send(PlayerCommand::SetMuted(self.config.settings.muted));
                                    let _ = self.config.save();
                                }
                            },
                        );

                        setting_divider(ui);

                        // 播放倍速
                        setting_row(
                            ui,
                            "默认播放倍速",
                            "调节动态壁纸视频的流畅速度",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    for rate in PLAYBACK_RATES {
                                        let active = (self.config.settings.playback_rate - rate)
                                            .abs()
                                            < 0.01;
                                        if ui
                                            .add(pill_button(&format!("{rate:.2}x"), active))
                                            .clicked()
                                        {
                                            self.config.settings.playback_rate = rate;
                                            self.player.send(PlayerCommand::SetRate(rate));
                                            let _ = self.config.save();
                                        }
                                    }
                                });
                            },
                        );

                        setting_divider(ui);

                        // 全屏自动暂停
                        setting_row(
                            ui,
                            "全屏应用自动暂停",
                            "打游戏或全屏观看视频时自动暂停壁纸，降低 GPU/CPU 占用",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    &mut self.config.settings.pause_on_fullscreen,
                                )
                                .changed()
                                {
                                    let _ = self.config.save();
                                }
                            },
                        );
                    });

                    ui.add_space(12.0);

                    // 3. 启动与自动化
                    settings_card(ui, ACCENT_IMAGE, "启动与自动化", "管理轮换计划、托盘行为与开机自启", |ui| {
                        // 自动轮换
                        setting_row(
                            ui,
                            "定时自动轮换",
                            "按设定周期在当前壁纸库筛选范围内自动切换",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    for mins in ROTATE_OPTIONS {
                                        let label = if mins == 0 {
                                            "关闭".to_owned()
                                        } else {
                                            format!("{mins} 分钟")
                                        };
                                        let active =
                                            self.config.settings.rotate_interval_minutes == mins;
                                        if ui.add(pill_button(&label, active)).clicked() {
                                            self.config.settings.rotate_interval_minutes = mins;
                                            self.last_rotate_at = Instant::now();
                                            let _ = self.config.save();
                                        }
                                    }
                                });
                            },
                        );

                        setting_divider(ui);

                        setting_row(
                            ui,
                            "启动时恢复上次壁纸",
                            "打开软件后自动重新应用退出前正在使用的壁纸",
                            |ui| {
                                if toggle_switch(ui, &mut self.config.settings.restore_on_start)
                                    .changed()
                                {
                                    let _ = self.config.save();
                                }
                            },
                        );

                        setting_divider(ui);

                        setting_row(
                            ui,
                            "关闭按钮最小化到托盘",
                            "隐藏主窗口后在后台继续维持动态壁纸播放",
                            |ui| {
                                if toggle_switch(ui, &mut self.config.settings.minimize_to_tray)
                                    .changed()
                                {
                                    let _ = self.config.save();
                                }
                            },
                        );

                        setting_divider(ui);

                        setting_row(
                            ui,
                            "左侧 macOS 图标整理 Dock",
                            "在屏幕最左侧常驻窄缩略栏，自动汇总桌面快捷方式与文件，支持搜索/置顶/放大",
                            |ui| {
                                if toggle_switch(ui, &mut self.config.settings.show_left_dock)
                                    .changed()
                                {
                                    let _ = self.config.save();
                                }
                            },
                        );

                        setting_divider(ui);

                        setting_row(
                            ui,
                            "Windows 原生桌面图标",
                            "隐藏后桌面只保留纯净 4K 动态壁纸，所有图标从左侧 Dock 一键启动",
                            |ui| {
                                let label = if self.desktop_icons_visible {
                                    "隐藏原生桌面图标"
                                } else {
                                    "恢复原生桌面图标"
                                };
                                if ui.button(label).clicked() {
                                    match toggle_desktop_icons_visibility() {
                                        Ok(vis) => {
                                            self.desktop_icons_visible = vis;
                                            self.set_status(if vis {
                                                "已恢复显示原生桌面图标"
                                            } else {
                                                "已隐藏原生桌面图标"
                                            });
                                        }
                                        Err(err) => self.set_status(err),
                                    }
                                }
                            },
                        );

                        setting_divider(ui);

                        setting_row(
                            ui,
                            "侧边栏自动隐藏（macOS 模式）",
                            "鼠标离开左侧 Dock 区域后自动缩回贴边微光细条；移至左边缘立刻滑出",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    &mut self.config.settings.smart_hide_overlays,
                                )
                                .changed()
                                {
                                    let _ = self.config.save();
                                }
                            },
                        );

                        setting_divider(ui);

                        setting_row(
                            ui,
                            "开机自动启动",
                            "登录 Windows 桌面后自动运行（写入当前用户启动项）",
                            |ui| {
                                if toggle_switch(ui, &mut self.config.settings.autostart).changed()
                                {
                                    match set_autostart(self.config.settings.autostart) {
                                        Ok(()) => {
                                            let _ = self.config.save();
                                            self.set_status("已更新开机自启设置");
                                        }
                                        Err(err) => {
                                            self.config.settings.autostart =
                                                !self.config.settings.autostart;
                                            self.set_status(err);
                                        }
                                    }
                                }
                            },
                        );
                    });

                    ui.add_space(12.0);

                    // 4. 存储与缓存
                    settings_card(ui, ACCENT_FAV, "存储与缓存", "管理本地壁纸索引、缩略图与在线广场下载文件", |ui| {
                        setting_row(
                            ui,
                            "壁纸库统计",
                            &format!(
                                "共 {total_items} 项素材（视频 {video_count} / 图片 {image_count}）"
                            ),
                            |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "本地缩略图 {} · 广场缓存 {} · 下载 {}",
                                        format_bytes(thumb_bytes),
                                        format_bytes(plaza_thumb_bytes),
                                        format_bytes(download_bytes)
                                    ))
                                    .size(12.0)
                                    .color(TEXT_SECONDARY),
                                );
                            },
                        );

                        setting_divider(ui);

                        setting_row(
                            ui,
                            "数据目录",
                            &AppConfig::data_dir().display().to_string(),
                            |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("打开目录")
                                                .size(12.0)
                                                .color(TEXT_PRIMARY),
                                        )
                                        .fill(BG_CARD_HOVER)
                                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                                        .corner_radius(CornerRadius::same(6)),
                                    )
                                    .clicked()
                                {
                                    open_in_explorer(&AppConfig::data_dir());
                                }
                            },
                        );

                        setting_divider(ui);

                        setting_row(
                            ui,
                            "缓存维护",
                            "缩略图异常时可重建；清理下载缓存不会影响已导入的本地文件",
                            |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("清空广场缓存")
                                                .size(12.0)
                                                .color(TEXT_PRIMARY),
                                        )
                                        .fill(BG_CARD_HOVER)
                                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                                        .corner_radius(CornerRadius::same(6)),
                                    )
                                    .clicked()
                                {
                                    let dir = plaza_thumb_cache_dir();
                                    let _ = fs::remove_dir_all(&dir);
                                    let _ = fs::create_dir_all(&dir);
                                    self.plaza_textures.clear();
                                    self.plaza_thumb_requested.clear();
                                    self.plaza_thumb_failed.clear();
                                    self.plaza_generation.fetch_add(1, Ordering::Release);
                                    self.set_status("已清空在线广场预览缓存");
                                }

                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("清空下载缓存")
                                                .size(12.0)
                                                .color(TEXT_PRIMARY),
                                        )
                                        .fill(BG_CARD_HOVER)
                                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                                        .corner_radius(CornerRadius::same(6)),
                                    )
                                    .clicked()
                                {
                                    let dir = AppConfig::downloads_dir();
                                    let _ = fs::remove_dir_all(&dir);
                                    let _ = fs::create_dir_all(&dir);
                                    self.set_status("已清空在线广场下载缓存");
                                }

                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("重建缩略图")
                                                .size(12.0)
                                                .color(Color32::WHITE),
                                        )
                                        .fill(ACCENT_PRIMARY)
                                        .corner_radius(CornerRadius::same(6)),
                                    )
                                    .clicked()
                                {
                                    let cache_dir = AppConfig::thumb_cache_dir();
                                    let _ = fs::remove_dir_all(&cache_dir);
                                    let _ = fs::create_dir_all(&cache_dir);
                                    self.textures.clear();
                                    self.pending_texture_failures.clear();
                                    for item in &mut self.config.items {
                                        item.thumbnail_path = None;
                                    }
                                    let _ = self.config.save();
                                    self.queue_missing_thumbnails();
                                    self.set_status("已启动缩略图缓存重建任务");
                                }
                            },
                        );
                    });

                    ui.add_space(12.0);

                    // 5. 关于软件
                    settings_card(ui, ACCENT_PRIMARY, "关于软件", "版本与引擎信息", |ui| {
                        setting_row(
                            ui,
                            APP_NAME,
                            "纯 Rust 原生 · Windows Media Foundation 硬件解码 · 免依赖单文件",
                            |ui| {
                                ui.label(
                                    RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                        .size(12.5)
                                        .strong()
                                        .color(ACCENT_PRIMARY),
                                );
                            },
                        );
                    });

                        ui.add_space(28.0);
                    });
                });
            });
    }

}
