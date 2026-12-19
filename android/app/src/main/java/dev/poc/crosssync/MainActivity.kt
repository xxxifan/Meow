package dev.poc.crosssync

import android.Manifest
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat

class MainActivity : AppCompatActivity() {

    private lateinit var statusView: TextView
    private lateinit var logView: TextView
    private lateinit var ipInput: EditText
    private lateinit var chatInput: EditText

    private val permLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) { result ->
        PocState.log("[权限] 授权结果: $result")
    }

    private val stateListener: () -> Unit = {
        runOnUiThread { refreshUi() }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(32, 28, 32, 28)
        }

        statusView = TextView(this).apply {
            textSize = 14f
            setPadding(0, 0, 0, 16)
        }
        root.addView(statusView)

        ipInput = EditText(this).apply {
            hint = "PC 局域网 IP（默认 192.168.1.51）"
            setText("192.168.1.51")
        }
        root.addView(ipInput)

        fun addButton(label: String, onClick: () -> Unit) {
            val btn = Button(this).apply {
                text = label
                setOnClickListener { onClick() }
            }
            root.addView(btn)
        }

        addButton("1. 申请蓝牙与通知权限") { requestNeededPermissions() }
        addButton("2. 开启“通知使用权”") {
            startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
        }
        addButton("3. 进入 L1 硬件待命（退后台，等 PC BLE 唤醒）") {
            StandbyManager.enableHardwareStandby(this)
        }
        addButton("4. 立即连接（同局域网直连 / 非同网自动 Wi-Fi Direct）") {
            val ip = ipInput.text.toString().trim()
            val i = Intent(this, SyncSessionService::class.java).apply {
                action = if (ip.isNotEmpty()) {
                    SyncSessionService.ACTION_CONNECT_LAN_MANUAL
                } else {
                    SyncSessionService.ACTION_CONNECT_BLE_WFD
                }
                putExtra(SyncSessionService.EXTRA_LAN_IP, ip)
                putExtra(SyncSessionService.EXTRA_LAN_PORT, WakeCrypto.DEFAULT_LAN_PORT)
            }
            ContextCompat.startForegroundService(this, i)
        }
        addButton("5. 强制测试 BLE -> Wi-Fi Direct 离线直连") {
            val i = Intent(this, SyncSessionService::class.java).apply {
                action = SyncSessionService.ACTION_CONNECT_BLE_WFD
            }
            ContextCompat.startForegroundService(this, i)
        }
        addButton("6. 按需发送当前剪贴板到 PC") {
            startService(Intent(this, SyncSessionService::class.java).apply {
                action = SyncSessionService.ACTION_PUSH_CLIPBOARD
            })
        }

        val chatRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        chatInput = EditText(this).apply {
            hint = "输入加密消息发往 PC..."
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        }
        val sendBtn = Button(this).apply {
            text = "发送"
            setOnClickListener {
                val txt = chatInput.text.toString().trim()
                if (txt.isNotEmpty()) {
                    chatInput.setText("")
                    startService(Intent(this@MainActivity, SyncSessionService::class.java).apply {
                        action = SyncSessionService.ACTION_SEND_CHAT
                        putExtra(SyncSessionService.EXTRA_CHAT_TEXT, txt)
                    })
                }
            }
        }
        chatRow.addView(chatInput)
        chatRow.addView(sendBtn)
        root.addView(chatRow)

        addButton("7. 彻底关闭（L2 DEEP_OFF，注销一切后台）") {
            startService(Intent(this, SyncSessionService::class.java).apply {
                action = SyncSessionService.ACTION_STOP_TO_DEEP_OFF
            })
            StandbyManager.disableHardwareStandby(this, markDeepOff = true)
            CrossSyncNotificationListenerService.requestUnbindIfBound()
        }

        val scroll = ScrollView(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
        }
        logView = TextView(this).apply {
            textSize = 11.5f
            setPadding(0, 12, 0, 12)
        }
        scroll.addView(logView)
        root.addView(scroll)

        setContentView(root)
        PocState.addListener(stateListener)
        PocState.log("CrossSync PoC v2 (E2EE + Wi-Fi Direct) 已启动 | tag=${WakeCrypto.currentRollingTagHex()}")
        refreshUi()
    }

    override fun onDestroy() {
        PocState.removeListener(stateListener)
        super.onDestroy()
    }

    private fun requestNeededPermissions() {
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
        statusView.text = buildString {
            appendLine("当前休眠层级 : ${PocState.lifecycleState}")
            appendLine("活跃传输通道 : ${PocState.activeTransport} | 加密=${if (PocState.e2eeEstablished) "🔒 AES-256-GCM" else "未握手"}")
            append("按需开关     : 通知=${PocState.notificationsMode} | 剪贴板=${PocState.clipboardMode}")
        }
        logView.text = PocState.getLogsText()
    }
}
