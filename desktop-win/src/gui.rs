use crate::app_state::{SharedState, UiCommand};
use eframe::egui;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

#[derive(PartialEq, Copy, Clone)]
enum NavPage {
    Notifications,
    Messages,
    Settings,
}

#[derive(PartialEq, Copy, Clone)]
enum NotifFilter {
    All,
    Unread,
    Dismissed,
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

pub struct MeowApp {
    shared: SharedState,
    cmd_tx: UnboundedSender<UiCommand>,
    allow_real_exit: Arc<AtomicBool>,
    active_page: NavPage,
    chat_input: String,
    notif_search: String,
    notif_filter: NotifFilter,
    expanded_timeline_notifs: HashSet<String>,
    show_clipboard_history: bool,
    notif_enabled: bool,
    clipboard_mode: String,
    show_advanced_logs: bool,
    toast_msg: Option<(String, std::time::Instant)>,
    was_focused: bool,
    auto_wake_at: Option<std::time::Instant>,
    last_manual_pause_at: Option<std::time::Instant>,
    last_applied_scale: Option<f32>,
    last_native_dpi: f32,
    last_window_title_unread: usize,
    last_active_transport: String,
    brand_logo_tex: Option<egui::TextureHandle>,
    desktop_shortcut_exists: bool,
    file_dialog_rx: Option<std::sync::mpsc::Receiver<Option<std::path::PathBuf>>>,
    suppress_next_focus_wake: bool,
    file_dialog_closed_at: Option<std::time::Instant>,
    was_ctrl_v_down: bool,
}

impl MeowApp {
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

        let brand_logo_tex = crate::tray::load_brand_icon_data().map(|icon| {
            let color_img = egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            cc.egui_ctx.load_texture(
                "meow_brand_logo",
                color_img,
                egui::TextureOptions::LINEAR,
            )
        });
        let desktop_shortcut_exists = crate::toast::is_desktop_shortcut_present();

        Self {
            shared,
            cmd_tx,
            allow_real_exit,
            active_page: NavPage::Messages,
            chat_input: String::new(),
            notif_search: String::new(),
            notif_filter: NotifFilter::All,
            expanded_timeline_notifs: HashSet::new(),
            show_clipboard_history: false,
            notif_enabled,
            clipboard_mode,
            show_advanced_logs: false,
            toast_msg: None,
            was_focused: true,
            auto_wake_at: None,
            last_manual_pause_at: None,
            last_applied_scale: manual_scale,
            last_native_dpi: native_dpi,
            last_window_title_unread: 0,
            last_active_transport: "NONE".to_string(),
            brand_logo_tex,
            desktop_shortcut_exists,
            file_dialog_rx: None,
            suppress_next_focus_wake: false,
            file_dialog_closed_at: None,
            was_ctrl_v_down: false,
        }
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast_msg = Some((msg.into(), std::time::Instant::now()));
    }

    /// 主动推送电脑剪贴板内容到手机（支持文本、图片/截图与复制的文件/音视频）
    fn push_pc_clipboard_now(&mut self) {
        use crate::clipboard_win::ClipboardPayload;
        match crate::clipboard_win::read_clipboard_for_push() {
            ClipboardPayload::Files(paths) => {
                let count = paths.len();
                for path in paths {
                    let _ = self.cmd_tx.send(UiCommand::SendFile(path));
                }
                self.active_page = NavPage::Messages;
                self.show_toast(format!("已从剪贴板加密发送 {} 个文件", count));
            }
            ClipboardPayload::ImagePng { file_name, bytes } => {
                let name = file_name.clone();
                let _ = self.cmd_tx.send(UiCommand::SendFileBytes { file_name, bytes });
                self.active_page = NavPage::Messages;
                self.show_toast(format!("已从剪贴板加密发送图片: {}", name));
            }
            ClipboardPayload::Text(txt) => {
                let _ = self.cmd_tx.send(UiCommand::PushClipboard(txt));
                self.show_toast("已主动发送电脑剪贴板到手机");
            }
            ClipboardPayload::Empty => {
                self.show_toast("电脑剪贴板为空");
            }
        }
    }

    /// 在「消息与文件」和「手机通知」页响应 Ctrl+V 粘贴文件、图片/截图或多媒体
    fn handle_ctrl_v_media_paste(&mut self, ctx: &egui::Context, is_focused: bool) {
        if !is_focused
            || !matches!(
                self.active_page,
                NavPage::Messages | NavPage::Notifications
            )
        {
            self.was_ctrl_v_down = false;
            return;
        }
        let ctrl_v_now = crate::clipboard_win::is_ctrl_v_down();
        let ctrl_v_edge = ctrl_v_now && !self.was_ctrl_v_down;
        self.was_ctrl_v_down = ctrl_v_now;

        if !ctrl_v_edge {
            return;
        }

        let files = crate::clipboard_win::read_clipboard_files();
        if !files.is_empty() {
            let count = files.len();
            let first_name = files[0]
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("文件")
                .to_string();
            for path in files {
                let _ = self.cmd_tx.send(UiCommand::SendFile(path));
            }
            if count == 1 {
                self.show_toast(format!("已粘贴并加密发送: {}", first_name));
            } else {
                self.show_toast(format!("已粘贴并加密发送 {} 个文件", count));
            }
            return;
        }

        // 若没有纯文本内容（例如截图、浏览器复制图片），把剪贴板图片直接编码 PNG 加密发往手机
        let has_text_paste = ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Paste(_)))
        });
        if !has_text_paste && crate::clipboard_win::read_clipboard_text().is_none() {
            if let Some((file_name, bytes)) = crate::clipboard_win::read_clipboard_image_png() {
                let name = file_name.clone();
                let _ = self.cmd_tx.send(UiCommand::SendFileBytes { file_name, bytes });
                self.show_toast(format!("已粘贴并加密发送图片: {}", name));
            }
        }
    }
}

fn install_chinese_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // 优先加载单字重、体量更轻的中文 TTF，避免整包常驻 18.8 MB 的 msyh.ttc 多字重集合
    let candidates = [
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\msyhl.ttc",
        r"C:\Windows\Fonts\msyh.ttc",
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

impl eframe::App for MeowApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.cmd_tx.send(UiCommand::Shutdown);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        crate::tray::capture_main_window_hwnd();

        // 拦截关闭窗口：若开启了最小化到托盘且不是从托盘选“退出”，则用 Win32 原生隐藏到托盘（确保点托盘 100% 拉回）
        if ctx.input(|i| i.viewport().close_requested()) {
            let minimize = self.shared.lock().unwrap().config.minimize_to_tray;
            if minimize && !self.allow_real_exit.load(Ordering::SeqCst) {
                self.was_focused = false;
                self.auto_wake_at = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                crate::tray::hide_main_window_to_tray(ctx);
                return;
            }
        }

        // 隐藏到系统托盘期间直接短路，不构建界面也不注册定时重绘，让 eframe/winit 停在 ControlFlow::Wait 零占用休眠
        if crate::tray::is_hidden_to_tray() && !self.allow_real_exit.load(Ordering::SeqCst) {
            return;
        }

        // 轮询后台文件选择对话框结果（绝不阻塞主 GUI / winit 事件循环）
        if let Some(rx) = &self.file_dialog_rx {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.file_dialog_rx = None;
                    self.file_dialog_closed_at = Some(std::time::Instant::now());
                    let fname = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("文件")
                        .to_string();
                    self.shared
                        .lock()
                        .unwrap()
                        .push_log(format!("[GUI] 已选择待发送文件: {}", path.display()));
                    let _ = self.cmd_tx.send(UiCommand::SendFile(path));
                    self.show_toast(format!("正在加密发送: {}", fname));
                }
                Ok(None) => {
                    self.file_dialog_rx = None;
                    self.file_dialog_closed_at = Some(std::time::Instant::now());
                    self.shared
                        .lock()
                        .unwrap()
                        .push_log("[GUI] 文件选择对话框已取消返回");
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.file_dialog_rx = None;
                    self.file_dialog_closed_at = Some(std::time::Instant::now());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        // 窗口从其他软件/托盘恢复前台焦点时：
        // 1) 高亮当前未读通知并自动设为已读（停留在前台时新来的通知不会触发此分支，保持高亮且未读）
        // 2) 若当前处于断开/暂停态，延迟 1 秒自动开启连接
        // 注意：打开/关闭本应用自己的文件选择对话框导致的失焦/复焦不触发此分支
        let is_focused = ctx.input(|i| i.viewport().focused).unwrap_or(false);
        if is_focused && !self.was_focused {
            let from_internal_dialog = self.file_dialog_rx.is_some()
                || self.suppress_next_focus_wake
                || self
                    .file_dialog_closed_at
                    .map(|t| t.elapsed() < std::time::Duration::from_secs(2))
                    .unwrap_or(false);
            if from_internal_dialog {
                if self.file_dialog_rx.is_none() {
                    self.suppress_next_focus_wake = false;
                }
            } else {
                let (disconnected, wake_active, pending_off) = {
                    let mut g = self.shared.lock().unwrap();
                    let _ = g.mark_unread_read_and_highlight();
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

        let (dark_mode, manual_scale, synced_notif_on, synced_clip_mode) = {
            let g = self.shared.lock().unwrap();
            (
                g.config.dark_mode,
                g.config.manual_scale,
                g.features.notifications_mode != "OFF",
                g.features.clipboard_mode.clone(),
            )
        };
        // 实时同步手机端回传的策略状态（例如在 Android 端切换了剪贴板开关）
        self.notif_enabled = synced_notif_on;
        self.clipboard_mode = synced_clip_mode;

        let (cur_unread, cur_transport, cur_peer_name, cur_unexpected_disconnect) = {
            let g = self.shared.lock().unwrap();
            (
                g.unread_notification_count(),
                g.active_transport.clone(),
                g.peer_name.clone(),
                g.unexpected_disconnect,
            )
        };
        // 连接状态切换瞬间立刻刷新顶部提示胶囊，不再滞留“正在唤醒/连接中...”
        if cur_transport != self.last_active_transport {
            let prev_connected = self.last_active_transport != "NONE";
            let now_connected = cur_transport != "NONE";
            self.last_active_transport = cur_transport.clone();
            if now_connected {
                let peer = cur_peer_name.as_deref().unwrap_or("手机");
                let tr_cn = match cur_transport.as_str() {
                    "LAN" => "局域网",
                    "WIFI_DIRECT" => "无线直连",
                    "BLE" => "低功耗蓝牙",
                    _ => cur_transport.as_str(),
                };
                self.show_toast(format!("已连接 {} ({})", peer, tr_cn));
            } else if prev_connected {
                let recent_local_pause = self
                    .last_manual_pause_at
                    .map(|t| t.elapsed() < std::time::Duration::from_secs(2))
                    .unwrap_or(false);
                if !recent_local_pause {
                    if cur_unexpected_disconnect {
                        self.show_toast("连接已意外断开");
                    } else {
                        self.show_toast("连接已断开");
                    }
                }
            }
        }
        if let Some((_, ts)) = &self.toast_msg {
            if ts.elapsed() >= std::time::Duration::from_millis(2500) {
                self.toast_msg = None;
            }
        }
        if cur_unread != self.last_window_title_unread {
            self.last_window_title_unread = cur_unread;
            let title = if cur_unread > 0 {
                format!("Meow ({} 条未读通知)", cur_unread)
            } else {
                "Meow".to_string()
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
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

        // 响应系统通知点击：直接切到「手机通知」页
        let open_notif_page = {
            let mut g = self.shared.lock().unwrap();
            if g.open_notifications_requested {
                g.open_notifications_requested = false;
                true
            } else {
                false
            }
        };
        if open_notif_page {
            self.active_page = NavPage::Notifications;
            self.shared
                .lock()
                .unwrap()
                .mark_unread_read_and_highlight();
        }

        // 消息与文件页 / 手机通知页支持 Ctrl+V 直接粘贴发送文件 / 截图 / 音视频
        self.handle_ctrl_v_media_paste(ctx, is_focused);

        // 顶部状态栏
        egui::TopBottomPanel::top("header_bar")
            .frame(
                egui::Frame::none()
                    .fill(p.bg_sidebar)
                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                    .inner_margin(egui::Margin::symmetric(16.0, 10.0)),
            )
            .show(ctx, |ui| {
                let (transport, wake_active, e2ee, peer_name, pending_deep_off, unexpected_disconnect) = {
                    let g = self.shared.lock().unwrap();
                    (
                        g.active_transport.clone(),
                        g.wake_beacon_active,
                        g.e2ee_established,
                        g.peer_name.clone(),
                        g.pending_deep_off,
                        g.unexpected_disconnect,
                    )
                };

                ui.horizontal(|ui| {
                    if let Some(tex) = &self.brand_logo_tex {
                        ui.add(
                            egui::Image::new(tex)
                                .fit_to_exact_size(egui::vec2(32.0, 32.0)),
                        );
                    } else {
                        let (logo_rect, _) =
                            ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::hover());
                        ui.painter()
                            .rect_filled(logo_rect, egui::Rounding::same(8.0), p.accent);
                        ui.painter().text(
                            logo_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "MW",
                            egui::FontId::proportional(13.5),
                            egui::Color32::WHITE,
                        );
                    }

                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            egui::RichText::new("Meow")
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
                        _ if unexpected_disconnect => (
                            p.danger,
                            egui::Color32::from_rgba_unmultiplied(239, 68, 68, 30),
                            p.danger,
                            "连接已意外断开",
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
                            crate::tray::hide_main_window_to_tray(ctx);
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
                        if let Some((msg, _)) = &self.toast_msg {
                            pill_badge(ui, None, p.accent_soft, p.accent, msg);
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

        // 剪贴板历史详情浮窗
        if self.show_clipboard_history {
            self.render_clipboard_history_modal(ctx, &p);
        }

        // 仅在主窗口可见时调度 160ms 状态刷新；若本帧刚触发“隐藏到托盘”，不再注册定时重绘
        if !crate::tray::is_hidden_to_tray() {
            ctx.request_repaint_after(std::time::Duration::from_millis(160));
        }
    }
}

impl MeowApp {
    fn render_sidebar(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        let (
            connected,
            wake_active,
            unexpected_disconnect,
            disconnect_reason,
            peer_name,
            unread_notif_count,
            chat_count,
            latest_clip,
            clip_hist_len,
        ) = {
            let g = self.shared.lock().unwrap();
            (
                g.active_transport != "NONE",
                g.wake_beacon_active,
                g.unexpected_disconnect,
                g.disconnect_reason.clone(),
                g.peer_name.clone(),
                g.unread_notification_count(),
                g.chats.len(),
                g.clipboard_history.front().cloned(),
                g.clipboard_history.len(),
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
                } else if unexpected_disconnect {
                    p.danger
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
            let (sub, sub_color) = if connected {
                ("实时同步中 · 退出或暂停即自动省电", p.text_muted)
            } else if wake_active {
                ("正在自动唤醒附近手机...", p.text_muted)
            } else if unexpected_disconnect {
                (
                    disconnect_reason
                        .as_deref()
                        .unwrap_or("连接已意外断开，请检查手机电池是否设为「不受限制」"),
                    p.danger,
                )
            } else {
                ("连接已暂停，手机处于零驻留待机", p.text_muted)
            };
            ui.label(egui::RichText::new(sub).size(11.0).color(sub_color));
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
                let btn_label = if unexpected_disconnect {
                    "重新连接手机"
                } else {
                    "连接手机"
                };
                let conn_btn = egui::Button::new(
                    egui::RichText::new(btn_label)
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

        // 2. 主导航菜单（手机通知角标仅显示未读数，标为已读即消提醒）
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
            self.active_page == NavPage::Messages,
            "消息与文件",
            Some(chat_count),
        )
        .clicked()
        {
            self.active_page = NavPage::Messages;
        }
        if nav_item(
            ui,
            self.active_page == NavPage::Notifications,
            "手机通知",
            Some(unread_notif_count),
        )
        .clicked()
        {
            if self.active_page != NavPage::Notifications {
                self.shared
                    .lock()
                    .unwrap()
                    .mark_unread_read_and_highlight();
            }
            self.active_page = NavPage::Notifications;
        }
        if nav_item(ui, self.active_page == NavPage::Settings, "偏好设置", None).clicked() {
            self.active_page = NavPage::Settings;
            self.desktop_shortcut_exists = crate::toast::is_desktop_shortcut_present();
        }

        ui.add_space(14.0);

        // 3. 快捷同步与剪贴板卡片
        card_frame(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("同步与剪贴板")
                        .size(13.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if clip_hist_len > 0
                        && ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(format!("历史 ({})", clip_hist_len))
                                        .size(11.0)
                                        .color(p.accent),
                                )
                                .fill(p.accent_soft)
                                .stroke(egui::Stroke::NONE)
                                .rounding(egui::Rounding::same(6.0)),
                            )
                            .clicked()
                    {
                        self.show_clipboard_history = true;
                    }
                });
            });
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

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("剪贴板策略")
                        .size(12.5)
                        .color(p.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mode_hint = match self.clipboard_mode.as_str() {
                        "AUTO_SESSION" => ("自动双向", p.success),
                        "ON_DEMAND" => ("按需手动", p.info),
                        _ => ("已关闭", p.text_muted),
                    };
                    ui.label(
                        egui::RichText::new(mode_hint.0)
                            .size(11.0)
                            .strong()
                            .color(mode_hint.1),
                    );
                });
            });
            ui.add_space(5.0);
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
                        self.show_toast(format!("剪贴板模式已同步: {}", label));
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
                    .on_hover_text("主动推送电脑剪贴板内容到手机（支持文本、截图图片与文件）")
                    .clicked()
                {
                    self.push_pc_clipboard_now();
                }
            });

            // 优化后的剪贴板预览卡片：显示方向、时间、字符数、多行清晰预览与一键复制
            ui.add_space(8.0);
            egui::Frame::none()
                .fill(p.bg_card_subtle)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .rounding(egui::Rounding::same(8.0))
                .inner_margin(egui::Margin::same(9.0))
                .show(ui, |ui| {
                    if let Some(clip) = latest_clip {
                        let (dir_label, dir_color) = if clip.from_phone {
                            ("来自手机", p.success)
                        } else {
                            ("发往手机", p.accent)
                        };
                        let char_count = clip.text.chars().count();
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(dir_label)
                                    .size(10.5)
                                    .strong()
                                    .color(dir_color),
                            );
                            ui.label(
                                egui::RichText::new(format!("{} · {}字", clip.time, char_count))
                                    .size(10.5)
                                    .color(p.text_muted),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("复制")
                                                    .size(10.5)
                                                    .color(p.text_primary),
                                            )
                                            .fill(p.bg_card)
                                            .rounding(egui::Rounding::same(5.0)),
                                        )
                                        .clicked()
                                    {
                                        if let Ok(mut cb) = arboard::Clipboard::new() {
                                            let _ = cb.set_text(clip.text.clone());
                                            self.show_toast("已重新复制到电脑剪贴板");
                                        }
                                    }
                                },
                            );
                        });
                        ui.add_space(4.0);
                        let normalized = clip.text.replace('\r', "").replace('\n', " ");
                        let preview: String = normalized.chars().take(96).collect();
                        let suffix = if normalized.chars().count() > 96 {
                            "…"
                        } else {
                            ""
                        };
                        ui.label(
                            egui::RichText::new(format!("{}{}", preview, suffix))
                                .size(11.5)
                                .color(p.text_primary),
                        )
                        .on_hover_text(&clip.text);
                    } else {
                        ui.label(
                            egui::RichText::new("暂无剪贴板同步记录")
                                .size(11.5)
                                .color(p.text_muted),
                        );
                        ui.label(
                            egui::RichText::new("点击上方按钮按需同步，或切换“自动”双向实时同步")
                                .size(10.5)
                                .color(p.text_muted),
                        );
                    }
                });
        });
    }

    fn render_clipboard_history_modal(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let mut open = self.show_clipboard_history;
        egui::Window::new("剪贴板同步记录")
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size([520.0, 440.0])
            .show(ctx, |ui| {
                let items = self.shared.lock().unwrap().clipboard_history.clone();
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("最近 {} 条加密同步记录", items.len()))
                            .size(12.0)
                            .color(p.text_muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("清空记录").clicked() {
                            self.shared.lock().unwrap().clipboard_history.clear();
                            self.shared.lock().unwrap().last_clipboard_from_phone.clear();
                            self.show_toast("已清空剪贴板记录");
                        }
                    });
                });
                ui.add_space(8.0);

                egui::ScrollArea::vertical().show(ui, |ui| {
                    if items.is_empty() {
                        ui.add_space(40.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new("暂无剪贴板记录")
                                    .size(13.0)
                                    .color(p.text_muted),
                            );
                        });
                        return;
                    }
                    for item in items {
                        card_frame(p)
                            .inner_margin(egui::Margin::same(10.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (tag, col) = if item.from_phone {
                                        ("手机 -> 电脑", p.success)
                                    } else {
                                        ("电脑 -> 手机", p.accent)
                                    };
                                    pill_badge(
                                        ui,
                                        None,
                                        egui::Color32::from_rgba_unmultiplied(
                                            col.r(),
                                            col.g(),
                                            col.b(),
                                            26,
                                        ),
                                        col,
                                        tag,
                                    );
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} · {} · {} 字符",
                                            item.origin,
                                            item.time,
                                            item.text.chars().count()
                                        ))
                                        .size(11.0)
                                        .color(p.text_muted),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.small_button("推送到手机").clicked() {
                                                let _ = self
                                                    .cmd_tx
                                                    .send(UiCommand::PushClipboard(item.text.clone()));
                                                self.show_toast("已推送至手机剪贴板");
                                            }
                                            if ui.small_button("复制").clicked() {
                                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                                    let _ = cb.set_text(item.text.clone());
                                                    self.show_toast("已复制到电脑剪贴板");
                                                }
                                            }
                                        },
                                    );
                                });
                                ui.add_space(6.0);
                                let preview: String = item.text.chars().take(260).collect();
                                let suffix = if item.text.chars().count() > 260 {
                                    "…"
                                } else {
                                    ""
                                };
                                ui.label(
                                    egui::RichText::new(format!("{}{}", preview, suffix))
                                        .size(12.5)
                                        .color(p.text_primary),
                                );
                            });
                        ui.add_space(6.0);
                    }
                });
            });
        self.show_clipboard_history = open;
    }

    fn render_notifications(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        let (total_cnt, unread_cnt, dismissed_cnt) = {
            let g = self.shared.lock().unwrap();
            let total = g.notifications.len();
            let unread = g.notifications.iter().filter(|n| !n.is_read).count();
            let dismissed = g.notifications.iter().filter(|n| n.is_dismissed).count();
            (total, unread, dismissed)
        };

        // 第 1 行：页面标题 + 右侧批量操作（彻底避免与搜索框互相挤压）
        ui.horizontal(|ui| {
            ui.heading(
                egui::RichText::new("手机通知")
                    .size(18.0)
                    .strong()
                    .color(p.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(egui::RichText::new("清空全部记录").color(p.danger))
                    .on_hover_text("仅删除客户端保存的全部通知记录，不影响手机通知栏")
                    .clicked()
                {
                    self.shared.lock().unwrap().delete_notification("*");
                    self.show_toast("已清空全部本地通知记录");
                }
                if ui
                    .button("全部清理")
                    .on_hover_text("同步清理手机通知栏，同时设为本地已读并保留记录")
                    .clicked()
                {
                    let _ = self
                        .cmd_tx
                        .send(UiCommand::DismissNotification("*".to_string()));
                    self.shared
                        .lock()
                        .unwrap()
                        .mark_notification_dismissed("*");
                    self.show_toast("已同步清理手机通知（记录已保留）");
                }
                if unread_cnt > 0 && ui.button("全部已读").clicked() {
                    self.shared.lock().unwrap().mark_notification_read("*");
                    self.show_toast("已全部标记为已读");
                }
            });
        });

        ui.add_space(8.0);

        // 第 2 行：搜索框 + 状态筛选胶囊
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.notif_search)
                    .hint_text("搜索应用、标题或正文...")
                    .desired_width(210.0),
            );
            ui.add_space(6.0);
            let filters = [
                (NotifFilter::All, format!("全部 ({})", total_cnt)),
                (NotifFilter::Unread, format!("未读提醒 ({})", unread_cnt)),
                (NotifFilter::Dismissed, format!("已清理 ({})", dismissed_cnt)),
            ];
            for (f, label) in filters {
                let selected = self.notif_filter == f;
                let btn = egui::Button::new(
                    egui::RichText::new(label)
                        .size(12.0)
                        .color(if selected {
                            egui::Color32::WHITE
                        } else {
                            p.text_muted
                        })
                        .strong(),
                )
                .fill(if selected { p.accent } else { p.bg_card })
                .rounding(egui::Rounding::same(99.0));
                if ui.add(btn).clicked() {
                    self.notif_filter = f;
                }
            }
        });

        ui.add_space(10.0);

        let mut actions: Vec<UiCommand> = Vec::new();
        let mut mark_read_keys: Vec<String> = Vec::new();
        let mut dismiss_keys: Vec<String> = Vec::new();
        let mut delete_keys: Vec<String> = Vec::new();
        let query = self.notif_search.trim().to_lowercase();

        egui::ScrollArea::vertical()
            .id_salt("notifications_list_scroll")
            .show(ui, |ui| {
                let mut g = self.shared.lock().unwrap();
                let visible_count = g
                    .notifications
                    .iter()
                    .filter(|n| {
                        let match_filter = match self.notif_filter {
                            NotifFilter::All => true,
                            NotifFilter::Unread => !n.is_read,
                            NotifFilter::Dismissed => n.is_dismissed,
                        };
                        let match_q = query.is_empty()
                            || n.app_name.to_lowercase().contains(&query)
                            || n.title.to_lowercase().contains(&query)
                            || n.text.to_lowercase().contains(&query);
                        match_filter && match_q
                    })
                    .count();

                if visible_count == 0 {
                    ui.add_space(90.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new("当前筛选下暂无通知记录")
                                .size(16.0)
                                .strong()
                                .color(p.text_muted),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(
                                "手机收到通知后会实时加密同步至此，清理后仍会保留历史记录以便追溯",
                            )
                            .size(12.0)
                            .color(p.text_muted),
                        );
                    });
                    return;
                }

                for item in g.notifications.iter_mut() {
                    let match_filter = match self.notif_filter {
                        NotifFilter::All => true,
                        NotifFilter::Unread => !item.is_read,
                        NotifFilter::Dismissed => item.is_dismissed,
                    };
                    if !match_filter {
                        continue;
                    }
                    if !query.is_empty()
                        && !item.app_name.to_lowercase().contains(&query)
                        && !item.title.to_lowercase().contains(&query)
                        && !item.text.to_lowercase().contains(&query)
                    {
                        continue;
                    }

                    let is_highlighted = !item.is_read || item.highlight_unread;
                    let border_color = if is_highlighted { p.accent } else { p.border };
                    let card_bg = if item.is_dismissed {
                        p.bg_card_subtle
                    } else if is_highlighted {
                        egui::Color32::from_rgba_unmultiplied(
                            p.accent.r(),
                            p.accent.g(),
                            p.accent.b(),
                            18,
                        )
                    } else {
                        p.bg_card
                    };

                    egui::Frame::none()
                        .fill(card_bg)
                        .stroke(egui::Stroke::new(
                            if is_highlighted { 1.5_f32 } else { 1.0_f32 },
                            border_color,
                        ))
                        .rounding(egui::Rounding::same(12.0))
                        .inner_margin(egui::Margin::symmetric(14.0, 12.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());

                            // 顶行：左侧纯单行元信息（头像+未读点+应用名+时间+状态），右侧操作按钮，永不错位
                            ui.horizontal(|ui| {
                                let (av_rect, _) = ui.allocate_exact_size(
                                    egui::vec2(26.0, 26.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(
                                    av_rect.center(),
                                    13.0,
                                    avatar_color(&item.app_name),
                                );
                                let first_ch: String = item.app_name.chars().take(1).collect();
                                ui.painter().text(
                                    av_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    first_ch,
                                    egui::FontId::proportional(12.0),
                                    egui::Color32::WHITE,
                                );

                                if !item.is_read {
                                    let (dr, _) = ui.allocate_exact_size(
                                        egui::vec2(8.0, 8.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(dr.center(), 4.0, p.accent);
                                }

                                ui.label(
                                    egui::RichText::new(&item.app_name)
                                        .size(12.5)
                                        .strong()
                                        .color(p.accent),
                                );
                                ui.label(
                                    egui::RichText::new(&item.received_time)
                                        .size(11.0)
                                        .color(p.text_muted),
                                );

                                let (status_txt, status_col) = if item.is_dismissed {
                                    ("· 已在手机清理", p.text_muted)
                                } else if !item.is_read {
                                    ("· 未读", p.accent)
                                } else if item.highlight_unread {
                                    ("· 新到达(已读)", p.accent)
                                } else {
                                    ("· 已读", p.text_muted)
                                };
                                ui.label(
                                    egui::RichText::new(status_txt)
                                        .size(11.0)
                                        .color(status_col),
                                );

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        if ui
                                            .add_sized(
                                                [68.0, 26.0],
                                                egui::Button::new(
                                                    egui::RichText::new("删除记录")
                                                        .size(11.5)
                                                        .color(p.danger),
                                                )
                                                .fill(p.bg_card_subtle),
                                            )
                                            .on_hover_text("从客户端历史记录中删除")
                                            .clicked()
                                        {
                                            delete_keys.push(item.notif_key.clone());
                                        }

                                        if !item.is_dismissed
                                            && item.can_dismiss
                                            && ui
                                                .add_sized(
                                                    [52.0, 26.0],
                                                    egui::Button::new(
                                                        egui::RichText::new("清理")
                                                            .size(11.5)
                                                            .color(p.text_primary),
                                                    )
                                                    .fill(p.bg_card_subtle),
                                                )
                                                .on_hover_text(
                                                    "不在手机上显示，同时设为本地已读并保留记录",
                                                )
                                                .clicked()
                                        {
                                            actions.push(UiCommand::DismissNotification(
                                                item.notif_key.clone(),
                                            ));
                                            dismiss_keys.push(item.notif_key.clone());
                                        }

                                        if !item.is_read
                                            && ui
                                                .add_sized(
                                                    [52.0, 26.0],
                                                    egui::Button::new(
                                                        egui::RichText::new("已读")
                                                            .size(11.5)
                                                            .color(p.accent),
                                                    )
                                                    .fill(p.accent_soft),
                                                )
                                                .on_hover_text(
                                                    "取消客户端未读提醒，不清理手机通知",
                                                )
                                                .clicked()
                                        {
                                            mark_read_keys.push(item.notif_key.clone());
                                        }
                                    },
                                );
                            });

                            // 独立全宽标题与正文（自然换行，绝不与按钮互相挤压）
                            if !item.title.is_empty() {
                                ui.add_space(6.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&item.title)
                                            .size(14.0)
                                            .strong()
                                            .color(if item.is_dismissed {
                                                p.text_muted
                                            } else {
                                                p.text_primary
                                            }),
                                    )
                                    .wrap(),
                                );
                            }

                            if !item.text.is_empty() {
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&item.text)
                                            .size(13.0)
                                            .color(if item.is_dismissed {
                                                p.text_muted
                                            } else {
                                                p.text_primary
                                            }),
                                    )
                                    .wrap(),
                                );
                            }

                            if item.can_reply && !item.is_dismissed {
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    let edit_w = (ui.available_width() - 78.0).max(120.0);
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut item.reply_draft)
                                            .hint_text("输入回复内容，回车直接发送到手机...")
                                            .desired_width(edit_w),
                                    );
                                    let enter = resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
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
                                        item.is_read = true;
                                        item.highlight_unread = false;
                                        item.reply_draft.clear();
                                    }
                                });
                            }
                        });
                    ui.add_space(8.0);
                }

                for k in &mark_read_keys {
                    g.mark_notification_read(k);
                }
                for k in &dismiss_keys {
                    g.mark_notification_dismissed(k);
                }
                for k in &delete_keys {
                    g.delete_notification(k);
                }
            });

        for act in actions {
            if matches!(act, UiCommand::ReplyNotification { .. }) {
                self.show_toast("回复已加密发送");
            } else if matches!(act, UiCommand::DismissNotification(_)) {
                self.show_toast("已同步清理手机通知并设为已读（记录已保留）");
            }
            let _ = self.cmd_tx.send(act);
        }
        if !mark_read_keys.is_empty() {
            self.show_toast("已标为已读");
        }
        if !delete_keys.is_empty() {
            self.show_toast("已删除通知记录");
        }
    }

    fn render_messages(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        let download_dir = self.shared.lock().unwrap().download_dir.clone();

        // 1. 顶部固定标题栏（去掉多余切换按钮，简洁干净）
        egui::TopBottomPanel::top("messages_header_panel")
            .frame(egui::Frame::none().inner_margin(egui::Margin {
                left: 0.0,
                right: 0.0,
                top: 0.0,
                bottom: 10.0,
            }))
            .show_separator_line(false)
            .show_inside(ui, |ui| {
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
                    });
                });
            });

        // 2. 底部沉底现代聊天 / AI Agent 风格 Composer 输入区（永远钉死在窗口底部）
        let mut trigger_send = false;
        egui::TopBottomPanel::bottom("messages_composer_panel")
            .frame(egui::Frame::none().inner_margin(egui::Margin {
                left: 0.0,
                right: 0.0,
                top: 10.0,
                bottom: 0.0,
            }))
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                egui::Frame::none()
                    .fill(p.bg_card)
                    .stroke(egui::Stroke::new(1.2_f32, p.border))
                    .rounding(egui::Rounding::same(14.0))
                    .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());

                        let enter_no_shift = ui.input(|i| {
                            i.key_pressed(egui::Key::Enter) && !i.modifiers.shift
                        });

                        egui::ScrollArea::vertical()
                            .id_salt("composer_input_scroll")
                            .max_height(88.0)
                            .show(ui, |ui| {
                                let resp = ui.add(
                                    egui::TextEdit::multiline(&mut self.chat_input)
                                        .hint_text("输入消息发往手机…（Enter 发送，Shift+Enter 换行，支持拖入或 Ctrl+V 粘贴文件/截图/音视频）")
                                        .frame(false)
                                        .desired_rows(3)
                                        .desired_width(ui.available_width()),
                                );
                                if resp.has_focus() && enter_no_shift {
                                    if self.chat_input.ends_with('\n') {
                                        self.chat_input.pop();
                                    }
                                    if !self.chat_input.trim().is_empty() {
                                        trigger_send = true;
                                    }
                                }
                            });

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let dialog_busy = self.file_dialog_rx.is_some();
                            let file_btn_label = if dialog_busy {
                                "选择文件中…"
                            } else {
                                "+ 发送文件"
                            };
                            let file_btn = egui::Button::new(
                                egui::RichText::new(file_btn_label)
                                    .size(12.0)
                                    .color(p.text_primary),
                            )
                            .fill(p.bg_card_subtle)
                            .rounding(egui::Rounding::same(8.0));
                            if ui
                                .add_enabled_ui(!dialog_busy, |ui| {
                                    ui.add_sized([96.0, 30.0], file_btn)
                                })
                                .inner
                                .clicked()
                            {
                                let (tx, rx) = std::sync::mpsc::channel();
                                self.file_dialog_rx = Some(rx);
                                self.suppress_next_focus_wake = true;
                                self.shared
                                    .lock()
                                    .unwrap()
                                    .push_log("[GUI] 打开系统文件选择对话框（独立后台线程）");
                                let ctx_clone = ui.ctx().clone();
                                let _ = std::thread::Builder::new()
                                    .name("meow-file-dialog".to_string())
                                    .spawn(move || {
                                        let picked = rfd::FileDialog::new().pick_file();
                                        let _ = tx.send(picked);
                                        if !crate::tray::is_hidden_to_tray() {
                                            ctx_clone.request_repaint();
                                        }
                                    });
                            }

                            let clip_btn = egui::Button::new(
                                egui::RichText::new("推送剪贴板")
                                    .size(12.0)
                                    .color(p.text_muted),
                            )
                            .fill(p.bg_card_subtle)
                            .rounding(egui::Rounding::same(8.0));
                            if ui
                                .add_sized([92.0, 30.0], clip_btn)
                                .on_hover_text("一键将电脑剪贴板中的文本、截图或文件发送到手机")
                                .clicked()
                            {
                                self.push_pc_clipboard_now();
                            }

                            ui.label(
                                egui::RichText::new("支持拖拽或 Ctrl+V 粘贴文件/截图/音视频")
                                    .size(11.0)
                                    .color(p.text_muted),
                            );

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let can_send = !self.chat_input.trim().is_empty();
                                    let send_btn = egui::Button::new(
                                        egui::RichText::new("发送")
                                            .size(13.0)
                                            .color(egui::Color32::WHITE)
                                            .strong(),
                                    )
                                    .fill(if can_send { p.accent } else { p.border })
                                    .rounding(egui::Rounding::same(10.0));
                                    if ui.add_sized([82.0, 32.0], send_btn).clicked() && can_send {
                                        trigger_send = true;
                                    }
                                },
                            );
                        });
                    });
            });

        // 3. 中间自适应撑满的统一时间线区域（100% 占满剩余全部高度与宽度）
        #[derive(Clone)]
        enum TimelineEntry {
            Chat(crate::app_state::ChatItem),
            Notif(crate::app_state::NotificationItem),
        }
        impl TimelineEntry {
            fn seq(&self) -> u64 {
                match self {
                    Self::Chat(c) => c.seq_id,
                    Self::Notif(n) => n.seq_id,
                }
            }
        }

        let timeline: Vec<TimelineEntry> = {
            let g = self.shared.lock().unwrap();
            let mut items: Vec<TimelineEntry> =
                g.chats.iter().cloned().map(TimelineEntry::Chat).collect();
            items.extend(g.notifications.iter().cloned().map(TimelineEntry::Notif));
            items.sort_by_key(|e| e.seq());
            items
        };

        let mut actions: Vec<UiCommand> = Vec::new();
        let mut mark_read_keys: Vec<String> = Vec::new();
        let mut dismiss_keys: Vec<String> = Vec::new();
        let mut delete_keys: Vec<String> = Vec::new();
        let mut draft_updates: Vec<(String, String)> = Vec::new();

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.bg_card_subtle)
                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                    .rounding(egui::Rounding::same(14.0))
                    .inner_margin(egui::Margin::same(14.0)),
            )
            .show_inside(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("unified_timeline_scroll")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        if timeline.is_empty() {
                            let h = ui.available_height();
                            ui.add_space((h * 0.36).max(40.0));
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    egui::RichText::new("开始跨端对话与文件互传")
                                        .size(16.0)
                                        .strong()
                                        .color(p.text_muted),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(
                                        "在下方输入消息、点击「+ 发送文件」或直接拖入文件；手机通知也会以可展开概览形式出现在这里",
                                    )
                                    .size(12.0)
                                    .color(p.text_muted),
                                );
                            });
                            return;
                        }

                        for entry in timeline {
                            match entry {
                                TimelineEntry::Chat(c) => {
                                    let align = if c.from_pc {
                                        egui::Layout::right_to_left(egui::Align::TOP)
                                    } else {
                                        egui::Layout::left_to_right(egui::Align::TOP)
                                    };
                                    ui.with_layout(align, |ui| {
                                        let bubble_bg = if c.from_pc {
                                            p.bubble_pc
                                        } else {
                                            p.bubble_phone
                                        };
                                        let txt_color = if c.from_pc {
                                            egui::Color32::WHITE
                                        } else {
                                            p.text_primary
                                        };
                                        let meta_color = if c.from_pc {
                                            egui::Color32::from_rgba_unmultiplied(
                                                255, 255, 255, 190,
                                            )
                                        } else {
                                            p.text_muted
                                        };

                                        egui::Frame::none()
                                            .fill(bubble_bg)
                                            .rounding(egui::Rounding::same(14.0))
                                            .inner_margin(egui::Margin::symmetric(13.0, 9.0))
                                            .show(ui, |ui| {
                                                ui.set_max_width(480.0);
                                                ui.vertical(|ui| {
                                                    ui.spacing_mut().item_spacing.y = 3.0;
                                                    ui.horizontal(|ui| {
                                                        if c.is_file {
                                                            ui.label(
                                                                egui::RichText::new("[文件]")
                                                                    .size(10.5)
                                                                    .strong()
                                                                    .color(meta_color),
                                                            );
                                                        }
                                                        ui.label(
                                                            egui::RichText::new(format!(
                                                                "{} · {}",
                                                                c.sender, c.time
                                                            ))
                                                            .size(10.5)
                                                            .color(meta_color),
                                                        );
                                                    });
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(&c.text)
                                                                .size(13.5)
                                                                .color(txt_color),
                                                        )
                                                        .wrap(),
                                                    );
                                                });
                                            });
                                    });
                                    ui.add_space(7.0);
                                }
                                TimelineEntry::Notif(mut n) => {
                                    let expanded =
                                        self.expanded_timeline_notifs.contains(&n.notif_key);
                                    let is_hi = !n.is_read || n.highlight_unread;
                                    let stroke_c = if is_hi { p.accent } else { p.border };
                                    let fill_c = if n.is_dismissed {
                                        p.bg_sidebar
                                    } else if is_hi {
                                        egui::Color32::from_rgba_unmultiplied(
                                            p.accent.r(),
                                            p.accent.g(),
                                            p.accent.b(),
                                            16,
                                        )
                                    } else {
                                        p.bg_card
                                    };

                                    egui::Frame::none()
                                        .fill(fill_c)
                                        .stroke(egui::Stroke::new(
                                            if is_hi { 1.3_f32 } else { 1.0_f32 },
                                            stroke_c,
                                        ))
                                        .rounding(egui::Rounding::same(11.0))
                                        .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());

                                            // 第 1 行：头像 + 应用名 + 状态 | 时间 + 展开/收起
                                            let header_resp = ui
                                                .horizontal(|ui| {
                                                    let (av_rect, _) = ui.allocate_exact_size(
                                                        egui::vec2(22.0, 22.0),
                                                        egui::Sense::hover(),
                                                    );
                                                    ui.painter().circle_filled(
                                                        av_rect.center(),
                                                        11.0,
                                                        avatar_color(&n.app_name),
                                                    );
                                                    let first_ch: String =
                                                        n.app_name.chars().take(1).collect();
                                                    ui.painter().text(
                                                        av_rect.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        first_ch,
                                                        egui::FontId::proportional(11.0),
                                                        egui::Color32::WHITE,
                                                    );

                                                    if !n.is_read {
                                                        let (dr, _) = ui.allocate_exact_size(
                                                            egui::vec2(7.0, 7.0),
                                                            egui::Sense::hover(),
                                                        );
                                                        ui.painter().circle_filled(
                                                            dr.center(),
                                                            3.5,
                                                            p.accent,
                                                        );
                                                    }

                                                    ui.label(
                                                        egui::RichText::new(format!(
                                                            "通知 · {}",
                                                            n.app_name
                                                        ))
                                                        .size(11.5)
                                                        .strong()
                                                        .color(p.accent),
                                                    );

                                                    let status_str = if n.is_dismissed {
                                                        "· 已清理"
                                                    } else if !n.is_read {
                                                        "· 未读"
                                                    } else if n.highlight_unread {
                                                        "· 新到达(已读)"
                                                    } else {
                                                        "· 已读"
                                                    };
                                                    ui.label(
                                                        egui::RichText::new(status_str)
                                                            .size(10.5)
                                                            .color(if is_hi {
                                                                p.accent
                                                            } else {
                                                                p.text_muted
                                                            }),
                                                    );

                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            let arrow = if expanded {
                                                                "收起"
                                                            } else {
                                                                "展开"
                                                            };
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        egui::RichText::new(arrow)
                                                                            .size(10.5)
                                                                            .color(p.accent),
                                                                    )
                                                                    .fill(egui::Color32::TRANSPARENT)
                                                                    .stroke(egui::Stroke::NONE),
                                                                )
                                                                .clicked()
                                                            {
                                                                if expanded {
                                                                    self.expanded_timeline_notifs
                                                                        .remove(&n.notif_key);
                                                                } else {
                                                                    self.expanded_timeline_notifs
                                                                        .insert(n.notif_key.clone());
                                                                }
                                                            }
                                                            ui.label(
                                                                egui::RichText::new(
                                                                    &n.received_time,
                                                                )
                                                                .size(10.5)
                                                                .color(p.text_muted),
                                                            );
                                                        },
                                                    );
                                                })
                                                .response;

                                            // 第 2 行：紧凑概览预览（未展开时显示，点击也可展开）
                                            if !expanded {
                                                ui.add_space(3.0);
                                                let summary_raw = if n.title.is_empty() {
                                                    n.text.clone()
                                                } else if n.text.is_empty() {
                                                    n.title.clone()
                                                } else {
                                                    format!("{} — {}", n.title, n.text)
                                                };
                                                let summary_clean = summary_raw
                                                    .replace('\r', "")
                                                    .replace('\n', " ");
                                                let preview: String =
                                                    summary_clean.chars().take(72).collect();
                                                let suffix =
                                                    if summary_clean.chars().count() > 72 {
                                                        "…"
                                                    } else {
                                                        ""
                                                    };
                                                let sub_resp = ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(format!(
                                                            "{}{}",
                                                            preview, suffix
                                                        ))
                                                        .size(12.0)
                                                        .color(if n.is_dismissed {
                                                            p.text_muted
                                                        } else {
                                                            p.text_primary
                                                        }),
                                                    )
                                                    .sense(egui::Sense::click())
                                                    .wrap(),
                                                );
                                                if sub_resp.clicked() {
                                                    self.expanded_timeline_notifs
                                                        .insert(n.notif_key.clone());
                                                }
                                            }

                                            if header_resp.interact(egui::Sense::click()).clicked()
                                            {
                                                if expanded {
                                                    self.expanded_timeline_notifs
                                                        .remove(&n.notif_key);
                                                } else {
                                                    self.expanded_timeline_notifs
                                                        .insert(n.notif_key.clone());
                                                }
                                            }

                                            // 展开详情区：完整内容 + 快捷回复 + 已读/清理/删除记录
                                            if expanded {
                                                ui.add_space(6.0);
                                                ui.separator();
                                                ui.add_space(6.0);
                                                if !n.title.is_empty() {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(&n.title)
                                                                .size(13.0)
                                                                .strong()
                                                                .color(p.text_primary),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                                if !n.text.is_empty() {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(&n.text)
                                                                .size(12.5)
                                                                .color(p.text_primary),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                                ui.add_space(6.0);
                                                ui.horizontal(|ui| {
                                                    if !n.is_read
                                                        && ui.small_button("已读").clicked()
                                                    {
                                                        mark_read_keys.push(n.notif_key.clone());
                                                    }
                                                    if !n.is_dismissed
                                                        && n.can_dismiss
                                                        && ui.small_button("清理").clicked()
                                                    {
                                                        actions.push(
                                                            UiCommand::DismissNotification(
                                                                n.notif_key.clone(),
                                                            ),
                                                        );
                                                        dismiss_keys.push(n.notif_key.clone());
                                                    }
                                                    if ui
                                                        .small_button(
                                                            egui::RichText::new("删除记录")
                                                                .color(p.danger),
                                                        )
                                                        .clicked()
                                                    {
                                                        delete_keys.push(n.notif_key.clone());
                                                    }
                                                });

                                                if n.can_reply && !n.is_dismissed {
                                                    ui.add_space(6.0);
                                                    ui.horizontal(|ui| {
                                                        let edit_w =
                                                            (ui.available_width() - 74.0).max(120.0);
                                                        let resp = ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut n.reply_draft,
                                                            )
                                                            .hint_text(
                                                                "直接回复这条手机通知...",
                                                            )
                                                            .desired_width(edit_w),
                                                        );
                                                        if resp.changed() {
                                                            draft_updates.push((
                                                                n.notif_key.clone(),
                                                                n.reply_draft.clone(),
                                                            ));
                                                        }
                                                        let enter = resp.lost_focus()
                                                            && ui.input(|i| {
                                                                i.key_pressed(egui::Key::Enter)
                                                            });
                                                        let send_r = egui::Button::new(
                                                            egui::RichText::new("回复")
                                                                .color(egui::Color32::WHITE),
                                                        )
                                                        .fill(p.accent);
                                                        if (ui.add_sized([64.0, 26.0], send_r).clicked()
                                                            || enter)
                                                            && !n.reply_draft.trim().is_empty()
                                                        {
                                                            actions.push(
                                                                UiCommand::ReplyNotification {
                                                                    notif_key: n.notif_key.clone(),
                                                                    reply_text: n
                                                                        .reply_draft
                                                                        .trim()
                                                                        .to_string(),
                                                                },
                                                            );
                                                            mark_read_keys
                                                                .push(n.notif_key.clone());
                                                            draft_updates.push((
                                                                n.notif_key.clone(),
                                                                String::new(),
                                                            ));
                                                        }
                                                    });
                                                }
                                            }
                                        });
                                    ui.add_space(7.0);
                                }
                            }
                        }
                    });
            });

        // 写回通知交互状态
        if !mark_read_keys.is_empty()
            || !dismiss_keys.is_empty()
            || !delete_keys.is_empty()
            || !draft_updates.is_empty()
        {
            let mut g = self.shared.lock().unwrap();
            for (k, d) in draft_updates {
                if let Some(item) = g.notifications.iter_mut().find(|n| n.notif_key == k) {
                    item.reply_draft = d;
                }
            }
            for k in &mark_read_keys {
                g.mark_notification_read(k);
            }
            for k in &dismiss_keys {
                g.mark_notification_dismissed(k);
            }
            for k in &delete_keys {
                g.delete_notification(k);
                self.expanded_timeline_notifs.remove(k);
            }
        }
        for act in actions {
            if matches!(act, UiCommand::ReplyNotification { .. }) {
                self.show_toast("回复已加密发送");
            } else if matches!(act, UiCommand::DismissNotification(_)) {
                self.show_toast("已同步清理手机通知并设为已读（记录已保留）");
            }
            let _ = self.cmd_tx.send(act);
        }

        if trigger_send && !self.chat_input.trim().is_empty() {
            let txt = self.chat_input.trim().to_string();
            self.chat_input.clear();
            {
                let mut g = self.shared.lock().unwrap();
                let name = g.device_name.clone();
                g.push_chat(true, false, name, txt.clone());
            }
            let _ = self.cmd_tx.send(UiCommand::SendChat(txt));
        }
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

                let (mut min_tray, mut native_toast, mut high_prio, mut ignore_sys, mut auto_wfd) = {
                    let g = self.shared.lock().unwrap();
                    (
                        g.config.minimize_to_tray,
                        g.config.native_toast_enabled,
                        g.config.toast_high_priority,
                        g.config.ignore_system_notifications,
                        g.config.auto_wifi_direct,
                    )
                };

                let mut changed = false;
                let mut ignore_sys_changed = false;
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
                        ui.label("不同步系统通知");
                        ui.label(
                            egui::RichText::new("开启后不再同步手机系统应用与厂商预装官方 App 的通知")
                                .size(11.0)
                                .color(p.text_muted),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if toggle_switch(ui, &mut ignore_sys, p).changed() {
                            changed = true;
                            ignore_sys_changed = true;
                        }
                    });
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label("高优先级通知（置顶与紧急场景）");
                        ui.label(
                            egui::RichText::new("设为系统高优先级；如需“请勿打扰”期间也弹横幅，请点击下方按钮将 Meow 加入优先通知")
                                .size(11.0)
                                .color(p.text_muted),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        changed |= toggle_switch(ui, &mut high_prio, p).changed();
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
                    let feat_to_sync = {
                        let mut g = self.shared.lock().unwrap();
                        g.config.minimize_to_tray = min_tray;
                        g.config.native_toast_enabled = native_toast;
                        g.config.toast_high_priority = high_prio;
                        g.config.ignore_system_notifications = ignore_sys;
                        g.config.auto_wifi_direct = auto_wfd;
                        g.config.save();
                        if ignore_sys_changed {
                            g.features.ignore_system_notifications = ignore_sys;
                            Some(g.features.clone())
                        } else {
                            None
                        }
                    };
                    if let Some(feat) = feat_to_sync {
                        let _ = self.cmd_tx.send(UiCommand::UpdateFeatures(feat));
                        self.show_toast(if ignore_sys {
                            "已开启：不同步系统应用通知"
                        } else {
                            "已关闭：恢复同步系统通知"
                        });
                    }
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label("桌面快捷方式");
                        let desc = if self.desktop_shortcut_exists {
                            "已在桌面创建 Meow 快捷方式（移动程序位置后可点击更新）"
                        } else {
                            "在 Windows 桌面创建 Meow 快捷方式，方便随时一键启动"
                        };
                        ui.label(egui::RichText::new(desc).size(11.0).color(p.text_muted));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.desktop_shortcut_exists {
                            let rm_btn = egui::Button::new(
                                egui::RichText::new("移除").color(p.danger),
                            )
                            .fill(p.bg_card_subtle)
                            .stroke(egui::Stroke::new(1.0_f32, p.border));
                            if ui.add(rm_btn).clicked() {
                                match crate::toast::remove_desktop_shortcut() {
                                    Ok(()) => {
                                        self.desktop_shortcut_exists = false;
                                        self.show_toast("已移除桌面快捷方式");
                                    }
                                    Err(e) => {
                                        self.show_toast(format!("移除桌面快捷方式失败: {}", e));
                                    }
                                }
                            }
                            if ui.button("更新桌面快捷方式").clicked() {
                                match crate::toast::create_desktop_shortcut() {
                                    Ok(_) => {
                                        self.desktop_shortcut_exists = true;
                                        self.show_toast("已更新桌面快捷方式");
                                    }
                                    Err(e) => {
                                        self.show_toast(format!("更新桌面快捷方式失败: {}", e));
                                    }
                                }
                            }
                        } else {
                            let add_btn = egui::Button::new(
                                egui::RichText::new("添加到桌面快捷方式")
                                    .color(egui::Color32::WHITE)
                                    .strong(),
                            )
                            .fill(p.accent);
                            if ui.add(add_btn).clicked() {
                                match crate::toast::create_desktop_shortcut() {
                                    Ok(_) => {
                                        self.desktop_shortcut_exists = true;
                                        self.show_toast("已添加到桌面快捷方式");
                                    }
                                    Err(e) => {
                                        self.show_toast(format!("添加桌面快捷方式失败: {}", e));
                                    }
                                }
                            }
                        }
                    });
                });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("发送本机测试弹窗").clicked() {
                        let ctx_slot = Arc::new(std::sync::Mutex::new(Some(ctx.clone())));
                        match crate::toast::show_phone_notification_toast(
                            "local-test".to_string(),
                            "Meow",
                            "桌面通知测试",
                            "如果您在右下角看到横幅并在通知中心可见，说明系统原生提醒已就绪",
                            true,
                            true,
                            high_prio,
                            self.cmd_tx.clone(),
                            ctx_slot,
                        ) {
                            Ok(()) => self.show_toast("已触发 Windows 原生通知弹窗"),
                            Err(e) => self.show_toast(format!("弹窗失败: {}", e)),
                        }
                    }
                    if ui
                        .button("打开 Windows 优先通知设置（允许勿扰弹窗）")
                        .on_hover_text("在 Windows 通知设置中点击「设置优先通知」并添加 Meow")
                        .clicked()
                    {
                        let _ = std::process::Command::new("explorer")
                            .arg("ms-settings:notifications")
                            .spawn();
                    }
                });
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
                        if ui.button("打开日志目录").clicked() {
                            let dir = crate::app_state::log_dir();
                            let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                        }
                        if ui.button("拉取手机日志").clicked() {
                            let _ = self.cmd_tx.send(UiCommand::PullPhoneLogs);
                            self.show_toast("正在从手机拉取诊断日志...");
                        }
                        if ui.button("清空").clicked() {
                            self.shared.lock().unwrap().logs.clear();
                        }
                    }
                });

                if self.show_advanced_logs {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "本地日志文件: {}",
                            crate::app_state::desktop_log_path().display()
                        ))
                        .size(11.0)
                        .color(p.text_muted),
                    );
                    ui.add_space(6.0);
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
