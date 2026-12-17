package io.p2pvpn.preview;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.drawable.Icon;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.VpnService;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.system.OsConstants;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.IOException;

public final class MeshVpnService extends VpnService {
    private static final String CHANNEL = "vpn";
    private static final int NOTIFICATION = 1;
    private static final String PROFILE = "profile";
    private static final String DISCONNECT = "io.p2pvpn.preview.DISCONNECT";

    static final class Snapshot {
        final String id, phase, error;
        // Each status is a fresh native result. Readers must not mutate it.
        final JSONObject status;

        private Snapshot(String id, String phase, String error, JSONObject status) {
            this.id = id;
            this.phase = phase;
            this.error = error;
            this.status = status;
        }
    }

    // Only the main thread issues commands and publishes state. Keep the profile
    // reserved from the button press through the release of the native TUN fd.
    private static volatile Snapshot current = new Snapshot(null, "stopped", null, null);

    static Snapshot snapshot() {
        return current;
    }

    static void connect(Context context, String id) {
        if (current.id != null) return;
        current = new Snapshot(id, "starting", null, null);
        try {
            context.startForegroundService(new Intent(context, MeshVpnService.class).putExtra(PROFILE, id));
        } catch (IllegalStateException | SecurityException e) {
            current = new Snapshot(null, "failed", context.getString(R.string.vpn_launch_failed), null);
        }
    }

    private static Intent stopIntent(Context context) {
        return new Intent(context, MeshVpnService.class).setAction(DISCONNECT);
    }

    static void disconnect(Context context) {
        if (current.id == null || "stopping".equals(current.phase)) return;
        context.startService(stopIntent(context));
        current = new Snapshot(current.id, "stopping", null, null);
    }

    private final Handler main = new Handler(Looper.getMainLooper());
    private final HandlerThread thread = new HandlerThread("mesh-vpn");
    private Handler worker;
    private boolean active, closing;
    private PendingIntent openApp;

    // These resources and all engine calls belong to the worker thread.
    private WifiManager.MulticastLock multicast;
    private ConnectivityManager connectivity;
    private boolean engineStarted;
    private final Runnable poll = () -> readStatus(null);
    private final ConnectivityManager.NetworkCallback networks = new ConnectivityManager.NetworkCallback() {
        // Android 8+ delivers link properties after each onAvailable, and again
        // when an existing network changes addresses without a handover.
        @Override public void onLinkPropertiesChanged(android.net.Network network, LinkProperties properties) {
            networkChanged();
        }

        @Override public void onLost(android.net.Network network) {
            networkChanged();
        }

        private void networkChanged() {
            if (!engineStarted) return;
            try {
                MeshEngine.networkChanged();
            } catch (IllegalArgumentException e) {
                fail(e.getMessage());
            }
        }
    };

    @Override public void onCreate() {
        super.onCreate();
        thread.start();
        worker = new Handler(thread.getLooper());
        openApp = PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP),
                PendingIntent.FLAG_IMMUTABLE);
        getSystemService(NotificationManager.class).createNotificationChannel(new NotificationChannel(
                CHANNEL, getString(R.string.vpn_channel), NotificationManager.IMPORTANCE_LOW));
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        String id = intent == null ? null : intent.getStringExtra(PROFILE);
        if (id == null) {
            if (active) stop(null);
            else stopSelf();
        } else if (!active) {
            active = true;
            if (current.id == null) current = new Snapshot(id, "starting", null, null);
            if (foreground(getString(R.string.vpn_starting), null)) {
                if ("stopping".equals(current.phase)) stop(null);
                else worker.post(() -> startTunnel(id));
            }
        }
        return START_NOT_STICKY;
    }

    private boolean foreground(String title, String text) {
        PendingIntent disconnect = PendingIntent.getService(this, 0, stopIntent(this), PendingIntent.FLAG_IMMUTABLE);
        Notification.Builder notification = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.ic_status)
                .setContentTitle(title).setContentText(text)
                .setCategory(Notification.CATEGORY_SERVICE)
                .setContentIntent(openApp).setOngoing(true).setOnlyAlertOnce(true)
                .addAction(new Notification.Action.Builder(Icon.createWithResource(this,
                        android.R.drawable.ic_menu_close_clear_cancel), getString(R.string.vpn_stop), disconnect).build());
        if (Build.VERSION.SDK_INT >= 31) {
            notification.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE);
        }
        try {
            startForeground(NOTIFICATION, notification.build());
            return true;
        } catch (IllegalStateException | SecurityException e) {
            stop(getString(R.string.vpn_launch_failed));
            return false;
        }
    }

    private void startTunnel(String id) {
        try {
            File dir = MeshEngine.directory(this, id);
            JSONObject config = MeshEngine.config(dir);
            String name = config.getString("name");
            String subnet = config.getString("subnet");
            int slash = subnet.indexOf('/');
            int prefix = Integer.parseInt(subnet.substring(slash + 1));
            Builder builder = new Builder().setSession(name).setConfigureIntent(openApp)
                    .setMtu(config.getInt("mtu")).setBlocking(false)
                    .addAddress(config.getString("ip"), prefix)
                    .addRoute(subnet.substring(0, slash), prefix)
                    .addRoute("224.0.2.60", 32) // Minecraft LAN discovery
                    .allowFamily(OsConstants.AF_INET6)
                    .addDisallowedApplication(getPackageName());
            if (Build.VERSION.SDK_INT >= 29) builder.setMetered(false);
            if ("stopping".equals(current.phase)) return;
            try (ParcelFileDescriptor tun = builder.establish()) {
                if (tun == null) {
                    fail(getString(R.string.vpn_permission_lost));
                    return;
                }
                // Rust duplicates the nonblocking fd before returning. Closing
                // this copy lets native shutdown alone tear down the interface.
                MeshEngine.start(dir, tun.getFd());
                engineStarted = true;
            }
            WifiManager wifi = getApplicationContext().getSystemService(WifiManager.class);
            if (wifi != null) {
                multicast = wifi.createMulticastLock("p2p-vpn:mdns");
                multicast.acquire();
            }
            ConnectivityManager manager = getSystemService(ConnectivityManager.class);
            manager.registerDefaultNetworkCallback(networks, worker);
            connectivity = manager;
            readStatus(name);
        } catch (IllegalArgumentException e) {
            fail(e.getMessage());
        } catch (IOException | JSONException | PackageManager.NameNotFoundException
                | IllegalStateException | SecurityException e) {
            fail(getString(R.string.vpn_setup_failed));
        }
    }

    private void readStatus(String name) {
        try {
            JSONObject status = MeshEngine.status();
            if (status == null) {
                fail(getString(R.string.vpn_unexpected_stop));
                return;
            }
            main.post(() -> {
                if ("stopping".equals(current.phase)) return;
                if (name != null && !foreground(getString(R.string.vpn_active, name),
                        getString(R.string.vpn_address, status.optString("local_ip")))) return;
                current = new Snapshot(current.id, "running", null, status);
                worker.postDelayed(poll, 1000);
            });
        } catch (IllegalArgumentException e) {
            fail(e.getMessage());
        }
    }

    private void fail(String error) {
        main.post(() -> stop(error == null ? getString(R.string.vpn_setup_failed) : error));
    }

    @Override public void onRevoke() {
        // VpnService can deliver revocation on a Binder thread.
        main.post(() -> stop(null));
    }

    private void stop(String error) {
        if (!active || closing) return;
        closing = true;
        current = new Snapshot(current.id, "stopping", null, null);
        worker.post(() -> closeTunnel(error));
    }

    private void closeTunnel(String error) {
        worker.removeCallbacks(poll);
        if (connectivity != null) {
            connectivity.unregisterNetworkCallback(networks);
            connectivity = null;
        }
        if (multicast != null && multicast.isHeld()) multicast.release();
        multicast = null;
        if (engineStarted) {
            try {
                MeshEngine.stop();
            } catch (IllegalArgumentException e) {
                error = getString(R.string.vpn_stop_failed);
            }
            engineStarted = false;
        }
        Snapshot result = new Snapshot(null, error == null ? "stopped" : "failed", error, null);
        main.post(() -> {
            active = closing = false;
            current = result;
            stopForeground(STOP_FOREGROUND_REMOVE);
            stopSelf();
        });
    }

    @Override public void onDestroy() {
        stop(null);
        thread.quitSafely();
        super.onDestroy();
    }
}
