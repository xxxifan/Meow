package dev.xxxifan.meow

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import androidx.core.content.ContextCompat

class SyncTileService : TileService() {

    companion object {
        fun requestTileUpdate(context: Context) {
            runCatching {
                requestListeningState(
                    context.applicationContext,
                    ComponentName(context.applicationContext, SyncTileService::class.java)
                )
            }
        }
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private val stateListener: () -> Unit = {
        mainHandler.post { refreshTile() }
    }

    override fun onStartListening() {
        super.onStartListening()
        PocState.initLogging(applicationContext)
        PocState.addListener(stateListener)
        refreshTile()
    }

    override fun onStopListening() {
        PocState.removeListener(stateListener)
        super.onStopListening()
    }

    override fun onClick() {
        super.onClick()
        PocState.initLogging(applicationContext)
        val prefs = getSharedPreferences("meow_prefs", Context.MODE_PRIVATE)
        PocState.ignoreSystemNotifications = prefs.getBoolean("ignore_sys_notifs", false)

        val state = PocState.lifecycleState
        val isBusyOrActive = state.startsWith("ACTIVE") ||
            state == "WAKING" ||
            state == "RECONNECTING"

        if (isBusyOrActive) {
            PocState.log("[磁贴] 用户点击快捷磁贴 -> 暂停并断开连接")
            val autoWake = prefs.getBoolean("auto_wake", true)
            val stopIntent = Intent(this, SyncSessionService::class.java).apply {
                action = if (autoWake) {
                    SyncSessionService.ACTION_STOP_TO_STANDBY
                } else {
                    SyncSessionService.ACTION_STOP_TO_DEEP_OFF
                }
            }
            runCatching { startService(stopIntent) }.onFailure {
                // 若服务未运行则直接更新本地待机状态
                if (autoWake) {
                    StandbyManager.enableHardwareStandby(this)
                } else {
                    StandbyManager.disableHardwareStandby(this, markDeepOff = true)
                }
            }
        } else {
            val savedIp = PocState.lastLanEndpoint?.substringBefore(":")?.takeIf { it.isNotBlank() }
                ?: prefs.getString("pc_ip", "")?.trim().orEmpty()
            PocState.log(
                "[磁贴] 用户点击快捷磁贴 -> 后台无界面拉起服务并连接 (${if (savedIp.isNotEmpty()) "优先LAN:$savedIp" else "BLE自动发现"})"
            )
            PocState.updateState("WAKING", "NONE", false)
            val startIntent = Intent(this, SyncSessionService::class.java).apply {
                if (savedIp.isNotEmpty()) {
                    action = SyncSessionService.ACTION_CONNECT_LAN_MANUAL
                    putExtra(SyncSessionService.EXTRA_LAN_IP, savedIp)
                    putExtra(SyncSessionService.EXTRA_LAN_PORT, WakeCrypto.DEFAULT_LAN_PORT)
                } else {
                    action = SyncSessionService.ACTION_CONNECT_BLE_WFD
                }
            }
            runCatching {
                ContextCompat.startForegroundService(this, startIntent)
            }.onFailure { e ->
                PocState.log("[磁贴] 启动连接服务失败 (${e.javaClass.simpleName}: ${e.message})")
                PocState.updateState(
                    if (prefs.getBoolean("auto_wake", true)) "HARDWARE_STANDBY" else "DEEP_OFF",
                    "NONE",
                    false
                )
            }
        }
        refreshTile()
    }

    private fun refreshTile() {
        val tile = qsTile ?: return
        val state = PocState.lifecycleState
        val isActiveOrConnecting = state.startsWith("ACTIVE") ||
            state == "WAKING" ||
            state == "RECONNECTING"

        tile.state = if (isActiveOrConnecting) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            tile.label = "Meow"
            tile.subtitle = when (state) {
                "ACTIVE_LAN" -> "已连接 · 局域网"
                "ACTIVE_WIFI_DIRECT" -> "已连接 · 无线直连"
                "ACTIVE_BLE" -> "已连接 · 蓝牙"
                "WAKING" -> "正在连接…"
                "RECONNECTING" -> "断开 · 重连中"
                "HARDWARE_STANDBY" -> "待命中"
                else -> "未连接"
            }
        } else {
            tile.label = when (state) {
                "ACTIVE_LAN" -> "Meow(LAN)"
                "ACTIVE_WIFI_DIRECT" -> "Meow(直连)"
                "ACTIVE_BLE" -> "Meow(BLE)"
                "WAKING" -> "Meow(连接中)"
                "RECONNECTING" -> "Meow(重连中)"
                "HARDWARE_STANDBY" -> "Meow(待命)"
                else -> "Meow"
            }
        }
        tile.updateTile()
    }
}
