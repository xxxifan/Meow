use crate::app_state::{now_hms, ChatItem, SharedState, UiCommand};
use eframe::egui;
use tokio::sync::mpsc::UnboundedSender;

#[derive(PartialEq, Copy, Clone)]
enum Tab {
    Notifications,
    Messages,
    Logs,
}

#[derive(PartialEq, Copy, Clone)]
enum LogFilter {
    All,
    Transport,
    Business,
}

struct ThemePalette {
    bg_app: egui::Color32,
    bg_sidebar: egui::Color32,
    bg_card: egui::Color32,
    bg_card_subtle: egui::Color32,
    border: egui::Color32,
    text_primary: egui::Color32,
    text_muted: egui::Color32,
    accent: egui::Color32,
    accent_soft: egui::Color32,
    success: egui::Color32,
    warning: egui::Color32,
    info: egui::Color32,
    danger: egui::Color32,
    bubble_pc: egui::Color32,
    bubble_phone: egui::Color32,
}

impl ThemePalette {
    fn dark() -> Self {
        Self {
            bg_app: egui::Color32::from_rgb(16, 19, 26),
            bg_sidebar: egui::Color32::from_rgb(21, 25, 34),
            bg_card: egui::Color32::from_rgb(28, 33, 45),
            bg_card_subtle: egui::Color32::from_rgb(23, 27, 37),
            border: egui::Color32::from_rgb(44, 52, 70),
            text_primary: egui::Color32::from_rgb(236, 241, 248),
            text_muted: egui::Color32::from_rgb(142, 154, 176),
            accent: egui::Color32::from_rgb(79, 140, 255),
            accent_soft: egui::Color32::from_rgb(33, 52, 92),
            success: egui::Color32::from_rgb(34, 197, 94),
            warning: egui::Color32::from_rgb(245, 158, 11),
            info: egui::Color32::from_rgb(56, 189, 248),
            danger: egui::Color32::from_rgb(239, 68, 68),
            bubble_pc: egui::Color32::from_rgb(45, 92, 184),
            bubble_phone: egui::Color32::from_rgb(34, 40, 54),
        }
    }

    fn light() -> Self {
        Self {
            bg_app: egui::Color32::from_rgb(244, 246, 250),
            bg_sidebar: egui::Color32::from_rgb(236, 240, 247),
            bg_card: egui::Color32::from_rgb(255, 255, 255),
            bg_card_subtle: egui::Color32::from_rgb(248, 250, 252),
            border: egui::Color32::from_rgb(218, 224, 234),
            text_primary: egui::Color32::from_rgb(22, 29, 43),
            text_muted: egui::Color32::from_rgb(100, 114, 136),
            accent: egui::Color32::from_rgb(37, 99, 235),
            accent_soft: egui::Color32::from_rgb(219, 234, 254),
            success: egui::Color32::from_rgb(22, 163, 74),
            warning: egui::Color32::from_rgb(217, 119, 6),
            info: egui::Color32::from_rgb(2, 132, 199),
            danger: egui::Color32::from_rgb(220, 38, 38),
            bubble_pc: egui::Color32::from_rgb(37, 99, 235),
            bubble_phone: egui::Color32::from_rgb(232, 237, 245),
        }
    }
}

pub struct CrossSyncApp {
    shared: SharedState,
    cmd_tx: UnboundedSender<UiCommand>,
    active_tab: Tab,
    dark_mode: bool,
    chat_input: String,
    notif_search: String,
    log_filter: LogFilter,
    notif_enabled: bool,
    clipboard_mode: String,
    toast_msg: Option<(String, std::time::Instant)>,
}

impl CrossSyncApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        shared: SharedState,
        cmd_tx: UnboundedSender<UiCommand>,
    ) -> Self {
        install_chinese_fonts(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx, true);

        let (notif_enabled, clipboard_mode) = {
            let g = shared.lock().unwrap();
            (
                g.features.notifications_mode != "OFF",
                g.features.clipboard_mode.clone(),
            )
        };

        Self {
            shared,
            cmd_tx,
            active_tab: Tab::Notifications,
            dark_mode: true,
            chat_input: String::new(),
            notif_search: String::new(),
            log_filter: LogFilter::All,
            notif_enabled,
            clipboard_mode,
            toast_msg: None,
        }
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast_msg = Some((msg.into(), std::time::Instant::now()));
    }
}

fn install_chinese_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let candidates = [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
    ];
    for path in candidates {
        if let Ok(data) = std::fs::read(path) {
            fonts
                .font_data
                .insert("cn_font".to_owned(), egui::FontData::from_owned(data));
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "cn_font".to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, "cn_font".to_owned());
            break;
        }
    }
    ctx.set_fonts(fonts);
}

fn apply_theme(ctx: &egui::Context, dark: bool) {
    let p = if dark {
        ThemePalette::dark()
    } else {
        ThemePalette::light()
    };
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.panel_fill = p.bg_app;
    visuals.window_fill = p.bg_card;
    visuals.extreme_bg_color = p.bg_card_subtle;
    visuals.window_rounding = egui::Rounding::same(12.0);
    visuals.widgets.noninteractive.rounding = egui::Rounding::same(8.0);
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, p.border);
    visuals.widgets.inactive.rounding = egui::Rounding::same(8.0);
    visuals.widgets.inactive.bg_fill = p.bg_card_subtle;
    visuals.widgets.inactive.weak_bg_fill = p.bg_card_subtle;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, p.border);
    visuals.widgets.hovered.rounding = egui::Rounding::same(8.0);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, p.accent);
    visuals.widgets.active.rounding = egui::Rounding::same(8.0);
    visuals.selection.bg_fill = p.accent_soft;
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, p.accent);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    ctx.set_style(style);
}

fn card_frame(p: &ThemePalette) -> egui::Frame {
    egui::Frame::none()
        .fill(p.bg_card)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .rounding(egui::Rounding::same(12.0))
        .inner_margin(egui::Margin::same(14.0))
}

fn pill_badge(ui: &mut egui::Ui, dot_color: Option<egui::Color32>, bg: egui::Color32, fg: egui::Color32, text: &str) {
    egui::Frame::none()
        .fill(bg)
        .rounding(egui::Rounding::same(99.0))
        .inner_margin(egui::Margin::symmetric(10.0, 4.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if let Some(c) = dot_color {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 4.0, c);
                }
                ui.label(egui::RichText::new(text).color(fg).size(12.0).strong());
            });
        });
}

fn toggle_switch(ui: &mut egui::Ui, on: &mut bool, p: &ThemePalette) -> egui::Response {
    let desired_size = egui::vec2(40.0, 22.0);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let how_on = ui.ctx().animate_bool(response.id, *on);
    let radius = 0.5 * rect.height();
    let bg = if *on { p.accent } else { p.border };
    ui.painter().rect_filled(rect, radius, bg);
    let circle_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
    let center = egui::pos2(circle_x, rect.center().y);
    ui.painter()
        .circle_filled(center, 0.72 * radius, egui::Color32::WHITE);
    response
}

fn avatar_color(name: &str) -> egui::Color32 {
    let palette = [
        egui::Color32::from_rgb(59, 130, 246),
        egui::Color32::from_rgb(16, 185, 129),
        egui::Color32::from_rgb(139, 92, 246),
        egui::Color32::from_rgb(245, 158, 11),
        egui::Color32::from_rgb(236, 72, 153),
        egui::Color32::from_rgb(6, 182, 212),
    ];
    let hash = name.bytes().fold(0usize, |acc, b| acc.wrapping_add(b as usize));
    palette[hash % palette.len()]
}

impl eframe::App for CrossSyncApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.cmd_tx.send(UiCommand::Shutdown);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(std::time::Duration::from_millis(160));
        let p = if self.dark_mode {
            ThemePalette::dark()
        } else {
            ThemePalette::light()
        };

        // 处理全窗口拖放文件加密发送
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() {
            for f in dropped {
                if let Some(path) = f.path {
                    let fname = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("文件")
                        .to_string();
                    let _ = self.cmd_tx.send(UiCommand::SendFile(path));
                    self.show_toast(format!("已加入加密发送队列: {}", fname));
                    self.active_tab = Tab::Messages;
                }
            }
        }

        // 顶部 Header Bar
        egui::TopBottomPanel::top("header_bar")
            .frame(
                egui::Frame::none()
                    .fill(p.bg_sidebar)
                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                    .inner_margin(egui::Margin::symmetric(16.0, 10.0)),
            )
            .show(ctx, |ui| {
                let (transport, wake_active, e2ee, peer_name, pending_deep_off) = {
                    let g = self.shared.lock().unwrap();
                    (
                        g.active_transport.clone(),
                        g.wake_beacon_active,
                        g.e2ee_established,
                        g.peer_name.clone(),
                        g.pending_deep_off,
                    )
                };

                ui.horizontal(|ui| {
                    // 矢量品牌徽标
                    let (logo_rect, _) =
                        ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(logo_rect, egui::Rounding::same(8.0), p.accent);
                    ui.painter().text(
                        logo_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "CS",
                        egui::FontId::proportional(14.0),
                        egui::Color32::WHITE,
                    );

                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            egui::RichText::new("CrossSync")
                                .size(16.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.label(
                            egui::RichText::new("低功耗 · 零服务器 · 端到端加密")
                                .size(11.0)
                                .color(p.text_muted),
                        );
                    });

                    ui.add_space(16.0);

                    // 状态胶囊
                    let (dot, bg, fg, label) = match transport.as_str() {
                        "LAN" => (
                            p.success,
                            egui::Color32::from_rgba_unmultiplied(34, 197, 94, 30),
                            p.success,
                            "已连接 · 局域网高速",
                        ),
                        "WIFI_DIRECT" => (
                            p.info,
                            egui::Color32::from_rgba_unmultiplied(56, 189, 248, 30),
                            p.info,
                            "已连接 · Wi-Fi Direct",
                        ),
                        "BLE" => (
                            p.warning,
                            egui::Color32::from_rgba_unmultiplied(245, 158, 11, 30),
                            p.warning,
                            "已连接 · BLE 低功耗",
                        ),
                        _ if pending_deep_off => (
                            p.danger,
                            egui::Color32::from_rgba_unmultiplied(239, 68, 68, 30),
                            p.danger,
                            "正在唤醒以彻底关闭 L2...",
                        ),
                        _ if wake_active => (
                            p.accent,
                            p.accent_soft,
                            p.accent,
                            "BLE 唤醒广播中",
                        ),
                        _ => (
                            p.text_muted,
                            p.bg_card,
                            p.text_muted,
                            "已休眠 / 待机",
                        ),
                    };
                    pill_badge(ui, Some(dot), bg, fg, label);

                    if e2ee {
                        pill_badge(
                            ui,
                            None,
                            egui::Color32::from_rgba_unmultiplied(34, 197, 94, 24),
                            p.success,
                            "E2EE · AES-256-GCM",
                        );
                    }

                    if let Some(peer) = peer_name {
                        pill_badge(ui, None, p.bg_card, p.text_primary, &peer);
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let theme_label = if self.dark_mode { "浅色模式" } else { "深色模式" };
                        if ui.button(theme_label).clicked() {
                            self.dark_mode = !self.dark_mode;
                            apply_theme(ctx, self.dark_mode);
                        }
                        if let Some((msg, ts)) = &self.toast_msg {
                            if ts.elapsed().as_secs() < 4 {
                                pill_badge(ui, None, p.accent_soft, p.accent, msg);
                            }
                        }
                    });
                });
            });

        // 左侧控制栏
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(276.0)
            .frame(
                egui::Frame::none()
                    .fill(p.bg_sidebar)
                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                    .inner_margin(egui::Margin::same(12.0)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.render_sidebar(ui, &p);
                });
            });

        // 右侧主工作区
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.bg_app)
                    .inner_margin(egui::Margin::same(16.0)),
            )
            .show(ctx, |ui| {
                self.render_main_area(ui, &p);
            });

        // 拖放文件悬停遮罩提示
        let hovering_files = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if hovering_files {
            let screen = ctx.screen_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("file_drop_overlay"),
            ));
            painter.rect_filled(
                screen,
                0.0,
                egui::Color32::from_rgba_unmultiplied(15, 23, 42, 195),
            );
            let box_rect = screen.shrink(48.0);
            painter.rect_stroke(
                box_rect,
                egui::Rounding::same(16.0),
                egui::Stroke::new(2.5_f32, p.accent),
            );
            painter.text(
                screen.center(),
                egui::Align2::CENTER_CENTER,
                "松开鼠标，立即通过 AES-256-GCM 加密发送到手机",
                egui::FontId::proportional(20.0),
                egui::Color32::WHITE,
            );
        }
    }
}

impl CrossSyncApp {
    fn render_sidebar(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        let (connected, wake_active, caps, wd_info, tag_hex, last_clip) = {
            let g = self.shared.lock().unwrap();
            (
                g.active_transport != "NONE",
                g.wake_beacon_active,
                g.capabilities.clone(),
                g.wifi_direct.clone(),
                g.rolling_tag_hex.clone(),
                g.last_clipboard_from_phone.clone(),
            )
        };

        // 卡片 1：按需后台控制
        card_frame(p).show(ui, |ui| {
            ui.label(
                egui::RichText::new("按需后台控制")
                    .size(13.5)
                    .strong()
                    .color(p.text_primary),
            );
            ui.label(
                egui::RichText::new("工作时开启唤醒，离开时一键零后台休眠")
                    .size(11.0)
                    .color(p.text_muted),
            );
            ui.add_space(8.0);

            let primary_label = if connected {
                "手机已在线（点击刷新广播）"
            } else if wake_active {
                "唤醒广播运行中（点击刷新）"
            } else {
                "开启唤醒 · 激活手机后台"
            };
            let primary_btn = egui::Button::new(
                egui::RichText::new(primary_label)
                    .color(egui::Color32::WHITE)
                    .strong(),
            )
            .fill(if connected { p.success } else { p.accent })
            .rounding(egui::Rounding::same(8.0));

            if ui
                .add_sized([ui.available_width(), 36.0], primary_btn)
                .clicked()
            {
                let _ = self.cmd_tx.send(UiCommand::StartWake);
                self.show_toast("已启动 BLE v2 滚动唤醒广播");
            }

            ui.add_space(6.0);
            ui.columns(2, |cols| {
                let w = cols[0].available_width();
                let sleep_btn = egui::Button::new(
                    egui::RichText::new("休眠 L1").color(p.warning).strong(),
                )
                .fill(p.bg_card_subtle)
                .stroke(egui::Stroke::new(1.0_f32, p.border));
                if cols[0]
                    .add_sized([w, 32.0], sleep_btn)
                    .on_hover_text("停止前台服务并解绑通知监听，保留芯片级 BLE 硬件待命")
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::SleepPhone);
                    self.show_toast("已下发 L1 休眠指令");
                }

                let w2 = cols[1].available_width();
                let stop_btn = egui::Button::new(
                    egui::RichText::new("彻底关闭 L2").color(p.danger).strong(),
                )
                .fill(p.bg_card_subtle)
                .stroke(egui::Stroke::new(1.0_f32, p.border));
                if cols[1]
                    .add_sized([w2, 32.0], stop_btn)
                    .on_hover_text("彻底注销手机所有监听（若当前在 L1，会自动短暂唤醒后关闭）")
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::StopPhone);
                    self.show_toast("已触发 L2 彻底关闭");
                }
            });
        });

        ui.add_space(10.0);

        // 卡片 2：按需能力开关
        card_frame(p).show(ui, |ui| {
            ui.label(
                egui::RichText::new("按需功能开关")
                    .size(13.5)
                    .strong()
                    .color(p.text_primary),
            );
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(
                        egui::RichText::new("手机通知同步")
                            .size(13.0)
                            .color(p.text_primary),
                    );
                    ui.label(
                        egui::RichText::new("关闭即解绑手机通知服务")
                            .size(10.5)
                            .color(p.text_muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, &mut self.notif_enabled, p).changed() {
                        let mut feat = self.shared.lock().unwrap().features.clone();
                        feat.notifications_mode = if self.notif_enabled {
                            "INTERACTIVE".to_string()
                        } else {
                            "OFF".to_string()
                        };
                        let _ = self.cmd_tx.send(UiCommand::UpdateFeatures(feat));
                        self.show_toast(if self.notif_enabled {
                            "已开启手机通知同步"
                        } else {
                            "已关闭并解绑手机通知同步"
                        });
                    }
                });
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.label(
                egui::RichText::new("剪贴板同步模式")
                    .size(12.5)
                    .color(p.text_primary),
            );
            ui.add_space(4.0);

            let modes = [("OFF", "关闭"), ("ON_DEMAND", "按需"), ("AUTO_SESSION", "自动 30m")];
            ui.columns(3, |cols| {
                for (i, (val, label)) in modes.iter().enumerate() {
                    let selected = self.clipboard_mode == *val;
                    let btn = egui::Button::new(
                        egui::RichText::new(*label)
                            .size(12.0)
                            .color(if selected {
                                egui::Color32::WHITE
                            } else {
                                p.text_muted
                            })
                            .strong(),
                    )
                    .fill(if selected { p.accent } else { p.bg_card_subtle })
                    .rounding(egui::Rounding::same(6.0));
                    if cols[i]
                        .add_sized([cols[i].available_width(), 28.0], btn)
                        .clicked()
                        && !selected
                    {
                        self.clipboard_mode = (*val).to_string();
                        let mut feat = self.shared.lock().unwrap().features.clone();
                        feat.clipboard_mode = self.clipboard_mode.clone();
                        feat.clipboard_lease_sec = if *val == "AUTO_SESSION" { 1800 } else { 0 };
                        let _ = self.cmd_tx.send(UiCommand::UpdateFeatures(feat));
                        self.show_toast(format!("剪贴板已切换为: {}", label));
                    }
                }
            });

            ui.add_space(6.0);
            ui.columns(2, |cols| {
                let w = cols[0].available_width();
                if cols[0]
                    .add_sized([w, 30.0], egui::Button::new("拉取手机"))
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::PullClipboard);
                    self.show_toast("已请求拉取手机剪贴板");
                }
                let w2 = cols[1].available_width();
                if cols[1]
                    .add_sized([w2, 30.0], egui::Button::new("推送电脑"))
                    .clicked()
                {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        if let Ok(txt) = cb.get_text() {
                            if !txt.is_empty() {
                                let _ = self.cmd_tx.send(UiCommand::PushClipboard(txt));
                                self.show_toast("已加密推送电脑剪贴板");
                            } else {
                                self.show_toast("电脑剪贴板当前为空");
                            }
                        }
                    }
                }
            });

            if !last_clip.is_empty() {
                ui.add_space(6.0);
                egui::Frame::none()
                    .fill(p.bg_card_subtle)
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::same(8.0))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new("最近从手机同步:")
                                .size(10.5)
                                .color(p.text_muted),
                        );
                        let preview: String = last_clip.chars().take(48).collect();
                        let suffix = if last_clip.chars().count() > 48 { "..." } else { "" };
                        ui.label(
                            egui::RichText::new(format!("{}{}", preview, suffix))
                                .size(11.5)
                                .color(p.text_primary),
                        )
                        .on_hover_text(&last_clip);
                    });
            }
        });

        ui.add_space(10.0);

        // 卡片 3：无线链路与 Wi-Fi Direct
        card_frame(p).show(ui, |ui| {
            ui.label(
                egui::RichText::new("自适应传输协议")
                    .size(13.5)
                    .strong()
                    .color(p.text_primary),
            )
            .on_hover_text(caps.summary_line());
            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                let cap_pill = |ui: &mut egui::Ui, ok: bool, name: &str| {
                    pill_badge(
                        ui,
                        Some(if ok { p.success } else { p.text_muted }),
                        p.bg_card_subtle,
                        if ok { p.text_primary } else { p.text_muted },
                        name,
                    );
                };
                cap_pill(ui, caps.lan_ip.is_some(), "LAN");
                cap_pill(ui, caps.ble_peripheral, "BLE 5");
                cap_pill(ui, caps.wifi_direct, "Direct");
                cap_pill(ui, caps.wifi_aware, "Aware");
            });

            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!(
                    "本机 IP: {}  |  Tag: {}",
                    caps.lan_ip.as_deref().unwrap_or("无"),
                    if tag_hex.is_empty() {
                        "-"
                    } else {
                        &tag_hex[..tag_hex.len().min(8)]
                    }
                ))
                .size(11.0)
                .color(p.text_muted),
            );

            ui.add_space(6.0);
            if let Some(info) = wd_info {
                egui::Frame::none()
                    .fill(egui::Color32::from_rgba_unmultiplied(56, 189, 248, 22))
                    .stroke(egui::Stroke::new(1.0_f32, p.info))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(8.0))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new("Wi-Fi Direct 热点活跃中")
                                .size(12.0)
                                .strong()
                                .color(p.info),
                        );
                        ui.label(
                            egui::RichText::new(format!("SSID: {}", info.ssid))
                                .size(11.0)
                                .color(p.text_primary),
                        );
                        ui.label(
                            egui::RichText::new(format!("网关: {}:45890", info.host_ip))
                                .size(11.0)
                                .color(p.text_muted),
                        );
                    });
                ui.add_space(6.0);
                if ui
                    .add_sized([ui.available_width(), 28.0], egui::Button::new("关闭 Wi-Fi Direct"))
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::StopWifiDirect);
                    self.show_toast("已关闭 Wi-Fi Direct 热点");
                }
            } else {
                ui.label(
                    egui::RichText::new("非同局域网/移动数据时默认自动开启")
                        .size(10.5)
                        .color(p.text_muted),
                );
                ui.add_space(4.0);
                if ui
                    .add_sized(
                        [ui.available_width(), 30.0],
                        egui::Button::new("手动开启 Wi-Fi Direct 热点"),
                    )
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::StartWifiDirect);
                    self.show_toast("正在拉起 Wi-Fi Direct 临时热点...");
                }
            }
        });
    }

    fn render_main_area(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        let notif_count = self.shared.lock().unwrap().notifications.len();
        let chat_count = self.shared.lock().unwrap().chats.len();

        // 顶部现代标签导航栏
        ui.horizontal(|ui| {
            let tab_btn = |ui: &mut egui::Ui, active: bool, text: String| {
                let btn = egui::Button::new(
                    egui::RichText::new(text)
                        .size(13.5)
                        .strong()
                        .color(if active {
                            egui::Color32::WHITE
                        } else {
                            p.text_muted
                        }),
                )
                .fill(if active { p.accent } else { p.bg_card })
                .stroke(egui::Stroke::new(
                    1.0_f32,
                    if active { p.accent } else { p.border },
                ))
                .rounding(egui::Rounding::same(8.0));
                ui.add_sized([140.0, 34.0], btn)
            };

            if tab_btn(
                ui,
                self.active_tab == Tab::Notifications,
                format!("通知中心 ({})", notif_count),
            )
            .clicked()
            {
                self.active_tab = Tab::Notifications;
            }
            if tab_btn(
                ui,
                self.active_tab == Tab::Messages,
                format!("消息与文件 ({})", chat_count),
            )
            .clicked()
            {
                self.active_tab = Tab::Messages;
            }
            if tab_btn(ui, self.active_tab == Tab::Logs, "诊断日志".to_string()).clicked() {
                self.active_tab = Tab::Logs;
            }
        });

        ui.add_space(12.0);

        match self.active_tab {
            Tab::Notifications => self.render_notifications(ui, p),
            Tab::Messages => self.render_messages(ui, p),
            Tab::Logs => self.render_logs(ui, p),
        }
    }

    fn render_notifications(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.notif_search)
                    .hint_text("搜索应用、标题或正文...")
                    .desired_width(240.0),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(egui::RichText::new("清除全部通知").color(p.danger))
                    .clicked()
                {
                    let _ = self
                        .cmd_tx
                        .send(UiCommand::DismissNotification("*".to_string()));
                    self.shared.lock().unwrap().notifications.clear();
                    self.show_toast("已发送清除全部通知指令");
                }
            });
        });
        ui.add_space(10.0);

        let mut actions: Vec<UiCommand> = Vec::new();
        let mut remove_keys: Vec<String> = Vec::new();
        let query = self.notif_search.trim().to_lowercase();

        egui::ScrollArea::vertical().show(ui, |ui| {
            let mut g = self.shared.lock().unwrap();
            let visible_count = g
                .notifications
                .iter()
                .filter(|n| {
                    query.is_empty()
                        || n.app_name.to_lowercase().contains(&query)
                        || n.title.to_lowercase().contains(&query)
                        || n.text.to_lowercase().contains(&query)
                })
                .count();

            if visible_count == 0 {
                ui.add_space(80.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new("暂无活跃通知")
                            .size(16.0)
                            .strong()
                            .color(p.text_muted),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(
                            "手机收到新通知后将经 AES-256-GCM 实时推送至此处，支持直接回复与清除",
                        )
                        .size(12.0)
                        .color(p.text_muted),
                    );
                });
                return;
            }

            for item in g.notifications.iter_mut() {
                if !query.is_empty()
                    && !item.app_name.to_lowercase().contains(&query)
                    && !item.title.to_lowercase().contains(&query)
                    && !item.text.to_lowercase().contains(&query)
                {
                    continue;
                }

                card_frame(p).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // 应用首字彩色圆标
                        let (av_rect, _) =
                            ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::hover());
                        ui.painter()
                            .circle_filled(av_rect.center(), 17.0, avatar_color(&item.app_name));
                        let first_ch: String = item.app_name.chars().take(1).collect();
                        ui.painter().text(
                            av_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            first_ch,
                            egui::FontId::proportional(14.0),
                            egui::Color32::WHITE,
                        );

                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(&item.app_name)
                                        .size(12.0)
                                        .strong()
                                        .color(p.accent),
                                );
                                ui.label(
                                    egui::RichText::new(&item.received_time)
                                        .size(11.0)
                                        .color(p.text_muted),
                                );
                            });
                            ui.label(
                                egui::RichText::new(&item.title)
                                    .size(14.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                            if item.can_dismiss
                                && ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("清除").size(11.5).color(p.text_muted),
                                        )
                                        .fill(p.bg_card_subtle),
                                    )
                                    .clicked()
                            {
                                actions.push(UiCommand::DismissNotification(
                                    item.notif_key.clone(),
                                ));
                                remove_keys.push(item.notif_key.clone());
                            }
                        });
                    });

                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(&item.text)
                            .size(13.0)
                            .color(p.text_primary),
                    );

                    if item.can_reply {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut item.reply_draft)
                                    .hint_text("输入回复内容，回车直接发送至手机原应用...")
                                    .desired_width(ui.available_width() - 78.0),
                            );
                            let enter =
                                resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let reply_btn = egui::Button::new(
                                egui::RichText::new("回复").color(egui::Color32::WHITE),
                            )
                            .fill(p.accent);
                            if (ui.add_sized([68.0, 28.0], reply_btn).clicked() || enter)
                                && !item.reply_draft.trim().is_empty()
                            {
                                actions.push(UiCommand::ReplyNotification {
                                    notif_key: item.notif_key.clone(),
                                    reply_text: item.reply_draft.trim().to_string(),
                                });
                                item.reply_draft.clear();
                            }
                        });
                    }
                });
                ui.add_space(8.0);
            }

            if !remove_keys.is_empty() {
                g.notifications
                    .retain(|n| !remove_keys.contains(&n.notif_key));
            }
        });

        for act in actions {
            if matches!(act, UiCommand::ReplyNotification { .. }) {
                self.show_toast("已加密发送回复");
            }
            let _ = self.cmd_tx.send(act);
        }
    }

    fn render_messages(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        let download_dir = self.shared.lock().unwrap().download_dir.clone();

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("支持将任意图片或文件直接拖入窗口加密发送")
                    .size(12.0)
                    .color(p.text_muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("打开接收目录").clicked() {
                    let _ = std::process::Command::new("explorer")
                        .arg(&download_dir)
                        .spawn();
                }
                if ui.button("选择文件发送").clicked() {
                    if let Some(path) = rfd::FileDialog::new().pick_file() {
                        let fname = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("文件")
                            .to_string();
                        let _ = self.cmd_tx.send(UiCommand::SendFile(path));
                        self.show_toast(format!("正在加密发送: {}", fname));
                    }
                }
            });
        });

        ui.add_space(8.0);

        // 对话消息流卡片区域
        let avail_h = (ui.available_height() - 62.0).max(160.0);
        egui::Frame::none()
            .fill(p.bg_card_subtle)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .rounding(egui::Rounding::same(12.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(avail_h)
                    .min_scrolled_height(avail_h)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        let g = self.shared.lock().unwrap();
                        if g.chats.is_empty() {
                            ui.add_space(60.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    egui::RichText::new("暂无互传消息")
                                        .size(15.0)
                                        .strong()
                                        .color(p.text_muted),
                                );
                                ui.label(
                                    egui::RichText::new("在下方输入文字，或直接拖入图片/文件开始加密互传")
                                        .size(12.0)
                                        .color(p.text_muted),
                                );
                            });
                            return;
                        }

                        for c in &g.chats {
                            let align = if c.from_pc {
                                egui::Layout::right_to_left(egui::Align::TOP)
                            } else {
                                egui::Layout::left_to_right(egui::Align::TOP)
                            };
                            ui.with_layout(align, |ui| {
                                let bubble_bg = if c.from_pc { p.bubble_pc } else { p.bubble_phone };
                                let txt_color = if c.from_pc {
                                    egui::Color32::WHITE
                                } else {
                                    p.text_primary
                                };
                                let meta_color = if c.from_pc {
                                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 180)
                                } else {
                                    p.text_muted
                                };

                                egui::Frame::none()
                                    .fill(bubble_bg)
                                    .rounding(egui::Rounding::same(12.0))
                                    .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                                    .show(ui, |ui| {
                                        ui.set_max_width(420.0);
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 3.0;
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "{} · {}",
                                                    c.sender, c.time
                                                ))
                                                .size(10.5)
                                                .color(meta_color),
                                            );
                                            ui.label(
                                                egui::RichText::new(&c.text)
                                                    .size(13.5)
                                                    .color(txt_color),
                                            );
                                        });
                                    });
                            });
                            ui.add_space(6.0);
                        }
                    });
            });

        ui.add_space(10.0);

        // 底部复合输入栏
        card_frame(p).inner_margin(egui::Margin::same(8.0)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.chat_input)
                        .hint_text("输入消息按回车发送（AES-256-GCM 端到端加密）...")
                        .frame(false)
                        .desired_width(ui.available_width() - 88.0),
                );
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let send_btn = egui::Button::new(
                    egui::RichText::new("发送")
                        .color(egui::Color32::WHITE)
                        .strong(),
                )
                .fill(p.accent);
                if (ui.add_sized([76.0, 30.0], send_btn).clicked() || enter)
                    && !self.chat_input.trim().is_empty()
                {
                    let txt = self.chat_input.trim().to_string();
                    self.chat_input.clear();
                    {
                        let mut g = self.shared.lock().unwrap();
                        let name = g.device_name.clone();
                        g.chats.push(ChatItem {
                            from_pc: true,
                            sender: name,
                            text: txt.clone(),
                            time: now_hms(),
                        });
                    }
                    let _ = self.cmd_tx.send(UiCommand::SendChat(txt));
                }
            });
        });
    }

    fn render_logs(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.log_filter, LogFilter::All, "全部日志");
            ui.selectable_value(&mut self.log_filter, LogFilter::Transport, "通道与加密");
            ui.selectable_value(&mut self.log_filter, LogFilter::Business, "通知与剪贴板");

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("清空").clicked() {
                    self.shared.lock().unwrap().logs.clear();
                }
                if ui.button("复制全部").clicked() {
                    let all: String = self
                        .shared
                        .lock()
                        .unwrap()
                        .logs
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("\n");
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(all);
                        self.show_toast("诊断日志已复制到剪贴板");
                    }
                }
            });
        });
        ui.add_space(8.0);

        egui::Frame::none()
            .fill(p.bg_card_subtle)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .rounding(egui::Rounding::same(10.0))
            .inner_margin(egui::Margin::same(12.0))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        let g = self.shared.lock().unwrap();
                        for line in &g.logs {
                            let keep = match self.log_filter {
                                LogFilter::All => true,
                                LogFilter::Transport => {
                                    line.contains("[BLE]")
                                        || line.contains("[LAN]")
                                        || line.contains("[TCP")
                                        || line.contains("[Wi-Fi Direct]")
                                        || line.contains("[按需后台]")
                                }
                                LogFilter::Business => {
                                    line.contains("[通知")
                                        || line.contains("[剪贴板")
                                        || line.contains("[消息")
                                        || line.contains("[文件")
                                }
                            };
                            if !keep {
                                continue;
                            }
                            let color = if line.contains("失败") || line.contains("拒绝") || line.contains("异常") {
                                p.danger
                            } else if line.contains("[Wi-Fi Direct]") {
                                p.info
                            } else if line.contains("完成 P-256") || line.contains("[通知") {
                                p.success
                            } else if line.contains("[BLE]") {
                                p.warning
                            } else {
                                p.text_primary
                            };
                            ui.label(
                                egui::RichText::new(line)
                                    .monospace()
                                    .size(12.0)
                                    .color(color),
                            );
                        }
                    });
            });
    }
}
