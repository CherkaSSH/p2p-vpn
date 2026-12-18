package tech.p2pvpn

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.drawable.Icon
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.VpnService
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.SystemClock
import android.service.quicksettings.TileService
import android.system.OsConstants
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONException
import tech.p2pvpn.data.DaemonStatus
import tech.p2pvpn.data.ProfileRepository
import tech.p2pvpn.data.VpnPhase
import tech.p2pvpn.data.VpnSnapshot
import java.io.File
import java.io.IOException

class MeshVpnService : VpnService() {
    companion object {
        private const val CHANNEL = "vpn"
        private const val NOTIFICATION_ID = 1
        private const val EXTRA_PROFILE = "profile"
        private const val ACTION_DISCONNECT = "tech.p2pvpn.DISCONNECT"

        private val mutableState = MutableStateFlow(VpnSnapshot())
        val state: StateFlow<VpnSnapshot> = mutableState.asStateFlow()

        fun snapshot(): VpnSnapshot = mutableState.value

        fun connect(context: Context, profileId: String) {
            val cur = mutableState.value
            if (cur.profileId != null) return
            publish(context, VpnSnapshot(profileId = profileId, phase = VpnPhase.Starting))
            try {
                context.startForegroundService(
                    Intent(context, MeshVpnService::class.java).putExtra(EXTRA_PROFILE, profileId)
                )
            } catch (_: IllegalStateException) {
                publish(
                    context,
                    VpnSnapshot(phase = VpnPhase.Failed, error = context.getString(R.string.vpn_launch_failed)),
                )
            } catch (_: SecurityException) {
                publish(
                    context,
                    VpnSnapshot(phase = VpnPhase.Failed, error = context.getString(R.string.vpn_launch_failed)),
                )
            }
        }

        fun disconnect(context: Context) {
            val cur = mutableState.value
            if (cur.profileId == null || cur.phase == VpnPhase.Stopping) return
            publish(
                context,
                VpnSnapshot(profileId = cur.profileId, phase = VpnPhase.Stopping),
            )
            runCatching { context.startService(stopIntent(context)) }
        }

        private fun stopIntent(context: Context): Intent =
            Intent(context, MeshVpnService::class.java).setAction(ACTION_DISCONNECT)

        private fun publish(context: Context, next: VpnSnapshot) {
            val prev = mutableState.value
            mutableState.value = next
            if (prev.phase != next.phase || prev.profileId != next.profileId ||
                prev.status?.connectedPeerCount != next.status?.connectedPeerCount
            ) {
                runCatching {
                    TileService.requestListeningState(
                        context.applicationContext,
                        ComponentName(context.applicationContext, MeshTileService::class.java),
                    )
                }
            }
        }
    }

    private val main = Handler(Looper.getMainLooper())
    private val thread = HandlerThread("mesh-vpn")
    private lateinit var worker: Handler
    private var active = false
    private var closing = false
    private lateinit var openApp: PendingIntent

    // Worker-owned native resources and telemetry state
    private var multicast: WifiManager.MulticastLock? = null
    private var connectivity: ConnectivityManager? = null
    private var engineStarted = false
    private var activeName: String = ""
    private var connectedSinceMs: Long = 0L
    private var lastSampleElapsedMs: Long = 0L
    private var lastTxBytes: Long = 0L
    private var lastRxBytes: Long = 0L
    private var lastNotifiedPeers: Int = -1
    private var lastNotifiedIp: String = ""

    private val poll = Runnable { readStatus(forceNotify = false) }

    private val networks = object : ConnectivityManager.NetworkCallback() {
        override fun onLinkPropertiesChanged(network: android.net.Network, properties: LinkProperties) {
            networkChanged()
        }

        override fun onLost(network: android.net.Network) {
            networkChanged()
        }

        private fun networkChanged() {
            if (!engineStarted) return
            try {
                MeshEngine.notifyNetworkChanged()
            } catch (e: IllegalArgumentException) {
                fail(e.message)
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        thread.start()
        worker = Handler(thread.looper)
        openApp = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE,
        )
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, getString(R.string.vpn_channel), NotificationManager.IMPORTANCE_LOW)
        )
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_DISCONNECT) {
            if (active) stop(null) else stopSelf()
            return START_NOT_STICKY
        }

        var profileId = intent?.getStringExtra(EXTRA_PROFILE)
        // Android Always-On VPN launches VpnService with action VpnService.SERVICE_INTERFACE and no extras.
        if (profileId == null) {
            val prefs = getSharedPreferences(ProfileRepository.PREFS_NAME, MODE_PRIVATE)
            val savedId = prefs.getString(ProfileRepository.KEY_SELECTED, null)
            if (savedId != null && File(File(noBackupFilesDir, savedId), "config.toml").isFile) {
                profileId = savedId
            }
        }

        if (profileId == null) {
            if (active) stop(null) else stopSelf()
            return START_NOT_STICKY
        }

        if (!active) {
            active = true
            if (mutableState.value.profileId == null) {
                publish(this, VpnSnapshot(profileId = profileId, phase = VpnPhase.Starting))
            }
            if (foreground(getString(R.string.vpn_starting), null)) {
                if (mutableState.value.phase == VpnPhase.Stopping) {
                    stop(null)
                } else {
                    val id = profileId
                    worker.post { startTunnel(id) }
                }
            }
        }
        return START_NOT_STICKY
    }

    private fun foreground(title: String, text: String?): Boolean {
        val disconnectIntent = PendingIntent.getService(
            this,
            0,
            stopIntent(this),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val notification = Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_status)
            .setContentTitle(title)
            .setContentText(text)
            .setCategory(Notification.CATEGORY_SERVICE)
            .setContentIntent(openApp)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .addAction(
                Notification.Action.Builder(
                    Icon.createWithResource(this, android.R.drawable.ic_menu_close_clear_cancel),
                    getString(R.string.vpn_stop),
                    disconnectIntent,
                ).build()
            )
        if (Build.VERSION.SDK_INT >= 31) {
            notification.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
        }
        return try {
            startForeground(NOTIFICATION_ID, notification.build())
            true
        } catch (_: IllegalStateException) {
            stop(getString(R.string.vpn_launch_failed))
            false
        } catch (_: SecurityException) {
            stop(getString(R.string.vpn_launch_failed))
            false
        }
    }

    private fun startTunnel(id: String) {
        try {
            val dir = MeshEngine.directory(this, id)
            val config = MeshEngine.config(dir)
            val name = config.getString("name")
            val subnet = config.getString("subnet")
            val lanDiscovery = config.optBoolean("lan_discovery", true)
            val slash = subnet.indexOf('/')
            val prefix = subnet.substring(slash + 1).toInt()

            val builder = Builder()
                .setSession(name)
                .setConfigureIntent(openApp)
                .setMtu(config.getInt("mtu"))
                .setBlocking(false)
                .addAddress(config.getString("ip"), prefix)
                .addRoute(subnet.substring(0, slash), prefix)
                .allowFamily(OsConstants.AF_INET6)
                .addDisallowedApplication(packageName)

            if (lanDiscovery) {
                builder.addRoute("224.0.2.60", 32) // Minecraft LAN discovery
            }
            if (Build.VERSION.SDK_INT >= 29) {
                builder.setMetered(false)
            }

            // Apply user-configured split-tunneling per-app exclusions.
            val prefs = getSharedPreferences(ProfileRepository.PREFS_NAME, MODE_PRIVATE)
            val excluded = prefs.getStringSet(ProfileRepository.KEY_EXCLUDED_APPS, emptySet()).orEmpty()
            for (pkg in excluded) {
                if (pkg.isNotBlank() && pkg != packageName) {
                    runCatching { builder.addDisallowedApplication(pkg) }
                }
            }

            if (mutableState.value.phase == VpnPhase.Stopping) return

            builder.establish().use { tun ->
                if (tun == null) {
                    fail(getString(R.string.vpn_permission_lost))
                    return
                }
                MeshEngine.start(dir, tun.fd)
                engineStarted = true
            }

            val wifi = applicationContext.getSystemService(WifiManager::class.java)
            if (wifi != null) {
                multicast = wifi.createMulticastLock("p2p-vpn:mdns").apply { acquire() }
            }

            val manager = getSystemService(ConnectivityManager::class.java)
            manager.registerDefaultNetworkCallback(networks, worker)
            connectivity = manager

            activeName = name
            connectedSinceMs = System.currentTimeMillis()
            lastSampleElapsedMs = SystemClock.elapsedRealtime()
            lastTxBytes = 0L
            lastRxBytes = 0L
            lastNotifiedPeers = -1
            lastNotifiedIp = ""

            readStatus(forceNotify = true)
        } catch (e: IllegalArgumentException) {
            fail(e.message)
        } catch (_: IOException) {
            fail(getString(R.string.vpn_setup_failed))
        } catch (_: JSONException) {
            fail(getString(R.string.vpn_setup_failed))
        } catch (_: PackageManager.NameNotFoundException) {
            fail(getString(R.string.vpn_setup_failed))
        } catch (_: IllegalStateException) {
            fail(getString(R.string.vpn_setup_failed))
        } catch (_: SecurityException) {
            fail(getString(R.string.vpn_setup_failed))
        }
    }

    private fun readStatus(forceNotify: Boolean) {
        try {
            val raw = MeshEngine.status()
            if (raw == null) {
                fail(getString(R.string.vpn_unexpected_stop))
                return
            }
            val parsed = DaemonStatus.fromJson(raw)
            val nowElapsed = SystemClock.elapsedRealtime()
            val dtMs = (nowElapsed - lastSampleElapsedMs).coerceAtLeast(1L)
            val txNow = parsed.totalTxBytes
            val rxNow = parsed.totalRxBytes
            val txRate = if (lastSampleElapsedMs > 0L && txNow >= lastTxBytes && !forceNotify) {
                ((txNow - lastTxBytes) * 1000L) / dtMs
            } else 0L
            val rxRate = if (lastSampleElapsedMs > 0L && rxNow >= lastRxBytes && !forceNotify) {
                ((rxNow - lastRxBytes) * 1000L) / dtMs
            } else 0L
            lastSampleElapsedMs = nowElapsed
            lastTxBytes = txNow
            lastRxBytes = rxNow

            val peerCount = parsed.connectedPeerCount
            val localIp = parsed.localIp
            val needNotify = forceNotify || peerCount != lastNotifiedPeers || localIp != lastNotifiedIp
            if (needNotify) {
                lastNotifiedPeers = peerCount
                lastNotifiedIp = localIp
            }

            main.post {
                val cur = mutableState.value
                if (cur.phase == VpnPhase.Stopping) return@post
                if (needNotify) {
                    val summaryText = if (peerCount == 1) {
                        getString(R.string.vpn_summary_one, localIp)
                    } else {
                        getString(R.string.vpn_summary, localIp, peerCount)
                    }
                    if (!foreground(getString(R.string.vpn_active, activeName), summaryText)) {
                        return@post
                    }
                }
                publish(
                    this,
                    VpnSnapshot(
                        profileId = cur.profileId,
                        phase = VpnPhase.Running,
                        error = null,
                        status = parsed,
                        connectedSinceMs = connectedSinceMs,
                        txBytesPerSec = txRate,
                        rxBytesPerSec = rxRate,
                    ),
                )
                worker.postDelayed(poll, 1000L)
            }
        } catch (e: IllegalArgumentException) {
            fail(e.message)
        }
    }

    private fun fail(error: String?) {
        main.post { stop(error ?: getString(R.string.vpn_setup_failed)) }
    }

    override fun onRevoke() {
        main.post { stop(null) }
    }

    private fun stop(error: String?) {
        if (!active || closing) return
        closing = true
        publish(
            this,
            VpnSnapshot(profileId = mutableState.value.profileId, phase = VpnPhase.Stopping),
        )
        worker.post { closeTunnel(error) }
    }

    private fun closeTunnel(initialError: String?) {
        var error = initialError
        worker.removeCallbacks(poll)
        connectivity?.let {
            runCatching { it.unregisterNetworkCallback(networks) }
            connectivity = null
        }
        multicast?.let {
            if (it.isHeld) runCatching { it.release() }
            multicast = null
        }
        if (engineStarted) {
            try {
                MeshEngine.stopTunnel()
            } catch (_: IllegalArgumentException) {
                error = getString(R.string.vpn_stop_failed)
            }
            engineStarted = false
        }
        val result = VpnSnapshot(
            profileId = null,
            phase = if (error == null) VpnPhase.Stopped else VpnPhase.Failed,
            error = error,
        )
        main.post {
            active = false
            closing = false
            publish(this, result)
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
        }
    }

    override fun onDestroy() {
        stop(null)
        thread.quitSafely()
        super.onDestroy()
    }
}
