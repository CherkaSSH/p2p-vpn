package io.p2pvpn.preview;

import android.content.Context;
import android.content.SharedPreferences;

import org.json.JSONObject;

import java.io.File;
import java.io.IOException;
import java.nio.file.FileVisitResult;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.SimpleFileVisitor;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.UUID;

/** Preferences index the profiles. The engine owns each private configuration and its keys. */
final class Profiles {
    static final class Profile {
        final String id, name, subnet, hostname, ip;
        final int mtu, bootstrapCount;
        final boolean hub;

        Profile(String id, String name, String subnet, String hostname, String ip, int mtu,
                int bootstrapCount, boolean hub) {
            this.id = id;
            this.name = name;
            this.subnet = subnet;
            this.hostname = hostname;
            this.ip = ip;
            this.mtu = mtu;
            this.bootstrapCount = bootstrapCount;
            this.hub = hub;
        }

        boolean imported() {
            return bootstrapCount >= 0;
        }
    }

    private final Context context;
    private final SharedPreferences prefs;
    final List<Profile> all = new ArrayList<>();
    Profile selected;

    Profiles(Context context, SharedPreferences prefs) {
        this.context = context;
        this.prefs = prefs;
        for (String id : prefs.getStringSet("profiles", java.util.Collections.emptySet())) {
            all.add(new Profile(id, prefs.getString(id + ".name", ""),
                    prefs.getString(id + ".subnet", ""), prefs.getString(id + ".host", ""),
                    prefs.getString(id + ".ip", ""), prefs.getInt(id + ".mtu", 1280),
                    prefs.getInt(id + ".peers", -1), prefs.getBoolean(id + ".hub", false)));
        }
        sort();
        selected = find(prefs.getString("selected", null));
    }

    Profile find(String id) {
        for (Profile p : all) if (p.id.equals(id)) return p;
        return null;
    }

    boolean nameTaken(String name, Profile editing) {
        for (Profile p : all) if (p != editing && p.name.equalsIgnoreCase(name)) return true;
        return false;
    }

    private void sort() {
        all.sort((a, b) -> a.name.compareToIgnoreCase(b.name));
    }

    boolean configured(Profile profile) {
        return new File(MeshEngine.directory(context, profile.id), "config.toml").isFile();
    }

    private void requireInactive(Profile profile) {
        if (profile.id.equals(MeshVpnService.snapshot().id)) {
            throw new IllegalArgumentException(context.getString(R.string.disconnect_first));
        }
    }

    void select(Profile profile) {
        if (MeshVpnService.snapshot().id != null) {
            throw new IllegalArgumentException(context.getString(R.string.disconnect_to_switch));
        }
        selected = profile;
        prefs.edit().putString("selected", profile.id).apply();
    }

    private SharedPreferences.Editor change() {
        Set<String> ids = new HashSet<>();
        for (Profile p : all) ids.add(p.id);
        return prefs.edit().putStringSet("profiles", ids)
                .putString("selected", selected == null ? null : selected.id);
    }

    Profile save(Profile editing, String name, String subnet, String hostname, String ip,
                 int mtu, Invite invite) {
        if (editing != null) {
            requireInactive(editing);
            // Old imports only have display metadata. Saving without the invite would
            // generate a different network with the same name.
            if (editing.imported() && !configured(editing) && (invite == null || invite.token == null)) {
                throw new IllegalArgumentException(context.getString(R.string.reimport_body));
            }
        }
        String id = editing == null ? UUID.randomUUID().toString() : editing.id;
        JSONObject config = MeshEngine.save(MeshEngine.directory(context, id), name, subnet,
                hostname, ip, mtu, invite == null ? null : invite.token);
        int peers = invite != null ? invite.bootstrapCount : editing != null ? editing.bootstrapCount : -1;
        boolean hub = invite != null ? invite.hub : editing != null && editing.hub;
        Profile saved = new Profile(id, config.optString("name"), config.optString("subnet"),
                config.optString("hostname"), config.optString("ip"), config.optInt("mtu"), peers, hub);
        if (editing != null) all.remove(editing);
        all.add(saved);
        sort();
        if (editing == selected || (editing == null && MeshVpnService.snapshot().id == null)) selected = saved;
        change().putString(id + ".name", saved.name).putString(id + ".subnet", saved.subnet)
                .putString(id + ".host", saved.hostname).putString(id + ".ip", saved.ip)
                .putInt(id + ".mtu", saved.mtu).putInt(id + ".peers", peers)
                .putBoolean(id + ".hub", hub).apply();
        return saved;
    }

    void delete(Profile p) throws IOException {
        requireInactive(p);
        File directory = MeshEngine.directory(context, p.id);
        if (directory.exists()) {
            Files.walkFileTree(directory.toPath(), new SimpleFileVisitor<Path>() {
                @Override public FileVisitResult visitFile(Path file, BasicFileAttributes attrs)
                        throws IOException {
                    Files.delete(file);
                    return FileVisitResult.CONTINUE;
                }

                @Override public FileVisitResult postVisitDirectory(Path dir, IOException error)
                        throws IOException {
                    if (error != null) throw error;
                    Files.delete(dir);
                    return FileVisitResult.CONTINUE;
                }
            });
        }
        all.remove(p);
        if (selected == p) selected = all.isEmpty() ? null : all.get(0);
        change().remove(p.id + ".name").remove(p.id + ".subnet").remove(p.id + ".host")
                .remove(p.id + ".ip").remove(p.id + ".mtu").remove(p.id + ".peers")
                .remove(p.id + ".hub").apply();
    }
}
