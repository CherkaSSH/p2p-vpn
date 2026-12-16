package io.p2pvpn.preview;

import android.content.SharedPreferences;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.UUID;

/** Offline setup metadata only. No keys, invite tokens or peer addresses. */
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

    private final SharedPreferences prefs;
    final List<Profile> all = new ArrayList<>();
    Profile selected;

    Profiles(SharedPreferences prefs) {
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

    void select(Profile profile) {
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
                 int mtu, int peers, boolean hub) {
        String id = editing == null ? UUID.randomUUID().toString() : editing.id;
        Profile saved = new Profile(id, name, subnet, hostname, ip, mtu, peers, hub);
        if (editing != null) all.remove(editing);
        all.add(saved);
        sort();
        if (editing == null || editing == selected) selected = saved;
        change().putString(id + ".name", name).putString(id + ".subnet", subnet)
                .putString(id + ".host", hostname).putString(id + ".ip", ip)
                .putInt(id + ".mtu", mtu).putInt(id + ".peers", peers)
                .putBoolean(id + ".hub", hub).apply();
        return saved;
    }

    void delete(Profile p) {
        all.remove(p);
        if (selected == p) selected = all.isEmpty() ? null : all.get(0);
        change().remove(p.id + ".name").remove(p.id + ".subnet").remove(p.id + ".host")
                .remove(p.id + ".ip").remove(p.id + ".mtu").remove(p.id + ".peers")
                .remove(p.id + ".hub").apply();
    }
}
