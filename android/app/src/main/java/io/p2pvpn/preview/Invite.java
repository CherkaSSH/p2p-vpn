package io.p2pvpn.preview;

import org.json.JSONObject;

/** Only the review screen holds the invite. Never put this in saved state or preferences. */
final class Invite {
    static final int MAX_LENGTH = 256 * 1024;
    final String name, subnet;
    final int bootstrapCount;
    final boolean hub;
    String token;

    Invite(String token) {
        if (token.isEmpty() || token.length() > MAX_LENGTH) throw new IllegalArgumentException();
        JSONObject info = MeshEngine.inspect(token);
        name = info.optString("name").trim();
        subnet = info.optString("subnet");
        bootstrapCount = info.optInt("peers");
        hub = info.optBoolean("hub");
        this.token = token;
    }
}
