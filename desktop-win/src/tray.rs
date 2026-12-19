use crate::app_state::UiCommand;
use anyhow::Result;
use eframe::egui;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub struct TrayController {
    _tray: TrayIcon,
}

fn generate_brand_icon() -> Result<Icon> {
    // 32x32 矢量绘制圆角靛蓝底 + 白色双链节点图标，零外部 .ico 文件依赖
    let w = 32usize;
    let h = 32usize;
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let dx = (x as f32 - 15.5).abs();
            let dy = (y as f32 - 15.5).abs();
            // 圆角矩形判定
            let in_box = if dx > 10.5 && dy > 10.5 {
                (dx - 10.5).hypot(dy - 10.5) <= 5.0
            } else {
                dx <= 15.5 && dy <= 15.5
            };
            if !in_box {
                continue;
            }
            // 内环互联图形（双环 C/S 轮廓）
            let d1 = ((x as f32 - 12.5).powi(2) + (y as f32 - 16.0).powi(2)).sqrt();
            let d2 = ((x as f32 - 19.5).powi(2) + (y as f32 - 16.0).powi(2)).sqrt();
            let is_ring = (d1 >= 4.2 && d1 <= 6.4) || (d2 >= 4.2 && d2 <= 6.4);
            if is_ring {
                rgba[idx] = 255;
                rgba[idx + 1] = 255;
                rgba[idx + 2] = 255;
                rgba[idx + 3] = 255;
            } else {
                // 电光蓝渐变底色
                rgba[idx] = 56;
                rgba[idx + 1] = 122;
                rgba[idx + 2] = 246;
                rgba[idx + 3] = 255;
            }
        }
    }
    Ok(Icon::from_rgba(rgba, w as u32, h as u32)?)
}

impl TrayController {
    pub fn start(
        egui_ctx_slot: Arc<Mutex<Option<egui::Context>>>,
        cmd_tx: UnboundedSender<UiCommand>,
        allow_real_exit: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Self> {
        let menu = Menu::new();
        let item_show = MenuItem::new("打开 CrossSync 主窗口", true, None);
        let item_wake = MenuItem::new("唤醒并连接手机", true, None);
        let item_sleep = MenuItem::new("暂停连接（手机零后台待机）", true, None);
        let item_quit = MenuItem::new("退出 CrossSync", true, None);

        let id_show: MenuId = item_show.id().clone();
        let id_wake: MenuId = item_wake.id().clone();
        let id_sleep: MenuId = item_sleep.id().clone();
        let id_quit: MenuId = item_quit.id().clone();

        menu.append(&item_show)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&item_wake)?;
        menu.append(&item_sleep)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&item_quit)?;

        let icon = generate_brand_icon()?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("CrossSync — 跨端加密互联")
            .with_icon(icon)
            .build()?;

        // 后台监听托盘点击与右键菜单（窗口隐藏时也能秒级唤醒！）
        let ctx_ref = Arc::clone(&egui_ctx_slot);
        let tx_ref = cmd_tx.clone();
        std::thread::spawn(move || {
            let show_window = || {
                if let Some(ctx) = ctx_ref.lock().unwrap().as_ref() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx.request_repaint();
                }
            };

            loop {
                while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = ev
                    {
                        show_window();
                    }
                }
                while let Ok(ev) = MenuEvent::receiver().try_recv() {
                    if ev.id == id_show {
                        show_window();
                    } else if ev.id == id_wake {
                        let _ = tx_ref.send(UiCommand::StartWake);
                    } else if ev.id == id_sleep {
                        let _ = tx_ref.send(UiCommand::SleepPhone);
                    } else if ev.id == id_quit {
                        allow_real_exit.store(true, std::sync::atomic::Ordering::SeqCst);
                        let _ = tx_ref.send(UiCommand::Shutdown);
                        if let Some(ctx) = ctx_ref.lock().unwrap().as_ref() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            ctx.request_repaint();
                        }
                        return;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
        });

        Ok(Self { _tray: tray })
    }
}
