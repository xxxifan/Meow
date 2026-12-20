use crate::crypto::{compute_rolling_tag, current_time_window};
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

pub const BLE_COMPANY_ID: u16 = 0xFFFF;
/// v2 BLE 唤醒载荷前缀: "MW" + version(0x02)
pub const BLE_WAKE_MAGIC_V2: [u8; 3] = [0x4D, 0x57, 0x02];
pub const DEFAULT_LAN_PORT: u16 = 45890;

pub const SERVICE_UUID_STR: &str = "7b5e0001-8c3d-4a2b-9f1e-6d4c2b8a1000";
pub const CHAR_TX_UUID_STR: &str = "7b5e0002-8c3d-4a2b-9f1e-6d4c2b8a1000";
pub const CHAR_RX_UUID_STR: &str = "7b5e0003-8c3d-4a2b-9f1e-6d4c2b8a1000";

/// 帧类型常量（TCP 与 BLE 统一）
pub const FRAME_HANDSHAKE: u8 = 0x01;
pub const FRAME_ENC_CONTROL: u8 = 0x02;
pub const FRAME_ENC_FILE_CHUNK: u8 = 0x03;

/// 构造 17 字节 BLE 唤醒广播载荷：
/// [0..3]="MW\x02" | [3..11]=RollingWakeTag(8B) | [11..15]=LAN IPv4(4B) | [15..17]=LAN Port(2B BE)
pub fn build_ble_wake_payload_v2(lan_ip: Option<&str>, lan_port: u16) -> (u64, Vec<u8>, String) {
    let window = current_time_window();
    let tag = compute_rolling_tag(window);
    let ip_bytes = lan_ip
        .and_then(|s| s.parse::<Ipv4Addr>().ok())
        .map(|ip| ip.octets())
        .unwrap_or([0, 0, 0, 0]);

    let mut payload = Vec::with_capacity(17);
    payload.extend_from_slice(&BLE_WAKE_MAGIC_V2);
    payload.extend_from_slice(&tag);
    payload.extend_from_slice(&ip_bytes);
    payload.extend_from_slice(&lan_port.to_be_bytes());
    (window, payload, hex::encode(tag))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureConfig {
    /// "OFF" | "READ_ONLY" | "INTERACTIVE"
    pub notifications_mode: String,
    /// "OFF" | "ON_DEMAND" | "AUTO_SESSION"
    pub clipboard_mode: String,
    pub clipboard_lease_sec: u32,
    /// 不同步系统应用/厂商官方 App 的通知
    #[serde(default)]
    pub ignore_system_notifications: bool,
}

impl Default for FeatureConfig {
    fn default() -> Self {
        Self {
            notifications_mode: "INTERACTIVE".to_string(),
            clipboard_mode: "ON_DEMAND".to_string(),
            clipboard_lease_sec: 0,
            ignore_system_notifications: false,
        }
    }
}

/// 握手消息（仅用于建立 P-256 ECDH + HMAC-SHA256 双向认证会话，之后全链路走 AES-256-GCM）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "stage")]
pub enum HandshakeMessage {
    ClientInit {
        device_name: String,
        os_type: String,
        capabilities: u32,
        transport: String,
        pub_key_b64: String,
        nonce_b64: String,
        mac_hex: String,
        wake_tag: String,
    },
    ServerAccept {
        device_name: String,
        capabilities: u32,
        pub_key_b64: String,
        nonce_b64: String,
        mac_hex: String,
        lan_ip: Option<String>,
        lan_port: u16,
        features: FeatureConfig,
    },
}

/// GATT CHAR_TX Read 返回的引导信息（供 BLE 扫描直连后快速感知 LAN / Wi-Fi Direct 状态）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapInfo {
    pub protocol_ver: u8,
    pub device_name: String,
    pub lan_ip: Option<String>,
    pub lan_port: u16,
    pub capabilities: u32,
    pub wake_tag: String,
    pub active_wake: bool,
    pub wifi_direct_active: bool,
    pub features: FeatureConfig,
}

/// 全链路加密控制消息（序列化后经 AES-256-GCM 加密传输）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ControlMessage {
    SessionControl {
        /// "ACTIVE" | "HARDWARE_STANDBY" | "DEEP_OFF"
        target_state: String,
        reason: String,
    },
    FeatureConfigUpdate {
        features: FeatureConfig,
    },
    RequestWifiDirect {
        reason: String,
    },
    P2pCredentials {
        ssid: String,
        passphrase: String,
        host_ip: String,
        port: u16,
        reason: String,
    },
    NotificationPost {
        notif_key: String,
        package_name: String,
        app_name: String,
        title: String,
        text: String,
        can_reply: bool,
        can_dismiss: bool,
    },
    NotificationRemove {
        notif_key: String,
    },
    NotificationReply {
        notif_key: String,
        reply_text: String,
    },
    NotificationReplyResult {
        notif_key: String,
        ok: bool,
        message: String,
    },
    NotificationDismiss {
        notif_key: String,
    },
    ClipboardPull {
        request_id: u32,
    },
    ClipboardData {
        origin_device: String,
        text: String,
        sha256: String,
        #[serde(default)]
        is_sensitive: bool,
    },
    ChatMessage {
        sender: String,
        text: String,
    },
    FileOffer {
        transfer_id: String,
        file_name: String,
        total_size: u64,
        sha256: String,
    },
    FileComplete {
        transfer_id: String,
        file_name: String,
        ok: bool,
        saved_path: String,
    },
    StateReport {
        state: String,
        transport: String,
        detail: String,
    },
    Ping {
        ts_ms: u64,
    },
    Pong {
        ts_ms: u64,
    },
    DiagnosticLogPull,
    DiagnosticLogData {
        lines: Vec<String>,
    },
}
