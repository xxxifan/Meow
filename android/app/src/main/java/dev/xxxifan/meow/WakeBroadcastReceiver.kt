package dev.xxxifan.meow

import android.app.ActivityManager
import android.bluetooth.le.BluetoothLeScanner
import android.bluetooth.le.ScanResult
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.content.ContextCompat

class WakeBroadcastReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        PocState.initLogging(context.applicationContext)
        val results: ArrayList<ScanResult>? =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                intent.getParcelableArrayListExtra(
                    BluetoothLeScanner.EXTRA_LIST_SCAN_RESULT,
                    ScanResult::class.java
                )
            } else {
                @Suppress("DEPRECATION")
                intent.getParcelableArrayListExtra(BluetoothLeScanner.EXTRA_LIST_SCAN_RESULT)
            }

        if (results.isNullOrEmpty()) return

        if (PocState.lifecycleState == "ACTIVE_LAN" ||
            PocState.lifecycleState == "ACTIVE_WIFI_DIRECT" ||
            PocState.lifecycleState == "ACTIVE_BLE" ||
            PocState.lifecycleState == "WAKING"
        ) {
            return
        }

        for (res in results) {
            val mfg = res.scanRecord?.getManufacturerSpecificData(WakeCrypto.BLE_COMPANY_ID)
                ?: continue
            val parsed = WakeCrypto.parseWakePayloadV2(mfg) ?: continue

            PocState.log(
                "[Wake v2] 蓝牙芯片硬件唤醒命中！tag=${parsed.tagHex} | PC_LAN=${parsed.lanIp ?: "无"}:${parsed.lanPort}"
            )
            // 息屏唤醒时短暂持有一把 15s 自动超时的 CPU WakeLock（绝不亮屏），防止建连中途 CPU 立刻睡去
            SyncSessionService.acquireShortWakeLock(context, 15_000L)
            PocState.updateState("WAKING", "NONE", false)

            val svcIntent = Intent(context, SyncSessionService::class.java).apply {
                action = SyncSessionService.ACTION_START_FROM_WAKE
                putExtra(SyncSessionService.EXTRA_LAN_IP, parsed.lanIp)
                putExtra(SyncSessionService.EXTRA_LAN_PORT, parsed.lanPort)
            }
            val started = try {
                ContextCompat.startForegroundService(context, svcIntent)
                true
            } catch (e: Exception) {
                val bgRestricted = Build.VERSION.SDK_INT >= Build.VERSION_CODES.P &&
                    (context.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager)?.isBackgroundRestricted == true
                val hint = if (bgRestricted) "（系统已设为「后台受限」，请在应用电池设置中改为「不受限制」）" else ""
                PocState.log("[Wake v2] 后台前台服务启动受限 (${e.javaClass.simpleName})$hint，尝试普通服务降级...")
                try {
                    context.startService(svcIntent)
                    true
                } catch (e2: Exception) {
                    PocState.log("[Wake v2] 系统禁止后台拉起服务 (${e2.javaClass.simpleName})$hint，保留 L1 待命不崩溃")
                    SyncSessionService.releaseShortWakeLock()
                    StandbyManager.enableHardwareStandby(context)
                    false
                }
            }
            if (started) {
                StandbyManager.disableHardwareStandby(context, markDeepOff = false)
            }
            break
        }
    }
}
