# Meow

> **零服务器、极低功耗、即开即用**的跨端加密互联工具（Windows + Android，计划扩展 Linux）。

打开电脑端 Meow，低功耗蓝牙芯片自动唤醒附近手机并建立端到端加密直连；离开电脑或暂停连接时，手机自动退回零常驻后台待命。无需云端账号、无需中转服务器，所有通知、消息、剪贴板与文件均在本地直连加密传输。

---

## 核心特性

- **按需后台 & 硬件级低功耗唤醒**
  - 平时手机无需常驻前台服务，仅向蓝牙芯片下发 3 字节紧凑硬件过滤规则（`L1` 待命态）。
  - 打开电脑端 Meow 即广播 17 字节带滚动防追踪标签与本机 IP 的 BLE v2 唤醒包，手机命中后毫秒级建连；暂停连接或关闭电脑端自动退回省电待机，也可一键彻底关闭待机监听（`L2`）。
- **自适应多传输路由（同局域网 / 非同局域网无缝切换）**
  - **同局域网优先**：直接经 LAN TCP 建立低延迟高速加密信道。
  - **跨网段 / 移动数据自动直连**：若手机使用蜂窝数据或处于不同路由器/AP 隔离环境，自动回落至可连接 BLE GATT 加密控制面，并**默认自动拉起 Windows Wi-Fi Direct 临时 WPA2 热点**，经加密 BLE 交换凭证后手机通过 Android `WifiNetworkSpecifier` 自动接入高速直连（不影响手机正常蜂窝上网）。
- **全链路端到端加密（E2EE）**
  - 每次会话采用 **P-256 ECDH + HMAC-SHA256** 双向认证握手，经 **HKDF-SHA256** 派生双向独立会话密钥，所有控制帧与文件分块均采用 **AES-256-GCM**（64-bit 严格递增 Nonce 防重放）加密。
- **实时手机通知同步与桌面原生交互**
  - 支持 **Windows 11 原生交互式 Toast 弹窗**（含通知中心历史、高优先级/紧急场景、一键跳转 Windows 优先通知设置），在桌面直接 **回复（`RemoteInput`）**。
  - 清晰的通知三层语义：**已读**（仅消客户端提醒）、**清理**（同步清除手机通知栏并设为本地已读，同时保留历史记录）、**删除记录**（仅删除本地记录）。
  - 支持**不同步系统通知**（双端同步开关，过滤系统应用与厂商预装官方 App）、**通知 update 自动去重**、以及切回软件/通知页时自动高亮未读并设为已读。
- **现代聊天风格「消息与文件」& 双向剪贴板**
  - Windows 与 Android 双端统一的现代聊天界面：上方消息/文件流内嵌可点击展开的通知概览卡片，底部沉底多行大输入框（支持全窗口拖放文件加密发送，SHA-256 完整性校验）。
  - 剪贴板支持 **关闭 / 按需 / 自动（30 分钟租约）** 三档策略，**Android 与 Windows 双向实时同步开关状态**，自动拦截 Android 13+ 敏感密码剪贴板，Windows 侧提供双向剪贴板历史记录面板。
- **原生轻量体验**
  - Windows 端使用 Rust（`eframe/egui` + WinRT），单文件纯 GUI 可执行程序，无控制台黑框、支持深浅主题、DPI 自动/手动缩放联动窗口大小、单实例锁与系统托盘常驻。
  - Android 端使用 Kotlin + Material Design 3，带状态栏快捷磁贴（Quick Settings Tile）。

---

## 通信架构概览

```mermaid
flowchart LR
    PC["Meow Desktop (Windows / Rust)"]
    Phone["Meow Android (Kotlin / Material 3)"]

    PC -- "1. BLE v2 17B 滚动唤醒广播 (含 IP+Port)" --> Phone
    Phone -- "2a. 同局域网: TCP P-256 ECDH + AES-256-GCM" --> PC
    Phone -. "2b. 跨网段/蜂窝: BLE GATT 加密协商" .-> PC
    PC -. "3. 自动拉起 Wi-Fi Direct 热点 + 加密下发凭证" .-> Phone
    Phone -. "4. WifiNetworkSpecifier 高速加密直连" .-> PC
```

完整协议与状态机设计见 [docs/protocol-and-state-machine.md](docs/protocol-and-state-machine.md)。

---

## 目录结构

```text
Meow/
├── desktop-win/                 # Windows 桌面端 (Rust + egui + WinRT)
│   ├── Cargo.toml
│   └── src/
│       ├── main.rs              # 异步引擎、单实例锁与 --self-test / --test-toast
│       ├── gui.rs               # 深浅主题界面、统一时间线、通知中心、剪贴板历史、DPI 缩放
│       ├── crypto.rs            # P-256 ECDH + HMAC-SHA256 + HKDF + AES-256-GCM
│       ├── protocol.rs          # 17B BLE v2 唤醒包与控制/文件帧协议
│       ├── lan.rs               # 加密 TCP 服务（20s 保活 + 45s 超时 + 加密文件收发）
│       ├── ble.rs               # WinRT BLE GATT Server + 滚动唤醒广播
│       ├── wifi_direct.rs       # WinRT Wi-Fi Direct Autonomous GO 热点管理
│       ├── toast.rs             # Windows 原生交互式 Toast + 开始菜单 AUMID 快捷方式
│       ├── tray.rs              # 系统托盘与 Win32 原生 HWND 窗口唤起
│       ├── capabilities.rs      # 本机 LAN / BLE / Wi-Fi Direct 能力探测
│       └── config.rs            # %APPDATA%\Meow\config.json 持久化
├── android/                     # Android 客户端 (Kotlin, 包名 dev.xxxifan.meow)
│   └── app/src/main/java/dev/xxxifan/meow/
│       ├── MainActivity.kt      # Material 3 三栏 UI、剪贴板开关同步、测试通知入口
│       ├── SyncSessionService.kt# E2EE TCP/BLE/Wi-Fi Direct 路由、心跳与文件收发
│       ├── StandbyManager.kt    # BLE 3B 硬件过滤低功耗待命注册
│       ├── WakeBroadcastReceiver.kt # 息屏硬件唤醒与短时 WakeLock 保护
│       ├── MeowNotificationListenerService.kt # 通知同步、回复、清理、去重与系统过滤
│       ├── WakeCrypto.kt        # 与 Rust 字节兼容的 P-256/HKDF/AES-GCM 与状态管理
│       ├── SyncTileService.kt   # 系统下拉快捷磁贴
│       └── TestNotificationReplyReceiver.kt # 测试通知远程回复验证回执
└── docs/
    └── protocol-and-state-machine.md
```

---

## 快速构建与运行

### 环境要求

- **Windows 端**：Windows 10/11（支持蓝牙 BLE 与 Wi-Fi Direct）、Rust 1.80+（MSVC 工具链）
- **Android 端**：Android 8.0+（API 26+，推荐 Android 12+）、JDK 17、Android SDK 35、Gradle 8.11+

### 1. 构建 Windows 桌面端

```powershell
cd desktop-win
cargo build --release
```

生成产物位于 `desktop-win/target/release/meow-desktop.exe`。

可选命令行自检：

```powershell
# 运行 5 项全链路 E2EE + BLE + Wi-Fi Direct 自动化自测
.\target\release\meow-desktop.exe --self-test

# 测试 Windows 原生 Toast 弹窗与开始菜单 AUMID 注册
.\target\release\meow-desktop.exe --test-toast
```

> **Windows 11「请勿打扰」期间允许弹窗提醒**：
> 在 Meow 桌面端进入 **偏好设置 → 桌面集成与提醒**，点击 **「打开 Windows 优先通知设置（允许勿扰弹窗）」**，在系统中点击 **设置优先通知 → 应用 → 添加应用 → 选择 `Meow`** 即可。

### 2. 构建 Android 客户端

```powershell
cd android
gradle assembleDebug
```

安装到手机（覆盖安装不丢失数据）：

```powershell
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

首次打开 Android 端按顶部引导授予：
1. 蓝牙（附近设备）权限与通知权限；
2. 通知使用权（用于转发通知、桌面回复与同步清理）；
3. 建议在手机系统设置中将 Meow 设为「电池不受限制」，以获得最稳定的息屏自动唤醒体验。

---

## 安全说明

- 所有会话数据（通知、回复、剪贴板、聊天文本、Wi-Fi Direct 凭证、文件分块）均经临时 P-256 ECDH 协商会话密钥并用 AES-256-GCM 加密，具备前向安全性与防重放保护。
- **当前版本提示**：v0.4.0 使用编译期预置共享主密钥（`MASTER_KEY`）完成握手鉴权与滚动唤醒标签派生，适合个人自编译局域网使用；**生产级动态配对（二维码 / 6 位 SPAKE2 配对码 + Windows Credential Manager / Android Keystore 持久化）** 已列入后续版本计划。若自行公网或多人环境部署，请先修改 `desktop-win/src/crypto.rs` 与 `android/.../WakeCrypto.kt` 中的 `MASTER_KEY` 后重新编译双端。

---

## Roadmap

- [ ] 二维码 / 6 位配对码（SPAKE2）动态设备配对与多设备管理
- [ ] Windows 开机自启与安装向导
- [ ] Android `CompanionDeviceManager` 深度集成
- [ ] Linux 桌面端（BlueZ D-Bus + `wpa_supplicant` + `freedesktop.org Notifications`）
- [ ] 图片内联预览与大文件断点续传

---

## License

[MIT](LICENSE) © 2026 xxxifan
