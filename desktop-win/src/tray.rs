use crate::app_state::UiCommand;
use anyhow::Result;
use eframe::egui;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

/// 缓存本进程的主窗口 HWND（在主窗口首次可见时调用，后续隐藏到托盘后也能精准拉回）
pub fn capture_main_window_hwnd() {
    if MAIN_HWND.load(Ordering::SeqCst) != 0 {
        return;
    }
    if let Some(hwnd) = find_main_window_hwnd() {
        MAIN_HWND.store(hwnd, Ordering::SeqCst);
    }
}

fn find_main_window_hwnd() -> Option<isize> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId,
    };

    struct FindCtx {
        pid: u32,
        found: isize,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut FindCtx);
        let mut wpid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut wpid));
        if wpid == ctx.pid {
            let mut title = [0u16; 128];
            let len = GetWindowTextW(hwnd, &mut title);
            if len > 0 {
                let s = String::from_utf16_lossy(&title[..len as usize]);
                if s.starts_with("CrossSync") {
                    ctx.found = hwnd.0 as isize;
                    return BOOL(0);
                }
            }
        }
        BOOL(1)
    }

    unsafe {
        let mut ctx = FindCtx {
            pid: GetCurrentProcessId(),
            found: 0,
        };
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut FindCtx as isize));
        if ctx.found != 0 {
            Some(ctx.found)
        } else {
            None
        }
    }
}

/// 通过 Win32 原生 ShowWindow/SetForegroundWindow 强制恢复被隐藏到托盘的主窗口，彻底绕过 winit 隐藏休眠问题
pub fn bring_main_window_to_front(ctx_slot: &Arc<Mutex<Option<egui::Context>>>) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, BringWindowToTop, IsIconic, SetForegroundWindow, ShowWindow,
        ASFW_ANY, SW_RESTORE, SW_SHOW,
    };

    let mut raw = MAIN_HWND.load(Ordering::SeqCst);
    if raw == 0 {
        if let Some(found) = find_main_window_hwnd() {
            MAIN_HWND.store(found, Ordering::SeqCst);
            raw = found;
        }
    }

    if raw != 0 {
        unsafe {
            let hwnd = HWND(raw as *mut core::ffi::c_void);
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = ShowWindow(hwnd, SW_SHOW);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
        }
    }

    if let Some(ctx) = ctx_slot.lock().unwrap().as_ref() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }
}

/// 将主窗口安全隐藏到系统托盘（优先缓存 HWND 后再隐藏，保证 100% 可恢复）
pub fn hide_main_window_to_tray(ctx: &egui::Context) {
    capture_main_window_hwnd();
    let raw = MAIN_HWND.load(Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
            let hwnd = HWND(raw as *mut core::ffi::c_void);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    } else {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }
}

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
            let in_box = if dx > 10.5 && dy > 10.5 {
                (dx - 10.5).hypot(dy - 10.5) <= 5.0
            } else {
                dx <= 15.5 && dy <= 15.5
            };
            if !in_box {
                continue;
            }
            let d1 = ((x as f32 - 12.5).powi(2) + (y as f32 - 16.0).powi(2)).sqrt();
            let d2 = ((x as f32 - 19.5).powi(2) + (y as f32 - 16.0).powi(2)).sqrt();
            let is_ring = (d1 >= 4.2 && d1 <= 6.4) || (d2 >= 4.2 && d2 <= 6.4);
            if is_ring {
                rgba[idx] = 255;
                rgba[idx + 1] = 255;
                rgba[idx + 2] = 255;
                rgba[idx + 3] = 255;
            } else {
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

        // 后台监听托盘点击与右键菜单（采用 Win32 原生 ShowWindow，100% 瞬间拉起）
        let ctx_ref = Arc::clone(&egui_ctx_slot);
        let tx_ref = cmd_tx.clone();
        std::thread::spawn(move || {
            loop {
                while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
                    match ev {
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                        | TrayIconEvent::DoubleClick {
                            button: MouseButton::Left,
                            ..
                        } => {
                            bring_main_window_to_front(&ctx_ref);
                        }
                        _ => {}
                    }
                }
                while let Ok(ev) = MenuEvent::receiver().try_recv() {
                    if ev.id == id_show {
                        bring_main_window_to_front(&ctx_ref);
                    } else if ev.id == id_wake {
                        let _ = tx_ref.send(UiCommand::StartWake);
                    } else if ev.id == id_sleep {
                        let _ = tx_ref.send(UiCommand::SleepPhone);
                    } else if ev.id == id_quit {
                        allow_real_exit.store(true, Ordering::SeqCst);
                        let _ = tx_ref.send(UiCommand::Shutdown);
                        bring_main_window_to_front(&ctx_ref);
                        if let Some(ctx) = ctx_ref.lock().unwrap().as_ref() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            ctx.request_repaint();
                        }
                        return;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(45));
            }
        });

        Ok(Self { _tray: tray })
    }
}
