use crate::app_state::UiCommand;
use anyhow::Result;
use tokio::sync::mpsc::UnboundedSender;
use windows::core::{IInspectable, Interface, HSTRING, PCWSTR};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{IPropertyValue, TypedEventHandler};
use windows::UI::Notifications::{
    ToastActivatedEventArgs, ToastNotification, ToastNotificationManager,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

const APP_AUMID: &str = "CrossSync.Desktop";

/// 注册当前用户级 AUMID（无需管理员权限），确保未打包 Win32 EXE 也能正常弹出 Windows 原生交互式 Toast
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
            let val: Vec<u16> = "CrossSync\0".encode_utf16().collect();
            let val_bytes =
                std::slice::from_raw_parts(val.as_ptr() as *const u8, val.len() * 2);
            let _ = RegSetValueExW(
                hkey,
                PCWSTR(name.as_ptr()),
                0,
                REG_SZ,
                Some(val_bytes),
            );
            let _ = RegCloseKey(hkey);
        }
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 弹出 Windows 右下角原生通知横幅，支持在弹窗内直接输入回复或一键清除手机通知
pub fn show_phone_notification_toast(
    notif_key: String,
    app_name: &str,
    title: &str,
    text: &str,
    can_reply: bool,
    can_dismiss: bool,
    cmd_tx: UnboundedSender<UiCommand>,
) -> Result<()> {
    let header = xml_escape(&format!("{} · {}", app_name, title));
    let body = xml_escape(text);
    let actions_xml = if can_reply {
        r#"
        <actions>
            <input id="replyBox" type="text" placeHolderContent="输入回复直接发送至手机..." />
            <action content="回复" activationType="foreground" arguments="reply" hint-inputId="replyBox" />
            <action content="已读" activationType="foreground" arguments="read" />
            <action content="同步清除" activationType="foreground" arguments="dismiss" />
        </actions>
        "#
    } else if can_dismiss {
        r#"
        <actions>
            <action content="标为已读" activationType="foreground" arguments="read" />
            <action content="在手机上清除" activationType="foreground" arguments="dismiss" />
        </actions>
        "#
    } else {
        r#"
        <actions>
            <action content="标为已读" activationType="foreground" arguments="read" />
        </actions>
        "#
    };

    let xml_str = format!(
        r#"<toast launch="open">
            <visual>
                <binding template="ToastGeneric">
                    <text>{}</text>
                    <text>{}</text>
                </binding>
            </visual>
            {}
        </toast>"#,
        header, body, actions_xml
    );

    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml_str))?;

    let toast = ToastNotification::CreateToastNotification(&doc)?;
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
                    }
                }
            }
            Ok(())
        },
    ))?;

    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_AUMID))?;
    notifier.Show(&toast)?;
    Ok(())
}
