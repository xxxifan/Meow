use crate::capabilities::detect_wifi_direct_ipv4;
use anyhow::{anyhow, Result};
use rand::distributions::Alphanumeric;
use rand::{thread_rng, Rng};
use std::time::Duration;
use windows::core::HSTRING;
use windows::Devices::WiFiDirect::{
    WiFiDirectAdvertisementListenStateDiscoverability, WiFiDirectAdvertisementPublisher,
    WiFiDirectAdvertisementPublisherStatus,
};

#[derive(Debug, Clone)]
pub struct WifiDirectInfo {
    pub ssid: String,
    pub passphrase: String,
    pub host_ip: String,
}

pub struct WifiDirectManager {
    publisher: Option<WiFiDirectAdvertisementPublisher>,
    pub active_info: Option<WifiDirectInfo>,
}

impl WifiDirectManager {
    pub fn new() -> Self {
        Self {
            publisher: None,
            active_info: None,
        }
    }

    #[allow(dead_code)]
    pub fn is_active(&self) -> bool {
        self.publisher.is_some()
    }

    /// 启动 Windows Wi-Fi Direct Autonomous Group Owner (Legacy AP 模式)
    /// 供手机处于移动数据网络 / 不同网关 / AP 隔离时通过加密 BLE 凭证直连
    pub fn start_go(&mut self) -> Result<WifiDirectInfo> {
        if let Some(info) = &self.active_info {
            return Ok(info.clone());
        }

        let publisher = WiFiDirectAdvertisementPublisher::new()?;
        let adv = publisher.Advertisement()?;
        adv.SetIsAutonomousGroupOwnerEnabled(true)?;
        adv.SetListenStateDiscoverability(
            WiFiDirectAdvertisementListenStateDiscoverability::Normal,
        )?;

        let legacy = adv.LegacySettings()?;
        legacy.SetIsEnabled(true)?;

        // 生成一次性随机 SSID & WPA2 密码（符合 DIRECT-XX- 前缀规范）
        let suffix: String = thread_rng()
            .sample_iter(&Alphanumeric)
            .take(6)
            .map(char::from)
            .collect();
        let passphrase: String = thread_rng()
            .sample_iter(&Alphanumeric)
            .take(12)
            .map(char::from)
            .collect();
        let ssid = format!("DIRECT-CS-{}", suffix.to_uppercase());

        legacy.SetSsid(&HSTRING::from(&ssid))?;
        let cred = legacy.Passphrase()?;
        cred.SetPassword(&HSTRING::from(&passphrase))?;

        publisher.Start()?;

        // 等待发布器进入 Started 状态并探测虚拟网卡 IP（最长等待 2.5 秒）
        let mut host_ip = String::from("192.168.137.1");
        for _ in 0..25 {
            std::thread::sleep(Duration::from_millis(100));
            if let Ok(st) = publisher.Status() {
                if st == WiFiDirectAdvertisementPublisherStatus::Aborted {
                    return Err(anyhow!("Wi-Fi Direct 发布被系统中止（请确认无线网卡已开启）"));
                }
            }
            if let Some(detected) = detect_wifi_direct_ipv4() {
                host_ip = detected;
                break;
            }
        }

        let actual_ssid = legacy
            .Ssid()
            .map(|h| h.to_string())
            .unwrap_or(ssid);
        let actual_pass = legacy
            .Passphrase()
            .and_then(|c| c.Password())
            .map(|h| h.to_string())
            .unwrap_or(passphrase);

        let info = WifiDirectInfo {
            ssid: actual_ssid,
            passphrase: actual_pass,
            host_ip,
        };
        self.publisher = Some(publisher);
        self.active_info = Some(info.clone());
        Ok(info)
    }

    pub fn stop_go(&mut self) {
        if let Some(p) = self.publisher.take() {
            let _ = p.Stop();
        }
        self.active_info = None;
    }
}

impl Drop for WifiDirectManager {
    fn drop(&mut self) {
        self.stop_go();
    }
}
