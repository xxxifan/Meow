use crate::capabilities::LocalCapabilities;
use crate::config::AppConfig;
use crate::protocol::FeatureConfig;
use crate::wifi_direct::WifiDirectInfo;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct NotificationItem {
    pub notif_key: String,
    #[allow(dead_code)]
    pub package_name: String,
    pub app_name: String,
    pub title: String,
    pub text: String,
    pub can_reply: bool,
    pub can_dismiss: bool,
    pub reply_draft: String,
    pub received_time: String,
}

#[derive(Debug, Clone)]
pub struct ChatItem {
    pub from_pc: bool,
    pub sender: String,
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
    ReplyNotification { notif_key: String, reply_text: String },
    DismissNotification(String),
    #[allow(dead_code)]
    StartWifiDirect,
    #[allow(dead_code)]
    StopWifiDirect,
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
    pub logs: VecDeque<String>,
    pub download_dir: PathBuf,
    pub pending_deep_off: bool,
    pub config: AppConfig,
}

impl AppSharedState {
    pub fn new(device_name: String, capabilities: LocalCapabilities, config: AppConfig) -> Self {
        let download_dir = PathBuf::from(r"E:\Gemini\Project\CrossSyncPoC\downloads");
        let _ = std::fs::create_dir_all(&download_dir);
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
            features: FeatureConfig::default(),
            wifi_direct: None,
            notifications: Vec::new(),
            chats: Vec::new(),
            last_clipboard_from_phone: String::new(),
            logs: VecDeque::with_capacity(200),
            download_dir,
            pending_deep_off: false,
            config,
        }
    }

    pub fn push_log(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        let line = format!("[{}] {}", now_hms(), msg);
        println!("{}", line);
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
