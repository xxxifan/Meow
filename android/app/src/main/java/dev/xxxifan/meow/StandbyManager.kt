package dev.xxxifan.meow

import android.annotation.SuppressLint
import android.app.PendingIntent
import android.bluetooth.BluetoothManager
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.content.Intent
import android.os.Build

object StandbyManager {
    private const val ACTION_BLE_WAKE = "dev.xxxifan.meow.ACTION_BLE_WAKE_V2"
    private const val REQ_CODE_BLE_WAKE = 20262

    private fun buildPendingIntent(context: Context): PendingIntent {
        val intent = Intent(context, WakeBroadcastReceiver::class.java).apply {
            action = ACTION_BLE_WAKE
        }
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
        return PendingIntent.getBroadcast(context, REQ_CODE_BLE_WAKE, intent, flags)
    }

    @SuppressLint("MissingPermission")
    fun enableHardwareStandby(context: Context): Boolean {
        val btMgr = context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager
        val scanner = btMgr?.adapter?.bluetoothLeScanner
        if (scanner == null) {
            PocState.log("[L1] 蓝牙未开启或设备不支持 BLE 扫描")
            return false
        }

        // 仅用 3 字节紧凑前缀匹配 CompanyId(0xFFFF) + "MW\x02"，确保高通/三星息屏硬件过滤 100% 命中
        val data = WakeCrypto.BLE_WAKE_MAGIC_V2.copyOf()
        val mask = byteArrayOf(0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte())

        val filter = ScanFilter.Builder()
            .setManufacturerData(WakeCrypto.BLE_COMPANY_ID, data, mask)
            .build()

        val settings = ScanSettings.Builder()
            .setScanMode(ScanSettings.SCAN_MODE_LOW_POWER)
            .setCallbackType(ScanSettings.CALLBACK_TYPE_ALL_MATCHES)
            .setMatchMode(ScanSettings.MATCH_MODE_AGGRESSIVE)
            .setNumOfMatches(ScanSettings.MATCH_NUM_MAX_ADVERTISEMENT)
            .build()

        return try {
            scanner.startScan(listOf(filter), settings, buildPendingIntent(context))
            PocState.updateState("HARDWARE_STANDBY", "NONE", false)
            SyncTileService.requestTileUpdate(context)
            PocState.log("[L1] 已注册系统硬件过滤唤醒 v2（可退后台，等 PC 唤醒）")
            true
        } catch (e: Exception) {
            PocState.log("[L1] 注册硬件唤醒失败: ${e.message}")
            false
        }
    }

    @SuppressLint("MissingPermission")
    fun disableHardwareStandby(context: Context, markDeepOff: Boolean) {
        val btMgr = context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager
        val scanner = btMgr?.adapter?.bluetoothLeScanner
        runCatching {
            scanner?.stopScan(buildPendingIntent(context))
        }
        if (markDeepOff) {
            PocState.updateState("DEEP_OFF", "NONE", false)
            SyncTileService.requestTileUpdate(context)
            PocState.log("[L2] 已彻底注销 BLE 硬件唤醒监听（DEEP_OFF）")
        }
    }
}
