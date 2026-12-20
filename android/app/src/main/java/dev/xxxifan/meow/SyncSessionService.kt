package dev.xxxifan.meow

import android.annotation.SuppressLint
import android.app.ActivityManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.pm.ServiceInfo
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.media.MediaScannerConnection
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiNetworkSpecifier
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.ParcelUuid
import android.os.PowerManager
import android.util.Base64
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import org.json.JSONObject
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.io.FileOutputStream
import java.net.InetSocketAddress
import java.net.Socket
import java.nio.ByteBuffer
import java.security.KeyPair
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

class SyncSessionService : Service() {

    companion object {
        const val ACTION_START_FROM_WAKE = "dev.xxxifan.meow.START_FROM_WAKE_V2"
        const val ACTION_CONNECT_LAN_MANUAL = "dev.xxxifan.meow.CONNECT_LAN_MANUAL_V2"
        const val ACTION_CONNECT_BLE_WFD = "dev.xxxifan.meow.CONNECT_BLE_WFD_V2"
        const val ACTION_ENSURE_FOREGROUND = "dev.xxxifan.meow.ENSURE_FOREGROUND_V2"
        const val ACTION_STOP_TO_STANDBY = "dev.xxxifan.meow.STOP_TO_STANDBY_V2"
        const val ACTION_STOP_TO_DEEP_OFF = "dev.xxxifan.meow.STOP_TO_DEEP_OFF_V2"
        const val ACTION_PUSH_CLIPBOARD = "dev.xxxifan.meow.PUSH_CLIPBOARD_V2"
        const val ACTION_UPDATE_CLIPBOARD_MODE = "dev.xxxifan.meow.UPDATE_CLIPBOARD_MODE_V2"
        const val ACTION_UPDATE_IGNORE_SYSTEM_NOTIFS = "dev.xxxifan.meow.UPDATE_IGNORE_SYS_NOTIFS_V2"
        const val ACTION_SEND_CHAT = "dev.xxxifan.meow.SEND_CHAT_V2"
        const val ACTION_SEND_FILE_URI = "dev.xxxifan.meow.SEND_FILE_URI_V2"

        const val EXTRA_LAN_IP = "lan_ip"
        const val EXTRA_LAN_PORT = "lan_port"
        const val EXTRA_CHAT_TEXT = "chat_text"
        const val EXTRA_FILE_URI = "file_uri"
        const val EXTRA_CLIPBOARD_MODE = "clipboard_mode"
        const val EXTRA_IGNORE_SYSTEM_NOTIFS = "ignore_system_notifications"

        private const val CHANNEL_SESSION = "meow_session"
        private const val CHANNEL_MSG = "meow_msg"
        private const val NOTIF_ID_FOREGROUND = 1001
        private const val BLE_CHUNK_MAX = 180

        @Volatile
        private var activeInstance: SyncSessionService? = null
        @Volatile
        private var wakeLock: android.os.PowerManager.WakeLock? = null

        @Synchronized
        fun acquireShortWakeLock(context: Context, timeoutMs: Long = 15_000L) {
            runCatching {
                if (wakeLock == null) {
                    val pm = context.applicationContext.getSystemService(Context.POWER_SERVICE) as android.os.PowerManager
                    wakeLock = pm.newWakeLock(android.os.PowerManager.PARTIAL_WAKE_LOCK, "Meow:ScreenOffWake")
                    wakeLock?.setReferenceCounted(false)
                }
                wakeLock?.acquire(timeoutMs)
            }
        }

        @Synchronized
        fun releaseShortWakeLock() {
            runCatching {
                if (wakeLock?.isHeld == true) {
                    wakeLock?.release()
                }
            }
        }

        fun sendOutbound(json: JSONObject) {
            activeInstance?.enqueueOutboundControl(json)
        }

        fun isForegroundPromoted(): Boolean = activeInstance?.foregroundPromoted == true
    }

    private data class IncomingFile(
        val fileName: String,
        val expectedSize: Long,
        var received: Long,
        val expectedSha256: String,
        val file: File,
        val out: FileOutputStream
    )

    private data class SarBuffer(
        val total: Int,
        val parts: MutableMap<Int, ByteArray> = HashMap()
    )

    private val ioExecutor = Executors.newCachedThreadPool()
    private val tcpWriteExecutor = Executors.newSingleThreadExecutor()
    private val mainHandler = Handler(Looper.getMainLooper())
    private val tcpConnected = AtomicBoolean(false)
    private val isTearingDown = AtomicBoolean(false)
    private val isServiceAlive = AtomicBoolean(false)
    private val bleOutSeq = AtomicInteger(1)
    private val bleSarRx = ConcurrentHashMap<Int, SarBuffer>()
    private val incomingFiles = ConcurrentHashMap<String, IncomingFile>()

    @Volatile private var tcpSocket: Socket? = null
    @Volatile private var tcpOut: DataOutputStream? = null
    @Volatile private var tcpE2ee: E2eeSession? = null
    @Volatile private var tcpTransportName: String = "LAN"

    @Volatile private var bluetoothGatt: BluetoothGatt? = null
    @Volatile private var charRx: BluetoothGattCharacteristic? = null
    @Volatile private var bleE2ee: E2eeSession? = null
    @Volatile private var pendingBleKeyPair: KeyPair? = null
    @Volatile private var pendingBleNonce: ByteArray? = null
    @Volatile private var activeGattScanCb: ScanCallback? = null
    @Volatile private var pendingGattConnectRunnable: Runnable? = null
    @Volatile private var pendingLanReconnectRunnable: Runnable? = null
    @Volatile private var bleHandshakeTimeoutRunnable: Runnable? = null
    @Volatile private var wifiDirectNetworkCb: ConnectivityManager.NetworkCallback? = null
    @Volatile private var lastSyncedClipSha256: String? = null
    @Volatile private var clipListener: ClipboardManager.OnPrimaryClipChangedListener? = null
    private var clipLeaseExpireRunnable: Runnable? = null
    private var heartbeatRunnable: Runnable? = null
    private var lastRenderedNotifState: String? = null
    @Volatile private var foregroundPromoted = false

    private val stateSyncListener: () -> Unit = {
        mainHandler.post {
            syncNotificationAndTile()
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        PocState.initLogging(applicationContext)
        // 无界面冷启动（如磁贴或 BLE 唤醒）时同样加载用户持久化偏好
        val prefs = getSharedPreferences("meow_prefs", Context.MODE_PRIVATE)
        PocState.ignoreSystemNotifications = prefs.getBoolean("ignore_sys_notifs", false)
        isServiceAlive.set(true)
        activeInstance = this
        ensureChannels()
        PocState.addListener(stateSyncListener)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == null) {
            if (!PocState.lifecycleState.startsWith("ACTIVE") &&
                PocState.lifecycleState != "WAKING" &&
                PocState.lifecycleState != "RECONNECTING"
            ) {
                cancelSessionNotification()
                stopSelf()
            }
            return START_NOT_STICKY
        }
        when (intent.action) {
            ACTION_STOP_TO_STANDBY -> {
                teardownToState("HARDWARE_STANDBY", "android_manual_sleep")
                return START_NOT_STICKY
            }
            ACTION_STOP_TO_DEEP_OFF -> {
                teardownToState("DEEP_OFF", "android_manual_stop")
                return START_NOT_STICKY
            }
            ACTION_PUSH_CLIPBOARD -> {
                pushCurrentClipboard()
                return START_NOT_STICKY
            }
            ACTION_UPDATE_CLIPBOARD_MODE -> {
                val mode = intent.getStringExtra(EXTRA_CLIPBOARD_MODE) ?: "ON_DEMAND"
                val leaseSec = if (mode == "AUTO_SESSION") 1800 else 0
                PocState.clipboardMode = mode
                updateAutoClipboardListener(mode == "AUTO_SESSION", leaseSec)
                PocState.notifyUi()
                // 同步回 Windows 端
                enqueueOutboundControl(JSONObject().apply {
                    put("type", "FeatureConfigUpdate")
                    put("features", JSONObject().apply {
                        put("notifications_mode", PocState.notificationsMode)
                        put("clipboard_mode", mode)
                        put("clipboard_lease_sec", leaseSec)
                        put("ignore_system_notifications", PocState.ignoreSystemNotifications)
                    })
                })
                PocState.log("[剪贴板] 本机切换策略 -> $mode，已同步回电脑端")
                return START_NOT_STICKY
            }
            ACTION_UPDATE_IGNORE_SYSTEM_NOTIFS -> {
                val ignoreSys = intent.getBooleanExtra(EXTRA_IGNORE_SYSTEM_NOTIFS, false)
                PocState.ignoreSystemNotifications = ignoreSys
                PocState.notifyUi()
                val leaseSec = if (PocState.clipboardMode == "AUTO_SESSION") 1800 else 0
                enqueueOutboundControl(JSONObject().apply {
                    put("type", "FeatureConfigUpdate")
                    put("features", JSONObject().apply {
                        put("notifications_mode", PocState.notificationsMode)
                        put("clipboard_mode", PocState.clipboardMode)
                        put("clipboard_lease_sec", leaseSec)
                        put("ignore_system_notifications", ignoreSys)
                    })
                })
                PocState.log("[通知] 本机切换不同步系统通知=$ignoreSys，已同步回电脑端")
                return START_NOT_STICKY
            }
            ACTION_SEND_CHAT -> {
                val txt = intent.getStringExtra(EXTRA_CHAT_TEXT)
                if (!txt.isNullOrBlank()) {
                    PocState.addChat(true, "本机", txt)
                    enqueueOutboundControl(JSONObject().apply {
                        put("type", "ChatMessage")
                        put("sender", "${Build.MANUFACTURER} ${Build.MODEL}")
                        put("text", txt)
                    })
                }
                return START_NOT_STICKY
            }
            ACTION_SEND_FILE_URI -> {
                val uriStr = intent.getStringExtra(EXTRA_FILE_URI)
                if (!uriStr.isNullOrBlank()) {
                    sendFileFromUri(android.net.Uri.parse(uriStr))
                }
                return START_NOT_STICKY
            }
            ACTION_ENSURE_FOREGROUND -> {
                val state = PocState.lifecycleState
                val isActiveOrBusy = state.startsWith("ACTIVE") ||
                    state == "WAKING" ||
                    state == "RECONNECTING"
                if (isActiveOrBusy && !foregroundPromoted && !isTearingDown.get()) {
                    val pair = computeNotificationTitleAndText()
                    if (pair != null) {
                        safeStartForeground(pair.first, pair.second)
                        if (foregroundPromoted) {
                            PocState.log("[系统] 回到前台后已补升为正式前台服务 (FGS)")
                        }
                    }
                    SyncTileService.requestTileUpdate(applicationContext)
                }
                return START_NOT_STICKY
            }
            ACTION_CONNECT_LAN_MANUAL -> {
                isTearingDown.set(false)
                cancelPendingTimers()
                stopActiveGattScan()
                logBackgroundRestrictionIfNeeded("LAN")
                PocState.updateState("WAKING", "NONE", false)
                safeStartForeground("Meow · 正在连接", "正在建立端到端加密局域网直连...")
                val ip = intent.getStringExtra(EXTRA_LAN_IP)?.trim().orEmpty()
                val port = intent.getIntExtra(EXTRA_LAN_PORT, WakeCrypto.DEFAULT_LAN_PORT)
                if (ip.isEmpty()) {
                    discoverConnectableGattAndHandshake(autoRequestWifiDirect = true)
                } else {
                    connectEncryptedTcp(ip, port, "LAN", null, fallbackToBleOnFail = true)
                }
                return START_NOT_STICKY
            }
            ACTION_CONNECT_BLE_WFD -> {
                isTearingDown.set(false)
                cancelPendingTimers()
                logBackgroundRestrictionIfNeeded("BLE")
                PocState.updateState("WAKING", "NONE", false)
                safeStartForeground("Meow · 正在连接", "正在通过低功耗蓝牙寻找电脑...")
                discoverConnectableGattAndHandshake(autoRequestWifiDirect = true)
                return START_NOT_STICKY
            }
            ACTION_START_FROM_WAKE -> {
                isTearingDown.set(false)
                cancelPendingTimers()
                stopActiveGattScan()
                logBackgroundRestrictionIfNeeded("Wake")
                PocState.updateState("WAKING", "NONE", false)
                safeStartForeground("Meow · 正在连接", "蓝牙硬件唤醒成功，正在建立加密连接...")
                val lanIp = intent.getStringExtra(EXTRA_LAN_IP)
                val lanPort = intent.getIntExtra(EXTRA_LAN_PORT, WakeCrypto.DEFAULT_LAN_PORT)
                if (!lanIp.isNullOrBlank()) {
                    // 优先 1.5s 尝试同局域网直连；若手机处于移动数据/不同网关，自动回落 BLE 并默认拉起 Wi-Fi Direct！
                    connectEncryptedTcp(lanIp, lanPort, "LAN", null, fallbackToBleOnFail = true)
                } else {
                    discoverConnectableGattAndHandshake(autoRequestWifiDirect = true)
                }
                return START_NOT_STICKY
            }
        }
        return START_NOT_STICKY
    }

    private fun ensureChannels() {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL_SESSION, "Meow 加密会话", NotificationManager.IMPORTANCE_LOW)
        )
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL_MSG, "来自 PC 的加密消息", NotificationManager.IMPORTANCE_DEFAULT)
        )
    }

    private fun buildOpenAppPendingIntent(): PendingIntent {
        val openIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or
                Intent.FLAG_ACTIVITY_SINGLE_TOP or
                Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val piFlags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        return PendingIntent.getActivity(this, 1001, openIntent, piFlags)
    }

    private fun isBackgroundRestricted(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) return false
        val am = getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager ?: return false
        return am.isBackgroundRestricted
    }

    private fun isIgnoringBatteryOptimizations(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M) return true
        val pm = getSystemService(Context.POWER_SERVICE) as? PowerManager ?: return true
        return pm.isIgnoringBatteryOptimizations(packageName)
    }

    private fun logBackgroundRestrictionIfNeeded(tag: String) {
        when {
            isBackgroundRestricted() -> PocState.log(
                "[$tag] 警告：系统已将 Meow 设为「后台受限」(RUN_ANY_IN_BACKGROUND=ignore)，返回桌面数秒后可能被冻结断连，请在应用电池设置中改为「不受限制」"
            )
            !isIgnoringBatteryOptimizations() -> PocState.log(
                "[$tag] 提示：Meow 尚未加入电池优化白名单，息屏或长时间后台连接可能受系统省电策略影响"
            )
        }
    }

    private fun buildSessionNotification(title: String, text: String, ongoing: Boolean = true): Notification {
        return NotificationCompat.Builder(this, CHANNEL_SESSION)
            .setSmallIcon(R.drawable.ic_stat_meow)
            .setContentTitle(title)
            .setContentText(text)
            .setContentIntent(buildOpenAppPendingIntent())
            .setOngoing(ongoing)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .build()
    }

    private fun computeNotificationTitleAndText(): Pair<String, String>? {
        val peer = PocState.peerDeviceName ?: "电脑"
        val ep = PocState.lastLanEndpoint?.substringBefore(":")
        return when (PocState.lifecycleState) {
            "ACTIVE_LAN" -> {
                val suffix = if (!ep.isNullOrBlank()) " ($ep)" else ""
                "Meow · 已连接（局域网）" to "已与 $peer 建立端到端加密连接$suffix"
            }
            "ACTIVE_WIFI_DIRECT" ->
                "Meow · 已连接（无线直连）" to "已与 $peer 建立 Wi-Fi Direct 加密连接"
            "ACTIVE_BLE" ->
                "Meow · 已连接（低功耗蓝牙）" to "已与 $peer 建立蓝牙加密控制通道"
            "WAKING" ->
                "Meow · 正在连接" to "正在寻找并建立端到端加密连接..."
            "RECONNECTING" ->
                "Meow · 连接已断开" to "连接已中断，正在尝试重新连接..."
            else -> null
        }
    }

    private fun cancelSessionNotification() {
        lastRenderedNotifState = null
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.cancel(NOTIF_ID_FOREGROUND)
    }

    private fun syncNotificationAndTile() {
        SyncTileService.requestTileUpdate(applicationContext)
        if (!isServiceAlive.get() || isTearingDown.get()) {
            cancelSessionNotification()
            return
        }
        val pair = computeNotificationTitleAndText()
        if (pair == null) {
            cancelSessionNotification()
            return
        }
        val (renderTitle, renderText, ongoing) = if (foregroundPromoted) {
            Triple(pair.first, pair.second, true)
        } else {
            Triple(
                "Meow · 后台保活受限",
                "前台服务未获系统放行，点此打开 Meow 恢复保护（切回桌面可能断开）",
                false
            )
        }
        val stateKey = "${PocState.lifecycleState}|$renderTitle|$renderText|fgs=$foregroundPromoted"
        if (stateKey == lastRenderedNotifState) return
        lastRenderedNotifState = stateKey
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.notify(NOTIF_ID_FOREGROUND, buildSessionNotification(renderTitle, renderText, ongoing))
    }

    private fun safeStartForeground(title: String, text: String) {
        if (!isServiceAlive.get() || isTearingDown.get()) return
        val notif = buildSessionNotification(title, text, ongoing = true)
        try {
            val fgsType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
            } else {
                0
            }
            ServiceCompat.startForeground(this, NOTIF_ID_FOREGROUND, notif, fgsType)
            foregroundPromoted = true
            lastRenderedNotifState = "${PocState.lifecycleState}|$title|$text|fgs=true"
        } catch (e: Exception) {
            foregroundPromoted = false
            lastRenderedNotifState = null
            cancelSessionNotification()
            PocState.log("[系统] 后台提升前台通知受限(${e.javaClass.simpleName})，无法挂起前台保活通知，继续以 WakeLock 保活建连")
        }
    }

    private fun updateForegroundText(text: String) {
        if (!isServiceAlive.get() || isTearingDown.get()) {
            cancelSessionNotification()
            return
        }
        if (!foregroundPromoted) {
            syncNotificationAndTile()
            return
        }
        val pair = computeNotificationTitleAndText() ?: run {
            cancelSessionNotification()
            return
        }
        val stateKey = "${PocState.lifecycleState}|${pair.first}|$text|fgs=true"
        lastRenderedNotifState = stateKey
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.notify(NOTIF_ID_FOREGROUND, buildSessionNotification(pair.first, text, ongoing = true))
    }

    // ==================== 1. 加密 TCP 通道（LAN & Wi-Fi Direct 共用） ====================

    private fun connectEncryptedTcp(
        hostIp: String,
        port: Int,
        transportLabel: String,
        boundNetwork: Network?,
        fallbackToBleOnFail: Boolean,
        reconnectAttempt: Int = 0,
        requestWfdOnFail: Boolean = false
    ) {
        ioExecutor.execute {
            var everEstablished = false
            try {
                PocState.log("[$transportLabel] 尝试建立 E2EE 直连 -> $hostIp:$port ...")
                val sock = boundNetwork?.socketFactory?.createSocket() ?: Socket()
                sock.keepAlive = true
                sock.tcpNoDelay = true
                sock.connect(InetSocketAddress(hostIp, port), 1500)
                sock.soTimeout = 0

                val input = DataInputStream(sock.getInputStream())
                val output = DataOutputStream(sock.getOutputStream())

                // P-256 ECDH + HMAC-SHA256 双向认证握手
                val (kp, pubUncompressed) = WakeCrypto.generateEphemeralP256()
                val nonce = WakeCrypto.randomBytes32()
                val macHex = WakeCrypto.computeHandshakeMac("CLIENT", pubUncompressed, nonce)

                val init = JSONObject().apply {
                    put("stage", "ClientInit")
                    put("device_name", "${Build.MANUFACTURER} ${Build.MODEL}")
                    put("os_type", "Android ${Build.VERSION.RELEASE}")
                    put("capabilities", 0x3F)
                    put("transport", transportLabel)
                    put("pub_key_b64", Base64.encodeToString(pubUncompressed, Base64.NO_WRAP))
                    put("nonce_b64", Base64.encodeToString(nonce, Base64.NO_WRAP))
                    put("mac_hex", macHex)
                    put("wake_tag", WakeCrypto.currentRollingTagHex())
                }
                writeTcpFrame(output, WakeCrypto.FRAME_HANDSHAKE, 0L, init.toString().toByteArray(Charsets.UTF_8))

                val (fkind, _, respPayload) = readTcpFrame(input)
                if (fkind != WakeCrypto.FRAME_HANDSHAKE) {
                    throw IllegalStateException("期望握手回复帧，实际=$fkind")
                }
                val ack = JSONObject(String(respPayload, Charsets.UTF_8))
                if (ack.optString("stage") != "ServerAccept") {
                    throw IllegalStateException("握手被拒: $ack")
                }
                val sPub = Base64.decode(ack.getString("pub_key_b64"), Base64.DEFAULT)
                val sNonce = Base64.decode(ack.getString("nonce_b64"), Base64.DEFAULT)
                val expectedSMac = WakeCrypto.computeHandshakeMac("SERVER", sPub, sNonce)
                if (!expectedSMac.equals(ack.getString("mac_hex"), ignoreCase = true)) {
                    throw SecurityException("服务端 HMAC 认证校验失败，疑似中间人攻击！")
                }

                val session = WakeCrypto.deriveClientSession(kp, nonce, sPub, sNonce)
                PocState.peerDeviceName = ack.optString("device_name", "Windows PC")
                applyFeatureConfig(ack.optJSONObject("features"))

                // 切换活跃高速加密连接
                runCatching { tcpSocket?.close() }
                tcpSocket = sock
                tcpOut = output
                tcpE2ee = session
                tcpTransportName = transportLabel
                tcpConnected.set(true)
                everEstablished = true
                PocState.lastLanEndpoint = "$hostIp:$port"
                if (transportLabel == "LAN") {
                    runCatching {
                        getSharedPreferences("meow_prefs", Context.MODE_PRIVATE)
                            .edit()
                            .putString("pc_ip", hostIp)
                            .apply()
                    }
                }

                val activeState = if (transportLabel == "WIFI_DIRECT") "ACTIVE_WIFI_DIRECT" else "ACTIVE_LAN"
                PocState.updateState(activeState, transportLabel, true)
                updateForegroundText("🔒 $transportLabel 端到端加密已连接 ($hostIp)")
                PocState.log("[$transportLabel] 🔒 P-256 ECDH + AES-256-GCM 双向加密建立成功！")

                // 高速加密通道（LAN / Wi-Fi Direct）已就绪：立即停止在途 BLE 扫描并关闭冗余 GATT，杜绝竞态覆盖状态且更省电
                cancelPendingTimers()
                closeBleGattOnly()

                // 35 秒读超时：PC 每 20 秒主动下发加密 Ping，超过 35 秒无任何帧即判定假死，迅速刷新状态并重连/退潮
                sock.soTimeout = 35_000
                // 握手完成，释放息屏唤醒时的短时 CPU WakeLock 以省电
                releaseShortWakeLock()

                startTcpHeartbeat()
                if (PocState.notificationsMode != "OFF") {
                    MeowNotificationListenerService.requestBind(this)
                    mainHandler.postDelayed({
                        if (tcpConnected.get() &&
                            PocState.notificationsMode != "OFF" &&
                            !MeowNotificationListenerService.isBound()
                        ) {
                            PocState.log("[通知] 检测到通知监听尚未就绪，自动重试绑定...")
                            MeowNotificationListenerService.requestBind(this)
                        }
                    }, 1500)
                }

                // 加密读循环
                while (tcpConnected.get()) {
                    val (kind, seq, ct) = readTcpFrame(input)
                    val pt = session.decrypt(seq, ct)
                    if (kind == WakeCrypto.FRAME_ENC_CONTROL) {
                        handleInboundControl(transportLabel, String(pt, Charsets.UTF_8))
                    } else if (kind == WakeCrypto.FRAME_ENC_FILE_CHUNK) {
                        handleInboundFileChunk(pt)
                    }
                }
            } catch (e: Exception) {
                if (isTearingDown.get()) {
                    PocState.log("[$transportLabel] 主动退潮关闭连接，跳过重连")
                    return@execute
                }
                PocState.log("[$transportLabel] 连接中断/未连通 (${e.javaClass.simpleName}: ${e.message})")
                val stillRunning = PocState.lifecycleState != "HARDWARE_STANDBY" &&
                    PocState.lifecycleState != "DEEP_OFF"
                if (stillRunning) {
                    // 息屏断连时短暂持有 10s CPU 锁，确保重连失败能 100% 走完退潮并重新注册 L1 硬件唤醒，不半路睡死
                    acquireShortWakeLock(this, 10_000L)
                    if (everEstablished && transportLabel == "LAN" && reconnectAttempt < 1) {
                        // 断开瞬间立刻退出“已连接”显示，切换为重连态，杜绝假在线！
                        PocState.updateState("RECONNECTING", "NONE", false)
                        updateForegroundText("连接已断开，正在尝试重连...")
                        PocState.log("[LAN] 已建立连接意外断开，1秒后优先尝试原局域网重连...")
                        pendingLanReconnectRunnable?.let { mainHandler.removeCallbacks(it) }
                        val retryTask = Runnable {
                            pendingLanReconnectRunnable = null
                            if (!isTearingDown.get() &&
                                PocState.lifecycleState != "HARDWARE_STANDBY" &&
                                PocState.lifecycleState != "DEEP_OFF" &&
                                !tcpConnected.get()
                            ) {
                                connectEncryptedTcp(hostIp, port, "LAN", null, fallbackToBleOnFail, reconnectAttempt + 1)
                            }
                        }
                        pendingLanReconnectRunnable = retryTask
                        mainHandler.postDelayed(retryTask, 1000)
                    } else if (fallbackToBleOnFail) {
                        PocState.updateState("RECONNECTING", "NONE", false)
                        updateForegroundText("正在通过低功耗蓝牙寻找电脑...")
                        PocState.log("[路由] 非同一局域网/网关不可达 -> 切换可连接 BLE 并默认启用 Wi-Fi Direct！")
                        discoverConnectableGattAndHandshake(autoRequestWifiDirect = true)
                    } else if (requestWfdOnFail && bleE2ee != null) {
                        PocState.updateState("ACTIVE_BLE", "BLE", true)
                        updateForegroundText("同局域网不可达，正在请求 Wi-Fi Direct...")
                        PocState.log("[Wi-Fi Direct] 局域网直连不可达 -> 自动向 PC 请求临时 Wi-Fi Direct 热点凭证...")
                        enqueueOutboundControl(JSONObject().apply {
                            put("type", "RequestWifiDirect")
                            put("reason", "not_same_lan_or_cellular")
                        })
                    } else if (bleE2ee != null) {
                        PocState.updateState("ACTIVE_BLE", "BLE", true)
                        updateForegroundText("已切回低功耗蓝牙加密连接")
                    } else {
                        teardownToState("HARDWARE_STANDBY", "tcp_closed_no_fallback")
                    }
                }
            } finally {
                if (tcpTransportName == transportLabel) {
                    stopTcpHeartbeat()
                    tcpConnected.set(false)
                    runCatching { tcpSocket?.close() }
                    tcpSocket = null
                    tcpOut = null
                    tcpE2ee = null
                    if (!isTearingDown.get() &&
                        (PocState.lifecycleState == "ACTIVE_LAN" || PocState.lifecycleState == "ACTIVE_WIFI_DIRECT")
                    ) {
                        if (bleE2ee != null) {
                            PocState.updateState("ACTIVE_BLE", "BLE", true)
                        } else {
                            PocState.updateState("RECONNECTING", "NONE", false)
                        }
                    }
                }
            }
        }
    }

    private fun startTcpHeartbeat() {
        stopTcpHeartbeat()
        val r = object : Runnable {
            override fun run() {
                if (tcpConnected.get()) {
                    enqueueOutboundControl(JSONObject().apply {
                        put("type", "Ping")
                        put("ts_ms", System.currentTimeMillis())
                    })
                    mainHandler.postDelayed(this, 25_000L)
                }
            }
        }
        heartbeatRunnable = r
        mainHandler.postDelayed(r, 25_000L)
    }

    private fun stopTcpHeartbeat() {
        heartbeatRunnable?.let { mainHandler.removeCallbacks(it) }
        heartbeatRunnable = null
    }

    private fun writeTcpFrame(out: DataOutputStream, kind: Byte, seq: Long, payload: ByteArray) {
        synchronized(out) {
            out.writeInt(9 + payload.size)
            out.writeByte(kind.toInt())
            out.writeLong(seq)
            out.write(payload)
            out.flush()
        }
    }

    private fun readTcpFrame(inp: DataInputStream): Triple<Byte, Long, ByteArray> {
        val totalLen = inp.readInt()
        require(totalLen in 9..(16 * 1024 * 1024)) { "非法帧长度: $totalLen" }
        val kind = inp.readByte()
        val seq = inp.readLong()
        val payload = ByteArray(totalLen - 9)
        inp.readFully(payload)
        return Triple(kind, seq, payload)
    }

    // ==================== 2. 可连接 BLE GATT 扫描 + E2EE 握手（彻底修复 WinRT 不可连地址问题） ====================

    @SuppressLint("MissingPermission")
    private fun discoverConnectableGattAndHandshake(autoRequestWifiDirect: Boolean) {
        val btMgr = getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager
        val scanner = btMgr?.adapter?.bluetoothLeScanner
        if (scanner == null) {
            PocState.log("[BLE] 蓝牙不可用，退回 L1")
            teardownToState("HARDWARE_STANDBY", "ble_unavailable")
            return
        }

        stopActiveGattScan()
        PocState.log("[BLE] 正在扫描 PC 可连接 GATT Service (${WakeCrypto.SERVICE_UUID})...")

        val filter = ScanFilter.Builder()
            .setServiceUuid(ParcelUuid(WakeCrypto.SERVICE_UUID))
            .build()
        val settings = ScanSettings.Builder()
            .setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY)
            .build()

        val found = AtomicBoolean(false)
        val cb = object : ScanCallback() {
            override fun onScanResult(callbackType: Int, result: ScanResult) {
                if (found.compareAndSet(false, true)) {
                    stopActiveGattScan()
                    val addr = result.device.address
                    PocState.lastPeerAddress = addr
                    PocState.log("[BLE] 发现可连接 PC GATT ($addr)，200ms 后发起连接...")
                    // Android 蓝牙栈在 stopScan 后需短暂冷却再 connectGatt，显著规避 status=133
                    pendingGattConnectRunnable?.let { mainHandler.removeCallbacks(it) }
                    val r = Runnable {
                        pendingGattConnectRunnable = null
                        if (tcpConnected.get() ||
                            PocState.lifecycleState == "HARDWARE_STANDBY" ||
                            PocState.lifecycleState == "DEEP_OFF"
                        ) {
                            PocState.log("[BLE] 高速通道已就绪或已退回待机，跳过冗余 GATT 连接")
                            return@Runnable
                        }
                        connectBleGatt(result.device, autoRequestWifiDirect, retryCount = 0)
                    }
                    pendingGattConnectRunnable = r
                    mainHandler.postDelayed(r, 200)
                }
            }
        }
        activeGattScanCb = cb
        scanner.startScan(listOf(filter), settings, cb)

        // 4 秒未扫描到 PC 可连接 GATT 即干净退回省电待命
        mainHandler.postDelayed({
            if (!found.get() && !tcpConnected.get() && bluetoothGatt == null) {
                stopActiveGattScan()
                PocState.log("[BLE] 扫描 PC GATT 超时，退回 L1 待命")
                teardownToState("HARDWARE_STANDBY", "gatt_scan_timeout")
            }
        }, 4000)
    }

    @SuppressLint("MissingPermission")
    private fun stopActiveGattScan() {
        val cb = activeGattScanCb ?: return
        activeGattScanCb = null
        val btMgr = getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager
        runCatching { btMgr?.adapter?.bluetoothLeScanner?.stopScan(cb) }
    }

    private fun cancelPendingTimers() {
        pendingGattConnectRunnable?.let { mainHandler.removeCallbacks(it) }
        pendingGattConnectRunnable = null
        pendingLanReconnectRunnable?.let { mainHandler.removeCallbacks(it) }
        pendingLanReconnectRunnable = null
        bleHandshakeTimeoutRunnable?.let { mainHandler.removeCallbacks(it) }
        bleHandshakeTimeoutRunnable = null
    }

    @SuppressLint("MissingPermission")
    private fun closeBleGattOnly() {
        pendingGattConnectRunnable?.let { mainHandler.removeCallbacks(it) }
        pendingGattConnectRunnable = null
        bleHandshakeTimeoutRunnable?.let { mainHandler.removeCallbacks(it) }
        bleHandshakeTimeoutRunnable = null
        stopActiveGattScan()
        val gatt = bluetoothGatt
        bluetoothGatt = null
        charRx = null
        bleE2ee = null
        pendingBleKeyPair = null
        pendingBleNonce = null
        bleSarRx.clear()
        if (gatt != null) {
            runCatching {
                gatt.disconnect()
                gatt.close()
            }
        }
    }

    @SuppressLint("MissingPermission")
    private fun connectBleGatt(device: BluetoothDevice, autoRequestWifiDirect: Boolean, retryCount: Int = 0) {
        bluetoothGatt?.close()
        bleE2ee = null
        bleSarRx.clear()

        // BLE 连接 + 握手 6 秒硬超时：防止 PC 退出或丢包导致手机永久卡在“正在重连...”
        bleHandshakeTimeoutRunnable?.let { mainHandler.removeCallbacks(it) }
        val timeoutTask = Runnable {
            bleHandshakeTimeoutRunnable = null
            if (!isTearingDown.get() && !tcpConnected.get() && bleE2ee == null) {
                PocState.log("[BLE] GATT 连接/握手超时 (6s)，清理并退回 L1 省电待命")
                teardownToState("HARDWARE_STANDBY", "ble_handshake_timeout")
            }
        }
        bleHandshakeTimeoutRunnable = timeoutTask
        mainHandler.postDelayed(timeoutTask, 6000L)

        bluetoothGatt = device.connectGatt(
            this,
            false,
            object : BluetoothGattCallback() {
                override fun onConnectionStateChange(gatt: BluetoothGatt, status: Int, newState: Int) {
                    if (newState == BluetoothProfile.STATE_CONNECTED) {
                        PocState.log("[BLE] GATT 已连接，协商 MTU=512...")
                        gatt.requestMtu(512)
                    } else if (newState == BluetoothProfile.STATE_DISCONNECTED) {
                        PocState.log("[BLE] GATT 已断开 (status=$status, retry=$retryCount)")
                        val shouldRetry = (status == 133 || status == 257) && retryCount < 2 &&
                            !tcpConnected.get() &&
                            PocState.lifecycleState != "HARDWARE_STANDBY" &&
                            PocState.lifecycleState != "DEEP_OFF"
                        if (shouldRetry) {
                            runCatching { gatt.close() }
                            PocState.log("[BLE] 遇到 Android 经典 status=$status，500ms 后自动第 ${retryCount + 1} 次重连...")
                            mainHandler.postDelayed({
                                connectBleGatt(device, autoRequestWifiDirect, retryCount + 1)
                            }, 500)
                        } else if (!tcpConnected.get() &&
                            PocState.lifecycleState != "HARDWARE_STANDBY" &&
                            PocState.lifecycleState != "DEEP_OFF"
                        ) {
                            teardownToState("HARDWARE_STANDBY", "ble_disconnected_$status")
                        }
                    }
                }

                override fun onMtuChanged(gatt: BluetoothGatt, mtu: Int, status: Int) {
                    PocState.log("[BLE] MTU=$mtu，发现服务...")
                    gatt.discoverServices()
                }

                override fun onServicesDiscovered(gatt: BluetoothGatt, status: Int) {
                    if (status != BluetoothGatt.GATT_SUCCESS) return
                    val svc = gatt.getService(WakeCrypto.SERVICE_UUID) ?: return
                    val tx = svc.getCharacteristic(WakeCrypto.CHAR_TX_UUID)
                    charRx = svc.getCharacteristic(WakeCrypto.CHAR_RX_UUID)
                    if (tx != null) {
                        gatt.setCharacteristicNotification(tx, true)
                        val cccd = tx.getDescriptor(WakeCrypto.CCCD_UUID)
                        if (cccd != null) {
                            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                                gatt.writeDescriptor(cccd, BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE)
                            } else {
                                @Suppress("DEPRECATION")
                                cccd.value = BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
                                @Suppress("DEPRECATION")
                                gatt.writeDescriptor(cccd)
                            }
                        }
                        mainHandler.postDelayed({
                            startBleE2eeHandshake(autoRequestWifiDirect)
                        }, 300)
                    }
                }

                @Deprecated("Deprecated in API 33")
                override fun onCharacteristicChanged(
                    gatt: BluetoothGatt,
                    characteristic: BluetoothGattCharacteristic
                ) {
                    @Suppress("DEPRECATION")
                    val bytes = characteristic.value ?: return
                    onBleFragmentReceived(bytes, autoRequestWifiDirect)
                }

                override fun onCharacteristicChanged(
                    gatt: BluetoothGatt,
                    characteristic: BluetoothGattCharacteristic,
                    value: ByteArray
                ) {
                    onBleFragmentReceived(value, autoRequestWifiDirect)
                }
            },
            BluetoothDevice.TRANSPORT_LE
        )
    }

    private fun startBleE2eeHandshake(autoRequestWifiDirect: Boolean) {
        val (kp, pubUncompressed) = WakeCrypto.generateEphemeralP256()
        val nonce = WakeCrypto.randomBytes32()
        pendingBleKeyPair = kp
        pendingBleNonce = nonce
        val macHex = WakeCrypto.computeHandshakeMac("CLIENT", pubUncompressed, nonce)

        val init = JSONObject().apply {
            put("stage", "ClientInit")
            put("device_name", "${Build.MANUFACTURER} ${Build.MODEL}")
            put("os_type", "Android ${Build.VERSION.RELEASE}")
            put("capabilities", 0x3F)
            put("transport", "BLE")
            put("pub_key_b64", Base64.encodeToString(pubUncompressed, Base64.NO_WRAP))
            put("nonce_b64", Base64.encodeToString(nonce, Base64.NO_WRAP))
            put("mac_hex", macHex)
            put("wake_tag", WakeCrypto.currentRollingTagHex())
        }
        val payload = init.toString().toByteArray(Charsets.UTF_8)
        val frame = ByteBuffer.allocate(9 + payload.size)
            .put(WakeCrypto.FRAME_HANDSHAKE)
            .putLong(0L)
            .put(payload)
            .array()

        PocState.log("[BLE] 发送 P-256 ECDH 加密握手 (autoWiFiDirect=$autoRequestWifiDirect)...")
        sendBleChunked(frame)
    }

    private fun onBleFragmentReceived(raw: ByteArray, autoRequestWifiDirect: Boolean) {
        if (raw.size < 4) return
        val msgSeq = raw[0].toInt() and 0xFF
        val idx = raw[1].toInt() and 0xFF
        val total = raw[2].toInt() and 0xFF
        val data = raw.copyOfRange(3, raw.size)
        if (total <= 0 || idx >= total) return

        val buf = bleSarRx.computeIfAbsent(msgSeq) { SarBuffer(total) }
        buf.parts[idx] = data
        if (buf.parts.size < buf.total) return
        bleSarRx.remove(msgSeq)

        val totalBytes = (0 until buf.total).sumOf { buf.parts[it]?.size ?: 0 }
        val full = ByteArray(totalBytes)
        var pos = 0
        for (i in 0 until buf.total) {
            val part = buf.parts[i] ?: continue
            System.arraycopy(part, 0, full, pos, part.size)
            pos += part.size
        }
        if (full.size < 9) return

        val kind = full[0]
        val seq = ByteBuffer.wrap(full, 1, 8).long
        val payload = full.copyOfRange(9, full.size)

        if (kind == WakeCrypto.FRAME_HANDSHAKE) {
            runCatching {
                val ack = JSONObject(String(payload, Charsets.UTF_8))
                val sPub = Base64.decode(ack.getString("pub_key_b64"), Base64.DEFAULT)
                val sNonce = Base64.decode(ack.getString("nonce_b64"), Base64.DEFAULT)
                val expectedSMac = WakeCrypto.computeHandshakeMac("SERVER", sPub, sNonce)
                if (!expectedSMac.equals(ack.getString("mac_hex"), ignoreCase = true)) {
                    throw SecurityException("BLE 服务端 HMAC 校验失败")
                }
                val kp = pendingBleKeyPair ?: return
                val cNonce = pendingBleNonce ?: return
                if (tcpConnected.get()) {
                    PocState.log("[BLE] 检测到高速链路 ($tcpTransportName) 已连通，忽略晚到的 BLE 状态并释放 BLE")
                    closeBleGattOnly()
                    return
                }
                bleHandshakeTimeoutRunnable?.let { mainHandler.removeCallbacks(it) }
                bleHandshakeTimeoutRunnable = null
                bleE2ee = WakeCrypto.deriveClientSession(kp, cNonce, sPub, sNonce)
                PocState.peerDeviceName = ack.optString("device_name", PocState.peerDeviceName ?: "Windows PC")
                applyFeatureConfig(ack.optJSONObject("features"))
                PocState.updateState("ACTIVE_BLE", "BLE", true)
                updateForegroundText("🔒 BLE 加密控制面已连接")
                PocState.log("[BLE] 🔒 BLE P-256 + AES-256-GCM 握手成功！")

                if (PocState.notificationsMode != "OFF") {
                    MeowNotificationListenerService.requestBind(this)
                }

                // 若服务端在 BLE 握手回执中给出了 LAN IP，优先 1.5s 尝试同局域网直连，避免同局域网下无谓拉起 Wi-Fi Direct
                val serverLanIp = ack.optString("lan_ip", "").takeIf { it.isNotBlank() && it != "null" }
                val serverLanPort = ack.optInt("lan_port", WakeCrypto.DEFAULT_LAN_PORT)
                if (!tcpConnected.get() && !serverLanIp.isNullOrBlank()) {
                    PocState.log("[路由] 从 BLE 握手获取 PC 局域网地址 $serverLanIp:$serverLanPort，优先尝试同局域网直连...")
                    connectEncryptedTcp(
                        serverLanIp,
                        serverLanPort,
                        "LAN",
                        null,
                        fallbackToBleOnFail = false,
                        requestWfdOnFail = autoRequestWifiDirect
                    )
                } else if (autoRequestWifiDirect && !tcpConnected.get()) {
                    PocState.log("[Wi-Fi Direct] 默认自动向 PC 请求临时 Wi-Fi Direct 热点凭证...")
                    enqueueOutboundControl(JSONObject().apply {
                        put("type", "RequestWifiDirect")
                        put("reason", "not_same_lan_or_cellular")
                    })
                }
            }.onFailure {
                PocState.log("[BLE] 握手处理失败: ${it.message}")
            }
        } else if (kind == WakeCrypto.FRAME_ENC_CONTROL) {
            runCatching {
                val sess = bleE2ee ?: return
                val pt = sess.decrypt(seq, payload)
                handleInboundControl("BLE", String(pt, Charsets.UTF_8))
            }.onFailure {
                PocState.log("[BLE] 解密失败: ${it.message}")
            }
        }
    }

    @SuppressLint("MissingPermission")
    private fun sendBleChunked(frame: ByteArray) {
        val gatt = bluetoothGatt ?: return
        val rx = charRx ?: return
        val seq = bleOutSeq.getAndIncrement() and 0xFF
        val total = ((frame.size + BLE_CHUNK_MAX - 1) / BLE_CHUNK_MAX).coerceAtLeast(1)

        ioExecutor.execute {
            for (i in 0 until total) {
                val start = i * BLE_CHUNK_MAX
                val end = (start + BLE_CHUNK_MAX).coerceAtMost(frame.size)
                val pkt = ByteArray(3 + (end - start))
                pkt[0] = seq.toByte()
                pkt[1] = i.toByte()
                pkt[2] = total.toByte()
                System.arraycopy(frame, start, pkt, 3, end - start)

                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    gatt.writeCharacteristic(rx, pkt, BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE)
                } else {
                    @Suppress("DEPRECATION")
                    rx.writeType = BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE
                    @Suppress("DEPRECATION")
                    rx.value = pkt
                    @Suppress("DEPRECATION")
                    gatt.writeCharacteristic(rx)
                }
                Thread.sleep(25)
            }
        }
    }

    // ==================== 3. Wi-Fi Direct 自动接入（Android 10+ WifiNetworkSpecifier） ====================

    private fun joinWifiDirectAndConnect(ssid: String, passphrase: String, hostIp: String, port: Int) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            PocState.log("[Wi-Fi Direct] 当前系统低于 Android 10，需手动连接热点 $ssid")
            return
        }
        releaseWifiDirectNetwork()
        PocState.log("[Wi-Fi Direct] 正在自动连接 PC 临时热点 SSID=$ssid -> $hostIp:$port ...")
        updateForegroundText("正在接入 Wi-Fi Direct 热点 ($ssid)...")

        val specifier = WifiNetworkSpecifier.Builder()
            .setSsid(ssid)
            .setWpa2Passphrase(passphrase)
            .build()

        val req = NetworkRequest.Builder()
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .setNetworkSpecifier(specifier)
            .build()

        val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                PocState.log("[Wi-Fi Direct] 热点接入成功！正在通过专属网卡建立 E2EE 直连...")
                // 使用 network.socketFactory 直连 Wi-Fi Direct 虚拟网段，不影响手机蜂窝上网
                connectEncryptedTcp(hostIp, port, "WIFI_DIRECT", network, fallbackToBleOnFail = false)
            }

            override fun onUnavailable() {
                PocState.log("[Wi-Fi Direct] 热点连接取消或超时，继续保持 BLE 加密控制面")
            }

            override fun onLost(network: Network) {
                PocState.log("[Wi-Fi Direct] 热点链路已释放")
                if (tcpTransportName == "WIFI_DIRECT") {
                    runCatching { tcpSocket?.close() }
                }
            }
        }
        wifiDirectNetworkCb = cb
        cm.requestNetwork(req, cb)
    }

    private fun releaseWifiDirectNetwork() {
        val cb = wifiDirectNetworkCb ?: return
        wifiDirectNetworkCb = null
        val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        runCatching { cm.unregisterNetworkCallback(cb) }
    }

    // ==================== 4. 加密出站路由与入站业务处理 ====================

    fun enqueueOutboundControl(json: JSONObject) {
        val plain = json.toString().toByteArray(Charsets.UTF_8)
        if (tcpConnected.get()) {
            val out = tcpOut
            val sess = tcpE2ee
            if (out != null && sess != null) {
                tcpWriteExecutor.execute {
                    runCatching {
                        val (seq, ct) = sess.encrypt(plain)
                        writeTcpFrame(out, WakeCrypto.FRAME_ENC_CONTROL, seq, ct)
                    }.onFailure {
                        PocState.log("[$tcpTransportName] 加密发送失败: ${it.message}")
                    }
                }
                return
            }
        }

        val bleSess = bleE2ee
        if (bleSess != null) {
            runCatching {
                val (seq, ct) = bleSess.encrypt(plain)
                val frame = ByteBuffer.allocate(9 + ct.size)
                    .put(WakeCrypto.FRAME_ENC_CONTROL)
                    .putLong(seq)
                    .put(ct)
                    .array()
                sendBleChunked(frame)
            }
        }
    }

    private fun handleInboundControl(transport: String, raw: String) {
        runCatching {
            val obj = JSONObject(raw)
            when (val type = obj.optString("type")) {
                "SessionControl" -> {
                    val target = obj.optString("target_state", "HARDWARE_STANDBY")
                    val reason = obj.optString("reason", "")
                    PocState.log("[$transport] 🔒 收到 PC 后台控制指令 -> $target ($reason)")
                    teardownToState(target, reason)
                }
                "FeatureConfigUpdate" -> {
                    applyFeatureConfig(obj.optJSONObject("features"))
                    PocState.log("[$transport] 按需开关更新: 通知=${PocState.notificationsMode}, 剪贴板=${PocState.clipboardMode}")
                }
                "P2pCredentials" -> {
                    val ssid = obj.getString("ssid")
                    val pass = obj.getString("passphrase")
                    val ip = obj.getString("host_ip")
                    val port = obj.optInt("port", WakeCrypto.DEFAULT_LAN_PORT)
                    PocState.log("[$transport] 🔒 收到加密 Wi-Fi Direct 凭证: SSID=$ssid IP=$ip")
                    joinWifiDirectAndConnect(ssid, pass, ip, port)
                }
                "ClipboardPull" -> {
                    PocState.log("[$transport] 收到 PC 按需拉取剪贴板")
                    pushCurrentClipboard()
                }
                "ClipboardData" -> {
                    val text = obj.optString("text", "")
                    val origin = obj.optString("origin_device", "PC")
                    if (text.isNotEmpty()) {
                        lastSyncedClipSha256 = WakeCrypto.sha256Hex(text.toByteArray(Charsets.UTF_8))
                        mainHandler.post {
                            val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                            cm.setPrimaryClip(ClipData.newPlainText("Meow", text))
                            PocState.log("[$transport] 已写入来自 $origin 的加密剪贴板 (${text.length}字)")
                        }
                    }
                }
                "Ping" -> {
                    enqueueOutboundControl(JSONObject().apply {
                        put("type", "Pong")
                        put("ts_ms", obj.optLong("ts_ms", System.currentTimeMillis()))
                    })
                }
                "Pong" -> { /* 静默保活回执 */ }
                "NotificationReply" -> {
                    val key = obj.optString("notif_key")
                    val reply = obj.optString("reply_text")
                    val (ok, msg) = MeowNotificationListenerService.replyToNotification(this, key, reply)
                    PocState.log("[$transport] 远程回复 ($key): ok=$ok ($msg)")
                    enqueueOutboundControl(JSONObject().apply {
                        put("type", "NotificationReplyResult")
                        put("notif_key", key)
                        put("ok", ok)
                        put("message", msg)
                    })
                }
                "NotificationDismiss" -> {
                    val key = obj.optString("notif_key")
                    MeowNotificationListenerService.dismissNotification(key)
                    PocState.log("[$transport] 已远程清除通知: $key")
                }
                "ChatMessage" -> {
                    val sender = obj.optString("sender", "PC")
                    val text = obj.optString("text", "")
                    PocState.log("[$transport] 🔒 加密消息 [$sender]: $text")
                    PocState.addChat(false, sender, text)
                    showIncomingMessageNotification(sender, text)
                }
                "FileOffer" -> {
                    val tid = obj.getString("transfer_id")
                    val fname = File(obj.getString("file_name")).name.ifBlank { "file_${System.currentTimeMillis()}.bin" }
                    val size = obj.getLong("total_size")
                    val hash = obj.getString("sha256")
                    val tempDir = File(cacheDir, "incoming").apply { mkdirs() }
                    val safeTid = tid.replace(Regex("[^A-Za-z0-9._-]"), "_")
                    val tempTarget = File(tempDir, "${safeTid}_$fname")
                    val inc = IncomingFile(fname, size, 0L, hash, tempTarget, FileOutputStream(tempTarget))
                    if (size <= 0L) {
                        finalizeIncomingFile(tid, inc)
                    } else {
                        incomingFiles[tid] = inc
                    }
                    PocState.log("[$transport] 🔒 开始加密接收文件: $fname ($size bytes)")
                }
                "DiagnosticLogPull" -> {
                    val lines = PocState.getRecentLogLines(200)
                    val arr = org.json.JSONArray()
                    lines.forEach { arr.put(it) }
                    enqueueOutboundControl(JSONObject().apply {
                        put("type", "DiagnosticLogData")
                        put("lines", arr)
                    })
                    PocState.log("[$transport] 已向电脑端回传最近 ${lines.size} 行诊断日志")
                }
                else -> PocState.log("[$transport] RX $type")
            }
        }.onFailure {
            PocState.log("[$transport] 入站控制解析异常: ${it.message}")
        }
    }

    private fun handleInboundFileChunk(plain: ByteArray) {
        if (plain.size < 2) return
        val idLen = ((plain[0].toInt() and 0xFF) shl 8) or (plain[1].toInt() and 0xFF)
        if (plain.size < 2 + idLen) return
        val tid = String(plain, 2, idLen, Charsets.UTF_8)
        val inc = incomingFiles[tid] ?: return
        val dataLen = plain.size - 2 - idLen
        inc.out.write(plain, 2 + idLen, dataLen)
        inc.received += dataLen
        if (inc.received >= inc.expectedSize) {
            incomingFiles.remove(tid)
            finalizeIncomingFile(tid, inc)
        }
    }

    private fun computeFileSha256Hex(file: File): String {
        val md = java.security.MessageDigest.getInstance("SHA-256")
        val buf = ByteArray(64 * 1024)
        file.inputStream().use { inp ->
            while (true) {
                val n = inp.read(buf)
                if (n <= 0) break
                md.update(buf, 0, n)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    private fun guessMimeAndCategory(fileName: String): Pair<String, String> {
        val ext = fileName.substringAfterLast('.', "").lowercase(java.util.Locale.US)
        val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: when (ext) {
            "png" -> "image/png"
            "jpg", "jpeg" -> "image/jpeg"
            "webp" -> "image/webp"
            "gif" -> "image/gif"
            "heic" -> "image/heic"
            "heif" -> "image/heif"
            "avif" -> "image/avif"
            "bmp" -> "image/bmp"
            "mp4", "m4v" -> "video/mp4"
            "mkv" -> "video/x-matroska"
            "mov" -> "video/quicktime"
            "webm" -> "video/webm"
            "avi" -> "video/x-msvideo"
            "3gp" -> "video/3gpp"
            "mp3" -> "audio/mpeg"
            "wav" -> "audio/wav"
            "flac" -> "audio/flac"
            "m4a" -> "audio/mp4"
            "aac" -> "audio/aac"
            "ogg", "opus" -> "audio/ogg"
            "pdf" -> "application/pdf"
            "zip" -> "application/zip"
            "apk" -> "application/vnd.android.package-archive"
            else -> "application/octet-stream"
        }
        val category = when {
            mime.startsWith("image/") || ext in setOf("jpg", "jpeg", "png", "webp", "gif", "bmp", "heic", "heif", "avif", "dng") -> "IMAGE"
            mime.startsWith("video/") || ext in setOf("mp4", "mkv", "mov", "webm", "avi", "3gp", "m4v", "ts", "flv", "wmv") -> "VIDEO"
            mime.startsWith("audio/") || ext in setOf("mp3", "wav", "flac", "m4a", "aac", "ogg", "opus", "amr", "wma") -> "AUDIO"
            else -> "DOWNLOAD"
        }
        return mime to category
    }

    /**
     * 自动将接收完成的文件/图片/音视频写入 Android 系统公开目录（MediaStore）：
     * - 图片 -> Pictures/Meow（相册立即可见）
     * - 视频 -> Movies/Meow（相册/视频立即可见）
     * - 音频 -> Music/Meow（音乐立即可见）
     * - 其他文件 -> Download/Meow（文件管理下载目录立即可见）
     */
    private fun publishReceivedFileToPublicStorage(tempFile: File, displayName: String): String {
        val (mime, category) = guessMimeAndCategory(displayName)
        val (relDir, collectionUri) = when (category) {
            "IMAGE" -> "${Environment.DIRECTORY_PICTURES}/Meow" to MediaStore.Images.Media.EXTERNAL_CONTENT_URI
            "VIDEO" -> "${Environment.DIRECTORY_MOVIES}/Meow" to MediaStore.Video.Media.EXTERNAL_CONTENT_URI
            "AUDIO" -> "${Environment.DIRECTORY_MUSIC}/Meow" to MediaStore.Audio.Media.EXTERNAL_CONTENT_URI
            else -> "${Environment.DIRECTORY_DOWNLOADS}/Meow" to if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                MediaStore.Downloads.EXTERNAL_CONTENT_URI
            } else {
                MediaStore.Files.getContentUri("external")
            }
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val saved = runCatching {
                val values = ContentValues().apply {
                    put(MediaStore.MediaColumns.DISPLAY_NAME, displayName)
                    put(MediaStore.MediaColumns.MIME_TYPE, mime)
                    put(MediaStore.MediaColumns.RELATIVE_PATH, relDir)
                    put(MediaStore.MediaColumns.IS_PENDING, 1)
                }
                val uri = contentResolver.insert(collectionUri, values)
                    ?: throw IllegalStateException("MediaStore.insert 返回 null")
                try {
                    contentResolver.openOutputStream(uri)?.use { out ->
                        tempFile.inputStream().use { inp -> inp.copyTo(out, 64 * 1024) }
                    } ?: throw IllegalStateException("无法打开 MediaStore 输出流")
                    val done = ContentValues().apply {
                        put(MediaStore.MediaColumns.IS_PENDING, 0)
                    }
                    contentResolver.update(uri, done, null, null)
                } catch (e: Exception) {
                    runCatching { contentResolver.delete(uri, null, null) }
                    throw e
                }
                runCatching { tempFile.delete() }
                "$relDir/$displayName"
            }
            if (saved.isSuccess) {
                return saved.getOrThrow()
            }
            PocState.log("[文件] 写入公开目录失败(${saved.exceptionOrNull()?.message})，回退到应用下载目录")
        } else {
            val pubResult = runCatching {
                val base = when (category) {
                    "IMAGE" -> Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_PICTURES)
                    "VIDEO" -> Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MOVIES)
                    "AUDIO" -> Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MUSIC)
                    else -> Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
                }
                val dir = File(base, "Meow").apply { mkdirs() }
                val dest = File(dir, displayName)
                tempFile.copyTo(dest, overwrite = true)
                runCatching { tempFile.delete() }
                MediaScannerConnection.scanFile(this, arrayOf(dest.absolutePath), arrayOf(mime), null)
                dest.absolutePath
            }
            if (pubResult.isSuccess) {
                return pubResult.getOrThrow()
            }
        }

        val fallbackDir = File(
            getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS) ?: filesDir,
            "Meow"
        ).apply { mkdirs() }
        val fallbackDest = File(fallbackDir, displayName)
        runCatching {
            tempFile.copyTo(fallbackDest, overwrite = true)
            tempFile.delete()
        }
        return fallbackDest.absolutePath
    }

    private fun finalizeIncomingFile(tid: String, inc: IncomingFile) {
        runCatching { inc.out.close() }
        val actualHash = runCatching { computeFileSha256Hex(inc.file) }.getOrDefault("")
        val ok = actualHash.equals(inc.expectedSha256, ignoreCase = true)
        val savedDisplayPath = publishReceivedFileToPublicStorage(inc.file, inc.fileName)
        val sizeKb = (inc.expectedSize / 1024.0)
        val sizeText = if (sizeKb >= 1024.0) {
            String.format(java.util.Locale.US, "%.1f MB", sizeKb / 1024.0)
        } else {
            String.format(java.util.Locale.US, "%.1f KB", sizeKb.coerceAtLeast(0.1))
        }
        PocState.log("[文件] 接收完成并已自动保存到公开目录: ${inc.fileName} -> $savedDisplayPath (SHA-256=$ok)")
        PocState.addChat(
            fromPhone = false,
            sender = PocState.peerDeviceName ?: "电脑",
            text = "${inc.fileName} ($sizeText) · 已保存至 $savedDisplayPath",
            isFile = true
        )
        showIncomingMessageNotification(
            "Meow 已保存文件",
            "${inc.fileName} → $savedDisplayPath"
        )
        enqueueOutboundControl(JSONObject().apply {
            put("type", "FileComplete")
            put("transfer_id", tid)
            put("file_name", inc.fileName)
            put("ok", ok)
            put("saved_path", savedDisplayPath)
        })
    }

    private fun applyFeatureConfig(feat: JSONObject?) {
        feat ?: return
        val notif = feat.optString("notifications_mode", "INTERACTIVE")
        val clip = feat.optString("clipboard_mode", "ON_DEMAND")
        val leaseSec = feat.optInt("clipboard_lease_sec", 0)
        val ignoreSys = feat.optBoolean("ignore_system_notifications", PocState.ignoreSystemNotifications)
        PocState.notificationsMode = notif
        PocState.clipboardMode = clip
        PocState.ignoreSystemNotifications = ignoreSys
        if (notif == "OFF") {
            MeowNotificationListenerService.requestUnbindIfBound()
        } else if (PocState.lifecycleState.startsWith("ACTIVE")) {
            MeowNotificationListenerService.requestBind(this)
        }
        updateAutoClipboardListener(clip == "AUTO_SESSION", leaseSec)
        PocState.notifyUi()
    }

    private fun updateAutoClipboardListener(enable: Boolean, leaseSec: Int) {
        mainHandler.post {
            val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            clipLeaseExpireRunnable?.let { mainHandler.removeCallbacks(it) }
            clipLeaseExpireRunnable = null

            clipListener?.let {
                runCatching { cm.removePrimaryClipChangedListener(it) }
                clipListener = null
            }

            if (enable) {
                val listener = ClipboardManager.OnPrimaryClipChangedListener {
                    pushCurrentClipboard(skipDuplicate = true)
                }
                cm.addPrimaryClipChangedListener(listener)
                clipListener = listener
                val ttl = if (leaseSec > 0) leaseSec else 1800
                PocState.log("[剪贴板] 已开启临时自动同步监听（租约 ${ttl}s 后自动关闭）")
                val expire = Runnable {
                    PocState.clipboardMode = "ON_DEMAND"
                    updateAutoClipboardListener(false, 0)
                    PocState.log("[剪贴板] 自动同步租约到期，已自动回落按需模式")
                }
                clipLeaseExpireRunnable = expire
                mainHandler.postDelayed(expire, ttl * 1000L)
            }
        }
    }

    private fun pushCurrentClipboard(skipDuplicate: Boolean = false) {
        mainHandler.post {
            val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            val clip: ClipData? = cm.primaryClip
            val isSensitive = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                clip?.description?.extras?.getBoolean("android.content.extra.IS_SENSITIVE", false) ?: false
            } else false
            if (isSensitive) {
                PocState.log("[剪贴板] 检测到敏感内容（密码），已自动拦截")
                return@post
            }
            val text = clip?.getItemAt(0)?.coerceToText(this)?.toString()
            if (text.isNullOrEmpty()) {
                if (!skipDuplicate) {
                    PocState.log("[剪贴板] 当前无可读文本（Android 10+ 后台读取需前台或授权）")
                }
                return@post
            }
            val hash = WakeCrypto.sha256Hex(text.toByteArray(Charsets.UTF_8))
            if (skipDuplicate && hash == lastSyncedClipSha256) {
                return@post
            }
            lastSyncedClipSha256 = hash
            enqueueOutboundControl(JSONObject().apply {
                put("type", "ClipboardData")
                put("origin_device", "${Build.MANUFACTURER} ${Build.MODEL}")
                put("text", text)
                put("sha256", hash)
                put("is_sensitive", false)
            })
            PocState.log("[剪贴板] 🔒 已加密发送当前剪贴板 (${text.length} 字符)")
        }
    }

    private fun sendFileFromUri(uri: android.net.Uri) {
        ioExecutor.execute {
            if (!tcpConnected.get() || tcpOut == null || tcpE2ee == null) {
                PocState.log("[文件] 发送失败：当前未建立高速加密通道（局域网或无线直连）")
                return@execute
            }
            runCatching {
                var fileName = "file_${System.currentTimeMillis()}"
                contentResolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                    if (c.moveToFirst()) {
                        val n = c.getString(0)
                        if (!n.isNullOrBlank()) fileName = n
                    }
                }
                val bytes = contentResolver.openInputStream(uri)?.use { it.readBytes() }
                    ?: throw IllegalStateException("无法读取所选文件")
                val hash = WakeCrypto.sha256Hex(bytes)
                val transferId = "android-${System.currentTimeMillis()}"

                val offer = JSONObject().apply {
                    put("type", "FileOffer")
                    put("transfer_id", transferId)
                    put("file_name", fileName)
                    put("total_size", bytes.size.toLong())
                    put("sha256", hash)
                }
                enqueueOutboundControl(offer)

                val idBytes = transferId.toByteArray(Charsets.UTF_8)
                val out = tcpOut ?: throw IllegalStateException("连接已断开")
                val sess = tcpE2ee ?: throw IllegalStateException("加密会话无效")

                tcpWriteExecutor.execute {
                    runCatching {
                        var offset = 0
                        val chunkSize = 32 * 1024
                        while (offset < bytes.size) {
                            val len = (bytes.size - offset).coerceAtMost(chunkSize)
                            val body = ByteArray(2 + idBytes.size + len)
                            body[0] = ((idBytes.size shr 8) and 0xFF).toByte()
                            body[1] = (idBytes.size and 0xFF).toByte()
                            System.arraycopy(idBytes, 0, body, 2, idBytes.size)
                            System.arraycopy(bytes, offset, body, 2 + idBytes.size, len)
                            val (seq, ct) = sess.encrypt(body)
                            writeTcpFrame(out, WakeCrypto.FRAME_ENC_FILE_CHUNK, seq, ct)
                            offset += len
                        }
                        PocState.log("[文件] 🔒 已加密发送 $fileName (${bytes.size} bytes)")
                        PocState.addChat(
                            fromPhone = true,
                            sender = "本机",
                            text = "$fileName (${bytes.size / 1024} KB) · 已加密发送",
                            isFile = true
                        )
                    }.onFailure {
                        PocState.log("[文件] 分块发送失败: ${it.message}")
                    }
                }
            }.onFailure {
                PocState.log("[文件] 读取/发送异常: ${it.message}")
            }
        }
    }

    private fun showIncomingMessageNotification(sender: String, text: String) {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val n = NotificationCompat.Builder(this, CHANNEL_MSG)
            .setSmallIcon(R.drawable.ic_stat_meow)
            .setContentTitle(sender)
            .setContentText(text)
            .setContentIntent(buildOpenAppPendingIntent())
            .setAutoCancel(true)
            .build()
        nm.notify((System.currentTimeMillis() % 100000).toInt(), n)
    }

    /**
     * 优雅告别：主动断开前先把加密 StateReport 同步发出并 flush，确保 PC 端（即便在 Wi-Fi Direct 下）毫秒级感知断开！
     */
    private fun sendGoodbyeAndThen(targetState: String, reason: String, onDone: () -> Unit) {
        val goodbyeJson = JSONObject().apply {
            put("type", "StateReport")
            put("state", targetState)
            put("transport", PocState.activeTransport)
            put("detail", reason)
        }
        val plain = goodbyeJson.toString().toByteArray(Charsets.UTF_8)

        // 优先走当前活跃 TCP 通道同步写出并 flush（最长阻塞 250ms 绝不卡 UI）
        val out = tcpOut
        val sess = tcpE2ee
        if (tcpConnected.get() && out != null && sess != null) {
            val latch = java.util.concurrent.CountDownLatch(1)
            tcpWriteExecutor.execute {
                runCatching {
                    val (seq, ct) = sess.encrypt(plain)
                    writeTcpFrame(out, WakeCrypto.FRAME_ENC_CONTROL, seq, ct)
                }
                latch.countDown()
            }
            ioExecutor.execute {
                runCatching { latch.await(250, java.util.concurrent.TimeUnit.MILLISECONDS) }
                // 给对端网卡留出极短传输窗口再拆 Wi-Fi Direct / socket
                runCatching { Thread.sleep(80) }
                mainHandler.post { onDone() }
            }
            return
        }

        // 若当前仅在 BLE 加密通道上，经 BLE 通知后再清理
        val bleSess = bleE2ee
        if (bleSess != null) {
            runCatching {
                val (seq, ct) = bleSess.encrypt(plain)
                val frame = ByteBuffer.allocate(9 + ct.size)
                    .put(WakeCrypto.FRAME_ENC_CONTROL)
                    .putLong(seq)
                    .put(ct)
                    .array()
                sendBleChunked(frame)
            }
            mainHandler.postDelayed({ onDone() }, 120)
            return
        }

        onDone()
    }

    @SuppressLint("MissingPermission")
    private fun teardownToState(targetState: String, reason: String) {
        // 先置退潮标记与目标状态，取消挂起任务，彻底杜绝 Socket closed 触发虚假 1 秒重连！
        isTearingDown.set(true)
        cancelPendingTimers()
        val shouldNotifyPeer = reason.startsWith("android_") && (tcpConnected.get() || bleE2ee != null)
        PocState.updateState(targetState, "NONE", false)
        PocState.log("[退潮] 执行清理 -> $targetState ($reason)")
        releaseShortWakeLock()
        stopTcpHeartbeat()
        updateAutoClipboardListener(false, 0)
        stopActiveGattScan()

        val finishCleanup = {
            releaseWifiDirectNetwork()

            incomingFiles.values.forEach { runCatching { it.out.close() } }
            incomingFiles.clear()

            tcpConnected.set(false)
            runCatching { tcpSocket?.close() }
            tcpSocket = null
            tcpOut = null
            tcpE2ee = null

            runCatching {
                bluetoothGatt?.disconnect()
                bluetoothGatt?.close()
            }
            bluetoothGatt = null
            charRx = null
            bleE2ee = null

            if (targetState == "DEEP_OFF") {
                MeowNotificationListenerService.requestUnbindIfBound()
                StandbyManager.disableHardwareStandby(this, markDeepOff = true)
            } else {
                // L1 硬件待机时不反复 unbind 通知服务（非活跃直接 return，零网络零耗电），避免 Android 15 节流导致重连后漏通知
                StandbyManager.enableHardwareStandby(this)
            }

            foregroundPromoted = false
            stopForeground(STOP_FOREGROUND_REMOVE)
            cancelSessionNotification()
            SyncTileService.requestTileUpdate(applicationContext)
            stopSelf()
        }

        if (shouldNotifyPeer) {
            PocState.log("[退潮] 先向电脑端发送主动断开通知，再关闭链路...")
            sendGoodbyeAndThen(targetState, reason, finishCleanup)
        } else {
            finishCleanup()
        }
    }

    override fun onDestroy() {
        isServiceAlive.set(false)
        foregroundPromoted = false
        PocState.removeListener(stateSyncListener)
        activeInstance = null
        stopActiveGattScan()
        releaseWifiDirectNetwork()
        cancelSessionNotification()
        SyncTileService.requestTileUpdate(applicationContext)
        ioExecutor.shutdownNow()
        tcpWriteExecutor.shutdownNow()
        super.onDestroy()
    }
}
