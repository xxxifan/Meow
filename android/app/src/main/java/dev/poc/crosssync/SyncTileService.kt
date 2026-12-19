package dev.poc.crosssync

import android.content.Intent
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import androidx.core.content.ContextCompat

class SyncTileService : TileService() {

    override fun onStartListening() {
        super.onStartListening()
        refreshTile()
    }

    override fun onClick() {
        super.onClick()
        if (PocState.lifecycleState.startsWith("ACTIVE")) {
            val stopIntent = Intent(this, SyncSessionService::class.java).apply {
                action = SyncSessionService.ACTION_STOP_TO_STANDBY
            }
            startService(stopIntent)
        } else {
            val lastIp = PocState.lastLanEndpoint?.substringBefore(":")
            val i = Intent(this, SyncSessionService::class.java).apply {
                if (!lastIp.isNullOrBlank()) {
                    action = SyncSessionService.ACTION_CONNECT_LAN_MANUAL
                    putExtra(SyncSessionService.EXTRA_LAN_IP, lastIp)
                } else {
                    action = SyncSessionService.ACTION_CONNECT_BLE_WFD
                }
            }
            ContextCompat.startForegroundService(this, i)
        }
        refreshTile()
    }

    private fun refreshTile() {
        val tile = qsTile ?: return
        tile.state = if (PocState.lifecycleState.startsWith("ACTIVE")) {
            Tile.STATE_ACTIVE
        } else {
            Tile.STATE_INACTIVE
        }
        tile.label = when (PocState.lifecycleState) {
            "ACTIVE_LAN" -> "互联(LAN)"
            "ACTIVE_WIFI_DIRECT" -> "互联(直连)"
            "ACTIVE_BLE" -> "互联(BLE)"
            "HARDWARE_STANDBY" -> "互联(L1待命)"
            else -> "互联(已关)"
        }
        tile.updateTile()
    }
}
