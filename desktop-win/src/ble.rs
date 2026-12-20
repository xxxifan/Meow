use crate::app_state::SharedState;
use crate::crypto::{
    compute_handshake_mac, current_time_window, verify_rolling_tag, E2eeSession, EphemeralKeyPair,
};
use crate::protocol::{
    build_ble_wake_payload_v2, BootstrapInfo, ControlMessage, HandshakeMessage, BLE_COMPANY_ID,
    CHAR_RX_UUID_STR, CHAR_TX_UUID_STR, DEFAULT_LAN_PORT, FRAME_ENC_CONTROL, FRAME_HANDSHAKE,
    SERVICE_UUID_STR,
};
use anyhow::{anyhow, Context, Result};
use base64::Engine;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;
use windows::core::GUID;
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementPublisher, BluetoothLEManufacturerData,
};
use windows::Devices::Bluetooth::BluetoothError;
use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristicProperties, GattLocalCharacteristic, GattLocalCharacteristicParameters,
    GattProtectionLevel, GattReadRequestedEventArgs, GattServiceProvider,
    GattServiceProviderAdvertisingParameters, GattWriteOption, GattWriteRequestedEventArgs,
};
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataReader, DataWriter, IBuffer};

const BLE_CHUNK_PAYLOAD_MAX: usize = 180;

fn parse_guid(s: &str) -> Result<GUID> {
    let clean = s.replace('-', "");
    if clean.len() != 32 {
        return Err(anyhow!("Invalid UUID: {}", s));
    }
    let data1 = u32::from_str_radix(&clean[0..8], 16)?;
    let data2 = u16::from_str_radix(&clean[8..12], 16)?;
    let data3 = u16::from_str_radix(&clean[12..16], 16)?;
    let mut data4 = [0u8; 8];
    for i in 0..8 {
        data4[i] = u8::from_str_radix(&clean[16 + i * 2..18 + i * 2], 16)?;
    }
    Ok(GUID::from_values(data1, data2, data3, data4))
}

fn bytes_to_ibuffer(bytes: &[u8]) -> Result<IBuffer> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(bytes)?;
    Ok(writer.DetachBuffer()?)
}

fn ibuffer_to_bytes(buf: &IBuffer) -> Result<Vec<u8>> {
    let reader = DataReader::FromBuffer(buf)?;
    let len = reader.UnconsumedBufferLength()? as usize;
    let mut out = vec![0u8; len];
    if len > 0 {
        reader.ReadBytes(&mut out)?;
    }
    Ok(out)
}

struct SarBuffer {
    total: u8,
    parts: HashMap<u8, Vec<u8>>,
}

struct BleCryptoState {
    session: Option<E2eeSession>,
    out_msg_seq: u8,
    sar_rx: HashMap<u8, SarBuffer>,
}

pub struct BleServer {
    _provider: GattServiceProvider,
    char_tx: GattLocalCharacteristic,
    wake_publisher: Option<BluetoothLEAdvertisementPublisher>,
    pub current_window: u64,
    pub current_tag_hex: String,
    shared: SharedState,
    crypto: Arc<Mutex<BleCryptoState>>,
}

impl BleServer {
    pub fn start(
        shared: SharedState,
        inbound_tx: UnboundedSender<(String, ControlMessage)>,
    ) -> Result<Self> {
        let service_uuid = parse_guid(SERVICE_UUID_STR)?;
        let tx_uuid = parse_guid(CHAR_TX_UUID_STR)?;
        let rx_uuid = parse_guid(CHAR_RX_UUID_STR)?;

        let provider_result = GattServiceProvider::CreateAsync(service_uuid)
            .context("GattServiceProvider::CreateAsync failed")?
            .get()
            .context("GattServiceProvider::CreateAsync await failed")?;

        if provider_result.Error()? != BluetoothError::Success {
            return Err(anyhow!(
                "创建 BLE GATT Service 失败: {:?}",
                provider_result.Error()?
            ));
        }

        let provider = provider_result.ServiceProvider()?;
        let service = provider.Service()?;

        let tx_params = GattLocalCharacteristicParameters::new()?;
        tx_params.SetCharacteristicProperties(
            GattCharacteristicProperties::Read | GattCharacteristicProperties::Notify,
        )?;
        tx_params.SetReadProtectionLevel(GattProtectionLevel::Plain)?;
        let tx_res = service.CreateCharacteristicAsync(tx_uuid, &tx_params)?.get()?;
        if tx_res.Error()? != BluetoothError::Success {
            return Err(anyhow!("创建 CHAR_TX 失败: {:?}", tx_res.Error()?));
        }
        let char_tx = tx_res.Characteristic()?;

        let shared_read = Arc::clone(&shared);
        char_tx.ReadRequested(&TypedEventHandler::<
            GattLocalCharacteristic,
            GattReadRequestedEventArgs,
        >::new(move |_sender, args| {
            if let Some(args) = args {
                if let Ok(deferral) = args.GetDeferral() {
                    if let Ok(req_op) = args.GetRequestAsync() {
                        if let Ok(req) = req_op.get() {
                            let info = {
                                let g = shared_read.lock().unwrap();
                                let (_, _, tag_hex) = build_ble_wake_payload_v2(
                                    g.capabilities.lan_ip.as_deref(),
                                    DEFAULT_LAN_PORT,
                                );
                                BootstrapInfo {
                                    protocol_ver: 2,
                                    device_name: g.device_name.clone(),
                                    lan_ip: g.capabilities.lan_ip.clone(),
                                    lan_port: DEFAULT_LAN_PORT,
                                    capabilities: g.capabilities.bitmap,
                                    wake_tag: tag_hex,
                                    active_wake: g.wake_beacon_active,
                                    wifi_direct_active: g.wifi_direct.is_some(),
                                    features: g.features.clone(),
                                }
                            };
                            if let Ok(json) = serde_json::to_vec(&info) {
                                if let Ok(buf) = bytes_to_ibuffer(&json) {
                                    let _ = req.RespondWithValue(&buf);
                                }
                            }
                        }
                    }
                    let _ = deferral.Complete();
                }
            }
            Ok(())
        }))?;

        let rx_params = GattLocalCharacteristicParameters::new()?;
        rx_params.SetCharacteristicProperties(
            GattCharacteristicProperties::Write
                | GattCharacteristicProperties::WriteWithoutResponse,
        )?;
        rx_params.SetWriteProtectionLevel(GattProtectionLevel::Plain)?;
        let rx_res = service.CreateCharacteristicAsync(rx_uuid, &rx_params)?.get()?;
        if rx_res.Error()? != BluetoothError::Success {
            return Err(anyhow!("创建 CHAR_RX 失败: {:?}", rx_res.Error()?));
        }
        let char_rx = rx_res.Characteristic()?;

        let crypto = Arc::new(Mutex::new(BleCryptoState {
            session: None,
            out_msg_seq: 1,
            sar_rx: HashMap::new(),
        }));

        let crypto_rx = Arc::clone(&crypto);
        let shared_rx = Arc::clone(&shared);
        let char_tx_reply = char_tx.clone();
        char_rx.WriteRequested(&TypedEventHandler::<
            GattLocalCharacteristic,
            GattWriteRequestedEventArgs,
        >::new(move |_sender, args| {
            if let Some(args) = args {
                if let Ok(deferral) = args.GetDeferral() {
                    if let Ok(req_op) = args.GetRequestAsync() {
                        if let Ok(req) = req_op.get() {
                            if let Ok(val) = req.Value() {
                                if let Ok(raw) = ibuffer_to_bytes(&val) {
                                    handle_ble_fragment(
                                        &raw,
                                        &crypto_rx,
                                        &shared_rx,
                                        &char_tx_reply,
                                        &inbound_tx,
                                    );
                                }
                            }
                            if let Ok(opt) = req.Option() {
                                if opt == GattWriteOption::WriteWithResponse {
                                    let _ = req.Respond();
                                }
                            }
                        }
                    }
                    let _ = deferral.Complete();
                }
            }
            Ok(())
        }))?;

        let adv_params = GattServiceProviderAdvertisingParameters::new()?;
        adv_params.SetIsConnectable(true)?;
        adv_params.SetIsDiscoverable(true)?;
        provider.StartAdvertisingWithParameters(&adv_params)?;

        {
            let mut g = shared.lock().unwrap();
            g.push_log(format!(
                "[BLE] 可连接 GATT Server 已启动 (Service={})",
                SERVICE_UUID_STR
            ));
        }

        let mut server = Self {
            _provider: provider,
            char_tx,
            wake_publisher: None,
            current_window: 0,
            current_tag_hex: String::new(),
            shared,
            crypto,
        };
        server.start_wake_beacon()?;
        Ok(server)
    }

    pub fn start_wake_beacon(&mut self) -> Result<()> {
        self.stop_wake_beacon();

        let lan_ip = self.shared.lock().unwrap().capabilities.lan_ip.clone();
        let (window, payload, tag_hex) =
            build_ble_wake_payload_v2(lan_ip.as_deref(), DEFAULT_LAN_PORT);

        let publisher = BluetoothLEAdvertisementPublisher::new()?;
        let adv = publisher.Advertisement()?;
        let data_buf = bytes_to_ibuffer(&payload)?;
        let mfg_data = BluetoothLEManufacturerData::Create(BLE_COMPANY_ID, &data_buf)?;
        adv.ManufacturerData()?.Append(&mfg_data)?;
        publisher.Start()?;

        self.wake_publisher = Some(publisher);
        self.current_window = window;
        self.current_tag_hex = tag_hex.clone();

        {
            let mut g = self.shared.lock().unwrap();
            g.wake_beacon_active = true;
            g.rolling_tag_hex = tag_hex.clone();
            g.push_log(format!(
                "[BLE] v2 滚动唤醒广播已启动 (17B含IP) | tag={} | LAN={}:{}",
                tag_hex,
                lan_ip.as_deref().unwrap_or("0.0.0.0"),
                DEFAULT_LAN_PORT
            ));
        }
        Ok(())
    }

    pub fn stop_wake_beacon(&mut self) {
        if let Some(p) = self.wake_publisher.take() {
            let _ = p.Stop();
            let mut g = self.shared.lock().unwrap();
            g.wake_beacon_active = false;
            g.push_log("[BLE] 滚动唤醒广播已停止");
        }
    }

    pub fn rotate_wake_beacon_if_needed(&mut self) -> Result<bool> {
        if self.wake_publisher.is_none() {
            return Ok(false);
        }
        if current_time_window() != self.current_window {
            self.start_wake_beacon()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn notify_encrypted_control(&self, msg: &ControlMessage) -> Result<usize> {
        let subs = self.char_tx.SubscribedClients()?.Size()? as usize;
        if subs == 0 {
            return Ok(0);
        }
        let plaintext = serde_json::to_vec(msg)?;
        let mut c = self.crypto.lock().unwrap();
        let sess = c
            .session
            .as_mut()
            .ok_or_else(|| anyhow!("BLE E2EE 会话尚未握手完成"))?;
        let (seq, ct) = sess.encrypt(&plaintext)?;
        let mut frame = Vec::with_capacity(9 + ct.len());
        frame.push(FRAME_ENC_CONTROL);
        frame.extend_from_slice(&seq.to_be_bytes());
        frame.extend_from_slice(&ct);
        let msg_seq = c.out_msg_seq;
        c.out_msg_seq = c.out_msg_seq.wrapping_add(1);
        drop(c);

        send_ble_chunked(&self.char_tx, msg_seq, &frame)?;
        Ok(subs)
    }

    pub fn is_wake_beacon_active(&self) -> bool {
        self.wake_publisher.is_some()
    }
}

fn send_ble_chunked(char_tx: &GattLocalCharacteristic, msg_seq: u8, frame: &[u8]) -> Result<()> {
    let total = ((frame.len() + BLE_CHUNK_PAYLOAD_MAX - 1) / BLE_CHUNK_PAYLOAD_MAX).max(1);
    if total > 255 {
        return Err(anyhow!("BLE 单条控制帧过大 ({} bytes)", frame.len()));
    }
    for (idx, chunk) in frame.chunks(BLE_CHUNK_PAYLOAD_MAX).enumerate() {
        let mut pkt = Vec::with_capacity(3 + chunk.len());
        pkt.push(msg_seq);
        pkt.push(idx as u8);
        pkt.push(total as u8);
        pkt.extend_from_slice(chunk);
        let buf = bytes_to_ibuffer(&pkt)?;
        let _ = char_tx.NotifyValueAsync(&buf)?.get()?;
    }
    Ok(())
}

fn handle_ble_fragment(
    raw: &[u8],
    crypto_state: &Arc<Mutex<BleCryptoState>>,
    shared: &SharedState,
    char_tx: &GattLocalCharacteristic,
    inbound_tx: &UnboundedSender<(String, ControlMessage)>,
) {
    if raw.len() < 4 {
        return;
    }
    let msg_seq = raw[0];
    let idx = raw[1];
    let total = raw[2];
    let data = &raw[3..];
    if total == 0 || idx >= total {
        return;
    }

    let assembled = {
        let mut c = crypto_state.lock().unwrap();
        let entry = c.sar_rx.entry(msg_seq).or_insert_with(|| SarBuffer {
            total,
            parts: HashMap::new(),
        });
        entry.parts.insert(idx, data.to_vec());
        if entry.parts.len() == entry.total as usize {
            let mut full = Vec::new();
            for i in 0..entry.total {
                if let Some(part) = entry.parts.get(&i) {
                    full.extend_from_slice(part);
                }
            }
            c.sar_rx.remove(&msg_seq);
            Some(full)
        } else {
            None
        }
    };

    let Some(frame) = assembled else {
        return;
    };
    if frame.len() < 9 {
        return;
    }
    let kind = frame[0];
    let seq = u64::from_be_bytes(frame[1..9].try_into().unwrap());
    let payload = &frame[9..];

    if kind == FRAME_HANDSHAKE {
        if let Ok(HandshakeMessage::ClientInit {
            device_name,
            pub_key_b64,
            nonce_b64,
            mac_hex,
            wake_tag,
            ..
        }) = serde_json::from_slice::<HandshakeMessage>(payload)
        {
            let tag_bytes = hex::decode(&wake_tag).unwrap_or_default();
            let client_pub = base64::engine::general_purpose::STANDARD
                .decode(&pub_key_b64)
                .unwrap_or_default();
            let client_nonce = base64::engine::general_purpose::STANDARD
                .decode(&nonce_b64)
                .unwrap_or_default();
            let expected_mac = compute_handshake_mac(b"CLIENT", &client_pub, &client_nonce);

            if !verify_rolling_tag(&tag_bytes) || hex::encode(expected_mac) != mac_hex {
                shared
                    .lock()
                    .unwrap()
                    .push_log("[BLE] 拒绝未授权的 BLE E2EE 握手（MAC/Tag 校验失败）");
                return;
            }

            let eph = EphemeralKeyPair::generate();
            let s_pub = eph.public_uncompressed.clone();
            let s_nonce = eph.nonce;
            let s_mac = compute_handshake_mac(b"SERVER", &s_pub, &s_nonce);

            match eph.derive_server_session(&client_pub, &client_nonce) {
                Ok(session) => {
                    let (ack_msg, out_seq) = {
                        let mut g = shared.lock().unwrap();
                        if g.active_transport == "NONE" {
                            g.active_transport = "BLE".to_string();
                        }
                        g.peer_name = Some(device_name.clone());
                        g.e2ee_established = true;
                        g.unexpected_disconnect = false;
                        g.disconnect_reason = None;
                        g.local_pause_in_progress = false;
                        g.phone_state = format!("L0 活跃 ({})", g.active_transport);
                        g.push_log(format!(
                            "[BLE] 与 {} 完成 P-256 ECDH + AES-256-GCM 加密握手！",
                            device_name
                        ));
                        let ack = HandshakeMessage::ServerAccept {
                            device_name: g.device_name.clone(),
                            capabilities: g.capabilities.bitmap,
                            pub_key_b64: base64::engine::general_purpose::STANDARD.encode(&s_pub),
                            nonce_b64: base64::engine::general_purpose::STANDARD.encode(s_nonce),
                            mac_hex: hex::encode(s_mac),
                            lan_ip: g.capabilities.lan_ip.clone(),
                            lan_port: DEFAULT_LAN_PORT,
                            features: g.features.clone(),
                        };
                        let mut c = crypto_state.lock().unwrap();
                        c.session = Some(session);
                        let seq_num = c.out_msg_seq;
                        c.out_msg_seq = c.out_msg_seq.wrapping_add(1);
                        (ack, seq_num)
                    };

                    if let Ok(ack_json) = serde_json::to_vec(&ack_msg) {
                        let mut resp_frame = Vec::with_capacity(9 + ack_json.len());
                        resp_frame.push(FRAME_HANDSHAKE);
                        resp_frame.extend_from_slice(&0u64.to_be_bytes());
                        resp_frame.extend_from_slice(&ack_json);
                        let _ = send_ble_chunked(char_tx, out_seq, &resp_frame);
                    }
                }
                Err(e) => {
                    shared
                        .lock()
                        .unwrap()
                        .push_log(format!("[BLE] E2EE 会话派生失败: {}", e));
                }
            }
        }
    } else if kind == FRAME_ENC_CONTROL {
        let decrypted = {
            let mut c = crypto_state.lock().unwrap();
            c.session.as_mut().map(|s| s.decrypt(seq, payload))
        };
        match decrypted {
            Some(Ok(pt)) => {
                if let Ok(msg) = serde_json::from_slice::<ControlMessage>(&pt) {
                    let _ = inbound_tx.send(("BLE".to_string(), msg));
                }
            }
            Some(Err(e)) => {
                shared
                    .lock()
                    .unwrap()
                    .push_log(format!("[BLE] 解密失败: {}", e));
            }
            None => {}
        }
    }
}
