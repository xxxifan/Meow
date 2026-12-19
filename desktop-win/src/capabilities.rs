use local_ip_address::list_afinet_netifas;
use std::net::{IpAddr, UdpSocket};
use windows::Devices::Bluetooth::BluetoothAdapter;
use windows::Devices::WiFiDirect::WiFiDirectAdvertisementPublisher;

pub const CAP_LAN_SOCKET: u32 = 1 << 0;
pub const CAP_MDNS: u32 = 1 << 1;
pub const CAP_BLE_CENTRAL: u32 = 1 << 2;
pub const CAP_BLE_PERIPHERAL: u32 = 1 << 3;
pub const CAP_BLE_EXT_ADV: u32 = 1 << 4;
pub const CAP_WIFI_DIRECT: u32 = 1 << 5;
#[allow(dead_code)]
pub const CAP_WIFI_AWARE: u32 = 1 << 6;

#[derive(Debug, Clone)]
pub struct LocalCapabilities {
    pub bitmap: u32,
    pub lan_ip: Option<String>,
    pub ble_central: bool,
    pub ble_peripheral: bool,
    pub ble_ext_adv: bool,
    pub ble_adv_offload: bool,
    pub ble_max_adv_len: u32,
    pub wifi_direct: bool,
    pub wifi_aware: bool,
}

impl LocalCapabilities {
    pub fn probe() -> Self {
        let lan_ip = detect_local_ipv4();
        let mut bitmap = 0u32;

        if lan_ip.is_some() {
            bitmap |= CAP_LAN_SOCKET | CAP_MDNS;
        }

        let mut ble_central = false;
        let mut ble_peripheral = false;
        let mut ble_ext_adv = false;
        let mut ble_adv_offload = false;
        let mut ble_max_adv_len = 0u32;

        if let Ok(op) = BluetoothAdapter::GetDefaultAsync() {
            if let Ok(adapter) = op.get() {
                ble_central = adapter.IsCentralRoleSupported().unwrap_or(false);
                ble_peripheral = adapter.IsPeripheralRoleSupported().unwrap_or(false);
                ble_ext_adv = adapter.IsExtendedAdvertisingSupported().unwrap_or(false);
                ble_adv_offload = adapter.IsAdvertisementOffloadSupported().unwrap_or(false);
                ble_max_adv_len = adapter.MaxAdvertisementDataLength().unwrap_or(0);
            }
        }

        if ble_central {
            bitmap |= CAP_BLE_CENTRAL;
        }
        if ble_peripheral {
            bitmap |= CAP_BLE_PERIPHERAL;
        }
        if ble_ext_adv {
            bitmap |= CAP_BLE_EXT_ADV;
        }

        let wifi_direct = WiFiDirectAdvertisementPublisher::new().is_ok();
        if wifi_direct {
            bitmap |= CAP_WIFI_DIRECT;
        }

        let wifi_aware = false;
        Self {
            bitmap,
            lan_ip,
            ble_central,
            ble_peripheral,
            ble_ext_adv,
            ble_adv_offload,
            ble_max_adv_len,
            wifi_direct,
            wifi_aware,
        }
    }

    pub fn summary_line(&self) -> String {
        format!(
            "LAN:{} | BLE(C:{}/P:{}/Ext:{}/Max:{}B/Offload:{}) | Wi-Fi Direct:{} | Wi-Fi Aware:{} | Bitmap:0x{:02X}",
            self.lan_ip.as_deref().unwrap_or("无"),
            self.ble_central,
            self.ble_peripheral,
            self.ble_ext_adv,
            self.ble_max_adv_len,
            self.ble_adv_offload,
            self.wifi_direct,
            self.wifi_aware,
            self.bitmap
        )
    }
}

pub fn detect_local_ipv4() -> Option<String> {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                if let IpAddr::V4(v4) = addr.ip() {
                    if !v4.is_loopback() && !v4.is_link_local() {
                        return Some(v4.to_string());
                    }
                }
            }
        }
    }

    if let Ok(ifaces) = list_afinet_netifas() {
        for (name, ip) in ifaces {
            if let IpAddr::V4(v4) = ip {
                let lower = name.to_lowercase();
                if !v4.is_loopback()
                    && !v4.is_link_local()
                    && !lower.contains("vethernet")
                    && !lower.contains("radmin")
                {
                    return Some(v4.to_string());
                }
            }
        }
    }
    None
}

/// 探测 Windows Wi-Fi Direct Legacy AP 虚拟网卡 IPv4（典型为 192.168.137.1 或带 Local Area Connection* 名称）
pub fn detect_wifi_direct_ipv4() -> Option<String> {
    let ifaces = list_afinet_netifas().ok()?;
    for (name, ip) in &ifaces {
        if let IpAddr::V4(v4) = ip {
            let s = v4.to_string();
            let lower = name.to_lowercase();
            if s.starts_with("192.168.137.")
                || lower.contains("wi-fi direct")
                || lower.contains("本地连接*")
                || lower.contains("local area connection*")
            {
                if !v4.is_link_local() {
                    return Some(s);
                }
            }
        }
    }
    // 兜底查找任何 192.168.137.x
    for (_name, ip) in &ifaces {
        if let IpAddr::V4(v4) = ip {
            let s = v4.to_string();
            if s.starts_with("192.168.137.") {
                return Some(s);
            }
        }
    }
    None
}
