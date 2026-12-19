package dev.poc.crosssync

import android.bluetooth.le.BluetoothLeScanner
import android.bluetooth.le.ScanResult
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.content.ContextCompat

class WakeBroadcastReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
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
            StandbyManager.disableHardwareStandby(context, markDeepOff = false)

            val svcIntent = Intent(context, SyncSessionService::class.java).apply {
                action = SyncSessionService.ACTION_START_FROM_WAKE
                putExtra(SyncSessionService.EXTRA_LAN_IP, parsed.lanIp)
                putExtra(SyncSessionService.EXTRA_LAN_PORT, parsed.lanPort)
            }
            ContextCompat.startForegroundService(context, svcIntent)
            break
        }
    }
}
