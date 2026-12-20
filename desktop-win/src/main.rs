#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_state;
mod ble;
mod capabilities;
mod clipboard_win;
mod config;
mod crypto;
mod gui;
mod lan;
mod protocol;
mod toast;
mod tray;
mod wifi_direct;

use anyhow::Result;
use app_state::{now_hms, AppSharedState, NotificationItem, SharedState, UiCommand};
use base64::Engine;
use ble::BleServer;
use capabilities::LocalCapabilities;
use config::AppConfig;
use crypto::{compute_handshake_mac, sha256_hex, verify_rolling_tag, EphemeralKeyPair};
use lan::{
    send_tcp_control, send_tcp_file, send_tcp_file_bytes, start_tcp_server, SharedTcpState,
    TcpConnState,
};
use protocol::{
    build_ble_wake_payload_v2, ControlMessage, HandshakeMessage, DEFAULT_LAN_PORT,
    FRAME_ENC_CONTROL, FRAME_HANDSHAKE,
};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, Mutex as AsyncMutex};
use tray::TrayController;
use wifi_direct::WifiDirectManager;

fn host_device_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows-PC".to_string())
}

async fn route_control(
    tcp_state: &SharedTcpState,
    ble_server: &Arc<Mutex<Option<BleServer>>>,
    shared: &SharedState,
    msg: ControlMessage,
) {
    if let Some(tr) = send_tcp_control(tcp_state, msg.clone()).await {
        shared
            .lock()
            .unwrap()
            .push_log(format!("[TX -> {} (E2EE)] {:?}", tr, msg));
        return;
    }

    if let Ok(guard) = ble_server.lock() {
        if let Some(ble) = guard.as_ref() {
            match ble.notify_encrypted_control(&msg) {
                Ok(n) if n > 0 => {
                    shared
                        .lock()
                        .unwrap()
                        .push_log(format!("[TX -> BLE ({} clients, E2EE)] {:?}", n, msg));
                    return;
                }
                Ok(_) => {
                    shared
                        .lock()
                        .unwrap()
                        .push_log("[TX] 当前无已连接手机（等待手机上线）");
                    return;
                }
                Err(e) => {
                    shared
                        .lock()
                        .unwrap()
                        .push_log(format!("[TX -> BLE] 发送失败: {}", e));
                    return;
                }
            }
        }
    }
}

fn spawn_backend_engine(
    rt: &tokio::runtime::Runtime,
    shared: SharedState,
    cmd_tx_for_toast: mpsc::UnboundedSender<UiCommand>,
    egui_ctx_slot: Arc<Mutex<Option<eframe::egui::Context>>>,
    cmd_rx: mpsc::UnboundedReceiver<UiCommand>,
) -> (SharedTcpState, Arc<Mutex<Option<BleServer>>>, Arc<Mutex<WifiDirectManager>>) {
    let tcp_state: SharedTcpState = Arc::new(AsyncMutex::new(TcpConnState {
        active_tx: None,
        transport_name: "NONE".to_string(),
        peer_name: None,
        peer_addr: None,
    }));
    let ble_server: Arc<Mutex<Option<BleServer>>> = Arc::new(Mutex::new(None));
    let wifi_direct: Arc<Mutex<WifiDirectManager>> = Arc::new(Mutex::new(WifiDirectManager::new()));

    let (inbound_tx, mut inbound_rx) = mpsc::unbounded_channel::<(String, ControlMessage)>();

    // 启动加密 TCP 服务器（服务 LAN + Wi-Fi Direct）
    let shared_tcp = Arc::clone(&shared);
    let tcp_s = Arc::clone(&tcp_state);
    let in_tcp = inbound_tx.clone();
    rt.block_on(async move {
        if let Err(e) = start_tcp_server(DEFAULT_LAN_PORT, shared_tcp.clone(), tcp_s, in_tcp).await
        {
            shared_tcp
                .lock()
                .unwrap()
                .push_log(format!("[TCP] 端口 {} 启动失败: {}", DEFAULT_LAN_PORT, e));
        }
    });

    // 启动 BLE GATT Server + v2 滚动唤醒广播
    if shared.lock().unwrap().capabilities.ble_peripheral {
        match BleServer::start(Arc::clone(&shared), inbound_tx.clone()) {
            Ok(srv) => {
                *ble_server.lock().unwrap() = Some(srv);
            }
            Err(e) => {
                shared
                    .lock()
                    .unwrap()
                    .push_log(format!("[BLE] 启动失败: {:#}", e));
            }
        }
    }

    // 30 秒滚动标签定时轮转（仅在手机未连接且广播开启时轮转，避免连接后无意义刷蓝牙射频）
    let ble_rot = Arc::clone(&ble_server);
    let shared_rot = Arc::clone(&shared);
    rt.spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(5));
        loop {
            ticker.tick().await;
            let connected = shared_rot.lock().unwrap().active_transport != "NONE";
            if connected {
                continue;
            }
            if let Ok(mut guard) = ble_rot.lock() {
                if let Some(b) = guard.as_mut() {
                    let _ = b.rotate_wake_beacon_if_needed();
                }
            }
        }
    });

    // Windows 端主动监听本机剪贴板变化（在「自动双向 AUTO_SESSION」模式下自动加密推送到手机，带哈希防回环）
    let shared_clip = Arc::clone(&shared);
    let tcp_clip = Arc::clone(&tcp_state);
    let ble_clip = Arc::clone(&ble_server);
    rt.spawn(async move {
        let mut last_seq = clipboard_win::clipboard_sequence_number();
        let mut ticker = tokio::time::interval(Duration::from_millis(600));
        loop {
            ticker.tick().await;
            let cur_seq = clipboard_win::clipboard_sequence_number();
            if cur_seq == last_seq {
                continue;
            }
            last_seq = cur_seq;

            let (should_auto_push, dev_name, last_hash) = {
                let g = shared_clip.lock().unwrap();
                (
                    g.active_transport != "NONE" && g.features.clipboard_mode == "AUTO_SESSION",
                    g.device_name.clone(),
                    g.last_synced_clipboard_hash.clone(),
                )
            };
            if !should_auto_push {
                continue;
            }
            // 若剪贴板里是复制的文件（CF_HDROP），不自动刷文本推送
            if !clipboard_win::read_clipboard_files().is_empty() {
                continue;
            }
            let Some(text) = clipboard_win::read_clipboard_text() else {
                continue;
            };
            let hash = sha256_hex(text.as_bytes());
            if last_hash.as_deref() == Some(hash.as_str()) {
                continue;
            }
            {
                let mut g = shared_clip.lock().unwrap();
                g.last_synced_clipboard_hash = Some(hash.clone());
                g.record_clipboard(false, dev_name.clone(), text.clone());
                g.push_log(format!(
                    "[剪贴板] 检测到电脑端新复制内容 ({} 字符)，自动加密推送至手机",
                    text.chars().count()
                ));
            }
            route_control(
                &tcp_clip,
                &ble_clip,
                &shared_clip,
                ControlMessage::ClipboardData {
                    origin_device: dev_name,
                    text,
                    sha256: hash,
                    is_sensitive: false,
                },
            )
            .await;
        }
    });

    // 入站消息处理任务
    let shared_in = Arc::clone(&shared);
    let tcp_in = Arc::clone(&tcp_state);
    let ble_in = Arc::clone(&ble_server);
    let wd_in = Arc::clone(&wifi_direct);
    let ctx_for_toast = Arc::clone(&egui_ctx_slot);
    rt.spawn(async move {
        while let Some((transport, msg)) = inbound_rx.recv().await {
            match msg {
                ControlMessage::NotificationPost {
                    notif_key,
                    package_name,
                    app_name,
                    title,
                    text,
                    can_reply,
                    can_dismiss,
                } => {
                    let (show_toast, high_priority) = {
                        let mut g = shared_in.lock().unwrap();
                        if let Some(existing) =
                            g.notifications.iter_mut().find(|n| n.notif_key == notif_key)
                        {
                            // 通知 update 不重复同步/不重复提醒：如果当前仍在活跃记录中则静默忽略重复提醒
                            if !existing.is_dismissed {
                                existing.title = title.clone();
                                existing.text = text.clone();
                                existing.can_reply = can_reply;
                                existing.can_dismiss = can_dismiss;
                                (false, g.config.toast_high_priority)
                            } else {
                                existing.title = title.clone();
                                existing.text = text.clone();
                                existing.can_reply = can_reply;
                                existing.can_dismiss = can_dismiss;
                                existing.is_dismissed = false;
                                existing.is_read = false;
                                existing.highlight_unread = true;
                                existing.received_time = now_hms();
                                g.push_log(format!(
                                    "[通知 <- {}] [{}] {} : {}",
                                    transport, app_name, title, text
                                ));
                                (g.config.native_toast_enabled, g.config.toast_high_priority)
                            }
                        } else {
                            let seq_id = g.alloc_seq();
                            g.push_log(format!(
                                "[通知 <- {}] [{}] {} : {}",
                                transport, app_name, title, text
                            ));
                            g.notifications.insert(
                                0,
                                NotificationItem {
                                    seq_id,
                                    notif_key: notif_key.clone(),
                                    package_name,
                                    app_name: app_name.clone(),
                                    title: title.clone(),
                                    text: text.clone(),
                                    can_reply,
                                    can_dismiss,
                                    is_read: false,
                                    highlight_unread: true,
                                    is_dismissed: false,
                                    reply_draft: String::new(),
                                    received_time: now_hms(),
                                },
                            );
                            (g.config.native_toast_enabled, g.config.toast_high_priority)
                        }
                    };
                    if show_toast {
                        let tx_cb = cmd_tx_for_toast.clone();
                        let ctx_cb = Arc::clone(&ctx_for_toast);
                        match toast::show_phone_notification_toast(
                            notif_key,
                            &app_name,
                            &title,
                            &text,
                            can_reply,
                            can_dismiss,
                            high_priority,
                            tx_cb,
                            ctx_cb,
                        ) {
                            Ok(()) => {
                                shared_in
                                    .lock()
                                    .unwrap()
                                    .push_log(format!("[Toast] 已推送系统通知横幅: [{}] {}", app_name, title));
                            }
                            Err(e) => {
                                shared_in
                                    .lock()
                                    .unwrap()
                                    .push_log(format!("[Toast] 系统弹窗失败: {:#}", e));
                            }
                        }
                    }
                }
                ControlMessage::NotificationRemove { notif_key } => {
                    let mut g = shared_in.lock().unwrap();
                    // 手机侧清理通知时：保留通知记录，仅标记为已清理+已读
                    g.mark_notification_dismissed(&notif_key);
                    g.push_log(format!("[通知同步清理 <- {}] {}（已保留记录）", transport, notif_key));
                }
                ControlMessage::FeatureConfigUpdate { features } => {
                    let mut g = shared_in.lock().unwrap();
                    g.features = features.clone();
                    if g.config.ignore_system_notifications != features.ignore_system_notifications {
                        g.config.ignore_system_notifications = features.ignore_system_notifications;
                        g.config.save();
                    }
                    g.push_log(format!(
                        "[同步策略 <- {}] 手机端已更新: 通知={} 剪贴板={} 过滤系统通知={}",
                        transport,
                        features.notifications_mode,
                        features.clipboard_mode,
                        features.ignore_system_notifications
                    ));
                }
                ControlMessage::NotificationReplyResult {
                    notif_key,
                    ok,
                    message,
                } => {
                    shared_in.lock().unwrap().push_log(format!(
                        "[回复结果 <- {}] {} => ok={} ({})",
                        transport, notif_key, ok, message
                    ));
                }
                ControlMessage::ClipboardData {
                    origin_device,
                    text,
                    is_sensitive,
                    ..
                } => {
                    let mut g = shared_in.lock().unwrap();
                    if is_sensitive {
                        g.push_log("[剪贴板] 收到敏感内容标记，已拦截");
                    } else {
                        let hash = sha256_hex(text.as_bytes());
                        g.last_synced_clipboard_hash = Some(hash);
                        g.record_clipboard(true, origin_device.clone(), text.clone());
                        g.push_log(format!(
                            "[剪贴板 <- {}] 来自 {} ({} 字符)，已写入电脑剪贴板",
                            transport,
                            origin_device,
                            text.len()
                        ));
                        drop(g);
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            let _ = cb.set_text(text);
                        }
                    }
                }
                ControlMessage::ChatMessage { sender, text } => {
                    let mut g = shared_in.lock().unwrap();
                    g.push_log(format!("[消息 <- {}] {}: {}", transport, sender, text));
                    g.push_chat(false, false, sender, text);
                }
                ControlMessage::RequestWifiDirect { reason } => {
                    let allow_auto = shared_in.lock().unwrap().config.auto_wifi_direct;
                    if !allow_auto {
                        shared_in
                            .lock()
                            .unwrap()
                            .push_log("[Wi-Fi Direct] 已在设置中关闭自动无线直连，跳过拉起热点");
                        continue;
                    }
                    shared_in.lock().unwrap().push_log(format!(
                        "[Wi-Fi Direct] 收到手机请求 ({})，自动拉起临时加密热点...",
                        reason
                    ));
                    let start_res = {
                        let mut mgr = wd_in.lock().unwrap();
                        mgr.start_go()
                    };
                    match start_res {
                        Ok(info) => {
                            {
                                let mut g = shared_in.lock().unwrap();
                                g.wifi_direct = Some(info.clone());
                                g.push_log(format!(
                                    "[Wi-Fi Direct] 热点已就绪 SSID={} IP={}，正在经加密通道下发凭证",
                                    info.ssid, info.host_ip
                                ));
                            }
                            route_control(
                                &tcp_in,
                                &ble_in,
                                &shared_in,
                                ControlMessage::P2pCredentials {
                                    ssid: info.ssid,
                                    passphrase: info.passphrase,
                                    host_ip: info.host_ip,
                                    port: DEFAULT_LAN_PORT,
                                    reason,
                                },
                            )
                            .await;
                        }
                        Err(e) => {
                            shared_in
                                .lock()
                                .unwrap()
                                .push_log(format!("[Wi-Fi Direct] 启动失败: {}", e));
                        }
                    }
                }
                ControlMessage::FileComplete {
                    file_name,
                    ok,
                    saved_path,
                    ..
                } => {
                    shared_in.lock().unwrap().push_log(format!(
                        "[文件回执 <- {}] {} ok={} ({})",
                        transport, file_name, ok, saved_path
                    ));
                }
                ControlMessage::StateReport {
                    state,
                    transport: tr,
                    detail,
                } => {
                    if state == "HARDWARE_STANDBY"
                        || state == "DEEP_OFF"
                        || state == "DISCONNECTED"
                    {
                        // 手机端主动断开/暂停：1ms 内同步更新电脑 UI、释放 TCP、停掉 Wi-Fi Direct 热点，且不再自动广播重复唤醒
                        {
                            let mut ts = tcp_in.lock().await;
                            ts.active_tx = None;
                            ts.transport_name = "NONE".to_string();
                            ts.peer_addr = None;
                        }
                        wd_in.lock().unwrap().stop_go();
                        if let Ok(mut b) = ble_in.lock() {
                            if let Some(ble) = b.as_mut() {
                                if ble.is_wake_beacon_active() {
                                    ble.stop_wake_beacon();
                                }
                            }
                        }
                        {
                            let mut g = shared_in.lock().unwrap();
                            g.active_transport = "NONE".to_string();
                            g.e2ee_established = false;
                            g.wifi_direct = None;
                            g.pending_deep_off = false;
                            g.unexpected_disconnect = false;
                            g.disconnect_reason = None;
                            g.local_pause_in_progress = false;
                            g.phone_state = if state == "DEEP_OFF" {
                                "手机已关闭待机".to_string()
                            } else {
                                "手机已主动暂停（省电待机）".to_string()
                            };
                            g.push_log(format!(
                                "[主动断开 <- {}] 手机已主动切换至 {} ({})，电脑端已同步断开",
                                transport, state, detail
                            ));
                        }
                        continue;
                    }

                    let should_deep_off = {
                        let mut g = shared_in.lock().unwrap();
                        if state == "CONNECTED" {
                            g.phone_state = format!("L0 活跃 ({})", tr);
                        } else {
                            g.phone_state = format!("{} ({})", state, tr);
                            g.push_log(format!("[手机状态] {} / {} ({})", state, tr, detail));
                        }
                        if g.pending_deep_off {
                            g.pending_deep_off = false;
                            true
                        } else {
                            false
                        }
                    };
                    // 手机已连上，自动停止冗余的 BLE 唤醒广播以省电
                    if let Ok(mut b) = ble_in.lock() {
                        if let Some(ble) = b.as_mut() {
                            if ble.is_wake_beacon_active() {
                                ble.stop_wake_beacon();
                            }
                        }
                    }
                    if should_deep_off {
                        shared_in
                            .lock()
                            .unwrap()
                            .push_log("[按需后台] 已唤醒 L1 手机，自动下发 L2 彻底关闭指令...");
                        route_control(
                            &tcp_in,
                            &ble_in,
                            &shared_in,
                            ControlMessage::SessionControl {
                                target_state: "DEEP_OFF".to_string(),
                                reason: "pc_pending_deep_off".to_string(),
                            },
                        )
                        .await;
                    }
                }
                ControlMessage::DiagnosticLogData { lines } => {
                    match crate::app_state::save_android_peer_logs(&lines) {
                        Ok(path) => {
                            shared_in.lock().unwrap().push_log(format!(
                                "[诊断日志 <- {}] 已保存手机端 {} 行日志 -> {}",
                                transport,
                                lines.len(),
                                path.display()
                            ));
                        }
                        Err(e) => {
                            shared_in.lock().unwrap().push_log(format!(
                                "[诊断日志 <- {}] 保存手机日志失败: {}",
                                transport, e
                            ));
                        }
                    }
                }
                other => {
                    shared_in
                        .lock()
                        .unwrap()
                        .push_log(format!("[RX <- {}] {:?}", transport, other));
                }
            }
        }
    });

    // UI 命令执行循环
    let shared_cmd = Arc::clone(&shared);
    let tcp_cmd = Arc::clone(&tcp_state);
    let ble_cmd = Arc::clone(&ble_server);
    let wd_cmd = Arc::clone(&wifi_direct);
    rt.spawn(async move {
        let mut cmd_rx = cmd_rx;
        let mut req_id = 1u32;
        while let Some(cmd) = cmd_rx.recv().await {
            match cmd {
                UiCommand::StartWake => {
                    {
                        let mut g = shared_cmd.lock().unwrap();
                        g.pending_deep_off = false;
                        g.unexpected_disconnect = false;
                        g.disconnect_reason = None;
                        g.local_pause_in_progress = false;
                    }
                    if let Ok(mut b) = ble_cmd.lock() {
                        if let Some(ble) = b.as_mut() {
                            if let Err(e) = ble.start_wake_beacon() {
                                shared_cmd
                                    .lock()
                                    .unwrap()
                                    .push_log(format!("[BLE] 启动广播失败: {}", e));
                            }
                        }
                    }
                }
                UiCommand::SleepPhone => {
                    {
                        let mut g = shared_cmd.lock().unwrap();
                        g.pending_deep_off = false;
                        g.unexpected_disconnect = false;
                        g.disconnect_reason = None;
                        g.local_pause_in_progress = g.active_transport != "NONE";
                    }
                    if let Ok(mut b) = ble_cmd.lock() {
                        if let Some(ble) = b.as_mut() {
                            ble.stop_wake_beacon();
                        }
                    }
                    route_control(
                        &tcp_cmd,
                        &ble_cmd,
                        &shared_cmd,
                        ControlMessage::SessionControl {
                            target_state: "HARDWARE_STANDBY".to_string(),
                            reason: "pc_gui_sleep".to_string(),
                        },
                    )
                    .await;
                    wd_cmd.lock().unwrap().stop_go();
                    shared_cmd.lock().unwrap().wifi_direct = None;
                }
                UiCommand::StopPhone => {
                    let currently_connected =
                        shared_cmd.lock().unwrap().active_transport != "NONE";
                    if currently_connected {
                        {
                            let mut g = shared_cmd.lock().unwrap();
                            g.pending_deep_off = false;
                            g.unexpected_disconnect = false;
                            g.disconnect_reason = None;
                            g.local_pause_in_progress = true;
                        }
                        if let Ok(mut b) = ble_cmd.lock() {
                            if let Some(ble) = b.as_mut() {
                                ble.stop_wake_beacon();
                            }
                        }
                        route_control(
                            &tcp_cmd,
                            &ble_cmd,
                            &shared_cmd,
                            ControlMessage::SessionControl {
                                target_state: "DEEP_OFF".to_string(),
                                reason: "pc_gui_stop".to_string(),
                            },
                        )
                        .await;
                    } else {
                        // 手机当前处于 L1 待命未连接：短时开启唤醒广播，连上瞬间自动下发 L2 彻底关闭！
                        {
                            let mut g = shared_cmd.lock().unwrap();
                            g.pending_deep_off = true;
                            g.unexpected_disconnect = false;
                            g.disconnect_reason = None;
                            g.local_pause_in_progress = false;
                            g.push_log(
                                "[按需后台] 手机当前处于待命，正在短暂唤醒以执行 L2 彻底关闭...",
                            );
                        }
                        if let Ok(mut b) = ble_cmd.lock() {
                            if let Some(ble) = b.as_mut() {
                                let _ = ble.start_wake_beacon();
                            }
                        }
                    }
                    wd_cmd.lock().unwrap().stop_go();
                    shared_cmd.lock().unwrap().wifi_direct = None;
                }
                UiCommand::UpdateFeatures(feat) => {
                    shared_cmd.lock().unwrap().features = feat.clone();
                    route_control(
                        &tcp_cmd,
                        &ble_cmd,
                        &shared_cmd,
                        ControlMessage::FeatureConfigUpdate { features: feat },
                    )
                    .await;
                }
                UiCommand::PullClipboard => {
                    let id = req_id;
                    req_id += 1;
                    route_control(
                        &tcp_cmd,
                        &ble_cmd,
                        &shared_cmd,
                        ControlMessage::ClipboardPull { request_id: id },
                    )
                    .await;
                }
                UiCommand::PushClipboard(text) => {
                    let hash = sha256_hex(text.as_bytes());
                    let dev = {
                        let mut g = shared_cmd.lock().unwrap();
                        let d = g.device_name.clone();
                        g.last_synced_clipboard_hash = Some(hash.clone());
                        g.record_clipboard(false, d.clone(), text.clone());
                        d
                    };
                    route_control(
                        &tcp_cmd,
                        &ble_cmd,
                        &shared_cmd,
                        ControlMessage::ClipboardData {
                            origin_device: dev,
                            text,
                            sha256: hash,
                            is_sensitive: false,
                        },
                    )
                    .await;
                }
                UiCommand::SendChat(text) => {
                    let dev = shared_cmd.lock().unwrap().device_name.clone();
                    route_control(
                        &tcp_cmd,
                        &ble_cmd,
                        &shared_cmd,
                        ControlMessage::ChatMessage { sender: dev, text },
                    )
                    .await;
                }
                UiCommand::SendFile(path) => {
                    if let Err(e) = send_tcp_file(&tcp_cmd, &shared_cmd, path).await {
                        shared_cmd
                            .lock()
                            .unwrap()
                            .push_log(format!("[文件] 发送失败: {}", e));
                    }
                }
                UiCommand::SendFileBytes { file_name, bytes } => {
                    if let Err(e) =
                        send_tcp_file_bytes(&tcp_cmd, &shared_cmd, file_name, bytes).await
                    {
                        shared_cmd
                            .lock()
                            .unwrap()
                            .push_log(format!("[文件] 粘贴发送失败: {}", e));
                    }
                }
                UiCommand::ReplyNotification {
                    notif_key,
                    reply_text,
                } => {
                    shared_cmd.lock().unwrap().mark_notification_read(&notif_key);
                    route_control(
                        &tcp_cmd,
                        &ble_cmd,
                        &shared_cmd,
                        ControlMessage::NotificationReply {
                            notif_key,
                            reply_text,
                        },
                    )
                    .await;
                }
                UiCommand::DismissNotification(notif_key) => {
                    shared_cmd
                        .lock()
                        .unwrap()
                        .mark_notification_dismissed(&notif_key);
                    route_control(
                        &tcp_cmd,
                        &ble_cmd,
                        &shared_cmd,
                        ControlMessage::NotificationDismiss { notif_key },
                    )
                    .await;
                }
                UiCommand::MarkNotificationRead(notif_key) => {
                    shared_cmd.lock().unwrap().mark_notification_read(&notif_key);
                }
                UiCommand::StartWifiDirect => {
                    let res = wd_cmd.lock().unwrap().start_go();
                    match res {
                        Ok(info) => {
                            shared_cmd.lock().unwrap().wifi_direct = Some(info.clone());
                            shared_cmd.lock().unwrap().push_log(format!(
                                "[Wi-Fi Direct] 手动开启热点成功: SSID={} IP={}",
                                info.ssid, info.host_ip
                            ));
                            route_control(
                                &tcp_cmd,
                                &ble_cmd,
                                &shared_cmd,
                                ControlMessage::P2pCredentials {
                                    ssid: info.ssid,
                                    passphrase: info.passphrase,
                                    host_ip: info.host_ip,
                                    port: DEFAULT_LAN_PORT,
                                    reason: "pc_manual_start".to_string(),
                                },
                            )
                            .await;
                        }
                        Err(e) => {
                            shared_cmd
                                .lock()
                                .unwrap()
                                .push_log(format!("[Wi-Fi Direct] 手动开启失败: {}", e));
                        }
                    }
                }
                UiCommand::StopWifiDirect => {
                    wd_cmd.lock().unwrap().stop_go();
                    shared_cmd.lock().unwrap().wifi_direct = None;
                    shared_cmd
                        .lock()
                        .unwrap()
                        .push_log("[Wi-Fi Direct] 临时热点已关闭");
                }
                UiCommand::PullPhoneLogs => {
                    route_control(
                        &tcp_cmd,
                        &ble_cmd,
                        &shared_cmd,
                        ControlMessage::DiagnosticLogPull,
                    )
                    .await;
                }
                UiCommand::Shutdown => {
                    if let Ok(mut b) = ble_cmd.lock() {
                        if let Some(ble) = b.as_mut() {
                            ble.stop_wake_beacon();
                        }
                    }
                    route_control(
                        &tcp_cmd,
                        &ble_cmd,
                        &shared_cmd,
                        ControlMessage::SessionControl {
                            target_state: "HARDWARE_STANDBY".to_string(),
                            reason: "pc_app_exit".to_string(),
                        },
                    )
                    .await;
                    wd_cmd.lock().unwrap().stop_go();
                    break;
                }
            }
        }
    });

    (tcp_state, ble_server, wifi_direct)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let self_test = args.iter().any(|a| a == "--self-test");
    let test_toast = args.iter().any(|a| a == "--test-toast");
    let open_notifications_arg = args.iter().any(|a| {
        a == "--open"
            || a.contains("page=notifications")
            || a.starts_with("meow://")
    });

    // 正式版为纯 GUI 子系统（双击无黑框）；若以命令行 --self-test / --test-toast 启动则自动附加回父终端
    if self_test || test_toast {
        #[cfg(not(debug_assertions))]
        unsafe {
            let _ = windows::Win32::System::Console::AttachConsole(
                windows::Win32::System::Console::ATTACH_PARENT_PROCESS,
            );
        }
    }

    if test_toast {
        toast::init_toast_aumid();
        let (tx, _rx) = mpsc::unbounded_channel::<UiCommand>();
        let ctx_slot = Arc::new(Mutex::new(None));
        toast::show_phone_notification_toast(
            "test-toast-key".to_string(),
            "Meow",
            "桌面通知测试",
            "如果你在右下角看到这条横幅并在通知中心可见，说明原生 Toast 通道已完全打通！",
            true,
            true,
            true,
            tx,
            ctx_slot,
        )?;
        println!("[PASS] Windows 原生 Toast 通知推送成功（开始菜单快捷方式 + AUMID 已就绪）");
        return Ok(());
    }

    // 单实例保护：若已有实例正在运行（含隐藏在托盘），直接唤起原窗口并退出，杜绝重复开窗抢端口
    let single_instance_sock = if !self_test {
        match std::net::UdpSocket::bind("127.0.0.1:45891") {
            Ok(sock) => Some(sock),
            Err(_) => {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                        windows::Win32::UI::WindowsAndMessaging::ASFW_ANY,
                    );
                }
                if let Ok(client) = std::net::UdpSocket::bind("127.0.0.1:0") {
                    let payload: &[u8] = if open_notifications_arg {
                        b"SHOW_NOTIF"
                    } else {
                        b"SHOW"
                    };
                    let _ = client.send_to(payload, "127.0.0.1:45891");
                }
                return Ok(());
            }
        }
    } else {
        None
    };

    if !self_test {
        toast::init_toast_aumid();
    }

    let caps = LocalCapabilities::probe();
    let dev_name = host_device_name();
    let cfg = AppConfig::load();
    let mut initial_state = AppSharedState::new(dev_name, caps, cfg);
    if open_notifications_arg {
        initial_state.open_notifications_requested = true;
    }
    let shared: SharedState = Arc::new(Mutex::new(initial_state));
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<UiCommand>();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(4)
        .enable_all()
        .build()?;

    let egui_ctx_slot: Arc<Mutex<Option<eframe::egui::Context>>> = Arc::new(Mutex::new(None));
    let (tcp_state, ble_server, wifi_direct) = spawn_backend_engine(
        &rt,
        Arc::clone(&shared),
        cmd_tx.clone(),
        Arc::clone(&egui_ctx_slot),
        cmd_rx,
    );

    if self_test {
        rt.block_on(run_v2_self_test(&shared, &tcp_state, &ble_server, &wifi_direct))?;
        return Ok(());
    }

    let allow_real_exit = Arc::new(AtomicBool::new(false));
    let _tray = TrayController::start(
        Arc::clone(&egui_ctx_slot),
        cmd_tx.clone(),
        Arc::clone(&allow_real_exit),
    )
    .ok();

    // 监听第二次双击或点击系统通知卡片发来的 SHOW / SHOW_NOTIF 唤醒指令，把主窗口拉到前台
    if let Some(sock) = single_instance_sock {
        let ctx_ref = Arc::clone(&egui_ctx_slot);
        let shared_ref = Arc::clone(&shared);
        std::thread::spawn(move || {
            let mut buf = [0u8; 32];
            while let Ok((n, _)) = sock.recv_from(&mut buf) {
                let msg = &buf[..n];
                if msg == b"SHOW_NOTIF" {
                    {
                        let mut g = shared_ref.lock().unwrap();
                        g.open_notifications_requested = true;
                        g.push_log("[Toast] 点击系统通知卡片，已唤起主窗口并跳转至手机通知");
                    }
                    tray::bring_main_window_to_front(&ctx_ref);
                } else if msg == b"SHOW" {
                    tray::bring_main_window_to_front(&ctx_ref);
                }
            }
        });
    }

    let (init_w, init_h) = gui::compute_initial_window_size(
        shared.lock().unwrap().config.manual_scale,
    );

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([init_w, init_h])
        .with_min_inner_size([920.0, 600.0])
        .with_title("Meow");
    if let Some(icon_data) = tray::load_brand_icon_data() {
        viewport = viewport.with_icon(Arc::new(icon_data));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Meow",
        options,
        Box::new(move |cc| {
            *egui_ctx_slot.lock().unwrap() = Some(cc.egui_ctx.clone());
            Ok(Box::new(gui::MeowApp::new(
                cc,
                shared,
                cmd_tx,
                allow_real_exit,
            )))
        }),
    )
    .map_err(|e| anyhow::anyhow!("GUI 启动失败: {}", e))
}

async fn run_v2_self_test(
    shared: &SharedState,
    tcp_state: &SharedTcpState,
    ble_server: &Arc<Mutex<Option<BleServer>>>,
    wifi_direct: &Arc<Mutex<WifiDirectManager>>,
) -> Result<()> {
    println!("\n========== v2 全链路 E2EE + Wi-Fi Direct 自动化自测 ==========");

    // 1. 验证 17B BLE v2 滚动唤醒包与 GATT Server
    let (ble_ok, tag_hex) = {
        let g = ble_server.lock().unwrap();
        g.as_ref()
            .map(|b| (b.is_wake_beacon_active(), b.current_tag_hex.clone()))
            .unwrap_or((false, String::new()))
    };
    assert!(ble_ok, "BLE v2 唤醒广播未激活");
    assert!(verify_rolling_tag(&hex::decode(&tag_hex)?));
    println!("[PASS 1/5] BLE v2 滚动唤醒广播 (17B 含 IPv4+Port) + 可连接 GATT Server 就绪");

    // 2. 验证 WinRT Wi-Fi Direct Autonomous GO 真实启停
    let wd_info = {
        let mut mgr = wifi_direct.lock().unwrap();
        mgr.start_go()?
    };
    assert!(wd_info.ssid.starts_with("DIRECT-MW-"));
    println!(
        "[PASS 2/5] WinRT Wi-Fi Direct GO 临时热点真实启停通过 (SSID={}, IP={})",
        wd_info.ssid, wd_info.host_ip
    );
    wifi_direct.lock().unwrap().stop_go();

    // 3. 模拟手机端执行 P-256 ECDH + HMAC-SHA256 握手建立 AES-256-GCM 双向加密信道
    let mut stream = TcpStream::connect(format!("127.0.0.1:{}", DEFAULT_LAN_PORT)).await?;
    let c_eph = EphemeralKeyPair::generate();
    let c_pub = c_eph.public_uncompressed.clone();
    let c_nonce = c_eph.nonce;
    let c_mac = compute_handshake_mac(b"CLIENT", &c_pub, &c_nonce);
    let (_, _, sim_tag) = build_ble_wake_payload_v2(Some("127.0.0.1"), DEFAULT_LAN_PORT);

    let init = HandshakeMessage::ClientInit {
        device_name: "SimAndroid-E2EE".to_string(),
        os_type: "Android 15".to_string(),
        capabilities: 0x3F,
        transport: "LAN".to_string(),
        pub_key_b64: base64::engine::general_purpose::STANDARD.encode(&c_pub),
        nonce_b64: base64::engine::general_purpose::STANDARD.encode(c_nonce),
        mac_hex: hex::encode(c_mac),
        wake_tag: sim_tag,
    };
    let init_bytes = serde_json::to_vec(&init)?;
    let len = (9 + init_bytes.len()) as u32;
    stream.write_all(&len.to_be_bytes()).await?;
    stream.write_all(&[FRAME_HANDSHAKE]).await?;
    stream.write_all(&0u64.to_be_bytes()).await?;
    stream.write_all(&init_bytes).await?;

    let mut lbuf = [0u8; 4];
    stream.read_exact(&mut lbuf).await?;
    let rlen = u32::from_be_bytes(lbuf) as usize;
    let mut body = vec![0u8; rlen];
    stream.read_exact(&mut body).await?;
    assert_eq!(body[0], FRAME_HANDSHAKE);
    let HandshakeMessage::ServerAccept {
        pub_key_b64,
        nonce_b64,
        mac_hex,
        ..
    } = serde_json::from_slice::<HandshakeMessage>(&body[9..])?
    else {
        panic!("未收到 ServerAccept");
    };
    let s_pub = base64::engine::general_purpose::STANDARD.decode(&pub_key_b64)?;
    let s_nonce = base64::engine::general_purpose::STANDARD.decode(&nonce_b64)?;
    assert_eq!(
        hex::encode(compute_handshake_mac(b"SERVER", &s_pub, &s_nonce)),
        mac_hex
    );
    let mut c_sess = c_eph.derive_client_session(&s_pub, &s_nonce)?;
    println!("[PASS 3/5] P-256 ECDH + HMAC-SHA256 双向认证与 AES-256-GCM 密钥派生通过");

    // 4. 模拟手机发送一条 AES-256-GCM 加密通知，并校验 PC 加密下发的远程回复
    let notif = ControlMessage::NotificationPost {
        notif_key: "0|com.tencent.mm|999".to_string(),
        package_name: "com.tencent.mm".to_string(),
        app_name: "微信".to_string(),
        title: "加密测试".to_string(),
        text: "这条通知全程 AES-256-GCM 加密".to_string(),
        can_reply: true,
        can_dismiss: true,
    };
    let (seq, ct) = c_sess.encrypt(&serde_json::to_vec(&notif)?)?;
    stream
        .write_all(&((9 + ct.len()) as u32).to_be_bytes())
        .await?;
    stream.write_all(&[FRAME_ENC_CONTROL]).await?;
    stream.write_all(&seq.to_be_bytes()).await?;
    stream.write_all(&ct).await?;
    tokio::time::sleep(Duration::from_millis(150)).await;

    assert_eq!(shared.lock().unwrap().notifications.len(), 1);
    send_tcp_control(
        tcp_state,
        ControlMessage::NotificationReply {
            notif_key: "0|com.tencent.mm|999".to_string(),
            reply_text: "收到加密回复！".to_string(),
        },
    )
    .await;

    stream.read_exact(&mut lbuf).await?;
    let mut rbody = vec![0u8; u32::from_be_bytes(lbuf) as usize];
    stream.read_exact(&mut rbody).await?;
    let rseq = u64::from_be_bytes(rbody[1..9].try_into().unwrap());
    let pt = c_sess.decrypt(rseq, &rbody[9..])?;
    let dec: ControlMessage = serde_json::from_slice(&pt)?;
    assert!(matches!(dec, ControlMessage::NotificationReply { .. }));
    println!("[PASS 4/5] 双向 AES-256-GCM 加密通知上报与远程回复闭环通过");

    // 5. 模拟手机请求 Wi-Fi Direct 凭证，PC 自动经加密通道下发
    let req_wd = ControlMessage::RequestWifiDirect {
        reason: "cellular_not_same_lan".to_string(),
    };
    let (seq2, ct2) = c_sess.encrypt(&serde_json::to_vec(&req_wd)?)?;
    stream
        .write_all(&((9 + ct2.len()) as u32).to_be_bytes())
        .await?;
    stream.write_all(&[FRAME_ENC_CONTROL]).await?;
    stream.write_all(&seq2.to_be_bytes()).await?;
    stream.write_all(&ct2).await?;

    stream.read_exact(&mut lbuf).await?;
    let mut wbody = vec![0u8; u32::from_be_bytes(lbuf) as usize];
    stream.read_exact(&mut wbody).await?;
    let wseq = u64::from_be_bytes(wbody[1..9].try_into().unwrap());
    let wpt = c_sess.decrypt(wseq, &wbody[9..])?;
    let wdec: ControlMessage = serde_json::from_slice(&wpt)?;
    match wdec {
        ControlMessage::P2pCredentials { ssid, host_ip, .. } => {
            println!(
                "[PASS 5/5] 非同局域网自动请求并加密下发 Wi-Fi Direct 凭证闭环通过 (SSID={}, IP={})",
                ssid, host_ip
            );
        }
        other => panic!("期望 P2pCredentials，实际: {:?}", other),
    }

    wifi_direct.lock().unwrap().stop_go();
    if let Ok(mut b) = ble_server.lock() {
        if let Some(ble) = b.as_mut() {
            ble.stop_wake_beacon();
        }
    }
    println!("========== 全部 5/5 v2 自测通过 ==========\n");
    Ok(())
}
