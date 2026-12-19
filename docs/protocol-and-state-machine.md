# 跨端低功耗互联工具：通信协议与状态机设计（v1.0）

- **目标平台**：Android（手机端） + Windows / Linux（桌面端）
- **核心约束**：零服务器（纯本地直连）、极低功耗、按需开启/关闭手机后台、细粒度按需功能开关、多传输协议动态能力探测与择优
- **核心功能**：文本与多媒体互传、通知实时同步（支持桌面回复与双向清除）、按需剪贴板同步

---

## 1. 核心难题解答：PC 远程按需开启/关闭 Android 后台能做到吗？

**结论：可以做到“一键彻底关停”+“平时零常驻进程，打开 PC 软件自动唤醒上线”，但需要理解 Android 系统的安全边界并采用“三级休眠模型”。**

### 1.1 两个方向的工程边界

| 动作 | 可行性 | 底层实现方式 |
| :--- | :--- | :--- |
| **PC 一键关闭 Android 后台** | **100% 可实现，非常干净** | PC 下发 `SessionControl(target=STANDBY/DEEP_OFF)`（或退出软件断连超时）。Android 收到后立刻停止前台服务（`stopForeground`）、断开网络与 mDNS、注销剪贴板监听，并调用 `NotificationListenerService.requestUnbind()`（API 24+）主动解绑通知服务，进程随即退回零消耗休眠。 |
| **PC 一键唤醒并开启 Android 后台** | **有条件可实现**（非 Force Stop 状态） | 在零服务器下，若 App 被用户手动“强行停止（Force Stop）”，Android 沙箱禁止任何本地信号拉起。但只要 App 处于系统托管的**硬件待命态**，即可靠 **BLE 硬件过滤唤醒**做到平时不驻留进程、PC 一开自动拉起。 |

### 1.2 三级后台休眠模型（推荐核心机制）

| 层级 | 状态名 | 手机端资源占用 | PC 打开后能否自动唤醒 | 典型使用场景 |
| :--- | :--- | :--- | :--- | :--- |
| **L0** | `ACTIVE`（工作会话态） | 轻度前台服务 + 活跃控制面（LAN 或 BLE） | 已在线 | 正在 PC 前工作，双向收发通知、消息、按需剪贴板 |
| **L1** | `HARDWARE_STANDBY`（硬件待命态，**推荐默认**） | **App 进程可完全退出、无常驻通知栏**；仅由蓝牙芯片硬件托管扫描过滤 | **可以**（PC 开启 BLE 广播，数秒内自动拉起） | 离开电脑/关闭 PC 软件后的日常待机，几乎零功耗 |
| **L2** | `DEEP_OFF`（彻底关闭态） | 完全注销 BLE 托管与所有监听，零系统钩子 | **不可自动唤醒**（需手机点快捷磁贴/NFC 一碰/打开 App） | 外出旅行、极度省电或明确短期不用桌面互联时 |

#### L1 硬件待命态的关键 Android API
1. **`CompanionDeviceManager` (CDM, Android 12+)**：首次配对时将 PC 注册为伴侣设备，调用 `startObservingDevicePresence(macAddress)`。系统底层蓝牙栈监听到该 PC 的 BLE 广播出现时，自动回调 `CompanionDeviceService.onDeviceAppeared()` 拉起 App 进程。
2. **`BluetoothLeScanner.startScan(filters, settings, pendingIntent)`（兼容 Android 8~11 及兜底）**：向蓝牙控制器硬件下发低功耗 `PendingIntent` 过滤规则（仅匹配专属 128-bit Service UUID）。进程退出后扫描仍由芯片托管，匹配到 PC 唤醒广播时由系统触发 `BroadcastReceiver` 拉起服务。
3. **通知服务按需绑定**：进入 `L0` 时调用 `NotificationListenerService.requestRebind(component)`，退回 `L1/L2` 时调用 `requestUnbind()`，确保不用时连通知监听都不在内存中运行。
4. **国产 ROM 兜底**：若某些深度定制 ROM 拦截了 L1 后台拉起，App 提供状态栏 **Quick Settings Tile（快捷磁贴）** 或桌边 **NFC 标签一碰**作为“一键上线”入口；用完依然由 PC 一键下发指令退回彻底关闭态。

---

## 2. 按需功能开关与租约机制（Feature Toggles & Lease）

所有高频率/隐私敏感能力**默认关闭**，由 PC 端按需开启，并支持**租约（`lease_ttl_sec`）自动过期**——PC 退出、锁屏或超时后，手机自动撤销对应监听器，杜绝后台无意义同步。

| 功能模块 | 支持模式 | 默认值 | 核心防坑设计 |
| :--- | :--- | :--- | :--- |
| **通知同步** (`notifications`) | `OFF` / `READ_ONLY` / `INTERACTIVE` | `INTERACTIVE`（仅 `L0` 生效） | 桌面回复走 `RemoteInput` + 缓存 `PendingIntent`；App 图标按 `(package, sha256)` 本地缓存，只传一次。 |
| **剪贴板同步** (`clipboard`) | `OFF` / `ON_DEMAND` / `AUTO_SESSION` | `ON_DEMAND` | - `ON_DEMAND`：**零后台监听**！仅在 PC 按快捷键“拉取手机剪贴板”或“推送到手机”时触发单次传输。<br>- `AUTO_SESSION`：临时开启双向自动监听，支持租约（如 30 分钟后自动回落 `ON_DEMAND`）；通过 `sha256 + origin_device_id` 防止双端回环；自动忽略 Android 13+ `EXTRA_IS_SENSITIVE` 密码类剪贴板。 |
| **文本与多媒体传输** (`transfer`) | `ENABLED`（随会话可用） | `ENABLED` | 永远按需拉起数据面通道，传完即断。 |

> **Android 10+ 后台读剪贴板分级策略**：
> - `ON_DEMAND`（基础无特权模式）：桌面点“拉取”时，若手机在前台直接读取；若在后台，手机弹一条可点击的静默快捷操作或由用户通过快捷磁贴一键推送。
> - `AUTO_SESSION`（进阶无感模式，用户可选开启）：通过 ADB/Shizuku 授权或轻量无障碍服务实现真后台静默读取。

---

## 3. 多传输协议能力探测与自适应路由

### 3.1 启动期能力探测（Capability Probe）

各端启动时探测本机真实硬件与 OS 能力，构造 32-bit `CapabilityFlags` 位图在握手阶段交换：

| Bit | 能力标志 | Windows 探测方式 | Linux 探测方式 | Android 探测方式 |
| :--- | :--- | :--- | :--- | :--- |
| `0` | `LAN_QUIC` | 本机非回环网卡 + UDP 套接字 | Netlink / `getifaddrs` + UDP | `ConnectivityManager` (Wi-Fi/Ethernet) |
| `1` | `MDNS` | UDP 5353 组播 / WinRT DNS-SD | Avahi D-Bus / 自研 mDNS | `NsdManager` / MulticastLock |
| `2` | `BLE_CENTRAL` | `BluetoothAdapter.IsCentralRoleSupported` | BlueZ Adapter 属性 | `PackageManager.FEATURE_BLUETOOTH_LE` |
| `3` | `BLE_PERIPHERAL` | `BluetoothAdapter.IsPeripheralRoleSupported` | BlueZ `LEAdvertisingManager1` | `BluetoothAdapter.isMultipleAdvertisementSupported` |
| `4` | `BLE_EXT_ADV` | `IsExtendedAdvertisingSupported` | BlueZ 控制器特性 | `isLeExtendedAdvertisingSupported` |
| `5` | `WIFI_DIRECT` | WinRT `WiFiDirectAdvertisementPublisher` | `wpa_supplicant` D-Bus P2P | `PackageManager.FEATURE_WIFI_DIRECT` |
| `6` | `WIFI_AWARE` | 预留（当前 Windows 为 `0`） | `nl80211` 检测 `IFTYPE_NAN` | `PackageManager.FEATURE_WIFI_AWARE` |

### 3.2 控制面与数据面分离选路规则

```
控制面（唤醒 / 通知 / 回复 / 清除 / 剪贴板 / 短文本）
  优先级 1: 同局域网 QUIC (TLS 1.3 mTLS)         ── 低延迟(<10ms)、不占蓝牙
  优先级 2: BLE GATT (Noise_IK 加密)             ── 极低功耗、息屏唤醒、穿透 AP 隔离
  优先级 3: Wi-Fi Aware (预留插件)               ── 双端均探测支持时启用

数据面（图片 / 视频 / 大文件，按需建立、用完即拆）
  优先级 1: 局域网直连 QUIC Stream (支持断点续传) ── 最快、不打断手机现有 Wi-Fi 上网
  优先级 2: BLE 协商 + Wi-Fi Direct / 临时热点    ── 零路由器 / 公司 AP 隔离兜底
  优先级 3: Wi-Fi Aware Data Path (预留插件)      ── 双端均支持 NAN 时可用
  优先级 4: BLE / RFCOMM (仅限 < 1MB 小图降级)    ── 彻底无 Wi-Fi 兜底
```

---

## 4. 零服务器端到端安全与配对协议

### 4.1 身份与信任模型
- 每台设备首次运行生成长期 **Ed25519** 密钥对：`(sk_id, pk_id)`，设备唯一标识 `device_id = BLAKE2s(pk_id)[0..16]`。
- 配对后双方额外派生一把 32 字节 **`wake_key`**（用于生成 BLE 滚动唤醒标签，防止旁人追踪设备）。

### 4.2 首次配对流程（二维码 / 6 位配对码 + SPAKE2）
1. **带外引导（二选一）**：
   - **扫码（推荐）**：PC 展示二维码，包含 `{v, device_id, pk_id, ephemeral_pin, ble_addr, lan_endpoints}`。
   - **手动 6 位码**：双方通过 mDNS 或 BLE 发现彼此后，输入 6 位一次性 PIN。
2. **认证密钥交换**：双方执行 **SPAKE2**（或二维码直接校验 `pk_id` 指纹 + X25519 ECDH），双方确认展示的 4 位安全校验码（SAS）一致后，将对方 `pk_id` 写入本地加密 Trust Store（Windows Credential Manager / Linux Secret Service / Android Keystore）。

### 4.3 信道加密与抗追踪
- **LAN / Wi-Fi Direct（QUIC）**：直接使用 **TLS 1.3 双向认证（mTLS）**，双方自签证书直接绑定 `pk_id`，支持 1-RTT 握手与 0-RTT 快速重连。
- **BLE GATT**：应用层运行 **`Noise_IK_25519_ChaChaPoly_BLAKE2s`**，2 条极小消息即可完成双向认证与前向安全密钥协商；每帧采用递增 64-bit Nonce 的 AEAD 加密防重放。
- **BLE 唤醒广播防追踪**：PC 广播时**不暴露明文设备名或固定 ID**，而是在 Service Data 中放入 8 字节滚动标签：
  ```
  rolling_tag = HMAC-SHA256(wake_key, floor(unix_timestamp / 30))[0..8]
  ```
  只有已配对手机用本地 `wake_key`（容忍 ±1 个时间窗口）校验通过后才会响应唤醒。

---

## 5. 核心状态机设计

### 5.1 Android 端按需后台生命周期状态机

```mermaid
stateDiagram-v2
    [*] --> DEEP_OFF : 首次安装/用户彻底关闭

    DEEP_OFF --> ACTIVE_CONNECTING : 用户点快捷磁贴 / NFC / 打开App
    DEEP_OFF --> HARDWARE_STANDBY : 用户开启"允许PC按需唤醒"

    HARDWARE_STANDBY --> WAKING : BLE硬件过滤器命中PC滚动唤醒标签
    HARDWARE_STANDBY --> ACTIVE_CONNECTING : 用户手动激活
    HARDWARE_STANDBY --> DEEP_OFF : 用户手动彻底关闭

    WAKING --> ACTIVE_LAN : 1.5s内局域网QUIC直连成功
    WAKING --> ACTIVE_BLE : 局域网不可达/AP隔离，建立BLE加密会话
    WAKING --> HARDWARE_STANDBY : 握手失败或PC已停止广播(超时10s)

    ACTIVE_BLE --> ACTIVE_LAN : 探测到同局域网可达，无感升级控制面
    ACTIVE_LAN --> ACTIVE_BLE : 切网/息屏Doze导致LAN断连，无缝降级BLE

    ACTIVE_LAN --> DRAINING : 收到PC指令(SLEEP/STOP) 或 租约到期/断连超时
    ACTIVE_BLE --> DRAINING : 收到PC指令(SLEEP/STOP) 或 BLE断连超时

    DRAINING --> HARDWARE_STANDBY : 停前台服务/解绑通知/关监听(保留BLE托管)
    DRAINING --> DEEP_OFF : PC指令要求DEEP_OFF(注销全部监听)
```

### 5.2 PC 唤醒休眠手机并发送大文件的完整时序（含 AP 隔离自动降级 Wi-Fi Direct）

```mermaid
sequenceDiagram
    participant PC as Desktop (Win/Linux)
    participant BLE as BLE 控制面 / 硬件唤醒
    participant Phone as Android (初始: L1 硬件待命)
    participant Fast as 高速数据面 (LAN QUIC / Wi-Fi Direct)

    Note over Phone: App进程未运行，仅蓝牙芯片托管扫描

    PC->>BLE: 开始广播 ServiceUUID + RollingWakeTag + WakeFlag
    BLE-->>Phone: 硬件过滤命中，系统回调唤醒 App (L1 -> WAKING)
    Phone->>BLE: 建立 BLE GATT 连接，完成 Noise_IK 认证
    PC->>BLE: Hello(Capabilities, lan_endpoints, FeatureConfig)
    Phone->>BLE: HelloAck(Capabilities, accepted_features)

    Note over Phone: 进入 L0(ACTIVE)：按 FeatureConfig 按需绑定通知/剪贴板

    alt 场景A: 同局域网互通 (优先)
        Phone->>Fast: 尝试直连 PC 的 LAN QUIC 端口 (1.5s 超时)
        Fast-->>PC: mTLS 握手成功，控制面升级为 LAN
        PC->>Fast: TransferOffer(file_meta, sha256)
        Phone->>Fast: TransferAccept(resume_offset)
        PC->>Fast: 高速流式传输多媒体数据 (QUIC Stream)
    else 场景B: 局域网不通 / AP隔离 (自动降级 Wi-Fi Direct)
        PC->>BLE: TransferOffer(file_meta, need_p2p=true)
        PC->>Fast: 启动 Wi-Fi Direct GO (临时随机 SSID + WPA2 密码)
        PC->>BLE: P2pCredentials(ssid, pass, ip, port, token)
        Phone->>Fast: 自动连接临时 Wi-Fi Direct 热点
        Phone->>Fast: mTLS 连接并高速拉取文件
        Phone->>Fast: 传输完成 -> 立刻断开 Wi-Fi Direct 恢复原网络
    end

    Note over PC: 用户点击"关闭手机后台"或退出 PC 客户端
    PC->>BLE: SessionControl(target=HARDWARE_STANDBY)
    PC->>BLE: 停止唤醒广播
    Phone->>Phone: stopForeground() + requestUnbind(通知) + 关剪贴板 + 断网
    Note over Phone: 退回 L1(HARDWARE_STANDBY)，零后台驻留
```

---

## 6. 通信协议帧格式与消息 Schema

### 6.1 统一帧封装

协议采用 **CBOR**（或 Protobuf）编码 Payload，二进制紧凑且天然支持字节数组（图标、哈希、分块）：

#### A. 通用应用帧头（14 字节，大端序）
```text
 0       1       2       3       4       5       6       7
+-------+-------+-------+-------+-------+-------+-------+-------+
|     Magic (0xA5, 0x5A)        |  Ver  | Flags |    MsgType    |
+-------+-------+-------+-------+-------+-------+-------+-------+
|                     Request ID (uint32)                       |
+-------+-------+-------+-------+-------+-------+-------+-------+
|                    Payload Length (uint32)                    |
+-------+-------+-------+-------+-------+-------+-------+-------+
|                  Payload (CBOR / Protobuf) ...                |
+---------------------------------------------------------------+
```
- `Flags`：`bit0 = IS_ACK`、`bit1 = COMPRESSED (zstd)`、`bit2 = PRIORITY_HIGH`

#### B. BLE GATT 链路分片头（仅走 BLE 时外层包裹，3 字节）
由于 BLE 单次 GATT Notify/Write 通常在 244~512 字节，外层增加极简 SAR（分段重组）头：
```text
[ msg_seq (1B) | chunk_idx (1B) | total_chunks (1B) | encrypted_fragment ... ]
```
- GATT Service 定义（1 个自定义 128-bit Service UUID + 2 个 Characteristic）：
  - `CHAR_TX`（PC → Phone，Write Without Response + Write）
  - `CHAR_RX`（Phone → PC，Notify / Indicate）

---

### 6.2 核心消息 Schema 清单

#### 1. 会话与按需后台控制 (`0x00xx`)
| MsgType | 名称 | 方向 | 核心字段 |
| :--- | :--- | :--- | :--- |
| `0x0001` | `Hello` | 双向 | `device_id`, `device_name`, `os_type`, `protocol_ver`, `capabilities_bitmap`, `lan_endpoints[]`, `session_id` |
| `0x0002` | `SessionControl` | PC → Phone | `target_state` (`ACTIVE` / `HARDWARE_STANDBY` / `DEEP_OFF`), `reason`, `grace_period_ms` |
| `0x0003` | `FeatureConfig` | PC → Phone | `notifications_mode`, `clipboard_mode`, `clipboard_lease_sec`, `app_filter_mode` (`ALL`/`ALLOWLIST`/`DENYLIST`), `app_packages[]` |
| `0x0004` | `FeatureStateAck` | Phone → PC | `applied_features`, `missing_permissions[]`（如提示需开启通知权限或剪贴板授权） |
| `0x0005` | `LeaseRenew` | 双向 | `session_id`, `extend_sec`（仅 `L0` 活跃态按需续约，低频如 60s 一次；超时未续约手机自动休眠） |

#### 2. 通知同步、回复与清除 (`0x01xx`)
| MsgType | 名称 | 方向 | 核心字段 |
| :--- | :--- | :--- | :--- |
| `0x0101` | `NotificationPost` | Phone → PC | `notif_key` (string), `package_name`, `app_name`, `icon_hash` (8B), `title`, `text`, `timestamp_ms`, `can_reply` (bool), `reply_actions[]` (`action_id`, `label`), `can_dismiss` (bool) |
| `0x0102` | `NotificationRemove` | Phone → PC | `notif_key`, `reason` |
| `0x0103` | `NotificationReply` | PC → Phone | `notif_key`, `action_id`, `reply_text` |
| `0x0104` | `NotificationReplyResult` | Phone → PC | `notif_key`, `ok` (bool), `error_code`（如 `EXPIRED_PENDING_INTENT`） |
| `0x0105` | `NotificationDismiss` | PC → Phone | `notif_key`（支持传 `["*"]` 批量清除） |
| `0x0106` | `AppIconRequest` | PC → Phone | `package_name`, `icon_hash`（仅当 PC 本地未命中缓存时拉取） |
| `0x0107` | `AppIconResponse` | Phone → PC | `package_name`, `icon_hash`, `webp_bytes`（压缩至 64x64 WebP，通常 < 3KB） |

#### 3. 按需剪贴板 (`0x02xx`)
| MsgType | 名称 | 方向 | 核心字段 |
| :--- | :--- | :--- | :--- |
| `0x0201` | `ClipboardPull` | PC → Phone | `request_id`, `accept_mimes[]`（如 `text/plain`, `image/png`） |
| `0x0202` | `ClipboardData` | 双向 | `origin_device_id`, `mime_type`, `content_sha256`, `text_or_inline_bytes`（≤ 32KB 内联直传，超出转走 `TransferOffer`）, `is_sensitive` (bool, 为 true 时默认不自动同步), `timestamp_ms` |

#### 4. 消息与多媒体文件传输 (`0x03xx`)
| MsgType | 名称 | 方向 | 核心字段 |
| :--- | :--- | :--- | :--- |
| `0x0301` | `ChatMessage` | 双向 | `msg_id`, `text`, `timestamp_ms`, `attachments[]` (`transfer_id`, `mime`, `size`, `thumb_webp`) |
| `0x0302` | `TransferOffer` | 双向 | `transfer_id`, `file_name`, `mime_type`, `total_size`, `file_sha256`, `preferred_transports[]`, `source` (`USER_SHARE` / `CLIPBOARD_IMAGE`) |
| `0x0303` | `TransferAccept` | 双向 | `transfer_id`, `selected_transport` (`LAN_QUIC` / `WIFI_DIRECT` / `BLE`), `resume_offset`, `endpoint_info` |
| `0x0304` | `TransferReject` | 双向 | `transfer_id`, `reason` (`USER_DECLINED` / `DISK_FULL` / `CANCELLED`) |
| `0x0305` | `P2pCredentials` | 双向 | `transfer_id`, `role` (`GO` / `CLIENT`), `ssid`, `passphrase`, `host_ip`, `port`, `one_time_token`, `ttl_sec` |
| `0x0306` | `TransferComplete` | 双向 | `transfer_id`, `verified_sha256`, `ok` (bool) |

---

## 7. 关键异常处理与省电防呆规则

1. **PC 异常崩溃/直接关机防手机干耗电**：
   - `L0` 会话自带租约（如无交互且连续丢失 `LeaseRenew` 超过 90 秒），Android 自动触发 `DRAINING -> HARDWARE_STANDBY`，不依赖 PC 一定发送 `SLEEP` 包。
2. **BLE 与 LAN 切换不丢消息**：
   - 所有控制面消息带单调递增 `req_id`；通道切换期间未收到 ACK 的消息（如通知回复、剪贴板推送）在 5 秒窗口内在新通道重发，接收端按 `(session_id, req_id)` 幂等去重。
3. **Wi-Fi Direct 用完必拆**：
   - 任何一次 Wi-Fi Direct 临时热点都绑定 `transfer_id` 与最大空闲超时（如传输完成 3 秒后或空闲 15 秒自动关闭），避免长时间占用手机 Wi-Fi 导致无法上网。
4. **Windows / Linux / Android 推荐工程结构**：
   - `core/`（Rust）：加密握手（Noise / mTLS）、CBOR 编解码、能力协商、状态机、QUIC 传输（桌面直接引用，Android 通过 UniFFI 编译为 `.so`）。
   - `desktop-win/`（Rust `windows-rs` + 系统托盘 + Windows Toast 原生交互回复）。
   - `desktop-linux/`（Rust `bluer` + `wpa_supplicant` D-Bus + `freedesktop.org Notifications` D-Bus）。
   - `android/`（Kotlin + `CompanionDeviceManager` + `NotificationListenerService` + `WifiP2pManager` + Quick Settings Tile）。
