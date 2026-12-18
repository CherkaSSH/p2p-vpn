package tech.p2pvpn

import android.app.PendingIntent
import android.content.Intent
import android.net.VpnService
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import tech.p2pvpn.data.ProfileRepository
import tech.p2pvpn.data.VpnPhase
import java.io.File

class MeshTileService : TileService() {
    override fun onStartListening() {
        super.onStartListening()
        syncTile()
    }

    override fun onClick() {
        super.onClick()
        val snap = MeshVpnService.snapshot()
        if (snap.phase == VpnPhase.Running || snap.phase == VpnPhase.Starting) {
            MeshVpnService.disconnect(this)
            syncTile()
            return
        }
        if (snap.phase == VpnPhase.Stopping) return

        val prefs = getSharedPreferences(ProfileRepository.PREFS_NAME, MODE_PRIVATE)
        val selectedId = prefs.getString(ProfileRepository.KEY_SELECTED, null)
        val configured = selectedId != null && File(File(noBackupFilesDir, selectedId), "config.toml").isFile

        if (!configured) {
            openApp(autoConnect = false)
            return
        }

        val consent = runCatching { VpnService.prepare(this) }.getOrNull()
        if (consent != null) {
            openApp(autoConnect = true)
            return
        }

        MeshVpnService.connect(this, selectedId)
        syncTile()
    }

    private fun openApp(autoConnect: Boolean) {
        val intent = Intent(this, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .putExtra(MainActivity.EXTRA_AUTO_CONNECT, autoConnect)
        if (Build.VERSION.SDK_INT >= 34) {
            val pi = PendingIntent.getActivity(
                this,
                1001,
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            startActivityAndCollapse(pi)
        } else {
            @Suppress("DEPRECATION")
            startActivityAndCollapse(intent)
        }
    }

    private fun syncTile() {
        val tile = qsTile ?: return
        val snap = MeshVpnService.snapshot()
        val prefs = getSharedPreferences(ProfileRepository.PREFS_NAME, MODE_PRIVATE)
        val activeId = snap.profileId ?: prefs.getString(ProfileRepository.KEY_SELECTED, null)
        val profileName = activeId?.let { prefs.getString("$it.name", null) }
        val configured = activeId != null && File(File(noBackupFilesDir, activeId), "config.toml").isFile

        tile.label = profileName?.takeIf { it.isNotBlank() } ?: getString(R.string.app_name)
        when (snap.phase) {
            VpnPhase.Running -> {
                tile.state = Tile.STATE_ACTIVE
                val peers = snap.status?.connectedPeerCount ?: 0
                setSubtitle(
                    tile,
                    if (peers > 0) "${getString(R.string.tile_active)} · $peers" else getString(R.string.tile_active),
                )
            }
            VpnPhase.Starting -> {
                tile.state = Tile.STATE_ACTIVE
                setSubtitle(tile, getString(R.string.tile_starting))
            }
            VpnPhase.Stopping -> {
                tile.state = Tile.STATE_INACTIVE
                setSubtitle(tile, getString(R.string.tile_stopping))
            }
            VpnPhase.Stopped, VpnPhase.Failed -> {
                tile.state = if (configured) Tile.STATE_INACTIVE else Tile.STATE_UNAVAILABLE
                setSubtitle(tile, getString(if (configured) R.string.tile_inactive else R.string.tile_no_profile))
            }
        }
        tile.updateTile()
    }

    private fun setSubtitle(tile: Tile, subtitle: String) {
        if (Build.VERSION.SDK_INT >= 29) {
            tile.subtitle = subtitle
        }
    }
}
