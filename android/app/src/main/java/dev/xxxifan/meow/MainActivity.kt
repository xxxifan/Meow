package dev.xxxifan.meow

import android.Manifest
import android.app.ActivityManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import com.google.android.material.bottomnavigation.BottomNavigationView
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.materialswitch.MaterialSwitch

class MainActivity : AppCompatActivity() {

    private lateinit var tvTopBadge: TextView
    private lateinit var pageHome: View
    private lateinit var pageChat: View
    private lateinit var pageSettings: View

    private lateinit var cardPermissions: MaterialCardView
    private lateinit var btnGrantBt: MaterialButton
    private lateinit var btnGrantNotif: MaterialButton
    private lateinit var cardBackgroundGuard: MaterialCardView
    private lateinit var tvBgGuardTitle: TextView
    private lateinit var tvBgGuardHint: TextView
    private lateinit var btnFixBattery: MaterialButton
    private lateinit var btnOpenAppInfo: MaterialButton

    private lateinit var viewStatusDot: View
    private lateinit var tvHeroTitle: TextView
    private lateinit var tvHeroSubtitle: TextView
    private lateinit var btnHeroAction: MaterialButton
    private lateinit var switchAutoWake: MaterialSwitch
    private lateinit var switchClipboard: MaterialSwitch
    private lateinit var tvClipSub: TextView
    private lateinit var btnClipOff: MaterialButton
    private lateinit var btnClipOnDemand: MaterialButton
    private lateinit var btnClipAuto: MaterialButton
    private lateinit var tvSyncSummary: TextView

    private lateinit var scrollChat: ScrollView
    private lateinit var chatListContainer: LinearLayout
    private lateinit var etChatInput: EditText

    private lateinit var etPcIp: EditText
    private lateinit var switchIgnoreSystemNotifs: MaterialSwitch
    private lateinit var tvBatteryStatus: TextView
    private lateinit var btnSettingsBattery: MaterialButton

    private var suppressSwitchEvent = false
    private var suppressClipSwitchEvent = false
    private var suppressIgnoreSysEvent = false
    private var lastRenderedTimelineVersion = -1L
    private val expandedNotifKeys = mutableSetOf<String>()
    private var testNotifSeq = 0
    private var isForegroundResumed = false
    private val mainHandler = android.os.Handler(android.os.Looper.getMainLooper())
    private var autoConnectRunnable: Runnable? = null

    private val prefs by lazy { getSharedPreferences("meow_prefs", Context.MODE_PRIVATE) }

    private val permLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) {
        refreshUi()
    }

    private val filePicker = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri != null) {
            if (!PocState.lifecycleState.startsWith("ACTIVE")) {
                Toast.makeText(this, "请先连接电脑后再发送文件", Toast.LENGTH_SHORT).show()
                return@registerForActivityResult
            }
            val i = Intent(this, SyncSessionService::class.java).apply {
                action = SyncSessionService.ACTION_SEND_FILE_URI
                putExtra(SyncSessionService.EXTRA_FILE_URI, uri.toString())
            }
            startService(i)
            Toast.makeText(this, "正在加密发送所选文件...", Toast.LENGTH_SHORT).show()
        }
    }

    private val stateListener: () -> Unit = {
        runOnUiThread { refreshUi() }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        PocState.initLogging(applicationContext)
        setContentView(R.layout.activity_main)

        tvTopBadge = findViewById(R.id.tvTopBadge)
        pageHome = findViewById(R.id.pageHome)
        pageChat = findViewById(R.id.pageChat)
        pageSettings = findViewById(R.id.pageSettings)

        cardPermissions = findViewById(R.id.cardPermissions)
        btnGrantBt = findViewById(R.id.btnGrantBt)
        btnGrantNotif = findViewById(R.id.btnGrantNotif)
        cardBackgroundGuard = findViewById(R.id.cardBackgroundGuard)
        tvBgGuardTitle = findViewById(R.id.tvBgGuardTitle)
        tvBgGuardHint = findViewById(R.id.tvBgGuardHint)
        btnFixBattery = findViewById(R.id.btnFixBattery)
        btnOpenAppInfo = findViewById(R.id.btnOpenAppInfo)

        viewStatusDot = findViewById(R.id.viewStatusDot)
        tvHeroTitle = findViewById(R.id.tvHeroTitle)
        tvHeroSubtitle = findViewById(R.id.tvHeroSubtitle)
        btnHeroAction = findViewById(R.id.btnHeroAction)
        switchAutoWake = findViewById(R.id.switchAutoWake)
        switchClipboard = findViewById(R.id.switchClipboard)
        tvClipSub = findViewById(R.id.tvClipSub)
        btnClipOff = findViewById(R.id.btnClipOff)
        btnClipOnDemand = findViewById(R.id.btnClipOnDemand)
        btnClipAuto = findViewById(R.id.btnClipAuto)
        tvSyncSummary = findViewById(R.id.tvSyncSummary)

        scrollChat = findViewById(R.id.scrollChat)
        chatListContainer = findViewById(R.id.chatListContainer)
        etChatInput = findViewById(R.id.etChatInput)
        etPcIp = findViewById(R.id.etPcIp)
        switchIgnoreSystemNotifs = findViewById(R.id.switchIgnoreSystemNotifs)
        tvBatteryStatus = findViewById(R.id.tvBatteryStatus)
        btnSettingsBattery = findViewById(R.id.btnSettingsBattery)

        etPcIp.setText(prefs.getString("pc_ip", ""))
        PocState.ignoreSystemNotifications = prefs.getBoolean("ignore_sys_notifs", false)

        // 底部三栏切换
        val bottomNav = findViewById<BottomNavigationView>(R.id.bottomNav)
        bottomNav.setOnItemSelectedListener { item ->
            pageHome.visibility = if (item.itemId == R.id.nav_home) View.VISIBLE else View.GONE
            pageChat.visibility = if (item.itemId == R.id.nav_chat) View.VISIBLE else View.GONE
            pageSettings.visibility = if (item.itemId == R.id.nav_settings) View.VISIBLE else View.GONE
            if (item.itemId == R.id.nav_chat) {
                renderTimeline(force = true)
            }
            true
        }

        // 智能权限引导按钮
        btnGrantBt.setOnClickListener { requestBleAndNotifPerms() }
        btnGrantNotif.setOnClickListener {
            startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
        }
        btnFixBattery.setOnClickListener {
            if (isBackgroundRestricted()) {
                openAppDetailsSettings()
                Toast.makeText(this, "请点击「电池」并设为「不受限制」", Toast.LENGTH_LONG).show()
            } else {
                requestIgnoreBatteryOptimizationDialog()
            }
        }
        btnOpenAppInfo.setOnClickListener {
            if (isBackgroundRestricted()) {
                openBatteryOptimizationSettings()
            } else {
                openAppDetailsSettings()
            }
        }
        btnSettingsBattery.setOnClickListener {
            if (!isBackgroundRestricted() && !isIgnoringBatteryOptimizations()) {
                requestIgnoreBatteryOptimizationDialog()
            } else {
                openAppDetailsSettings()
                if (isBackgroundRestricted()) {
                    Toast.makeText(this, "请点击「电池」并设为「不受限制」", Toast.LENGTH_LONG).show()
                }
            }
        }

        // Hero 主操作按钮（连接 / 暂停）
        btnHeroAction.setOnClickListener {
            if (PocState.lifecycleState.startsWith("ACTIVE") ||
                PocState.lifecycleState == "RECONNECTING" ||
                PocState.lifecycleState == "WAKING"
            ) {
                startService(Intent(this, SyncSessionService::class.java).apply {
                    action = SyncSessionService.ACTION_STOP_TO_STANDBY
                })
                Toast.makeText(this, "已暂停连接，进入低功耗待命", Toast.LENGTH_SHORT).show()
            } else {
                val savedIp = prefs.getString("pc_ip", "")?.trim().orEmpty()
                val i = Intent(this, SyncSessionService::class.java).apply {
                    action = if (savedIp.isNotEmpty()) {
                        SyncSessionService.ACTION_CONNECT_LAN_MANUAL
                    } else {
                        SyncSessionService.ACTION_CONNECT_BLE_WFD
                    }
                    putExtra(SyncSessionService.EXTRA_LAN_IP, savedIp)
                    putExtra(SyncSessionService.EXTRA_LAN_PORT, WakeCrypto.DEFAULT_LAN_PORT)
                }
                ContextCompat.startForegroundService(this, i)
                Toast.makeText(this, "正在建立加密连接...", Toast.LENGTH_SHORT).show()
            }
        }

        // 自动唤醒待机总开关（透明封装 L1 硬件待命与 L2 彻底停服）
        switchAutoWake.setOnCheckedChangeListener { _, isChecked ->
            if (suppressSwitchEvent) return@setOnCheckedChangeListener
            prefs.edit().putBoolean("auto_wake", isChecked).apply()
            if (isChecked) {
                if (!hasBluetoothPerms()) {
                    requestBleAndNotifPerms()
                }
                if (!PocState.lifecycleState.startsWith("ACTIVE")) {
                    StandbyManager.enableHardwareStandby(this)
                }
                Toast.makeText(this, "已开启自动唤醒待机，退出页面后零后台驻留", Toast.LENGTH_SHORT).show()
            } else {
                startService(Intent(this, SyncSessionService::class.java).apply {
                    action = SyncSessionService.ACTION_STOP_TO_DEEP_OFF
                })
                StandbyManager.disableHardwareStandby(this, markDeepOff = true)
                MeowNotificationListenerService.requestUnbindIfBound()
                Toast.makeText(this, "已彻底关闭自动待机", Toast.LENGTH_SHORT).show()
            }
            refreshUi()
        }

        // 剪贴板同步开关与模式切换（修改立即同步回 Win 端）
        val updateClipMode: (String, String) -> Unit = { mode, label ->
            PocState.clipboardMode = mode
            if (PocState.lifecycleState.startsWith("ACTIVE")) {
                startService(Intent(this, SyncSessionService::class.java).apply {
                    action = SyncSessionService.ACTION_UPDATE_CLIPBOARD_MODE
                    putExtra(SyncSessionService.EXTRA_CLIPBOARD_MODE, mode)
                })
                Toast.makeText(this, "剪贴板已设为$label，并同步到电脑", Toast.LENGTH_SHORT).show()
            } else {
                Toast.makeText(this, "剪贴板已设为$label（连上电脑后生效）", Toast.LENGTH_SHORT).show()
            }
            refreshUi()
        }
        switchClipboard.setOnCheckedChangeListener { _, isChecked ->
            if (suppressClipSwitchEvent) return@setOnCheckedChangeListener
            if (isChecked) {
                updateClipMode("AUTO_SESSION", "自动同步")
            } else {
                updateClipMode("OFF", "关闭")
            }
        }
        btnClipOff.setOnClickListener { updateClipMode("OFF", "关闭") }
        btnClipOnDemand.setOnClickListener { updateClipMode("ON_DEMAND", "按需同步") }
        btnClipAuto.setOnClickListener { updateClipMode("AUTO_SESSION", "自动同步") }

        findViewById<View>(R.id.cardQuickFile).setOnClickListener {
            filePicker.launch(arrayOf("*/*"))
        }

        // 消息与文件页：快捷剪贴板发送、文件与消息发送
        findViewById<View>(R.id.btnSendClipQuick).setOnClickListener {
            if (!PocState.lifecycleState.startsWith("ACTIVE")) {
                Toast.makeText(this, "请先连接电脑", Toast.LENGTH_SHORT).show()
                return@setOnClickListener
            }
            startService(Intent(this, SyncSessionService::class.java).apply {
                action = SyncSessionService.ACTION_PUSH_CLIPBOARD
            })
            Toast.makeText(this, "已发送当前剪贴板到电脑", Toast.LENGTH_SHORT).show()
        }
        findViewById<View>(R.id.btnPickFile).setOnClickListener {
            filePicker.launch(arrayOf("*/*"))
        }
        val doSendChat = {
            val txt = etChatInput.text.toString().trim()
            if (txt.isNotEmpty()) {
                if (!PocState.lifecycleState.startsWith("ACTIVE")) {
                    Toast.makeText(this, "当前未连接电脑", Toast.LENGTH_SHORT).show()
                } else {
                    etChatInput.setText("")
                    startService(Intent(this, SyncSessionService::class.java).apply {
                        action = SyncSessionService.ACTION_SEND_CHAT
                        putExtra(SyncSessionService.EXTRA_CHAT_TEXT, txt)
                    })
                }
            }
        }
        findViewById<View>(R.id.btnSendChat).setOnClickListener { doSendChat() }
        etChatInput.setOnEditorActionListener { _, actionId, _ ->
            if (actionId == EditorInfo.IME_ACTION_SEND) {
                doSendChat()
                true
            } else false
        }

        // 设置页
        findViewById<View>(R.id.btnSaveIp).setOnClickListener {
            val ip = etPcIp.text.toString().trim()
            prefs.edit().putString("pc_ip", ip).apply()
            Toast.makeText(this, "已保存电脑地址: $ip", Toast.LENGTH_SHORT).show()
        }

        switchIgnoreSystemNotifs.setOnCheckedChangeListener { _, isChecked ->
            if (suppressIgnoreSysEvent) return@setOnCheckedChangeListener
            prefs.edit().putBoolean("ignore_sys_notifs", isChecked).apply()
            PocState.ignoreSystemNotifications = isChecked
            if (PocState.lifecycleState.startsWith("ACTIVE")) {
                startService(Intent(this, SyncSessionService::class.java).apply {
                    action = SyncSessionService.ACTION_UPDATE_IGNORE_SYSTEM_NOTIFS
                    putExtra(SyncSessionService.EXTRA_IGNORE_SYSTEM_NOTIFS, isChecked)
                })
            }
            Toast.makeText(
                this,
                if (isChecked) "已开启：不同步系统应用通知" else "已关闭：恢复同步系统通知",
                Toast.LENGTH_SHORT
            ).show()
            refreshUi()
        }

        findViewById<View>(R.id.btnAddQuickTile).setOnClickListener {
            requestAddQuickSettingsTile()
        }

        findViewById<View>(R.id.btnSendTestNotif).setOnClickListener {
            sendTestNotification()
        }

        findViewById<View>(R.id.btnViewLogs).setOnClickListener {
            MaterialAlertDialogBuilder(this)
                .setTitle("连接诊断日志")
                .setMessage(PocState.getLogsText().ifBlank { "暂无日志" })
                .setPositiveButton("关闭", null)
                .show()
        }

        // 首次打开且已授权时，按用户偏好自动进入低功耗待命
        if (prefs.getBoolean("auto_wake", true) &&
            hasBluetoothPerms() &&
            PocState.lifecycleState == "DEEP_OFF"
        ) {
            StandbyManager.enableHardwareStandby(this)
        }

        PocState.addListener(stateListener)
        refreshUi()
    }

    override fun onResume() {
        super.onResume()
        isForegroundResumed = true
        val state = PocState.lifecycleState
        if ((state.startsWith("ACTIVE") || state == "WAKING" || state == "RECONNECTING") &&
            !SyncSessionService.isForegroundPromoted()
        ) {
            runCatching {
                ContextCompat.startForegroundService(
                    this,
                    Intent(this, SyncSessionService::class.java).apply {
                        action = SyncSessionService.ACTION_ENSURE_FOREGROUND
                    }
                )
            }
        }
        refreshUi()
        scheduleAutoConnectOnResume()
    }

    override fun onPause() {
        isForegroundResumed = false
        cancelPendingAutoConnect()
        super.onPause()
    }

    override fun onDestroy() {
        cancelPendingAutoConnect()
        PocState.removeListener(stateListener)
        super.onDestroy()
    }

    private fun cancelPendingAutoConnect() {
        autoConnectRunnable?.let { mainHandler.removeCallbacks(it) }
        autoConnectRunnable = null
    }

    private fun scheduleAutoConnectOnResume() {
        cancelPendingAutoConnect()
        // 仅在蓝牙与通知权限全部授予完毕后再自动连接，避免初次配置权限中途抢跑连接
        if (!hasBluetoothPerms() || !hasNotificationListenerAccess()) return
        val disconnected = PocState.lifecycleState == "HARDWARE_STANDBY" ||
            PocState.lifecycleState == "DEEP_OFF"
        if (!disconnected) return

        val task = Runnable {
            if (!isForegroundResumed || isFinishing) return@Runnable
            val stillDisconnected = PocState.lifecycleState == "HARDWARE_STANDBY" ||
                PocState.lifecycleState == "DEEP_OFF"
            if (!stillDisconnected) return@Runnable

            val savedIp = prefs.getString("pc_ip", "")?.trim().orEmpty()
            PocState.log("[自动连接] 页面恢复后检测到断开，1秒缓冲完成，自动发起加密连接...")
            val i = Intent(this, SyncSessionService::class.java).apply {
                action = if (savedIp.isNotEmpty()) {
                    SyncSessionService.ACTION_CONNECT_LAN_MANUAL
                } else {
                    SyncSessionService.ACTION_CONNECT_BLE_WFD
                }
                putExtra(SyncSessionService.EXTRA_LAN_IP, savedIp)
                putExtra(SyncSessionService.EXTRA_LAN_PORT, WakeCrypto.DEFAULT_LAN_PORT)
            }
            ContextCompat.startForegroundService(this, i)
        }
        autoConnectRunnable = task
        mainHandler.postDelayed(task, 1000L)
    }

    private fun requestAddQuickSettingsTile() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val sbm = getSystemService(android.app.StatusBarManager::class.java)
            if (sbm != null) {
                sbm.requestAddTileService(
                    android.content.ComponentName(this, SyncTileService::class.java),
                    "Meow",
                    android.graphics.drawable.Icon.createWithResource(this, R.drawable.ic_stat_meow),
                    mainExecutor
                ) { resultCode ->
                    val msg = when (resultCode) {
                        android.app.StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ADDED ->
                            "已将 Meow 快捷磁贴添加到下拉控制面板"
                        android.app.StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ALREADY_ADDED ->
                            "Meow 快捷磁贴已在下拉控制面板中"
                        android.app.StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_NOT_ADDED ->
                            "已取消添加快捷磁贴"
                        else -> "请在系统下拉控制面板编辑中添加「Meow」磁贴"
                    }
                    Toast.makeText(this, msg, Toast.LENGTH_SHORT).show()
                }
                return
            }
        }
        Toast.makeText(
            this,
            "请在系统下拉快捷面板点击编辑，将「Meow」磁贴拖入面板即可使用",
            Toast.LENGTH_LONG
        ).show()
    }

    private fun hasBluetoothPerms(): Boolean {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            ContextCompat.checkSelfPermission(this, Manifest.permission.BLUETOOTH_SCAN) == PackageManager.PERMISSION_GRANTED &&
                ContextCompat.checkSelfPermission(this, Manifest.permission.BLUETOOTH_CONNECT) == PackageManager.PERMISSION_GRANTED
        } else {
            ContextCompat.checkSelfPermission(this, Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED
        }
    }

    private fun hasNotificationListenerAccess(): Boolean {
        val enabled = Settings.Secure.getString(contentResolver, "enabled_notification_listeners") ?: return false
        return enabled.contains(packageName)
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

    private fun requestIgnoreBatteryOptimizationDialog() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            val intent = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS).apply {
                data = Uri.parse("package:$packageName")
            }
            val ok = runCatching { startActivity(intent); true }.getOrDefault(false)
            if (ok) return
        }
        openAppDetailsSettings()
    }

    private fun openAppDetailsSettings() {
        val intent = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS).apply {
            data = Uri.parse("package:$packageName")
        }
        runCatching { startActivity(intent) }.onFailure {
            openBatteryOptimizationSettings()
        }
    }

    private fun openBatteryOptimizationSettings() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            val ok = runCatching {
                startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
                true
            }.getOrDefault(false)
            if (ok) return
        }
        Toast.makeText(this, "请在系统设置 → 应用 → Meow → 电池 中设为「不受限制」", Toast.LENGTH_LONG).show()
    }

    private fun refreshBackgroundGuardUi() {
        val bgRestricted = isBackgroundRestricted()
        val ignoringOpt = isIgnoringBatteryOptimizations()
        when {
            bgRestricted -> {
                cardBackgroundGuard.visibility = View.VISIBLE
                cardBackgroundGuard.setCardBackgroundColor(Color.parseColor("#FEE2E2"))
                cardBackgroundGuard.strokeColor = Color.parseColor("#EF4444")
                tvBgGuardTitle.setTextColor(Color.parseColor("#991B1B"))
                tvBgGuardHint.setTextColor(Color.parseColor("#991B1B"))
                tvBgGuardTitle.text = "后台运行已被系统限制（切桌面数秒即断连）"
                tvBgGuardHint.text = "检测到系统已开启「后台受限」，退回桌面后系统会立即冻结连接且拦截蓝牙唤醒。请进入应用信息 → 电池 → 设为「不受限制」。"
                btnFixBattery.text = "前往应用信息设置"
                btnOpenAppInfo.text = "电池优化列表"
                tvBatteryStatus.text = "当前状态：后台受限（高风险，返回桌面数秒后会被系统冻结）。请进入应用信息 → 电池 → 设为「不受限制」。"
                btnSettingsBattery.text = "立即解除后台限制"
            }
            !ignoringOpt -> {
                cardBackgroundGuard.visibility = View.VISIBLE
                cardBackgroundGuard.setCardBackgroundColor(Color.parseColor("#FEF3C7"))
                cardBackgroundGuard.strokeColor = Color.parseColor("#F59E0B")
                tvBgGuardTitle.setTextColor(Color.parseColor("#92400E"))
                tvBgGuardHint.setTextColor(Color.parseColor("#92400E"))
                tvBgGuardTitle.text = "建议将 Meow 设为电池「不受限制」"
                tvBgGuardHint.text = "当前尚未加入电池优化白名单，长时间息屏或后台驻留时连接与自动唤醒可能不稳定。"
                btnFixBattery.text = "一键申请不受限制"
                btnOpenAppInfo.text = "应用电池设置"
                tvBatteryStatus.text = "当前状态：尚未加入电池优化白名单（息屏或后台保活可能不稳定）。"
                btnSettingsBattery.text = "一键申请电池不受限制"
            }
            else -> {
                cardBackgroundGuard.visibility = View.GONE
                tvBatteryStatus.text = "当前状态：已放行后台运行与电池优化，后台连接受系统保护。"
                btnSettingsBattery.text = "查看应用电池设置"
            }
        }
    }

    private fun sendTestNotification() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            requestBleAndNotifPerms()
            Toast.makeText(this, "请先授予通知权限后再发送测试通知", Toast.LENGTH_SHORT).show()
            return
        }

        testNotifSeq += 1
        val notifId = 2000 + testNotifSeq
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as android.app.NotificationManager
        nm.createNotificationChannel(
            android.app.NotificationChannel(
                TestNotificationReplyReceiver.CHANNEL_TEST_NOTIF,
                "Meow 测试通知",
                android.app.NotificationManager.IMPORTANCE_HIGH
            ).apply {
                description = "用于测试手机通知实时同步、桌面弹窗与远程回复"
            }
        )

        val replyIntent = Intent(this, TestNotificationReplyReceiver::class.java).apply {
            action = TestNotificationReplyReceiver.ACTION_TEST_REPLY
            putExtra(TestNotificationReplyReceiver.EXTRA_NOTIF_ID, notifId)
        }
        val piFlags = android.app.PendingIntent.FLAG_UPDATE_CURRENT or
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) android.app.PendingIntent.FLAG_MUTABLE else 0
        val replyPi = android.app.PendingIntent.getBroadcast(this, notifId, replyIntent, piFlags)

        val remoteInput = androidx.core.app.RemoteInput.Builder(TestNotificationReplyReceiver.KEY_TEST_REPLY)
            .setLabel("输入回复内容...")
            .build()
        val replyAction = androidx.core.app.NotificationCompat.Action.Builder(
            android.R.drawable.ic_menu_send,
            "回复",
            replyPi
        ).addRemoteInput(remoteInput).build()

        val timeStr = java.text.SimpleDateFormat("HH:mm:ss", java.util.Locale.US).format(java.util.Date())
        val extras = Bundle().apply {
            putBoolean("meow_allow_forward", true)
        }

        val notif = androidx.core.app.NotificationCompat.Builder(this, TestNotificationReplyReceiver.CHANNEL_TEST_NOTIF)
            .setSmallIcon(R.drawable.ic_stat_meow)
            .setContentTitle("Meow 测试通知 #$testNotifSeq")
            .setContentText("[$timeStr] 验证 Windows 弹窗提醒、未读状态、远程回复与同步清除功能")
            .setPriority(androidx.core.app.NotificationCompat.PRIORITY_HIGH)
            .setAutoCancel(true)
            .addAction(replyAction)
            .addExtras(extras)
            .build()

        nm.notify(notifId, notif)
        val listenerReady = MeowNotificationListenerService.isBound()
        if (!listenerReady && hasNotificationListenerAccess()) {
            MeowNotificationListenerService.requestBind(this)
        }
        val hint = if (PocState.lifecycleState.startsWith("ACTIVE") && PocState.notificationsMode != "OFF") {
            if (listenerReady) {
                "已发起测试通知 #$testNotifSeq，请查看 Windows 弹窗与界面提醒"
            } else {
                "已发起测试通知 #$testNotifSeq（通知监听正在重新绑定，请 1 秒后再试一次）"
            }
        } else {
            "已发起本机测试通知 #$testNotifSeq（当前未连接或通知同步已关闭）"
        }
        Toast.makeText(this, hint, Toast.LENGTH_SHORT).show()
    }

    private fun requestBleAndNotifPerms() {
        val perms = mutableListOf<String>()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            perms += Manifest.permission.BLUETOOTH_SCAN
            perms += Manifest.permission.BLUETOOTH_CONNECT
        } else {
            perms += Manifest.permission.ACCESS_FINE_LOCATION
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            perms += Manifest.permission.POST_NOTIFICATIONS
        }
        permLauncher.launch(perms.toTypedArray())
    }

    private fun refreshUi() {
        // 1. 权限提醒卡片：齐全后自动消失
        val btOk = hasBluetoothPerms()
        val notifOk = hasNotificationListenerAccess()
        cardPermissions.visibility = if (btOk && notifOk) View.GONE else View.VISIBLE
        btnGrantBt.visibility = if (btOk) View.GONE else View.VISIBLE
        btnGrantNotif.visibility = if (notifOk) View.GONE else View.VISIBLE
        refreshBackgroundGuardUi()

        // 2. Hero 状态卡片
        val isActive = PocState.lifecycleState.startsWith("ACTIVE")
        val peerName = PocState.peerDeviceName ?: "电脑"
        val dotDrawable = GradientDrawable().apply { shape = GradientDrawable.OVAL }

        when (PocState.lifecycleState) {
            "ACTIVE_LAN" -> {
                dotDrawable.setColor(Color.parseColor("#22C55E"))
                tvHeroTitle.text = "已连接到 $peerName"
                tvHeroSubtitle.text = "局域网高速直连 · AES-256-GCM 端到端加密"
                btnHeroAction.text = "暂停连接（退回省电待机）"
            }
            "ACTIVE_WIFI_DIRECT" -> {
                dotDrawable.setColor(Color.parseColor("#0EA5E9"))
                tvHeroTitle.text = "已连接到 $peerName"
                tvHeroSubtitle.text = "无线直连（Wi-Fi Direct） · 不影响移动网络上网"
                btnHeroAction.text = "暂停连接（退回省电待机）"
            }
            "ACTIVE_BLE" -> {
                dotDrawable.setColor(Color.parseColor("#F59E0B"))
                tvHeroTitle.text = "已连接到 $peerName"
                tvHeroSubtitle.text = "低功耗蓝牙加密通道 · 正在按需准备高速链路"
                btnHeroAction.text = "暂停连接（退回省电待机）"
            }
            "WAKING" -> {
                dotDrawable.setColor(Color.parseColor("#3B82F6"))
                tvHeroTitle.text = "正在建立加密连接..."
                tvHeroSubtitle.text = "已检测到电脑唤醒信号，正在完成安全握手"
                btnHeroAction.text = "取消连接"
            }
            "RECONNECTING" -> {
                dotDrawable.setColor(Color.parseColor("#F59E0B"))
                tvHeroTitle.text = "连接已断开，正在重连..."
                tvHeroSubtitle.text = "正在尝试恢复加密链路，若电脑已关闭将自动转入省电待机"
                btnHeroAction.text = "暂停并转入待机"
            }
            "HARDWARE_STANDBY" -> {
                dotDrawable.setColor(Color.parseColor("#3B82F6"))
                tvHeroTitle.text = "等待电脑自动唤醒"
                tvHeroSubtitle.text = "零后台省电待命中 · 打开电脑端 Meow 即自动连接"
                btnHeroAction.text = "立即连接电脑"
            }
            else -> {
                dotDrawable.setColor(Color.parseColor("#94A3B8"))
                tvHeroTitle.text = "待机已关闭"
                tvHeroSubtitle.text = "已停止所有后台监听 · 打开下方开关即可支持自动唤醒"
                btnHeroAction.text = "立即连接电脑"
            }
        }
        viewStatusDot.background = dotDrawable
        tvTopBadge.text = if (PocState.e2eeEstablished) "加密已就绪" else "端到端加密"

        // 3. 同步自动唤醒开关状态
        suppressSwitchEvent = true
        switchAutoWake.isChecked = isActive ||
            PocState.lifecycleState == "HARDWARE_STANDBY" ||
            PocState.lifecycleState == "WAKING" ||
            PocState.lifecycleState == "RECONNECTING"
        suppressSwitchEvent = false

        // 4. 同步剪贴板开关与策略摘要（双端实时保持一致）
        val notifStr = if (PocState.notificationsMode == "OFF") "已暂停" else "已开启（支持桌面回复）"
        val clipStr = when (PocState.clipboardMode) {
            "OFF" -> "已关闭"
            "AUTO_SESSION" -> "自动同步"
            else -> "按需同步"
        }
        suppressClipSwitchEvent = true
        switchClipboard.isChecked = PocState.clipboardMode != "OFF"
        suppressClipSwitchEvent = false
        tvClipSub.text = "当前：$clipStr · 修改实时同步回电脑端"

        val activeBg = Color.parseColor("#2563EB")
        val inactiveBg = Color.parseColor("#E2E8F0")
        val activeFg = Color.WHITE
        val inactiveFg = Color.parseColor("#475569")
        val styleModeBtn: (MaterialButton, Boolean) -> Unit = { btn, selected ->
            btn.setBackgroundColor(if (selected) activeBg else inactiveBg)
            btn.setTextColor(if (selected) activeFg else inactiveFg)
        }
        styleModeBtn(btnClipOff, PocState.clipboardMode == "OFF")
        styleModeBtn(btnClipOnDemand, PocState.clipboardMode == "ON_DEMAND")
        styleModeBtn(btnClipAuto, PocState.clipboardMode == "AUTO_SESSION")

        suppressIgnoreSysEvent = true
        switchIgnoreSystemNotifs.isChecked = PocState.ignoreSystemNotifications
        suppressIgnoreSysEvent = false
        if (prefs.getBoolean("ignore_sys_notifs", false) != PocState.ignoreSystemNotifications) {
            prefs.edit().putBoolean("ignore_sys_notifs", PocState.ignoreSystemNotifications).apply()
        }

        val sysFilterStr = if (PocState.ignoreSystemNotifications) " · 已过滤系统通知" else ""
        val listenerBindStr = if (MeowNotificationListenerService.isBound()) "已就绪" else "等待绑定"
        tvSyncSummary.text = "通知同步：$notifStr（监听:$listenerBindStr）$sysFilterStr\n剪贴板策略：$clipStr"

        // 5. 若最新拿到了 PC IP 则同步保存到偏好
        val latestIp = PocState.lastLanEndpoint?.substringBefore(":")
        if (!latestIp.isNullOrBlank() && latestIp != prefs.getString("pc_ip", "")) {
            prefs.edit().putString("pc_ip", latestIp).apply()
            if (!etPcIp.hasFocus()) {
                etPcIp.setText(latestIp)
            }
        }

        if (pageChat.visibility == View.VISIBLE) {
            renderTimeline(force = false)
        }
    }

    private fun appAvatarColor(name: String): Int {
        val palette = intArrayOf(
            Color.parseColor("#3B82F6"),
            Color.parseColor("#10B981"),
            Color.parseColor("#8B5CF6"),
            Color.parseColor("#F59E0B"),
            Color.parseColor("#EC4899"),
            Color.parseColor("#06B6D4")
        )
        var h = 0
        for (c in name) h += c.code
        return palette[kotlin.math.abs(h) % palette.size]
    }

    private fun renderTimeline(force: Boolean) {
        val ver = PocState.getTimelineVersion()
        if (!force && ver == lastRenderedTimelineVersion) return
        lastRenderedTimelineVersion = ver
        chatListContainer.removeAllViews()

        val list = PocState.getTimeline(includeNotifications = true)
        if (list.isEmpty()) {
            val empty = TextView(this).apply {
                text = "暂无互传消息与通知记录\n在下方输入多行内容或点「+ 文件」发往电脑\n手机通知也会以可展开概览出现在这里"
                gravity = Gravity.CENTER
                alpha = 0.6f
                setPadding(32, 140, 32, 32)
            }
            chatListContainer.addView(empty)
            return
        }

        val density = resources.displayMetrics.density
        val dp = { v: Int -> (v * density).toInt() }

        for (entry in list) {
            when (entry) {
                is TimelineEntry.Chat -> {
                    val item = entry.item
                    val row = LinearLayout(this).apply {
                        orientation = LinearLayout.HORIZONTAL
                        gravity = if (item.fromPhone) Gravity.END else Gravity.START
                        layoutParams = LinearLayout.LayoutParams(
                            LinearLayout.LayoutParams.MATCH_PARENT,
                            LinearLayout.LayoutParams.WRAP_CONTENT
                        ).apply { setMargins(0, dp(5), 0, dp(5)) }
                    }

                    val bubble = LinearLayout(this).apply {
                        orientation = LinearLayout.VERTICAL
                        setPadding(dp(14), dp(10), dp(14), dp(10))
                        background = GradientDrawable().apply {
                            cornerRadius = 16 * density
                            setColor(
                                if (item.fromPhone) Color.parseColor("#2563EB")
                                else Color.parseColor("#273043")
                            )
                        }
                        layoutParams = LinearLayout.LayoutParams(
                            LinearLayout.LayoutParams.WRAP_CONTENT,
                            LinearLayout.LayoutParams.WRAP_CONTENT
                        )
                    }

                    val prefix = if (item.isFile) "[文件] " else ""
                    val meta = TextView(this).apply {
                        text = "$prefix${item.sender} · ${item.time}"
                        textSize = 10.5f
                        setTextColor(Color.parseColor("#CBD5E1"))
                    }
                    val body = TextView(this).apply {
                        text = item.text
                        textSize = 14f
                        setTextColor(Color.WHITE)
                        setPadding(0, dp(3), 0, 0)
                    }
                    bubble.addView(meta)
                    bubble.addView(body)
                    row.addView(bubble)
                    chatListContainer.addView(row)
                }

                is TimelineEntry.Notif -> {
                    val n = entry.item
                    val expanded = expandedNotifKeys.contains(n.notifKey)

                    val card = LinearLayout(this).apply {
                        orientation = LinearLayout.VERTICAL
                        setPadding(dp(12), dp(10), dp(12), dp(10))
                        background = GradientDrawable().apply {
                            cornerRadius = 14 * density
                            setColor(
                                when {
                                    n.isDismissed -> Color.parseColor("#F1F5F9")
                                    !n.isRead -> Color.parseColor("#EFF6FF")
                                    else -> Color.parseColor("#F8FAFC")
                                }
                            )
                            setStroke(
                                dp(1),
                                if (!n.isRead) Color.parseColor("#60A5FA")
                                else Color.parseColor("#E2E8F0")
                            )
                        }
                        layoutParams = LinearLayout.LayoutParams(
                            LinearLayout.LayoutParams.MATCH_PARENT,
                            LinearLayout.LayoutParams.WRAP_CONTENT
                        ).apply { setMargins(0, dp(5), 0, dp(5)) }
                        isClickable = true
                        setOnClickListener {
                            if (expanded) expandedNotifKeys.remove(n.notifKey)
                            else expandedNotifKeys.add(n.notifKey)
                            renderTimeline(force = true)
                        }
                    }

                    // 紧凑概览头行
                    val topRow = LinearLayout(this).apply {
                        orientation = LinearLayout.HORIZONTAL
                        gravity = Gravity.CENTER_VERTICAL
                    }

                    val avatar = TextView(this).apply {
                        text = n.appName.take(1)
                        textSize = 11f
                        setTextColor(Color.WHITE)
                        gravity = Gravity.CENTER
                        background = GradientDrawable().apply {
                            shape = GradientDrawable.OVAL
                            setColor(appAvatarColor(n.appName))
                        }
                        layoutParams = LinearLayout.LayoutParams(dp(24), dp(24)).apply {
                            marginEnd = dp(8)
                        }
                    }
                    topRow.addView(avatar)

                    if (!n.isRead) {
                        val unreadDot = View(this).apply {
                            background = GradientDrawable().apply {
                                shape = GradientDrawable.OVAL
                                setColor(Color.parseColor("#2563EB"))
                            }
                            layoutParams = LinearLayout.LayoutParams(dp(7), dp(7)).apply {
                                marginEnd = dp(6)
                            }
                        }
                        topRow.addView(unreadDot)
                    }

                    val statusTag = when {
                        n.isDismissed -> " · 已清理"
                        n.isRead -> " · 已读"
                        else -> " · 未读"
                    }
                    val headerText = TextView(this).apply {
                        text = "通知 · ${n.appName}$statusTag"
                        textSize = 11.5f
                        setTextColor(
                            if (n.isDismissed) Color.parseColor("#64748B")
                            else Color.parseColor("#2563EB")
                        )
                        layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
                    }
                    topRow.addView(headerText)

                    val rightMeta = TextView(this).apply {
                        text = "${n.time} ${if (expanded) "收起" else "展开"}"
                        textSize = 10.5f
                        setTextColor(Color.parseColor("#64748B"))
                    }
                    topRow.addView(rightMeta)
                    card.addView(topRow)

                    // 摘要预览（未展开为单行概览，展开为完整标题+正文）
                    if (!expanded) {
                        val summaryRaw = when {
                            n.title.isBlank() -> n.text
                            n.text.isBlank() -> n.title
                            else -> "${n.title} — ${n.text}"
                        }.replace("\n", " ")
                        val preview = TextView(this).apply {
                            text = if (summaryRaw.length > 52) summaryRaw.take(52) + "…" else summaryRaw
                            textSize = 12.5f
                            maxLines = 1
                            setTextColor(
                                if (n.isDismissed) Color.parseColor("#64748B")
                                else Color.parseColor("#1E293B")
                            )
                            setPadding(0, dp(4), 0, 0)
                        }
                        card.addView(preview)
                    } else {
                        if (n.title.isNotBlank()) {
                            card.addView(TextView(this).apply {
                                text = n.title
                                textSize = 13.5f
                                setTypeface(null, android.graphics.Typeface.BOLD)
                                setTextColor(
                                    if (n.isDismissed) Color.parseColor("#475569")
                                    else Color.parseColor("#0F172A")
                                )
                                setPadding(0, dp(6), 0, 0)
                            })
                        }
                        if (n.text.isNotBlank()) {
                            card.addView(TextView(this).apply {
                                text = n.text
                                textSize = 13f
                                setTextColor(
                                    if (n.isDismissed) Color.parseColor("#64748B")
                                    else Color.parseColor("#334155")
                                )
                                setPadding(0, dp(4), 0, 0)
                            })
                        }

                        // 展开后的三操作按钮（浅色胶囊样式）：已读 / 清理 / 删除记录
                        val btnRow = LinearLayout(this).apply {
                            orientation = LinearLayout.HORIZONTAL
                            setPadding(0, dp(8), 0, 0)
                        }
                        val makeChip = { label: String, fg: Int, bg: Int, onClick: () -> Unit ->
                            TextView(this).apply {
                                text = label
                                textSize = 11.5f
                                setTextColor(fg)
                                setPadding(dp(10), dp(5), dp(10), dp(5))
                                background = GradientDrawable().apply {
                                    cornerRadius = 8 * density
                                    setColor(bg)
                                }
                                layoutParams = LinearLayout.LayoutParams(
                                    LinearLayout.LayoutParams.WRAP_CONTENT,
                                    LinearLayout.LayoutParams.WRAP_CONTENT
                                ).apply { marginEnd = dp(8) }
                                setOnClickListener { onClick() }
                            }
                        }

                        if (!n.isRead) {
                            btnRow.addView(makeChip("已读", Color.parseColor("#1D4ED8"), Color.parseColor("#DBEAFE")) {
                                PocState.markNotificationRead(n.notifKey)
                            })
                        }
                        if (!n.isDismissed && n.canDismiss) {
                            btnRow.addView(makeChip("清理", Color.parseColor("#1E293B"), Color.parseColor("#E2E8F0")) {
                                MeowNotificationListenerService.dismissNotification(n.notifKey)
                                Toast.makeText(this, "已清理手机通知并设为已读（记录已保留）", Toast.LENGTH_SHORT).show()
                            })
                        }
                        btnRow.addView(makeChip("删除记录", Color.parseColor("#DC2626"), Color.parseColor("#FEE2E2")) {
                            expandedNotifKeys.remove(n.notifKey)
                            PocState.deleteNotification(n.notifKey)
                        })
                        card.addView(btnRow)
                    }

                    chatListContainer.addView(card)
                }
            }
        }

        if (!force) {
            scrollChat.post { scrollChat.fullScroll(View.FOCUS_DOWN) }
        }
    }
}
