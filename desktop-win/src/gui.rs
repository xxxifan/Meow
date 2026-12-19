use crate::app_state::{now_hms, ChatItem, SharedState, UiCommand};
use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

#[derive(PartialEq, Copy, Clone)]
enum NavPage {
    Notifications,
    Messages,
    Settings,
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

const BASE_WINDOW_W: f32 = 1240.0;
const BASE_WINDOW_H: f32 = 800.0;

/// 读取 Windows 系统当前主屏 DPI 缩放倍率（1.0 = 100%, 1.25 = 125%, 1.5 = 150% ...）
pub fn query_windows_system_scale() -> f32 {
    unsafe {
        let dpi = windows::Win32::UI::HiDpi::GetDpiForSystem();
        if dpi >= 72 && dpi <= 480 {
            (dpi as f32) / 96.0
        } else {
            1.0
        }
    }
}

/// 读取主屏物理分辨率（用于防止放大后窗口超出屏幕工作区）
fn query_primary_screen_px() -> (f32, f32) {
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
        let w = GetSystemMetrics(SM_CXSCREEN).max(1024) as f32;
        let h = GetSystemMetrics(SM_CYSCREEN).max(720) as f32;
        (w, h)
    }
}

/// 按系统显示倍率与用户手动倍率计算合适的初始逻辑窗口大小（确保放大内容时窗口也随之增大且不溢出屏幕）
pub fn compute_initial_window_size(manual_scale: Option<f32>) -> (f32, f32) {
    let sys_scale = query_windows_system_scale().max(0.5);
    let zoom = match manual_scale {
        None => 1.0,
        Some(target) => (target / sys_scale).clamp(0.75, 2.5),
    };
    // 在 2K/4K 等宽裕屏幕上，默认给足舒展空间；同时当系统倍率 > 1.0 或手动放大时等比联动
    let (screen_w_px, screen_h_px) = query_primary_screen_px();
    let max_logical_w = (screen_w_px / sys_scale) * 0.88;
    let max_logical_h = (screen_h_px / sys_scale) * 0.86;

    // 逻辑窗口尺寸随 zoom 等比放大，同时随系统倍率微调保证高分屏不局促
    let desired_w = (BASE_WINDOW_W * zoom).min(max_logical_w).max(920.0);
    let desired_h = (BASE_WINDOW_H * zoom).min(max_logical_h).max(600.0);
    (desired_w, desired_h)
}

pub struct CrossSyncApp {
    shared: SharedState,
    cmd_tx: UnboundedSender<UiCommand>,
    allow_real_exit: Arc<AtomicBool>,
    active_page: NavPage,
    chat_input: String,
    notif_search: String,
    notif_enabled: bool,
    clipboard_mode: String,
    show_advanced_logs: bool,
    toast_msg: Option<(String, std::time::Instant)>,
    was_focused: bool,
    auto_wake_at: Option<std::time::Instant>,
    last_manual_pause_at: Option<std::time::Instant>,
    last_applied_scale: Option<f32>,
    last_native_dpi: f32,
}

impl CrossSyncApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        shared: SharedState,
        cmd_tx: UnboundedSender<UiCommand>,
        allow_real_exit: Arc<AtomicBool>,
    ) -> Self {
        install_chinese_fonts(&cc.egui_ctx);

        let (dark_mode, manual_scale, notif_enabled, clipboard_mode) = {
            let g = shared.lock().unwrap();
            (
                g.config.dark_mode,
                g.config.manual_scale,
                g.features.notifications_mode != "OFF",
                g.features.clipboard_mode.clone(),
            )
        };

        apply_theme(&cc.egui_ctx, dark_mode);
        apply_dpi_scale(&cc.egui_ctx, manual_scale);

        let native_dpi = cc
            .egui_ctx
            .native_pixels_per_point()
            .unwrap_or_else(query_windows_system_scale);

        Self {
            shared,
            cmd_tx,
            allow_real_exit,
            active_page: NavPage::Notifications,
            chat_input: String::new(),
            notif_search: String::new(),
            notif_enabled,
            clipboard_mode,
            show_advanced_logs: false,
            toast_msg: None,
            was_focused: true,
            auto_wake_at: None,
            last_manual_pause_at: None,
            last_applied_scale: manual_scale,
            last_native_dpi: native_dpi,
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

fn apply_dpi_scale(ctx: &egui::Context, manual_scale: Option<f32>) -> f32 {
    let native = ctx
        .native_pixels_per_point()
        .unwrap_or_else(query_windows_system_scale)
        .max(0.5_f32);
    let zoom = match manual_scale {
        None => 1.0_f32,
        Some(target_scale) => (target_scale / native).clamp(0.6_f32, 2.5_f32),
    };
    ctx.set_zoom_factor(zoom);
    zoom
}

fn resize_window_for_scale(ctx: &egui::Context, manual_scale: Option<f32>) {
    let zoom = apply_dpi_scale(ctx, manual_scale);
    let native = ctx
        .native_pixels_per_point()
        .unwrap_or_else(query_windows_system_scale)
        .max(0.5_f32);
    let (screen_w_px, screen_h_px) = query_primary_screen_px();
    let max_w = (screen_w_px / native) * 0.88;
    let max_h = (screen_h_px / native) * 0.86;
    let w = (BASE_WINDOW_W * zoom).min(max_w).max(920.0);
    let h = (BASE_WINDOW_H * zoom).min(max_h).max(600.0);
    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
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

fn pill_badge(
    ui: &mut egui::Ui,
    dot_color: Option<egui::Color32>,
    bg: egui::Color32,
    fg: egui::Color32,
    text: &str,
) {
    egui::Frame::none()
        .fill(bg)
        .rounding(egui::Rounding::same(99.0))
        .inner_margin(egui::Margin::symmetric(10.0, 4.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if let Some(c) = dot_color {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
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
    let hash = name
        .bytes()
        .fold(0usize, |acc, b| acc.wrapping_add(b as usize));
    palette[hash % palette.len()]
}

impl eframe::App for CrossSyncApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.cmd_tx.send(UiCommand::Shutdown);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(std::time::Duration::from_millis(160));

        // 拦截关闭窗口：若开启了最小化到托盘且不是从托盘选“退出”，则隐藏到托盘继续收通知
        if ctx.input(|i| i.viewport().close_requested()) {
            let minimize = self.shared.lock().unwrap().config.minimize_to_tray;
            if minimize && !self.allow_real_exit.load(Ordering::SeqCst) {
                self.was_focused = false;
                self.auto_wake_at = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                return;
            }
        }

        // 窗口恢复前台焦点时，若当前处于断开/暂停态，延迟 1 秒自动开启连接（让用户看清状态变化）
        let is_focused = ctx.input(|i| i.viewport().focused).unwrap_or(false);
        if is_focused && !self.was_focused {
            let (disconnected, wake_active, pending_off) = {
                let g = self.shared.lock().unwrap();
                (
                    g.active_transport == "NONE",
                    g.wake_beacon_active,
                    g.pending_deep_off,
                )
            };
            let recently_paused = self
                .last_manual_pause_at
                .map(|t| t.elapsed() < std::time::Duration::from_secs(2))
                .unwrap_or(false);
            if disconnected && !wake_active && !pending_off && !recently_paused {
                self.auto_wake_at =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(1));
                self.show_toast("窗口已恢复，1 秒后自动连接手机...");
            }
        }
        self.was_focused = is_focused;

        if let Some(target_at) = self.auto_wake_at {
            if std::time::Instant::now() >= target_at {
                self.auto_wake_at = None;
                let should_wake = {
                    let g = self.shared.lock().unwrap();
                    g.active_transport == "NONE" && !g.wake_beacon_active && !g.pending_deep_off
                };
                if should_wake {
                    let _ = self.cmd_tx.send(UiCommand::StartWake);
                    self.show_toast("已自动开启唤醒连接");
                }
            }
        }

        let (dark_mode, manual_scale) = {
            let g = self.shared.lock().unwrap();
            (g.config.dark_mode, g.config.manual_scale)
        };
        // 监听系统显示倍率变化（如系统修改缩放比例或跨不同 DPI 屏幕拖动）并自动同步窗口大小
        let current_native = ctx
            .native_pixels_per_point()
            .unwrap_or_else(query_windows_system_scale);
        if (current_native - self.last_native_dpi).abs() > 0.01
            || manual_scale != self.last_applied_scale
        {
            self.last_native_dpi = current_native;
            self.last_applied_scale = manual_scale;
            resize_window_for_scale(ctx, manual_scale);
        } else {
            apply_dpi_scale(ctx, manual_scale);
        }

        let p = if dark_mode {
            ThemePalette::dark()
        } else {
            ThemePalette::light()
        };

        // 全窗口拖放文件加密发送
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
                    self.show_toast(format!("正在加密发送: {}", fname));
                    self.active_page = NavPage::Messages;
                }
            }
        }

        // 顶部状态栏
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
                            egui::RichText::new("跨端低功耗加密互联")
                                .size(11.0)
                                .color(p.text_muted),
                        );
                    });

                    ui.add_space(14.0);

                    let (dot, bg, fg, label) = match transport.as_str() {
                        "LAN" => (
                            p.success,
                            egui::Color32::from_rgba_unmultiplied(34, 197, 94, 30),
                            p.success,
                            "已连接 · 局域网",
                        ),
                        "WIFI_DIRECT" => (
                            p.info,
                            egui::Color32::from_rgba_unmultiplied(56, 189, 248, 30),
                            p.info,
                            "已连接 · 无线直连",
                        ),
                        "BLE" => (
                            p.warning,
                            egui::Color32::from_rgba_unmultiplied(245, 158, 11, 30),
                            p.warning,
                            "已连接 · 低功耗蓝牙",
                        ),
                        _ if pending_deep_off => (
                            p.danger,
                            egui::Color32::from_rgba_unmultiplied(239, 68, 68, 30),
                            p.danger,
                            "正在停止手机后台待机...",
                        ),
                        _ if wake_active => (
                            p.accent,
                            p.accent_soft,
                            p.accent,
                            "正在等待手机上线",
                        ),
                        _ => (p.text_muted, p.bg_card, p.text_muted, "已暂停连接"),
                    };
                    pill_badge(ui, Some(dot), bg, fg, label);

                    if e2ee {
                        pill_badge(
                            ui,
                            None,
                            egui::Color32::from_rgba_unmultiplied(34, 197, 94, 24),
                            p.success,
                            "端到端加密",
                        );
                    }

                    if let Some(peer) = peer_name {
                        pill_badge(ui, None, p.bg_card, p.text_primary, &peer);
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button("隐藏到托盘")
                            .on_hover_text("后台常驻托盘，手机来通知时仍在右下角弹窗提醒")
                            .clicked()
                        {
                            self.was_focused = false;
                            self.auto_wake_at = None;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                        }
                        let theme_label = if dark_mode { "浅色" } else { "深色" };
                        if ui.button(theme_label).clicked() {
                            let new_dark = !dark_mode;
                            {
                                let mut g = self.shared.lock().unwrap();
                                g.config.dark_mode = new_dark;
                                g.config.save();
                            }
                            apply_theme(ctx, new_dark);
                        }
                        if let Some((msg, ts)) = &self.toast_msg {
                            if ts.elapsed().as_secs() < 4 {
                                pill_badge(ui, None, p.accent_soft, p.accent, msg);
                            }
                        }
                    });
                });
            });

        // 左侧产品导航栏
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

        // 主内容区
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.bg_app)
                    .inner_margin(egui::Margin::same(18.0)),
            )
            .show(ctx, |ui| match self.active_page {
                NavPage::Notifications => self.render_notifications(ui, &p),
                NavPage::Messages => self.render_messages(ui, &p),
                NavPage::Settings => self.render_settings(ui, ctx, &p),
            });

        // 拖放文件悬停遮罩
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
            painter.rect_stroke(
                screen.shrink(48.0),
                egui::Rounding::same(16.0),
                egui::Stroke::new(2.5_f32, p.accent),
            );
            painter.text(
                screen.center(),
                egui::Align2::CENTER_CENTER,
                "松开鼠标，加密发送文件至手机",
                egui::FontId::proportional(20.0),
                egui::Color32::WHITE,
            );
        }
    }
}

impl CrossSyncApp {
    fn render_sidebar(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        let (connected, wake_active, peer_name, notif_count, chat_count, last_clip) = {
            let g = self.shared.lock().unwrap();
            (
                g.active_transport != "NONE",
                g.wake_beacon_active,
                g.peer_name.clone(),
                g.notifications.len(),
                g.chats.len(),
                g.last_clipboard_from_phone.clone(),
            )
        };

        // 1. 设备连接主控卡（无开发术语）
        card_frame(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                let (dot_r, _) =
                    ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                let dot_c = if connected {
                    p.success
                } else if wake_active {
                    p.accent
                } else {
                    p.text_muted
                };
                ui.painter().circle_filled(dot_r.center(), 5.0, dot_c);
                ui.label(
                    egui::RichText::new(peer_name.as_deref().unwrap_or("我的 Android 手机"))
                        .size(14.0)
                        .strong()
                        .color(p.text_primary),
                );
            });
            ui.add_space(2.0);
            let sub = if connected {
                "实时同步中 · 退出或暂停即自动省电"
            } else if wake_active {
                "正在自动唤醒附近手机..."
            } else {
                "连接已暂停，手机处于零驻留待机"
            };
            ui.label(egui::RichText::new(sub).size(11.0).color(p.text_muted));
            ui.add_space(10.0);

            if connected || wake_active {
                let pause_btn = egui::Button::new(
                    egui::RichText::new("暂停连接（手机自动省电）")
                        .color(p.text_primary)
                        .strong(),
                )
                .fill(p.bg_card_subtle)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .rounding(egui::Rounding::same(8.0));
                if ui
                    .add_sized([ui.available_width(), 34.0], pause_btn)
                    .clicked()
                {
                    self.auto_wake_at = None;
                    self.last_manual_pause_at = Some(std::time::Instant::now());
                    let _ = self.cmd_tx.send(UiCommand::SleepPhone);
                    self.show_toast("已暂停连接，手机已退回省电待机");
                }
            } else {
                let conn_btn = egui::Button::new(
                    egui::RichText::new("连接手机")
                        .color(egui::Color32::WHITE)
                        .strong(),
                )
                .fill(p.accent)
                .rounding(egui::Rounding::same(8.0));
                if ui
                    .add_sized([ui.available_width(), 36.0], conn_btn)
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::StartWake);
                    self.show_toast("正在自动唤醒并连接手机...");
                }
            }
        });

        ui.add_space(12.0);

        // 2. 主导航菜单
        let nav_item = |ui: &mut egui::Ui, active: bool, title: &str, badge: Option<usize>| {
            let label = match badge {
                Some(n) if n > 0 => format!("{}  ({})", title, n),
                _ => title.to_string(),
            };
            let btn = egui::Button::new(
                egui::RichText::new(label)
                    .size(13.5)
                    .strong()
                    .color(if active {
                        egui::Color32::WHITE
                    } else {
                        p.text_primary
                    }),
            )
            .fill(if active { p.accent } else { egui::Color32::TRANSPARENT })
            .stroke(egui::Stroke::NONE)
            .rounding(egui::Rounding::same(8.0));
            ui.add_sized([ui.available_width(), 36.0], btn)
        };

        if nav_item(
            ui,
            self.active_page == NavPage::Notifications,
            "手机通知",
            Some(notif_count),
        )
        .clicked()
        {
            self.active_page = NavPage::Notifications;
        }
        if nav_item(
            ui,
            self.active_page == NavPage::Messages,
            "消息与文件",
            Some(chat_count),
        )
        .clicked()
        {
            self.active_page = NavPage::Messages;
        }
        if nav_item(ui, self.active_page == NavPage::Settings, "偏好设置", None).clicked() {
            self.active_page = NavPage::Settings;
        }

        ui.add_space(14.0);

        // 3. 快捷同步控制卡
        card_frame(p).show(ui, |ui| {
            ui.label(
                egui::RichText::new("快捷同步")
                    .size(13.0)
                    .strong()
                    .color(p.text_primary),
            );
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("同步手机通知")
                        .size(12.5)
                        .color(p.text_primary),
                );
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
                            "已开启通知同步"
                        } else {
                            "已暂停手机通知同步"
                        });
                    }
                });
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.label(
                egui::RichText::new("剪贴板同步")
                    .size(12.5)
                    .color(p.text_primary),
            );
            ui.add_space(4.0);
            let modes = [("OFF", "关闭"), ("ON_DEMAND", "按需"), ("AUTO_SESSION", "自动")];
            ui.columns(3, |cols| {
                for (i, (val, label)) in modes.iter().enumerate() {
                    let selected = self.clipboard_mode == *val;
                    let btn = egui::Button::new(
                        egui::RichText::new(*label)
                            .size(11.5)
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
                        .add_sized([cols[i].available_width(), 27.0], btn)
                        .clicked()
                        && !selected
                    {
                        self.clipboard_mode = (*val).to_string();
                        let mut feat = self.shared.lock().unwrap().features.clone();
                        feat.clipboard_mode = self.clipboard_mode.clone();
                        feat.clipboard_lease_sec = if *val == "AUTO_SESSION" { 1800 } else { 0 };
                        let _ = self.cmd_tx.send(UiCommand::UpdateFeatures(feat));
                        self.show_toast(format!("剪贴板模式: {}", label));
                    }
                }
            });

            ui.add_space(6.0);
            ui.columns(2, |cols| {
                let w = cols[0].available_width();
                if cols[0]
                    .add_sized([w, 29.0], egui::Button::new("拉取手机"))
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::PullClipboard);
                    self.show_toast("正在拉取手机剪贴板...");
                }
                let w2 = cols[1].available_width();
                if cols[1]
                    .add_sized([w2, 29.0], egui::Button::new("推送电脑"))
                    .clicked()
                {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        if let Ok(txt) = cb.get_text() {
                            if !txt.is_empty() {
                                let _ = self.cmd_tx.send(UiCommand::PushClipboard(txt));
                                self.show_toast("已同步到手机剪贴板");
                            } else {
                                self.show_toast("电脑剪贴板为空");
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
                        let preview: String = last_clip.chars().take(42).collect();
                        let suffix = if last_clip.chars().count() > 42 {
                            "..."
                        } else {
                            ""
                        };
                        ui.label(
                            egui::RichText::new(format!("{}{}", preview, suffix))
                                .size(11.0)
                                .color(p.text_muted),
                        )
                        .on_hover_text(&last_clip);
                    });
            }
        });
    }

    fn render_notifications(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        ui.horizontal(|ui| {
            ui.heading(
                egui::RichText::new("手机通知")
                    .size(18.0)
                    .strong()
                    .color(p.text_primary),
            );
            ui.add_space(12.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.notif_search)
                    .hint_text("搜索应用或内容...")
                    .desired_width(220.0),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(egui::RichText::new("全部清除").color(p.danger))
                    .clicked()
                {
                    let _ = self
                        .cmd_tx
                        .send(UiCommand::DismissNotification("*".to_string()));
                    self.shared.lock().unwrap().notifications.clear();
                    self.show_toast("已清除全部通知");
                }
            });
        });
        ui.add_space(12.0);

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
                ui.add_space(90.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new("暂无新通知")
                            .size(16.0)
                            .strong()
                            .color(p.text_muted),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(
                            "手机收到通知后会实时加密同步至此，最小化到托盘时也会在右下角弹窗提醒",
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
                                            egui::RichText::new("清除")
                                                .size(11.5)
                                                .color(p.text_muted),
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
                                    .hint_text("输入回复内容，回车直接发送到手机...")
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
                self.show_toast("回复已加密发送");
            }
            let _ = self.cmd_tx.send(act);
        }
    }

    fn render_messages(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        let download_dir = self.shared.lock().unwrap().download_dir.clone();

        ui.horizontal(|ui| {
            ui.heading(
                egui::RichText::new("消息与文件")
                    .size(18.0)
                    .strong()
                    .color(p.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("打开接收文件夹").clicked() {
                    let _ = std::process::Command::new("explorer")
                        .arg(&download_dir)
                        .spawn();
                }
                if ui.button("发送图片 / 文件").clicked() {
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

        ui.add_space(10.0);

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
                            ui.add_space(70.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    egui::RichText::new("开始跨端互传")
                                        .size(15.5)
                                        .strong()
                                        .color(p.text_muted),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(
                                        "在下方输入文本消息，或直接把图片、文档拖入窗口即可加密发给手机",
                                    )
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
                                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 185)
                                } else {
                                    p.text_muted
                                };

                                egui::Frame::none()
                                    .fill(bubble_bg)
                                    .rounding(egui::Rounding::same(12.0))
                                    .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                                    .show(ui, |ui| {
                                        ui.set_max_width(430.0);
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

        card_frame(p)
            .inner_margin(egui::Margin::same(8.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.chat_input)
                            .hint_text("输入消息按回车发送，或直接拖入文件...")
                            .frame(false)
                            .desired_width(ui.available_width() - 88.0),
                    );
                    let enter =
                        resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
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

    fn render_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &ThemePalette) {
        ui.heading(
            egui::RichText::new("偏好设置")
                .size(18.0)
                .strong()
                .color(p.text_primary),
        );
        ui.add_space(12.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            // 1. 界面缩放与外观
            card_frame(p).show(ui, |ui| {
                ui.label(
                    egui::RichText::new("界面显示与缩放倍率")
                        .size(14.0)
                        .strong()
                        .color(p.text_primary),
                );
                let native_dpi = ctx
                    .native_pixels_per_point()
                    .or_else(|| Some(query_windows_system_scale()));
                let dpi_hint = match native_dpi {
                    Some(v) => format!(
                        "当前已识别 Windows 显示倍率: {:.0}%（切换倍率时窗口大小也会同步联动）",
                        v * 100.0
                    ),
                    None => "未读取到系统 DPI，建议下方手动选择合适倍率".to_string(),
                };
                ui.label(egui::RichText::new(dpi_hint).size(11.5).color(p.text_muted));
                ui.add_space(8.0);

                let current_manual = self.shared.lock().unwrap().config.manual_scale;
                let choices: [(Option<f32>, &str); 6] = [
                    (None, "跟随系统"),
                    (Some(1.0), "100%"),
                    (Some(1.25), "125%"),
                    (Some(1.5), "150%"),
                    (Some(1.75), "175%"),
                    (Some(2.0), "200%"),
                ];
                ui.horizontal_wrapped(|ui| {
                    for (opt, label) in choices {
                        let selected = match (current_manual, opt) {
                            (None, None) => true,
                            (Some(a), Some(b)) => (a - b).abs() < 0.01,
                            _ => false,
                        };
                        let btn = egui::Button::new(
                            egui::RichText::new(label)
                                .color(if selected {
                                    egui::Color32::WHITE
                                } else {
                                    p.text_primary
                                })
                                .strong(),
                        )
                        .fill(if selected { p.accent } else { p.bg_card_subtle });
                        if ui.add_sized([76.0, 30.0], btn).clicked() && !selected {
                            {
                                let mut g = self.shared.lock().unwrap();
                                g.config.manual_scale = opt;
                                g.config.save();
                            }
                            self.last_applied_scale = opt;
                            resize_window_for_scale(ctx, opt);
                            self.show_toast(format!("界面与窗口缩放已设为: {}", label));
                        }
                    }
                });
            });

            ui.add_space(10.0);

            // 2. 托盘常驻与通知提醒
            card_frame(p).show(ui, |ui| {
                ui.label(
                    egui::RichText::new("桌面集成与提醒")
                        .size(14.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.add_space(8.0);

                let (mut min_tray, mut native_toast, mut auto_wfd) = {
                    let g = self.shared.lock().unwrap();
                    (
                        g.config.minimize_to_tray,
                        g.config.native_toast_enabled,
                        g.config.auto_wifi_direct,
                    )
                };

                let mut changed = false;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label("关闭窗口时最小化到系统托盘");
                        ui.label(
                            egui::RichText::new("保持静默接收手机通知，右键托盘图标可彻底退出")
                                .size(11.0)
                                .color(p.text_muted),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        changed |= toggle_switch(ui, &mut min_tray, p).changed();
                    });
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label("Windows 右下角原生弹窗提醒");
                        ui.label(
                            egui::RichText::new("收到手机通知时弹出系统横幅，支持在弹窗内直接回复")
                                .size(11.0)
                                .color(p.text_muted),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        changed |= toggle_switch(ui, &mut native_toast, p).changed();
                    });
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label("非同局域网自动启用无线直连（Wi-Fi Direct）");
                        ui.label(
                            egui::RichText::new("手机使用移动数据或处于不同路由器时，自动建立加密直连")
                                .size(11.0)
                                .color(p.text_muted),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        changed |= toggle_switch(ui, &mut auto_wfd, p).changed();
                    });
                });

                if changed {
                    let mut g = self.shared.lock().unwrap();
                    g.config.minimize_to_tray = min_tray;
                    g.config.native_toast_enabled = native_toast;
                    g.config.auto_wifi_direct = auto_wfd;
                    g.config.save();
                }
            });

            ui.add_space(10.0);

            // 3. 设备电源与安全管理
            card_frame(p).show(ui, |ui| {
                ui.label(
                    egui::RichText::new("连接与省电管理")
                        .size(14.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.add_space(6.0);

                let (caps_line, wd_info, dl_dir) = {
                    let g = self.shared.lock().unwrap();
                    (
                        g.capabilities.summary_line(),
                        g.wifi_direct.clone(),
                        g.download_dir.clone(),
                    )
                };

                ui.label(
                    egui::RichText::new(format!("本机无线能力: {}", caps_line))
                        .size(11.5)
                        .color(p.text_muted),
                );
                if let Some(info) = wd_info {
                    ui.label(
                        egui::RichText::new(format!(
                            "当前无线直连热点: {} ({}:45890)",
                            info.ssid, info.host_ip
                        ))
                        .size(11.5)
                        .color(p.info),
                    );
                }
                ui.label(
                    egui::RichText::new(format!("文件默认保存路径: {}", dl_dir.display()))
                        .size(11.5)
                        .color(p.text_muted),
                );

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let stop_btn = egui::Button::new(
                        egui::RichText::new("彻底断开并停止手机后台待机").color(p.danger),
                    )
                    .fill(p.bg_card_subtle)
                    .stroke(egui::Stroke::new(1.0_f32, p.danger));
                    if ui
                        .add(stop_btn)
                        .on_hover_text("彻底关闭手机的自动唤醒待机，下次需在手机上重新打开")
                        .clicked()
                    {
                        let _ = self.cmd_tx.send(UiCommand::StopPhone);
                        self.show_toast("已发送彻底停止后台待机指令");
                    }

                    if ui.button("打开接收目录").clicked() {
                        let _ = std::process::Command::new("explorer").arg(&dl_dir).spawn();
                    }
                });
            });

            ui.add_space(10.0);

            // 4. 折叠诊断日志（平时隐藏，排查问题时按需展开）
            card_frame(p).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let label = if self.show_advanced_logs {
                        "收起连接诊断日志"
                    } else {
                        "展开连接诊断日志（排障用）"
                    };
                    if ui.button(label).clicked() {
                        self.show_advanced_logs = !self.show_advanced_logs;
                    }
                    if self.show_advanced_logs {
                        if ui.button("复制日志").clicked() {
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
                                self.show_toast("日志已复制");
                            }
                        }
                        if ui.button("清空").clicked() {
                            self.shared.lock().unwrap().logs.clear();
                        }
                    }
                });

                if self.show_advanced_logs {
                    ui.add_space(8.0);
                    egui::Frame::none()
                        .fill(p.bg_card_subtle)
                        .rounding(egui::Rounding::same(8.0))
                        .inner_margin(egui::Margin::same(10.0))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(220.0)
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    let g = self.shared.lock().unwrap();
                                    for line in &g.logs {
                                        ui.label(
                                            egui::RichText::new(line)
                                                .monospace()
                                                .size(11.5)
                                                .color(p.text_muted),
                                        );
                                    }
                                });
                        });
                }
            });
        });
    }
}
