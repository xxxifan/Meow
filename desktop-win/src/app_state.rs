use crate::capabilities::LocalCapabilities;
use crate::config::AppConfig;
use crate::protocol::FeatureConfig;
use crate::wifi_direct::WifiDirectInfo;
use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_FILE_BYTES: u64 = 2 * 1024 * 1024;
static LOG_FILE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub fn log_dir() -> PathBuf {
    let base = std::env::var("MEOW_LOG_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var("APPDATA")
                .map(|p| PathBuf::from(p).join("Meow").join("logs"))
                .unwrap_or_else(|_| PathBuf::from("logs"))
        });
    let _ = std::fs::create_dir_all(&base);
    base
}

pub fn desktop_log_path() -> PathBuf {
    log_dir().join("desktop-win.log")
}

pub fn android_peer_log_path() -> PathBuf {
    log_dir().join("android-peer.log")
}

fn append_persistent_log(line: &str) {
    let lock = LOG_FILE_LOCK.get_or_init(|| Mutex::new(()));
    let Ok(_guard) = lock.lock() else {
        return;
    };
    let path = desktop_log_path();
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() >= MAX_LOG_FILE_BYTES {
            let prev = log_dir().join("desktop-win.prev.log");
            let _ = std::fs::remove_file(&prev);
            let _ = std::fs::rename(&path, &prev);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{}", line);
        let _ = f.flush();
    }
}

pub fn save_android_peer_logs(lines: &[String]) -> std::io::Result<PathBuf> {
    let path = android_peer_log_path();
    let mut content = String::new();
    content.push_str(&format!("# Synced from Android at {}\n", now_ymdhms_ms()));
    for l in lines {
        content.push_str(l);
        content.push('\n');
    }
    std::fs::write(&path, content)?;
    Ok(path)
}

#[derive(Debug, Clone)]
pub struct NotificationItem {
    pub seq_id: u64,
    pub notif_key: String,
    #[allow(dead_code)]
    pub package_name: String,
    pub app_name: String,
    pub title: String,
    pub text: String,
    pub can_reply: bool,
    pub can_dismiss: bool,
    pub is_read: bool,
    pub highlight_unread: bool,
    pub is_dismissed: bool,
    pub reply_draft: String,
    pub received_time: String,
}

#[derive(Debug, Clone)]
pub struct ChatItem {
    pub seq_id: u64,
    pub from_pc: bool,
    pub is_file: bool,
    pub sender: String,
    pub text: String,
    pub time: String,
}

#[derive(Debug, Clone)]
pub struct ClipboardHistoryItem {
    pub from_phone: bool,
    pub origin: String,
    pub text: String,
    pub time: String,
}

#[derive(Debug, Clone)]
pub enum UiCommand {
    StartWake,
    SleepPhone,
    StopPhone,
    UpdateFeatures(FeatureConfig),
    PullClipboard,
    PushClipboard(String),
    SendChat(String),
    SendFile(PathBuf),
    SendFileBytes { file_name: String, bytes: Vec<u8> },
    ReplyNotification { notif_key: String, reply_text: String },
    DismissNotification(String),
    MarkNotificationRead(String),
    #[allow(dead_code)]
    StartWifiDirect,
    #[allow(dead_code)]
    StopWifiDirect,
    PullPhoneLogs,
    Shutdown,
}

pub struct AppSharedState {
    pub device_name: String,
    pub capabilities: LocalCapabilities,
    pub wake_beacon_active: bool,
    pub rolling_tag_hex: String,
    pub phone_state: String,
    pub active_transport: String, // "NONE" | "BLE" | "LAN" | "WIFI_DIRECT"
    pub peer_name: Option<String>,
    pub peer_addr: Option<String>,
    pub e2ee_established: bool,
    pub features: FeatureConfig,
    pub wifi_direct: Option<WifiDirectInfo>,
    pub notifications: Vec<NotificationItem>,
    pub chats: Vec<ChatItem>,
    pub last_clipboard_from_phone: String,
    pub last_synced_clipboard_hash: Option<String>,
    pub clipboard_history: VecDeque<ClipboardHistoryItem>,
    pub logs: VecDeque<String>,
    pub download_dir: PathBuf,
    pub pending_deep_off: bool,
    pub unexpected_disconnect: bool,
    pub disconnect_reason: Option<String>,
    pub local_pause_in_progress: bool,
    pub config: AppConfig,
    pub next_seq: u64,
    pub open_notifications_requested: bool,
}

impl AppSharedState {
    pub fn new(device_name: String, capabilities: LocalCapabilities, config: AppConfig) -> Self {
        let download_dir = std::env::var("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Downloads").join("Meow"))
            .unwrap_or_else(|_| PathBuf::from("downloads"));
        let _ = std::fs::create_dir_all(&download_dir);
        let mut features = FeatureConfig::default();
        features.ignore_system_notifications = config.ignore_system_notifications;
        Self {
            device_name,
            capabilities,
            wake_beacon_active: false,
            rolling_tag_hex: String::new(),
            phone_state: "待机中".to_string(),
            active_transport: "NONE".to_string(),
            peer_name: None,
            peer_addr: None,
            e2ee_established: false,
            features,
            wifi_direct: None,
            notifications: Vec::new(),
            chats: Vec::new(),
            last_clipboard_from_phone: String::new(),
            last_synced_clipboard_hash: None,
            clipboard_history: VecDeque::with_capacity(16),
            logs: VecDeque::with_capacity(200),
            download_dir,
            pending_deep_off: false,
            unexpected_disconnect: false,
            disconnect_reason: None,
            local_pause_in_progress: false,
            config,
            next_seq: 1,
            open_notifications_requested: false,
        }
    }

    pub fn alloc_seq(&mut self) -> u64 {
        let id = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        id
    }

    pub fn push_chat(&mut self, from_pc: bool, is_file: bool, sender: String, text: String) {
        let seq_id = self.alloc_seq();
        self.chats.push(ChatItem {
            seq_id,
            from_pc,
            is_file,
            sender,
            text,
            time: now_hms(),
        });
        if self.chats.len() > 300 {
            let excess = self.chats.len() - 300;
            self.chats.drain(0..excess);
        }
    }

    pub fn record_clipboard(&mut self, from_phone: bool, origin: String, text: String) {
        if from_phone {
            self.last_clipboard_from_phone = text.clone();
        }
        // 避免连续相同内容刷屏
        if let Some(front) = self.clipboard_history.front_mut() {
            if front.text == text && front.from_phone == from_phone {
                front.time = now_hms();
                return;
            }
        }
        self.clipboard_history.push_front(ClipboardHistoryItem {
            from_phone,
            origin,
            text,
            time: now_hms(),
        });
        while self.clipboard_history.len() > 12 {
            self.clipboard_history.pop_back();
        }
    }

    pub fn mark_notification_read(&mut self, notif_key: &str) {
        for n in &mut self.notifications {
            if notif_key == "*" || n.notif_key == notif_key {
                n.is_read = true;
                n.highlight_unread = false;
            }
        }
    }

    /// 从其他页或其他软件切入时：清理上一轮旧高亮，将本轮未读通知设为已读并保留高亮以供一眼辨认
    pub fn mark_unread_read_and_highlight(&mut self) -> usize {
        let mut newly_marked = 0usize;
        for n in &mut self.notifications {
            if !n.is_read {
                n.is_read = true;
                n.highlight_unread = true;
                newly_marked += 1;
            } else {
                n.highlight_unread = false;
            }
        }
        newly_marked
    }

    pub fn mark_notification_dismissed(&mut self, notif_key: &str) {
        for n in &mut self.notifications {
            if notif_key == "*" || n.notif_key == notif_key {
                n.is_dismissed = true;
                n.is_read = true;
                n.highlight_unread = false;
            }
        }
    }

    pub fn delete_notification(&mut self, notif_key: &str) {
        if notif_key == "*" {
            self.notifications.clear();
        } else {
            self.notifications.retain(|n| n.notif_key != notif_key);
        }
    }

    pub fn unread_notification_count(&self) -> usize {
        self.notifications.iter().filter(|n| !n.is_read).count()
    }

    pub fn push_log(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        let line = format!("[{}] {}", now_hms(), msg);
        let full_line = format!("[{}] {}", now_ymdhms_ms(), msg);
        println!("{}", line);
        append_persistent_log(&full_line);
        if self.logs.len() >= 250 {
            self.logs.pop_front();
        }
        self.logs.push_back(line);
    }
}

pub type SharedState = Arc<Mutex<AppSharedState>>;

pub fn now_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // UTC+8 本地时间显示
    let local = (secs + 8 * 3600) % 86400;
    let h = local / 3600;
    let m = (local % 3600) / 60;
    let s = local % 60;
    format!("{:02}:{:02}:{:02}", h, m, s)
}

pub fn now_ymdhms_ms() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs() + 8 * 3600;
    let millis = dur.subsec_millis();
    let days = (total_secs / 86400) as i64;
    let sod = total_secs % 86400;
    let h = sod / 3600;
    let m = (sod % 3600) / 60;
    let s = sod % 60;
    // Howard Hinnant civil-from-days algorithm (UTC+8)
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        yr, mo, d, h, m, s, millis
    )
}

pub fn now_ymdhms_compact() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs() + 8 * 3600;
    let days = (total_secs / 86400) as i64;
    let sod = total_secs % 86400;
    let h = sod / 3600;
    let m = (sod % 3600) / 60;
    let s = sod % 60;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };
    format!("{:04}{:02}{:02}_{:02}{:02}{:02}", yr, mo, d, h, m, s)
}
