package dev.poc.crosssync

import android.annotation.SuppressLint
import android.app.PendingIntent
import android.bluetooth.BluetoothManager
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.content.Intent
import android.os.Build

object StandbyManager {
    private const val ACTION_BLE_WAKE = "dev.poc.crosssync.ACTION_BLE_WAKE_V2"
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

        // 按 CompanyId(0xFFFF) + 魔数前缀 "CS\x02" 做蓝牙芯片级硬件过滤
        val data = ByteArray(17)
        val mask = ByteArray(17)
        System.arraycopy(WakeCrypto.BLE_WAKE_MAGIC_V2, 0, data, 0, 3)
        mask[0] = 0xFF.toByte()
        mask[1] = 0xFF.toByte()
        mask[2] = 0xFF.toByte()

        val filter = ScanFilter.Builder()
            .setManufacturerData(WakeCrypto.BLE_COMPANY_ID, data, mask)
            .build()

        val settings = ScanSettings.Builder()
            .setScanMode(ScanSettings.SCAN_MODE_LOW_POWER)
            .setCallbackType(ScanSettings.CALLBACK_TYPE_ALL_MATCHES)
            .build()

        return try {
            scanner.startScan(listOf(filter), settings, buildPendingIntent(context))
            PocState.updateState("HARDWARE_STANDBY", "NONE", false)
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
            PocState.log("[L2] 已彻底注销 BLE 硬件唤醒监听（DEEP_OFF）")
        }
    }
}
