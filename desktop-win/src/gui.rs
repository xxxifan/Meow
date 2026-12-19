use crate::app_state::{ChatItem, SharedState, UiCommand, now_hms};
use eframe::egui;
use tokio::sync::mpsc::UnboundedSender;

#[derive(PartialEq)]
enum Tab {
    Notifications,
    Messages,
    Logs,
}

pub struct CrossSyncApp {
    shared: SharedState,
    cmd_tx: UnboundedSender<UiCommand>,
    active_tab: Tab,
    chat_input: String,
    notif_enabled: bool,
    clipboard_mode: String,
}

impl CrossSyncApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        shared: SharedState,
        cmd_tx: UnboundedSender<UiCommand>,
    ) -> Self {
        install_chinese_fonts(&cc.egui_ctx);
        configure_visuals(&cc.egui_ctx);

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
            chat_input: String::new(),
            notif_enabled,
            clipboard_mode,
        }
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

fn configure_visuals(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_rounding = egui::Rounding::same(10.0);
    visuals.widgets.noninteractive.rounding = egui::Rounding::same(8.0);
    visuals.widgets.inactive.rounding = egui::Rounding::same(8.0);
    visuals.widgets.hovered.rounding = egui::Rounding::same(8.0);
    visuals.widgets.active.rounding = egui::Rounding::same(8.0);
    ctx.set_visuals(visuals);
}

impl eframe::App for CrossSyncApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.cmd_tx.send(UiCommand::Shutdown);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 定时刷新 UI 以实时显示后台事件
        ctx.request_repaint_after(std::time::Duration::from_millis(200));

        // 顶部状态栏
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(6.0);
            let g = self.shared.lock().unwrap();
            ui.horizontal(|ui| {
                ui.heading("CrossSync 跨端低功耗互联");
                ui.separator();

                let (badge_color, badge_text) = match g.active_transport.as_str() {
                    "LAN" => (egui::Color32::from_rgb(46, 204, 113), "● 已连接 (局域网高速)"),
                    "WIFI_DIRECT" => (egui::Color32::from_rgb(52, 152, 219), "● 已连接 (Wi-Fi Direct)"),
                    "BLE" => (egui::Color32::from_rgb(241, 196, 15), "● 已连接 (BLE 低功耗)"),
                    _ if g.wake_beacon_active => (egui::Color32::from_rgb(155, 89, 182), "◐ 唤醒广播中 (等手机上线)"),
                    _ => (egui::Color32::from_rgb(149, 165, 166), "○ 待机休眠"),
                };
                ui.colored_label(badge_color, egui::RichText::new(badge_text).strong());

                ui.separator();
                if g.e2ee_established {
                    ui.colored_label(
                        egui::Color32::from_rgb(46, 204, 113),
                        "🔒 E2EE: P-256 + AES-256-GCM",
                    );
                } else {
                    ui.label("🔓 等待加密握手");
                }

                if let Some(peer) = &g.peer_name {
                    ui.separator();
                    ui.label(format!("📱 {}", peer));
                }
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!(
                    "能力探测: {} | 滚动标签: {}",
                    g.capabilities.summary_line(),
                    if g.rolling_tag_hex.is_empty() {
                        "-"
                    } else {
                        &g.rolling_tag_hex
                    }
                ))
                .small()
                .weak(),
            );
            ui.add_space(6.0);
        });

        // 左侧按需后台与通道控制栏
        egui::SidePanel::left("control_panel")
            .resizable(false)
            .min_width(245.0)
            .show(ctx, |ui| {
                ui.add_space(8.0);
                ui.label(egui::RichText::new("按需后台控制").strong().size(15.0));
                ui.add_space(4.0);

                let wake_active = self.shared.lock().unwrap().wake_beacon_active;
                if ui
                    .add_sized(
                        [225.0, 34.0],
                        egui::Button::new(if wake_active {
                            "📡 刷新 / 持续唤醒手机"
                        } else {
                            "▶ 开启唤醒（激活手机后台）"
                        }),
                    )
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::StartWake);
                }

                ui.add_space(4.0);
                if ui
                    .add_sized([225.0, 32.0], egui::Button::new("🌙 休眠手机（L1 零驻留）"))
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::SleepPhone);
                }

                ui.add_space(4.0);
                if ui
                    .add_sized([225.0, 30.0], egui::Button::new("⏹ 彻底关闭手机（L2）"))
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::StopPhone);
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(egui::RichText::new("按需功能开关").strong().size(15.0));
                ui.add_space(4.0);

                if ui
                    .checkbox(&mut self.notif_enabled, "同步手机通知（含回复/清除）")
                    .changed()
                {
                    let mut feat = self.shared.lock().unwrap().features.clone();
                    feat.notifications_mode = if self.notif_enabled {
                        "INTERACTIVE".to_string()
                    } else {
                        "OFF".to_string()
                    };
                    let _ = self.cmd_tx.send(UiCommand::UpdateFeatures(feat));
                }

                ui.add_space(6.0);
                ui.label("剪贴板同步模式:");
                let mut clip_changed = false;
                ui.horizontal(|ui| {
                    clip_changed |= ui
                        .radio_value(&mut self.clipboard_mode, "OFF".to_string(), "关闭")
                        .changed();
                    clip_changed |= ui
                        .radio_value(&mut self.clipboard_mode, "ON_DEMAND".to_string(), "按需")
                        .changed();
                    clip_changed |= ui
                        .radio_value(&mut self.clipboard_mode, "AUTO_SESSION".to_string(), "临时自动")
                        .changed();
                });
                if clip_changed {
                    let mut feat = self.shared.lock().unwrap().features.clone();
                    feat.clipboard_mode = self.clipboard_mode.clone();
                    feat.clipboard_lease_sec = if self.clipboard_mode == "AUTO_SESSION" {
                        1800
                    } else {
                        0
                    };
                    let _ = self.cmd_tx.send(UiCommand::UpdateFeatures(feat));
                }

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("📋 拉取手机剪贴板").clicked() {
                        let _ = self.cmd_tx.send(UiCommand::PullClipboard);
                    }
                    if ui.button("📤 推送电脑剪贴板").clicked() {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            if let Ok(txt) = cb.get_text() {
                                if !txt.is_empty() {
                                    let _ = self.cmd_tx.send(UiCommand::PushClipboard(txt));
                                }
                            }
                        }
                    }
                });

                let last_clip = self.shared.lock().unwrap().last_clipboard_from_phone.clone();
                if !last_clip.is_empty() {
                    ui.add_space(4.0);
                    ui.group(|ui| {
                        ui.label(egui::RichText::new("最近拉取:").small().weak());
                        ui.label(egui::RichText::new(last_clip).small());
                    });
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(egui::RichText::new("Wi-Fi Direct 离线直连").strong().size(15.0));
                ui.label(
                    egui::RichText::new("非同局域网/移动数据时默认自动启用")
                        .small()
                        .weak(),
                );
                ui.add_space(4.0);

                let wd_info = self.shared.lock().unwrap().wifi_direct.clone();
                if let Some(info) = wd_info {
                    ui.group(|ui| {
                        ui.colored_label(
                            egui::Color32::from_rgb(52, 152, 219),
                            "● 热点已启动 (WPA2)",
                        );
                        ui.label(egui::RichText::new(format!("SSID: {}", info.ssid)).small());
                        ui.label(egui::RichText::new(format!("IP: {}", info.host_ip)).small());
                    });
                    if ui
                        .add_sized([225.0, 28.0], egui::Button::new("关闭 Wi-Fi Direct 热点"))
                        .clicked()
                    {
                        let _ = self.cmd_tx.send(UiCommand::StopWifiDirect);
                    }
                } else if ui
                    .add_sized([225.0, 28.0], egui::Button::new("📶 手动开启 Wi-Fi Direct"))
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::StartWifiDirect);
                }
            });

        // 右侧主工作区
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                let notif_count = self.shared.lock().unwrap().notifications.len();
                ui.selectable_value(
                    &mut self.active_tab,
                    Tab::Notifications,
                    format!("🔔 通知中心 ({})", notif_count),
                );
                ui.selectable_value(&mut self.active_tab, Tab::Messages, "💬 消息与文件互传");
                ui.selectable_value(&mut self.active_tab, Tab::Logs, "🛠 实时诊断日志");
            });
            ui.separator();

            match self.active_tab {
                Tab::Notifications => self.render_notifications(ui),
                Tab::Messages => self.render_messages(ui),
                Tab::Logs => self.render_logs(ui),
            }
        });
    }
}

impl CrossSyncApp {
    fn render_notifications(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("实时同步来自 Android 的通知，支持直接回复与双向清除：");
            if ui.button("🗑 清除全部通知").clicked() {
                let _ = self
                    .cmd_tx
                    .send(UiCommand::DismissNotification("*".to_string()));
                self.shared.lock().unwrap().notifications.clear();
            }
        });
        ui.add_space(6.0);

        let mut actions: Vec<UiCommand> = Vec::new();
        let mut remove_keys: Vec<String> = Vec::new();

        egui::ScrollArea::vertical().show(ui, |ui| {
            let mut g = self.shared.lock().unwrap();
            if g.notifications.is_empty() {
                ui.add_space(40.0);
                ui.centered_and_justified(|ui| {
                    ui.label(egui::RichText::new("暂无活跃通知（手机收到新通知后将加密推送至此）").weak());
                });
                return;
            }

            for item in g.notifications.iter_mut() {
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("[{}] {}", item.app_name, item.title))
                                    .strong(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if item.can_dismiss && ui.small_button("✖ 清除").clicked() {
                                        actions.push(UiCommand::DismissNotification(
                                            item.notif_key.clone(),
                                        ));
                                        remove_keys.push(item.notif_key.clone());
                                    }
                                    ui.label(egui::RichText::new(&item.received_time).small().weak());
                                },
                            );
                        });
                        ui.label(&item.text);

                        if item.can_reply {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut item.reply_draft)
                                        .hint_text("输入回复内容直接发送至手机原应用...")
                                        .desired_width(ui.available_width() - 80.0),
                                );
                                let enter = resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                if (ui.button("回复").clicked() || enter)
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
                ui.add_space(6.0);
            }

            if !remove_keys.is_empty() {
                g.notifications
                    .retain(|n| !remove_keys.contains(&n.notif_key));
            }
        });

        for act in actions {
            let _ = self.cmd_tx.send(act);
        }
    }

    fn render_messages(&mut self, ui: &mut egui::Ui) {
        let download_dir = self.shared.lock().unwrap().download_dir.clone();
        ui.horizontal(|ui| {
            if ui.button("📎 选择图片 / 文件加密发送").clicked() {
                if let Some(path) = rfd::FileDialog::new().pick_file() {
                    let _ = self.cmd_tx.send(UiCommand::SendFile(path));
                }
            }
            if ui.button("📂 打开接收目录").clicked() {
                let _ = std::process::Command::new("explorer").arg(&download_dir).spawn();
            }
        });
        ui.add_space(6.0);

        let avail_h = ui.available_height() - 48.0;
        egui::ScrollArea::vertical()
            .max_height(avail_h.max(120.0))
            .stick_to_bottom(true)
            .show(ui, |ui| {
                let g = self.shared.lock().unwrap();
                for c in &g.chats {
                    egui::Frame::group(ui.style())
                        .inner_margin(egui::Margin::same(8.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let label = if c.from_pc {
                                    egui::RichText::new(format!("💻 {}", c.sender))
                                        .color(egui::Color32::from_rgb(100, 181, 246))
                                        .strong()
                                } else {
                                    egui::RichText::new(format!("📱 {}", c.sender))
                                        .color(egui::Color32::from_rgb(129, 199, 132))
                                        .strong()
                                };
                                ui.label(label);
                                ui.label(egui::RichText::new(&c.time).small().weak());
                            });
                            ui.label(&c.text);
                        });
                    ui.add_space(4.0);
                }
            });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.chat_input)
                    .hint_text("输入加密消息发送到手机...")
                    .desired_width(ui.available_width() - 80.0),
            );
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("发送").clicked() || enter) && !self.chat_input.trim().is_empty() {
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
    }

    fn render_logs(&self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .show(ui, |ui| {
                let g = self.shared.lock().unwrap();
                for line in &g.logs {
                    ui.label(egui::RichText::new(line).monospace().size(12.0));
                }
            });
    }
}
