use crate::app_state::SharedState;
use crate::crypto::{
    compute_handshake_mac, sha256_hex, verify_rolling_tag, EphemeralKeyPair,
};
use crate::protocol::{
    ControlMessage, HandshakeMessage, DEFAULT_LAN_PORT, FRAME_ENC_CONTROL, FRAME_ENC_FILE_CHUNK,
    FRAME_HANDSHAKE,
};
use anyhow::{anyhow, Result};
use base64::Engine;
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Mutex};

static NEXT_TRANSFER_ID: AtomicU64 = AtomicU64::new(1);

fn unique_save_path(dir: &Path, safe_name: &str) -> PathBuf {
    let candidate = dir.join(safe_name);
    if !candidate.exists() {
        return candidate;
    }
    let p = Path::new(safe_name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = p.extension().and_then(|s| s.to_str());
    for i in 1..10000 {
        let name = match ext {
            Some(e) => format!("{} ({}).{}", stem, i, e),
            None => format!("{} ({})", stem, i),
        };
        let next = dir.join(name);
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!(
        "{}_{}",
        NEXT_TRANSFER_ID.fetch_add(1, Ordering::Relaxed),
        safe_name
    ))
}

pub enum OutboundTcpPacket {
    Control(ControlMessage),
    FileChunk { transfer_id: String, data: Vec<u8> },
}

pub struct TcpConnState {
    pub active_tx: Option<mpsc::UnboundedSender<OutboundTcpPacket>>,
    pub transport_name: String, // "LAN" | "WIFI_DIRECT"
    pub peer_name: Option<String>,
    pub peer_addr: Option<String>,
}

pub type SharedTcpState = Arc<Mutex<TcpConnState>>;

async fn write_frame<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    kind: u8,
    seq: u64,
    payload: &[u8],
) -> Result<()> {
    let total_len = (9 + payload.len()) as u32;
    writer.write_all(&total_len.to_be_bytes()).await?;
    writer.write_all(&[kind]).await?;
    writer.write_all(&seq.to_be_bytes()).await?;
    writer.write_all(payload).await?;
    writer.flush().await?;
    Ok(())
}

async fn read_frame<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<(u8, u64, Vec<u8>)> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let total_len = u32::from_be_bytes(len_buf) as usize;
    if total_len < 9 || total_len > 16 * 1024 * 1024 {
        return Err(anyhow!("非法帧长度: {}", total_len));
    }
    let mut body = vec![0u8; total_len];
    reader.read_exact(&mut body).await?;
    let kind = body[0];
    let seq = u64::from_be_bytes(body[1..9].try_into().unwrap());
    Ok((kind, seq, body[9..].to_vec()))
}

struct IncomingFile {
    file_name: String,
    expected_size: u64,
    received: u64,
    expected_sha256: String,
    path: PathBuf,
    file: File,
}

pub async fn start_tcp_server(
    port: u16,
    shared: SharedState,
    tcp_state: SharedTcpState,
    inbound_tx: mpsc::UnboundedSender<(String, ControlMessage)>,
) -> Result<()> {
    let listener = TcpListener::bind(format!("0.0.0.0:{}", port)).await?;
    {
        let mut g = shared.lock().unwrap();
        let ip = g
            .capabilities
            .lan_ip
            .clone()
            .unwrap_or_else(|| "0.0.0.0".to_string());
        g.push_log(format!(
            "[TCP/E2EE] 加密通道已监听 0.0.0.0:{} (LAN={}:{}，同时服务 Wi-Fi Direct)",
            port, ip, port
        ));
    }

    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, addr)) => {
                    let peer_str = addr.to_string();
                    let shared_c = Arc::clone(&shared);
                    let tcp_c = Arc::clone(&tcp_state);
                    let in_tx = inbound_tx.clone();

                    tokio::spawn(async move {
                        let shared_err = Arc::clone(&shared_c);
                        let peer_err = peer_str.clone();
                        if let Err(e) =
                            handle_tcp_client(stream, peer_str, shared_c, tcp_c, in_tx).await
                        {
                            shared_err
                                .lock()
                                .unwrap()
                                .push_log(format!("[TCP] 连接结束 ({}): {:#}", peer_err, e));
                        }
                    });
                }
                Err(e) => {
                    shared
                        .lock()
                        .unwrap()
                        .push_log(format!("[TCP] accept 异常: {}", e));
                }
            }
        }
    });

    Ok(())
}

async fn handle_tcp_client(
    stream: tokio::net::TcpStream,
    peer_str: String,
    shared: SharedState,
    tcp_state: SharedTcpState,
    inbound_tx: mpsc::UnboundedSender<(String, ControlMessage)>,
) -> Result<()> {
    let _ = stream.set_nodelay(true);
    let (mut reader, mut writer) = stream.into_split();

    // 1. 首帧必须为 P-256 ECDH + HMAC-SHA256 握手帧
    let (kind, _seq, payload) = read_frame(&mut reader).await?;
    if kind != FRAME_HANDSHAKE {
        return Err(anyhow!("首帧非握手帧"));
    }

    let HandshakeMessage::ClientInit {
        device_name,
        transport,
        pub_key_b64,
        nonce_b64,
        mac_hex,
        wake_tag,
        ..
    } = serde_json::from_slice::<HandshakeMessage>(&payload)?
    else {
        return Err(anyhow!("握手首包类型错误"));
    };

    let tag_bytes = hex::decode(&wake_tag).unwrap_or_default();
    let client_pub = base64::engine::general_purpose::STANDARD.decode(&pub_key_b64)?;
    let client_nonce = base64::engine::general_purpose::STANDARD.decode(&nonce_b64)?;
    let expected_mac = compute_handshake_mac(b"CLIENT", &client_pub, &client_nonce);

    if !verify_rolling_tag(&tag_bytes) || hex::encode(expected_mac) != mac_hex {
        shared
            .lock()
            .unwrap()
            .push_log(format!("[TCP] 拒绝未授权连接 {}（HMAC/Tag 校验失败）", peer_str));
        return Err(anyhow!("认证失败"));
    }

    let eph = EphemeralKeyPair::generate();
    let s_pub = eph.public_uncompressed.clone();
    let s_nonce = eph.nonce;
    let s_mac = compute_handshake_mac(b"SERVER", &s_pub, &s_nonce);
    let session = eph.derive_server_session(&client_pub, &client_nonce)?;

    // 判断是否为 Wi-Fi Direct 热点来源
    let effective_transport = if transport.eq_ignore_ascii_case("WIFI_DIRECT")
        || peer_str.starts_with("192.168.137.")
    {
        "WIFI_DIRECT".to_string()
    } else {
        "LAN".to_string()
    };

    let ack = {
        let mut g = shared.lock().unwrap();
        g.active_transport = effective_transport.clone();
        g.peer_name = Some(device_name.clone());
        g.peer_addr = Some(peer_str.clone());
        g.e2ee_established = true;
        g.unexpected_disconnect = false;
        g.disconnect_reason = None;
        g.local_pause_in_progress = false;
        g.phone_state = format!("L0 活跃 ({})", effective_transport);
        g.push_log(format!(
            "[{}] 已与 {} ({}) 完成 P-256 ECDH + AES-256-GCM 双向加密握手！",
            effective_transport, device_name, peer_str
        ));
        HandshakeMessage::ServerAccept {
            device_name: g.device_name.clone(),
            capabilities: g.capabilities.bitmap,
            pub_key_b64: base64::engine::general_purpose::STANDARD.encode(&s_pub),
            nonce_b64: base64::engine::general_purpose::STANDARD.encode(s_nonce),
            mac_hex: hex::encode(s_mac),
            lan_ip: g.capabilities.lan_ip.clone(),
            lan_port: DEFAULT_LAN_PORT,
            features: g.features.clone(),
        }
    };

    let ack_bytes = serde_json::to_vec(&ack)?;
    write_frame(&mut writer, FRAME_HANDSHAKE, 0, &ack_bytes).await?;

    let _ = inbound_tx.send((
        effective_transport.clone(),
        ControlMessage::StateReport {
            state: "CONNECTED".to_string(),
            transport: effective_transport.clone(),
            detail: device_name.clone(),
        },
    ));

    let session_arc = Arc::new(Mutex::new(session));
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<OutboundTcpPacket>();

    {
        let mut ts = tcp_state.lock().await;
        ts.active_tx = Some(out_tx.clone());
        ts.transport_name = effective_transport.clone();
        ts.peer_name = Some(device_name.clone());
        ts.peer_addr = Some(peer_str.clone());
    }

    // 独立加密写任务（写失败立刻通知读循环退出，杜绝半开僵尸连接假在线）
    let sess_w = Arc::clone(&session_arc);
    let (write_dead_tx, mut write_dead_rx) = tokio::sync::oneshot::channel::<String>();
    let write_task = tokio::spawn(async move {
        while let Some(pkt) = out_rx.recv().await {
            let (kind, plain) = match pkt {
                OutboundTcpPacket::Control(msg) => match serde_json::to_vec(&msg) {
                    Ok(v) => (FRAME_ENC_CONTROL, v),
                    Err(_) => continue,
                },
                OutboundTcpPacket::FileChunk { transfer_id, data } => {
                    let id_bytes = transfer_id.as_bytes();
                    let mut buf = Vec::with_capacity(2 + id_bytes.len() + data.len());
                    buf.extend_from_slice(&(id_bytes.len() as u16).to_be_bytes());
                    buf.extend_from_slice(id_bytes);
                    buf.extend_from_slice(&data);
                    (FRAME_ENC_FILE_CHUNK, buf)
                }
            };
            let enc = {
                let mut s = sess_w.lock().await;
                s.encrypt(&plain)
            };
            if let Ok((seq, ct)) = enc {
                if let Err(e) = write_frame(&mut writer, kind, seq, &ct).await {
                    let _ = write_dead_tx.send(format!("{:#}", e));
                    break;
                }
            }
        }
    });

    // PC 主动 20 秒加密保活心跳：防止手机息屏后路由器/Wi-Fi 掐断 TCP，且帮助手机快速发现 PC 离线
    let ping_tx = out_tx.clone();
    let ping_task = tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(20));
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let ts_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            if ping_tx
                .send(OutboundTcpPacket::Control(ControlMessage::Ping { ts_ms }))
                .is_err()
            {
                break;
            }
        }
    });

    // 读与解密循环（45s 无任何数据/心跳即判定假死，或写任务报错立刻退出，彻底消灭假在线）
    let mut incoming_files: HashMap<String, IncomingFile> = HashMap::new();
    let download_dir = shared.lock().unwrap().download_dir.clone();
    let mut peer_said_goodbye = false;
    let mut disconnect_cause: Option<String> = None;

    loop {
        let frame_res = tokio::select! {
            reason = &mut write_dead_rx => {
                let detail = reason.unwrap_or_else(|_| "写任务已退出".to_string());
                disconnect_cause = Some("写入通道意外中断，连接已断开".to_string());
                shared.lock().unwrap().push_log(format!(
                    "[{}] 检测到写入失败，主动清理失效连接: {}",
                    effective_transport, detail
                ));
                break;
            }
            res = tokio::time::timeout(std::time::Duration::from_secs(45), read_frame(&mut reader)) => {
                match res {
                    Ok(Ok(frame)) => frame,
                    Ok(Err(e)) => {
                        let is_peer_reset = e
                            .downcast_ref::<std::io::Error>()
                            .map(|ioe| {
                                matches!(
                                    ioe.kind(),
                                    std::io::ErrorKind::ConnectionReset
                                        | std::io::ErrorKind::ConnectionAborted
                                        | std::io::ErrorKind::BrokenPipe
                                        | std::io::ErrorKind::UnexpectedEof
                                ) || ioe.raw_os_error() == Some(10054)
                            })
                            .unwrap_or(false);
                        disconnect_cause = Some(if is_peer_reset {
                            "连接被对端中断（若手机刚切回桌面，请将手机 Meow 电池设为「不受限制」）".to_string()
                        } else {
                            "网络读取中断，请检查局域网或手机后台权限".to_string()
                        });
                        let kind_info = e
                            .downcast_ref::<std::io::Error>()
                            .map(|ioe| format!("{:?}, os={:?}", ioe.kind(), ioe.raw_os_error()))
                            .unwrap_or_else(|| "non-io".to_string());
                        shared.lock().unwrap().push_log(format!(
                            "[{}] 读取对端帧结束/异常 ({}): {:#}",
                            effective_transport, kind_info, e
                        ));
                        break;
                    }
                    Err(_) => {
                        disconnect_cause = Some("心跳超时（45秒无响应，手机可能被系统后台冻结或网络断开）".to_string());
                        shared.lock().unwrap().push_log(format!(
                            "[{}] 45 秒未收到手机心跳，主动断开僵尸连接并刷新状态",
                            effective_transport
                        ));
                        break;
                    }
                }
            }
        };
        let (fkind, seq, ct) = frame_res;
        let plain = {
            let mut s = session_arc.lock().await;
            match s.decrypt(seq, &ct) {
                Ok(p) => p,
                Err(e) => {
                    disconnect_cause = Some("加密帧校验失败，连接已断开".to_string());
                    shared
                        .lock()
                        .unwrap()
                        .push_log(format!("[{}] 帧解密失败，断开连接: {}", effective_transport, e));
                    break;
                }
            }
        };

        if fkind == FRAME_ENC_CONTROL {
            if let Ok(msg) = serde_json::from_slice::<ControlMessage>(&plain) {
                if let ControlMessage::Ping { ts_ms } = msg {
                    let _ = out_tx.send(OutboundTcpPacket::Control(ControlMessage::Pong { ts_ms }));
                    continue;
                }
                if matches!(msg, ControlMessage::Pong { .. }) {
                    continue;
                }
                if let ControlMessage::FileOffer {
                    transfer_id,
                    file_name,
                    total_size,
                    sha256,
                } = &msg
                {
                    let safe_name = Path::new(file_name)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("received_file.bin")
                        .to_string();
                    let save_path = unique_save_path(&download_dir, &safe_name);
                    if let Ok(f) = File::create(&save_path) {
                        incoming_files.insert(
                            transfer_id.clone(),
                            IncomingFile {
                                file_name: safe_name.clone(),
                                expected_size: *total_size,
                                received: 0,
                                expected_sha256: sha256.clone(),
                                path: save_path,
                                file: f,
                            },
                        );
                        shared.lock().unwrap().push_log(format!(
                            "[文件] 开始加密接收 {} ({} bytes)",
                            safe_name, total_size
                        ));
                    }
                }
                let is_peer_goodbye = matches!(
                    &msg,
                    ControlMessage::StateReport { state, .. }
                        if state == "HARDWARE_STANDBY"
                            || state == "DEEP_OFF"
                            || state == "DISCONNECTED"
                );
                let _ = inbound_tx.send((effective_transport.clone(), msg));
                if is_peer_goodbye {
                    peer_said_goodbye = true;
                    shared.lock().unwrap().push_log(format!(
                        "[{}] 收到手机主动断开通知，立即关闭当前连接",
                        effective_transport
                    ));
                    break;
                }
            }
        } else if fkind == FRAME_ENC_FILE_CHUNK && plain.len() >= 2 {
            let id_len = u16::from_be_bytes([plain[0], plain[1]]) as usize;
            if plain.len() >= 2 + id_len {
                let tid = String::from_utf8_lossy(&plain[2..2 + id_len]).to_string();
                let chunk = &plain[2 + id_len..];
                let mut finished = false;
                if let Some(inc) = incoming_files.get_mut(&tid) {
                    if inc.file.write_all(chunk).is_ok() {
                        inc.received += chunk.len() as u64;
                        if inc.received >= inc.expected_size {
                            finished = true;
                        }
                    }
                }
                if finished {
                    if let Some(inc) = incoming_files.remove(&tid) {
                        drop(inc.file);
                        let actual_hash = std::fs::read(&inc.path)
                            .map(|b| sha256_hex(&b))
                            .unwrap_or_default();
                        let ok = actual_hash.eq_ignore_ascii_case(&inc.expected_sha256);
                        let saved_str = inc.path.to_string_lossy().to_string();
                        let mut g = shared.lock().unwrap();
                        g.push_log(format!(
                            "[文件] 接收完成: {} -> {} (SHA-256 校验={})",
                            inc.file_name, saved_str, ok
                        ));
                        g.push_chat(
                            false,
                            true,
                            device_name.clone(),
                            format!(
                                "{} ({:.1} KB) {}",
                                inc.file_name,
                                inc.expected_size as f64 / 1024.0,
                                if ok { "· 已加密保存" } else { "· 校验异常" }
                            ),
                        );
                        drop(g);
                        let _ = out_tx.send(OutboundTcpPacket::Control(
                            ControlMessage::FileComplete {
                                transfer_id: tid,
                                file_name: inc.file_name,
                                ok,
                                saved_path: saved_str,
                            },
                        ));
                    }
                }
            }
        }
    }

    ping_task.abort();
    write_task.abort();
    let mut ts = tcp_state.lock().await;
    if ts.peer_addr.as_deref() == Some(peer_str.as_str()) {
        ts.active_tx = None;
        ts.transport_name = "NONE".to_string();
        ts.peer_name = None;
        ts.peer_addr = None;
        let mut g = shared.lock().unwrap();
        let was_local_pause = g.local_pause_in_progress;
        g.local_pause_in_progress = false;
        if g.active_transport == effective_transport {
            g.active_transport = "NONE".to_string();
            g.e2ee_established = false;
            if !peer_said_goodbye && !was_local_pause && !g.pending_deep_off {
                g.unexpected_disconnect = true;
                g.disconnect_reason = disconnect_cause.or_else(|| {
                    Some("连接意外断开，请检查手机后台运行权限或网络".to_string())
                });
                g.phone_state = "连接已意外断开".to_string();
            } else {
                g.unexpected_disconnect = false;
                g.disconnect_reason = None;
                g.phone_state = if g.wake_beacon_active {
                    "等待连接 / L1 待命".to_string()
                } else {
                    "已休眠 (L1/L2)".to_string()
                };
            }
        }
        let unexpected = g.unexpected_disconnect;
        g.push_log(format!(
            "[{}] 手机 {} 已断开连接{}",
            effective_transport,
            device_name,
            if unexpected { "（意外中断）" } else { "" }
        ));
    }

    Ok(())
}

pub async fn send_tcp_control(tcp_state: &SharedTcpState, msg: ControlMessage) -> Option<String> {
    let guard = tcp_state.lock().await;
    if let Some(tx) = &guard.active_tx {
        if tx.send(OutboundTcpPacket::Control(msg)).is_ok() {
            return Some(guard.transport_name.clone());
        }
    }
    None
}

pub async fn send_tcp_file(
    tcp_state: &SharedTcpState,
    shared: &SharedState,
    path: PathBuf,
) -> Result<()> {
    let bytes = tokio::fs::read(&path).await?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file.bin")
        .to_string();
    send_tcp_file_bytes(tcp_state, shared, file_name, bytes).await
}

pub async fn send_tcp_file_bytes(
    tcp_state: &SharedTcpState,
    shared: &SharedState,
    file_name: String,
    bytes: Vec<u8>,
) -> Result<()> {
    let total_size = bytes.len() as u64;
    let hash = sha256_hex(&bytes);
    let seq_id = NEXT_TRANSFER_ID.fetch_add(1, Ordering::Relaxed);
    let transfer_id = format!("tx-{}-{}", crate::crypto::current_time_window(), seq_id);

    let tx = {
        let g = tcp_state.lock().await;
        g.active_tx
            .clone()
            .ok_or_else(|| anyhow!("当前无高速加密通道（请先通过 LAN 或 Wi-Fi Direct 连接）"))?
    };

    tx.send(OutboundTcpPacket::Control(ControlMessage::FileOffer {
        transfer_id: transfer_id.clone(),
        file_name: file_name.clone(),
        total_size,
        sha256: hash,
    }))?;

    for chunk in bytes.chunks(32 * 1024) {
        tx.send(OutboundTcpPacket::FileChunk {
            transfer_id: transfer_id.clone(),
            data: chunk.to_vec(),
        })?;
    }

    let mut g = shared.lock().unwrap();
    g.push_log(format!(
        "[文件] 已加密发送 {} ({} bytes)",
        file_name, total_size
    ));
    let dev = g.device_name.clone();
    g.push_chat(
        true,
        true,
        dev,
        format!("{} ({:.1} KB) · 已加密发送", file_name, total_size as f64 / 1024.0),
    );
    Ok(())
}
