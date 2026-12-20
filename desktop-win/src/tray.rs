use crate::app_state::UiCommand;
use anyhow::Result;
use eframe::egui;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static MAIN_UI_TID: AtomicU32 = AtomicU32::new(0);
static HIDDEN_TO_TRAY: AtomicBool = AtomicBool::new(false);
static HIDE_GEN: AtomicU64 = AtomicU64::new(0);

/// 当前主窗口是否处于隐藏到系统托盘状态（若外部工具重新显示了窗口会自动同步回可见态）
pub fn is_hidden_to_tray() -> bool {
    if !HIDDEN_TO_TRAY.load(Ordering::SeqCst) {
        return false;
    }
    let raw = MAIN_HWND.load(Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
            let hwnd = HWND(raw as *mut core::ffi::c_void);
            if IsWindowVisible(hwnd).as_bool() {
                HIDDEN_TO_TRAY.store(false, Ordering::SeqCst);
                return false;
            }
        }
    }
    true
}

/// 向隐藏中的主窗口显式投递一次 WM_PAINT，驱动 winit/eframe 完成当前排队的空帧并切回 ControlFlow::Wait，
/// 彻底避免 Windows 不向 SW_HIDE 窗口合成 WM_PAINT 导致的 ControlFlow::Poll 单核忙等死循环。
fn post_hidden_paint_drain() {
    let raw = MAIN_HWND.load(Ordering::SeqCst);
    if raw == 0 {
        return;
    }
    unsafe {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_PAINT};
        let hwnd = HWND(raw as *mut core::ffi::c_void);
        let _ = PostMessageW(hwnd, WM_PAINT, WPARAM(0), LPARAM(0));
    }
}

/// 隐藏到托盘后主动修剪进程物理工作集，降低常驻内存占用
pub fn trim_process_working_set() {
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// 读取主 UI 线程累计 CPU 时间（单位：100ns），用于在隐藏态下兜底检测 eframe 是否被系统消息再次推入 Poll
fn query_ui_thread_cpu_100ns() -> Option<u64> {
    let tid = MAIN_UI_TID.load(Ordering::SeqCst);
    if tid == 0 {
        return None;
    }
    unsafe {
        use windows::Win32::Foundation::{CloseHandle, FILETIME};
        use windows::Win32::System::Threading::{
            GetThreadTimes, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
        };
        let handle = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, tid).ok()?;
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let ok = GetThreadTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user).is_ok();
        let _ = CloseHandle(handle);
        if !ok {
            return None;
        }
        let k = ((kernel.dwHighDateTime as u64) << 32) | (kernel.dwLowDateTime as u64);
        let u = ((user.dwHighDateTime as u64) << 32) | (user.dwLowDateTime as u64);
        Some(k.saturating_add(u))
    }
}

/// 缓存本进程的主窗口 HWND 与 UI 线程 ID（在主窗口首次可见时调用，后续隐藏到托盘后也能精准拉回）
pub fn capture_main_window_hwnd() {
    let mut raw = MAIN_HWND.load(Ordering::SeqCst);
    if raw == 0 {
        if let Some(hwnd) = find_main_window_hwnd() {
            MAIN_HWND.store(hwnd, Ordering::SeqCst);
            raw = hwnd;
        }
    }
    if raw != 0 && MAIN_UI_TID.load(Ordering::SeqCst) == 0 {
        unsafe {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
            let tid = GetWindowThreadProcessId(HWND(raw as *mut core::ffi::c_void), None);
            if tid != 0 {
                MAIN_UI_TID.store(tid, Ordering::SeqCst);
            }
        }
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
                if s.starts_with("Meow") {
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

/// 通过 Win32 原生 ShowWindow/AttachThreadInput/SetForegroundWindow 强制恢复被隐藏到托盘或后台的主窗口
pub fn bring_main_window_to_front(ctx_slot: &Arc<Mutex<Option<egui::Context>>>) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::AttachThreadInput;
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId,
        IsIconic, SetForegroundWindow, SetWindowPos, ShowWindow, ASFW_ANY, HWND_NOTOPMOST,
        HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_RESTORE, SW_SHOW,
    };

    HIDDEN_TO_TRAY.store(false, Ordering::SeqCst);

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

            let fg_hwnd = GetForegroundWindow();
            let fg_tid = if !fg_hwnd.0.is_null() {
                GetWindowThreadProcessId(fg_hwnd, None)
            } else {
                0
            };
            let target_tid = GetWindowThreadProcessId(hwnd, None);
            let attached = fg_tid != 0 && target_tid != 0 && fg_tid != target_tid
                && AttachThreadInput(fg_tid, target_tid, true).as_bool();

            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);

            if attached {
                let _ = AttachThreadInput(fg_tid, target_tid, false);
            }
        }
    }

    if let Some(ctx) = ctx_slot.lock().unwrap().as_ref() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }
}

/// 将主窗口安全隐藏到系统托盘（优先缓存 HWND 后再隐藏，并清理残留重绘避免 eframe 进入 ControlFlow::Poll 忙等）
pub fn hide_main_window_to_tray(ctx: &egui::Context) {
    capture_main_window_hwnd();
    HIDDEN_TO_TRAY.store(true, Ordering::SeqCst);
    HIDE_GEN.fetch_add(1, Ordering::SeqCst);
    let raw = MAIN_HWND.load(Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
            let hwnd = HWND(raw as *mut core::ffi::c_void);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        // ShowWindow(SW_HIDE) 会触发 WM_KILLFOCUS/CursorLeft 进而令 eframe 排队一次重绘并置 Poll；
        // 立即投递 WM_PAINT 让该空帧在隐藏后立刻结算回 ControlFlow::Wait。
        post_hidden_paint_drain();
    } else {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }
}

pub struct TrayController {
    _tray: TrayIcon,
}

pub const BRAND_ICON_PNG: &[u8] = include_bytes!("../assets/meow-icon.png");

/// 加载内嵌的 Meow 品牌默认图标（供主窗口、任务栏、系统托盘与顶部品牌标识复用）
pub fn load_brand_icon_data() -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(BRAND_ICON_PNG).ok()
}

fn generate_brand_icon() -> Result<Icon> {
    if let Some(icon_data) = load_brand_icon_data() {
        return Ok(Icon::from_rgba(
            icon_data.rgba,
            icon_data.width,
            icon_data.height,
        )?);
    }
    // 兜底：32x32 蓝色圆角底
    let w = 32usize;
    let h = 32usize;
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) * 4;
            rgba[idx] = 59;
            rgba[idx + 1] = 130;
            rgba[idx + 2] = 246;
            rgba[idx + 3] = 255;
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
        let item_show = MenuItem::new("打开 Meow 主窗口", true, None);
        let item_wake = MenuItem::new("唤醒并连接手机", true, None);
        let item_sleep = MenuItem::new("暂停连接（手机零后台待机）", true, None);
        let item_quit = MenuItem::new("退出 Meow", true, None);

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
            .with_tooltip("Meow — 跨端低功耗加密互联")
            .with_icon(icon)
            .build()?;

        // 后台监听托盘点击与右键菜单（采用 Win32 原生 ShowWindow，100% 瞬间拉起）
        // 同时承担隐藏态的 WM_PAINT 排空、工作集修剪与 Poll 兜底看门狗
        let ctx_ref = Arc::clone(&egui_ctx_slot);
        let tx_ref = cmd_tx.clone();
        std::thread::spawn(move || {
            let mut last_hide_gen = HIDE_GEN.load(Ordering::SeqCst);
            let mut pending_drain_at: Option<Instant> = None;
            let mut pending_drain2_at: Option<Instant> = None;
            let mut pending_trim_at: Option<Instant> = None;
            let mut last_cpu_check = Instant::now();
            let mut last_ui_cpu_100ns = query_ui_thread_cpu_100ns();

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

                let cur_gen = HIDE_GEN.load(Ordering::SeqCst);
                if cur_gen != last_hide_gen {
                    last_hide_gen = cur_gen;
                    let now = Instant::now();
                    pending_drain_at = Some(now + Duration::from_millis(120));
                    pending_drain2_at = Some(now + Duration::from_millis(320));
                    pending_trim_at = Some(now + Duration::from_millis(520));
                    last_cpu_check = now;
                    last_ui_cpu_100ns = query_ui_thread_cpu_100ns();
                }

                if is_hidden_to_tray() {
                    let now = Instant::now();
                    if let Some(t) = pending_drain_at {
                        if now >= t {
                            pending_drain_at = None;
                            post_hidden_paint_drain();
                        }
                    }
                    if let Some(t) = pending_drain2_at {
                        if now >= t {
                            pending_drain2_at = None;
                            post_hidden_paint_drain();
                        }
                    }
                    if let Some(t) = pending_trim_at {
                        if now >= t {
                            pending_trim_at = None;
                            trim_process_working_set();
                            last_cpu_check = now;
                            last_ui_cpu_100ns = query_ui_thread_cpu_100ns();
                        }
                    }
                    // 兜底看门狗：隐藏期间若因迟到窗口消息或系统主题/DPI/显示变更再次触发 eframe Poll，500ms 内自动投递 WM_PAINT 复位回 Wait
                    if now.duration_since(last_cpu_check) >= Duration::from_millis(500) {
                        last_cpu_check = now;
                        let cur_cpu = query_ui_thread_cpu_100ns();
                        if let (Some(prev), Some(curr)) = (last_ui_cpu_100ns, cur_cpu) {
                            // 30ms = 300_000 * 100ns
                            if curr.saturating_sub(prev) > 300_000 {
                                post_hidden_paint_drain();
                            }
                        }
                        last_ui_cpu_100ns = cur_cpu;
                    }
                } else {
                    pending_drain_at = None;
                    pending_drain2_at = None;
                    pending_trim_at = None;
                }

                std::thread::sleep(Duration::from_millis(80));
            }
        });

        Ok(Self { _tray: tray })
    }
}
