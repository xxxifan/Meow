package dev.poc.crosssync

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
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

    private lateinit var viewStatusDot: View
    private lateinit var tvHeroTitle: TextView
    private lateinit var tvHeroSubtitle: TextView
    private lateinit var btnHeroAction: MaterialButton
    private lateinit var switchAutoWake: MaterialSwitch
    private lateinit var tvSyncSummary: TextView

    private lateinit var scrollChat: ScrollView
    private lateinit var chatListContainer: LinearLayout
    private lateinit var etChatInput: EditText

    private lateinit var etPcIp: EditText

    private var suppressSwitchEvent = false
    private var lastRenderedChatCount = -1
    private var isForegroundResumed = false
    private val mainHandler = android.os.Handler(android.os.Looper.getMainLooper())
    private var autoConnectRunnable: Runnable? = null

    private val prefs by lazy { getSharedPreferences("crosssync_prefs", Context.MODE_PRIVATE) }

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
        setContentView(R.layout.activity_main)

        tvTopBadge = findViewById(R.id.tvTopBadge)
        pageHome = findViewById(R.id.pageHome)
        pageChat = findViewById(R.id.pageChat)
        pageSettings = findViewById(R.id.pageSettings)

        cardPermissions = findViewById(R.id.cardPermissions)
        btnGrantBt = findViewById(R.id.btnGrantBt)
        btnGrantNotif = findViewById(R.id.btnGrantNotif)

        viewStatusDot = findViewById(R.id.viewStatusDot)
        tvHeroTitle = findViewById(R.id.tvHeroTitle)
        tvHeroSubtitle = findViewById(R.id.tvHeroSubtitle)
        btnHeroAction = findViewById(R.id.btnHeroAction)
        switchAutoWake = findViewById(R.id.switchAutoWake)
        tvSyncSummary = findViewById(R.id.tvSyncSummary)

        scrollChat = findViewById(R.id.scrollChat)
        chatListContainer = findViewById(R.id.chatListContainer)
        etChatInput = findViewById(R.id.etChatInput)
        etPcIp = findViewById(R.id.etPcIp)

        etPcIp.setText(prefs.getString("pc_ip", "192.168.1.51"))

        // 底部三栏切换
        val bottomNav = findViewById<BottomNavigationView>(R.id.bottomNav)
        bottomNav.setOnItemSelectedListener { item ->
            pageHome.visibility = if (item.itemId == R.id.nav_home) View.VISIBLE else View.GONE
            pageChat.visibility = if (item.itemId == R.id.nav_chat) View.VISIBLE else View.GONE
            pageSettings.visibility = if (item.itemId == R.id.nav_settings) View.VISIBLE else View.GONE
            if (item.itemId == R.id.nav_chat) {
                renderChatBubbles(force = true)
            }
            true
        }

        // 智能权限引导按钮
        btnGrantBt.setOnClickListener { requestBleAndNotifPerms() }
        btnGrantNotif.setOnClickListener {
            startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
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
                val savedIp = prefs.getString("pc_ip", "192.168.1.51")?.trim().orEmpty()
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
                CrossSyncNotificationListenerService.requestUnbindIfBound()
                Toast.makeText(this, "已彻底关闭自动待机", Toast.LENGTH_SHORT).show()
            }
            refreshUi()
        }

        // 首页快捷卡片
        findViewById<View>(R.id.cardQuickClip).setOnClickListener {
            if (!PocState.lifecycleState.startsWith("ACTIVE")) {
                Toast.makeText(this, "请先连接电脑", Toast.LENGTH_SHORT).show()
                return@setOnClickListener
            }
            startService(Intent(this, SyncSessionService::class.java).apply {
                action = SyncSessionService.ACTION_PUSH_CLIPBOARD
            })
            Toast.makeText(this, "已发送当前剪贴板到电脑", Toast.LENGTH_SHORT).show()
        }

        findViewById<View>(R.id.cardQuickFile).setOnClickListener {
            filePicker.launch(arrayOf("*/*"))
        }

        // 消息与文件页发送操作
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
        if (!hasBluetoothPerms()) return
        val disconnected = PocState.lifecycleState == "HARDWARE_STANDBY" ||
            PocState.lifecycleState == "DEEP_OFF"
        if (!disconnected) return

        val task = Runnable {
            if (!isForegroundResumed || isFinishing) return@Runnable
            val stillDisconnected = PocState.lifecycleState == "HARDWARE_STANDBY" ||
                PocState.lifecycleState == "DEEP_OFF"
            if (!stillDisconnected) return@Runnable

            val savedIp = prefs.getString("pc_ip", "192.168.1.51")?.trim().orEmpty()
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
                tvHeroSubtitle.text = "零后台省电待命中 · 打开电脑端 CrossSync 即自动连接"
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

        // 4. 同步策略摘要
        val notifStr = if (PocState.notificationsMode == "OFF") "已暂停" else "已开启（支持桌面回复）"
        val clipStr = when (PocState.clipboardMode) {
            "OFF" -> "已关闭"
            "AUTO_SESSION" -> "临时自动同步"
            else -> "按需同步"
        }
        tvSyncSummary.text = "通知同步：$notifStr\n剪贴板策略：$clipStr"

        // 5. 若最新拿到了 PC IP 则同步保存到偏好
        val latestIp = PocState.lastLanEndpoint?.substringBefore(":")
        if (!latestIp.isNullOrBlank() && latestIp != prefs.getString("pc_ip", "")) {
            prefs.edit().putString("pc_ip", latestIp).apply()
            if (!etPcIp.hasFocus()) {
                etPcIp.setText(latestIp)
            }
        }

        if (pageChat.visibility == View.VISIBLE) {
            renderChatBubbles(force = false)
        }
    }

    private fun renderChatBubbles(force: Boolean) {
        val list = PocState.getChats()
        if (!force && list.size == lastRenderedChatCount) return
        lastRenderedChatCount = list.size
        chatListContainer.removeAllViews()

        if (list.isEmpty()) {
            val empty = TextView(this).apply {
                text = "暂无互传消息\n在下方输入文字或点「+ 文件」发送图片和文档到电脑"
                gravity = Gravity.CENTER
                alpha = 0.6f
                setPadding(32, 160, 32, 32)
            }
            chatListContainer.addView(empty)
            return
        }

        val density = resources.displayMetrics.density
        val padH = (14 * density).toInt()
        val padV = (10 * density).toInt()
        val marginV = (6 * density).toInt()

        for (item in list) {
            val row = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = if (item.fromPhone) Gravity.END else Gravity.START
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT
                ).apply { setMargins(0, marginV, 0, marginV) }
            }

            val bubble = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(padH, padV, padH, padV)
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

            val meta = TextView(this).apply {
                text = "${item.sender} · ${item.time}"
                textSize = 10.5f
                setTextColor(Color.parseColor("#CBD5E1"))
            }
            val body = TextView(this).apply {
                text = item.text
                textSize = 14f
                setTextColor(Color.WHITE)
                setPadding(0, (3 * density).toInt(), 0, 0)
            }
            bubble.addView(meta)
            bubble.addView(body)
            row.addView(bubble)
            chatListContainer.addView(row)
        }

        scrollChat.post { scrollChat.fullScroll(View.FOCUS_DOWN) }
    }
}
