use serde::{Deserialize, Serialize};
use std::path::PathBuf;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub dark_mode: bool,
    /// None 表示自动跟随 Windows 系统 DPI 缩放；Some(1.25) 等表示用户手动指定的缩放倍率
    pub manual_scale: Option<f32>,
    /// 关闭窗口时最小化到系统托盘常驻
    pub minimize_to_tray: bool,
    /// 收到手机通知时弹出 Windows 原生右下角交互式横幅
    pub native_toast_enabled: bool,
    /// 使用高优先级 / 紧急通知场景（置顶显示，配合 Windows 优先通知可在请勿打扰时弹出横幅）
    #[serde(default = "default_true")]
    pub toast_high_priority: bool,
    /// 不同步系统应用与手机厂商官方 App 的通知
    #[serde(default)]
    pub ignore_system_notifications: bool,
    /// 非同一局域网 / 移动数据时自动启用 Wi-Fi Direct
    pub auto_wifi_direct: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            dark_mode: true,
            manual_scale: None,
            minimize_to_tray: true,
            native_toast_enabled: true,
            toast_high_priority: true,
            ignore_system_notifications: false,
            auto_wifi_direct: true,
        }
    }
}

impl AppConfig {
    fn config_path() -> PathBuf {
        let base = std::env::var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."));
        let dir = base.join("CrossSync");
        let _ = std::fs::create_dir_all(&dir);
        dir.join("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }
}
