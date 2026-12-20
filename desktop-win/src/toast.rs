use crate::app_state::UiCommand;
use crate::tray::bring_main_window_to_front;
use anyhow::Result;
use eframe::egui;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::mpsc::UnboundedSender;
use windows::core::{IInspectable, Interface, GUID, HSTRING, PCWSTR, PROPVARIANT};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{IPropertyValue, TypedEventHandler};
use windows::UI::Notifications::{
    ToastActivatedEventArgs, ToastNotification, ToastNotificationManager, ToastNotificationPriority,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
    REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PROPERTYKEY};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, IShellLinkW, SHChangeNotify, SHGetKnownFolderPath,
    SetCurrentProcessExplicitAppUserModelID, ShellLink, KF_FLAG_DEFAULT, SHCNE_CREATE,
    SHCNE_DELETE, SHCNE_UPDATEITEM, SHCNF_PATHW,
};

const APP_AUMID: &str = "Meow.Desktop";
static ACTIVE_TOASTS: OnceLock<Mutex<VecDeque<ToastNotification>>> = OnceLock::new();

fn retain_active_toast(toast: ToastNotification) {
    let store = ACTIVE_TOASTS.get_or_init(|| Mutex::new(VecDeque::with_capacity(32)));
    if let Ok(mut guard) = store.lock() {
        while guard.len() >= 32 {
            guard.pop_front();
        }
        guard.push_back(toast);
    }
}

unsafe fn set_reg_sz(subkey: &str, name: Option<&str>, value: &str) {
    let subkey_w = HSTRING::from(subkey);
    let mut hkey = HKEY::default();
    if RegCreateKeyExW(
        HKEY_CURRENT_USER,
        PCWSTR(subkey_w.as_ptr()),
        0,
        PCWSTR::null(),
        REG_OPTION_NON_VOLATILE,
        KEY_WRITE,
        None,
        &mut hkey,
        None,
    )
    .is_ok()
    {
        let name_h = name.map(HSTRING::from);
        let name_ptr = name_h
            .as_ref()
            .map(|h| PCWSTR(h.as_ptr()))
            .unwrap_or(PCWSTR::null());
        let mut wide: Vec<u16> = value.encode_utf16().collect();
        wide.push(0);
        let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
        let _ = RegSetValueExW(hkey, name_ptr, 0, REG_SZ, Some(bytes));
        let _ = RegCloseKey(hkey);
    }
}

/// 注册当前用户级 meow:// 自定义协议（无需管理员权限），确保点击系统通知卡片（含通知中心历史卡片）100% 唤起并切到 Meow 主窗口
fn register_meow_url_protocol() {
    let Ok(exe_path) = std::env::current_exe() else {
        return;
    };
    let exe_str = exe_path.to_string_lossy();
    let icon_val = format!("{},0", exe_str);
    let cmd_val = format!("\"{}\" --open \"%1\"", exe_str);
    unsafe {
        set_reg_sz(r"Software\Classes\meow", None, "URL:Meow Protocol");
        set_reg_sz(r"Software\Classes\meow", Some("URL Protocol"), "");
        set_reg_sz(r"Software\Classes\meow\DefaultIcon", None, &icon_val);
        set_reg_sz(r"Software\Classes\meow\shell\open\command", None, &cmd_val);
    }
}

/// 在指定路径创建/更新指向当前可执行文件的 Windows 快捷方式（含默认图标与 AUMID）
/// 必须在独立子线程中初始化/反初始化 COM，绝不污染主 GUI 线程的 STA / OleInitialize 状态
fn create_windows_shortcut(lnk_path: PathBuf) -> Result<()> {
    let exe_path = std::env::current_exe()?;
    let exe_dir = exe_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let existed = lnk_path.exists();

    std::thread::spawn(move || -> Result<()> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let need_uninit = hr.is_ok();
            let res = (|| -> Result<()> {
                let shell_link: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                let exe_h = HSTRING::from(exe_path.to_string_lossy().as_ref());
                let dir_h = HSTRING::from(exe_dir.to_string_lossy().as_ref());
                let desc_h = HSTRING::from("Meow 跨端低功耗加密互联");

                shell_link.SetPath(PCWSTR(exe_h.as_ptr()))?;
                shell_link.SetWorkingDirectory(PCWSTR(dir_h.as_ptr()))?;
                shell_link.SetDescription(PCWSTR(desc_h.as_ptr()))?;
                shell_link.SetIconLocation(PCWSTR(exe_h.as_ptr()), 0)?;

                // 写入 PKEY_AppUserModel_ID = {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, pid=5
                let prop_store: IPropertyStore = shell_link.cast()?;
                let pkey_aumid = PROPERTYKEY {
                    fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
                    pid: 5,
                };
                let prop_val = PROPVARIANT::from(APP_AUMID);
                prop_store.SetValue(&pkey_aumid, &prop_val)?;
                prop_store.Commit()?;

                if let Some(parent) = lnk_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }

                let persist_file: IPersistFile = shell_link.cast()?;
                let lnk_h = HSTRING::from(lnk_path.to_string_lossy().as_ref());
                persist_file.Save(PCWSTR(lnk_h.as_ptr()), true)?;

                let event = if existed {
                    SHCNE_UPDATEITEM
                } else {
                    SHCNE_CREATE
                };
                SHChangeNotify(event, SHCNF_PATHW, Some(lnk_h.as_ptr() as *const _), None);
                Ok(())
            })();
            if need_uninit {
                windows::Win32::System::Com::CoUninitialize();
            }
            res
        }
    })
    .join()
    .map_err(|_| anyhow::anyhow!("shortcut thread panicked"))?
}

/// 获取当前用户真实的 Windows 桌面目录（兼容 OneDrive 重定向与自定义桌面位置）
pub fn desktop_shortcut_path() -> Result<PathBuf> {
    let desktop_dir = unsafe {
        match SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) {
            Ok(pwstr) => {
                let s = pwstr.to_string();
                CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
                s.ok().map(PathBuf::from)
            }
            Err(_) => None,
        }
    };
    let dir = match desktop_dir {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => PathBuf::from(std::env::var("USERPROFILE")?).join("Desktop"),
    };
    Ok(dir.join("Meow.lnk"))
}

pub fn is_desktop_shortcut_present() -> bool {
    desktop_shortcut_path()
        .map(|p| p.exists())
        .unwrap_or(false)
}

pub fn create_desktop_shortcut() -> Result<PathBuf> {
    let lnk_path = desktop_shortcut_path()?;
    create_windows_shortcut(lnk_path.clone())?;
    Ok(lnk_path)
}

pub fn remove_desktop_shortcut() -> Result<()> {
    let lnk_path = desktop_shortcut_path()?;
    if lnk_path.exists() {
        std::fs::remove_file(&lnk_path)?;
        let lnk_h = HSTRING::from(lnk_path.to_string_lossy().as_ref());
        unsafe {
            SHChangeNotify(
                SHCNE_DELETE,
                SHCNF_PATHW,
                Some(lnk_h.as_ptr() as *const _),
                None,
            );
        }
    }
    Ok(())
}

/// 创建/更新开始菜单快捷方式并写入 System.AppUserModel.ID，这是 Windows 10/11 非打包 Win32 程序弹出原生 Toast 并进入通知中心的硬性要求
fn ensure_start_menu_shortcut() -> Result<()> {
    let appdata = std::env::var("APPDATA")?;
    let lnk_path = PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Meow.lnk");
    create_windows_shortcut(lnk_path)
}

/// 注册当前用户级 AUMID + 开始菜单快捷方式（无需管理员权限），确保 Windows 11 原生弹窗与右下角通知中心 100% 可用
pub fn init_toast_aumid() {
    unsafe {
        let aumid_w = HSTRING::from(APP_AUMID);
        let _ = SetCurrentProcessExplicitAppUserModelID(PCWSTR(aumid_w.as_ptr()));

        let subkey = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{}", APP_AUMID));
        let mut hkey = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .is_ok()
        {
            let name = HSTRING::from("DisplayName");
            let val: Vec<u16> = "Meow\0".encode_utf16().collect();
            let val_bytes =
                std::slice::from_raw_parts(val.as_ptr() as *const u8, val.len() * 2);
            let _ = RegSetValueExW(
                hkey,
                PCWSTR(name.as_ptr()),
                0,
                REG_SZ,
                Some(val_bytes),
            );

            let show_name = HSTRING::from("ShowInSettings");
            let show_val: u32 = 1;
            let _ = RegSetValueExW(
                hkey,
                PCWSTR(show_name.as_ptr()),
                0,
                REG_DWORD,
                Some(&show_val.to_le_bytes()),
            );
            let _ = RegCloseKey(hkey);
        }
    }

    let _ = ensure_start_menu_shortcut();
    register_meow_url_protocol();
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 弹出 Windows 右下角原生通知横幅并写入系统通知中心，支持高优先级置顶、弹窗内直接回复、标为已读、同步清除或点击拉起主窗口
pub fn show_phone_notification_toast(
    notif_key: String,
    app_name: &str,
    title: &str,
    text: &str,
    can_reply: bool,
    can_dismiss: bool,
    high_priority: bool,
    cmd_tx: UnboundedSender<UiCommand>,
    egui_ctx_slot: Arc<Mutex<Option<egui::Context>>>,
) -> Result<()> {
    let header_raw = if title.is_empty() {
        app_name.to_string()
    } else if title.starts_with(app_name) {
        title.to_string()
    } else {
        format!("{} · {}", app_name, title)
    };
    let header = xml_escape(&header_raw);
    let body = xml_escape(if text.is_empty() { title } else { text });
    let actions_xml = if can_reply {
        r#"
        <actions>
            <input id="replyBox" type="text" placeHolderContent="输入回复直接发送至手机..." />
            <action content="回复" activationType="foreground" arguments="reply" hint-inputId="replyBox" />
            <action content="已读" activationType="foreground" arguments="read" />
            <action content="清理" activationType="foreground" arguments="dismiss" />
        </actions>
        "#
    } else if can_dismiss {
        r#"
        <actions>
            <action content="标为已读" activationType="foreground" arguments="read" />
            <action content="在手机上清理" activationType="foreground" arguments="dismiss" />
        </actions>
        "#
    } else {
        r#"
        <actions>
            <action content="标为已读" activationType="foreground" arguments="read" />
        </actions>
        "#
    };

    let scenario = if high_priority { "urgent" } else { "default" };
    let xml_str = format!(
        r#"<toast activationType="protocol" launch="meow://open?page=notifications" scenario="{}">
            <visual>
                <binding template="ToastGeneric">
                    <text>{}</text>
                    <text>{}</text>
                </binding>
            </visual>
            <audio src="ms-winsoundevent:Notification.Default" loop="false" />
            {}
        </toast>"#,
        scenario, header, body, actions_xml
    );

    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml_str))?;

    let toast = ToastNotification::CreateToastNotification(&doc)?;
    if high_priority {
        let _ = toast.SetPriority(ToastNotificationPriority::High);
    }
    let key_for_cb = notif_key.clone();
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
        move |_sender, args| {
            if let Some(insp) = args {
                if let Ok(act_args) = insp.cast::<ToastActivatedEventArgs>() {
                    let arg_str = act_args
                        .Arguments()
                        .map(|h| h.to_string())
                        .unwrap_or_default();
                    if arg_str == "reply" {
                        if let Ok(inputs) = act_args.UserInput() {
                            if let Ok(val) = inputs.Lookup(&HSTRING::from("replyBox")) {
                                if let Ok(pv) = val.cast::<IPropertyValue>() {
                                    if let Ok(reply_text) = pv.GetString() {
                                        let trimmed = reply_text.to_string();
                                        if !trimmed.trim().is_empty() {
                                            let _ = cmd_tx.send(UiCommand::ReplyNotification {
                                                notif_key: key_for_cb.clone(),
                                                reply_text: trimmed.trim().to_string(),
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    } else if arg_str == "read" {
                        let _ = cmd_tx.send(UiCommand::MarkNotificationRead(key_for_cb.clone()));
                    } else if arg_str == "dismiss" {
                        let _ = cmd_tx.send(UiCommand::DismissNotification(key_for_cb.clone()));
                    } else {
                        // 点击通知主体：直接把隐藏在托盘的主窗口拉到前台
                        bring_main_window_to_front(&egui_ctx_slot);
                    }
                }
            }
            Ok(())
        },
    ))?;

    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_AUMID))?;
    notifier.Show(&toast)?;
    retain_active_toast(toast);
    Ok(())
}
