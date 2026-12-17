package io.p2pvpn.preview;

import android.content.Context;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.util.UUID;

/** Android controls the VPN interface; Rust owns all credentials and wire formats. */
final class MeshEngine {
    static {
        System.loadLibrary("p2p_vpn");
    }

    private MeshEngine() {}

    static File directory(Context context, String id) {
        initialize(context.getApplicationContext());
        return new File(context.getNoBackupFilesDir(), UUID.fromString(id).toString());
    }

    static JSONObject inspect(String token) {
        return parse(readInvite(token));
    }

    static JSONObject save(File dir, String name, String subnet, String hostname, String ip,
                           int mtu, String token) {
        JSONObject settings = new JSONObject();
        try {
            settings.put("name", name).put("subnet", subnet).put("hostname", hostname)
                    .put("ip", ip.isEmpty() ? JSONObject.NULL : ip).put("mtu", mtu);
        } catch (JSONException e) {
            throw new IllegalArgumentException("Invalid profile settings.", e);
        }
        return parse(writeProfile(dir.getPath(), settings.toString(), token == null ? "" : token));
    }

    static JSONObject config(File dir) {
        return parse(readProfile(dir.getPath()));
    }

    static void start(File dir, int fd) {
        startVpn(dir.getPath(), fd);
    }

    static JSONObject status() {
        String status = readStatus();
        return status == null ? null : parse(status);
    }

    private static JSONObject parse(String json) {
        try {
            return new JSONObject(json);
        } catch (JSONException e) {
            throw new IllegalArgumentException("Invalid response from the VPN engine.");
        }
    }

    private static native void initialize(Context application);
    private static native String readInvite(String token);
    private static native String writeProfile(String dir, String settings, String token);
    private static native String readProfile(String dir);
    private static native void startVpn(String dir, int fd);
    private static native String readStatus();
    static native void networkChanged();
    static native String invite();
    static native void stop();
}
