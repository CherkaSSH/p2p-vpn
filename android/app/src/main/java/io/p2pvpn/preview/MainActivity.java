package io.p2pvpn.preview;

import android.Manifest;
import android.animation.ValueAnimator;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Color;
import android.graphics.Insets;
import android.net.VpnService;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.InputFilter;
import android.text.InputType;
import android.view.Gravity;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.RadioButton;
import android.widget.RadioGroup;
import android.widget.ScrollView;
import android.widget.TextView;
import android.window.OnBackInvokedCallback;
import android.window.OnBackInvokedDispatcher;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.IOException;
import java.util.Objects;

import io.p2pvpn.preview.MeshVpnService.Snapshot;
import io.p2pvpn.preview.Profiles.Profile;

import static android.view.ViewGroup.LayoutParams.MATCH_PARENT;
import static android.view.ViewGroup.LayoutParams.WRAP_CONTENT;

public final class MainActivity extends Activity {
    private enum Page {
        STATUS(R.string.status, R.drawable.ic_status),
        PROFILES(R.string.profiles, R.drawable.ic_profiles),
        PEERS(R.string.peers, R.drawable.ic_peers),
        SETTINGS(R.string.settings, R.drawable.ic_settings),
        CREATE(R.string.create, 0), JOIN(R.string.join, 0), REVIEW(R.string.review, 0),
        DETAIL(R.string.profile, 0), EDIT(R.string.edit, 0), HOST(R.string.default_host, 0);

        final int label, icon;
        Page(int label, int icon) {
            this.label = label;
            this.icon = icon;
        }
    }

    private static final int PLAIN = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
    private static final int VPN_PERMISSION = 1, NOTIFICATION_PERMISSION = 2;
    private String pendingId, attemptedId;
    private Snapshot snapshot;
    private Runnable live;
    private final Handler handler = new Handler(Looper.getMainLooper());
    private final Runnable poll = new Runnable() {
        @Override public void run() {
            refresh();
            handler.postDelayed(this, 750);
        }
    };
    private Page page = Page.STATUS, origin = Page.STATUS;
    private SharedPreferences prefs;
    private Profiles profiles;
    private Profile detail;
    private Invite invite;
    private Ui ui;
    private LinearLayout root;
    private Runnable unregisterBack;

    @Override protected void onCreate(Bundle state) {
        prefs = getSharedPreferences("preview", MODE_PRIVATE);
        Configuration config = getResources().getConfiguration();
        boolean night = (config.uiMode & Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES;
        int theme = prefs.getInt("theme", 0);
        boolean dark = theme == 0 ? night : theme == 2;
        setTheme(dark ? R.style.Obsidian : R.style.Preview);
        super.onCreate(state);
        ui = new Ui(this, dark);
        profiles = new Profiles(this, prefs);
        if (profiles.selected != null) attemptedId = profiles.selected.id;
        boolean lostInvite = false;
        if (state != null) {
            page = Page.valueOf(state.getString("page"));
            origin = Page.valueOf(state.getString("origin"));
            detail = profiles.find(state.getString("detail"));
            if ((page == Page.DETAIL || page == Page.EDIT) && detail == null) page = Page.PROFILES;
            pendingId = state.getString("pendingId");
            attemptedId = state.getString("attemptedId", attemptedId);
            if (page == Page.REVIEW) {
                invite = (Invite) getLastNonConfigurationInstance();
                if (invite == null) {
                    page = Page.JOIN;
                    lostInvite = true;
                }
            }
        }
        root = ui.group(false);
        root.setBackgroundColor(ui.canvas);
        root.setFocusableInTouchMode(true);
        setContentView(root);
        if (Build.VERSION.SDK_INT >= 30) edgeToEdge(dark);
        render(false);
        if (lostInvite) message(getString(R.string.invite_expired));
    }

    @Override public Object onRetainNonConfigurationInstance() {
        return invite;
    }

    @Override protected void onResume() {
        super.onResume();
        poll.run();
    }

    @Override protected void onPause() {
        handler.removeCallbacks(poll);
        super.onPause();
    }

    private void refresh() {
        Snapshot next = MeshVpnService.snapshot();
        if (snapshot == next) return;
        Snapshot previous = snapshot;
        snapshot = next;
        if (page != Page.STATUS && page != Page.PEERS && page != Page.DETAIL) return;
        if (!previous.phase.equals(next.phase) || !Objects.equals(previous.id, next.id)
                || !Objects.equals(previous.error, next.error)) {
            render(false);
        } else if (live != null) {
            live.run();
        }
    }

    private void edgeToEdge(boolean dark) {
        Window window = getWindow();
        window.setDecorFitsSystemWindows(false);
        window.setStatusBarColor(Color.TRANSPARENT);
        window.setNavigationBarColor(Color.TRANSPARENT);
        window.setNavigationBarContrastEnforced(false);
        int light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
        window.getInsetsController().setSystemBarsAppearance(dark ? 0 : light, light);
    }

    private void applyInsets(View dock) {
        if (Build.VERSION.SDK_INT < 30) {
            getWindow().setNavigationBarColor(dock == null ? ui.canvas : ui.surface);
            return;
        }
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            Insets safe = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout()
                    | WindowInsets.Type.ime());
            // Extend the dock surface under the system bar, not its touch targets.
            view.setPadding(safe.left, safe.top, safe.right, dock == null ? safe.bottom : 0);
            if (dock != null) {
                int gap = dock.getPaddingTop();
                dock.setPadding(dock.getPaddingLeft(), gap, dock.getPaddingRight(), gap + safe.bottom);
            }
            return WindowInsets.CONSUMED;
        });
        root.requestApplyInsets();
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        state.putString("page", page.name());
        state.putString("origin", origin.name());
        if (detail != null) state.putString("detail", detail.id);
        if (pendingId != null) state.putString("pendingId", pendingId);
        state.putString("attemptedId", attemptedId);
        super.onSaveInstanceState(state);
    }

    @Override public void onBackPressed() {
        if (page == Page.STATUS) super.onBackPressed();
        else back();
    }

    private void back() {
        switch (page) {
            case CREATE: case DETAIL: go(origin); break;
            case JOIN: go(detail == null ? origin : Page.DETAIL); break;
            case REVIEW: go(Page.JOIN); break;
            case EDIT: go(Page.DETAIL); break;
            case HOST: go(Page.SETTINGS); break;
            default: go(Page.STATUS);
        }
    }

    private void updateBackGesture() {
        if (page == Page.STATUS && unregisterBack != null) {
            unregisterBack.run();
            unregisterBack = null;
        } else if (page != Page.STATUS && unregisterBack == null) {
            OnBackInvokedCallback callback = this::back;
            OnBackInvokedDispatcher dispatcher = getOnBackInvokedDispatcher();
            dispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, callback);
            unregisterBack = () -> dispatcher.unregisterOnBackInvokedCallback(callback);
        }
    }

    private void go(Page next) {
        if (page == next) return;
        if (page.icon != 0) origin = page;
        if (next.icon != 0) detail = null;
        if (invite != null && next != Page.REVIEW) {
            invite.token = null;
            invite = null;
        }
        getSystemService(InputMethodManager.class).hideSoftInputFromWindow(root.getWindowToken(), 0);
        page = next;
        render(true);
    }

    private void render(boolean transition) {
        snapshot = MeshVpnService.snapshot();
        live = null;
        if (Build.VERSION.SDK_INT >= 33) updateBackGesture();
        if (page == Page.JOIN) getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        else getWindow().clearFlags(WindowManager.LayoutParams.FLAG_SECURE);
        root.removeAllViews();
        root.requestFocus();
        int width = getResources().getConfiguration().screenWidthDp;
        boolean rail = width >= 600 && page.icon != 0;
        boolean split = width >= 840 && page == Page.STATUS;
        root.setOrientation(rail ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        if (rail) root.addView(navigation(true), ui.dp(108), MATCH_PARENT);
        ScrollView scroll = new ScrollView(this);
        scroll.setId(R.id.content_scroll);
        LinearLayout content = ui.group(false);
        int available = width - (rail ? 108 : 0);
        int margin = Math.max(available >= 520 ? 32 : 20, (available - (split ? 960 : 584)) / 2);
        content.setPadding(ui.dp(margin), ui.dp(16), ui.dp(margin), ui.dp(32));
        scroll.addView(content, MATCH_PARENT, WRAP_CONTENT);
        root.addView(scroll, new LinearLayout.LayoutParams(rail ? 0 : MATCH_PARENT, rail ? MATCH_PARENT : 0, 1));
        View dock = !rail && page.icon != 0 ? navigation(false) : null;
        if (dock != null) root.addView(dock, MATCH_PARENT, WRAP_CONTENT);
        applyInsets(dock);
        if (Build.VERSION.SDK_INT >= 28) content.setAccessibilityPaneTitle(getString(page.label));
        appBar(content);
        switch (page) {
            case STATUS: status(content, split); break;
            case PROFILES: profileList(content); break;
            case PEERS: peers(content); break;
            case SETTINGS: settings(content); break;
            case HOST: hostname(content); break;
            case JOIN: join(content); break;
            case DETAIL: details(content); break;
            case CREATE: case REVIEW: case EDIT: form(content); break;
        }
        if (transition && ValueAnimator.areAnimatorsEnabled()) {
            content.setAlpha(0.65f);
            content.animate().alpha(1f).setDuration(150).start();
        }
    }

    private View navigation(boolean rail) {
        LinearLayout nav = ui.group(!rail);
        nav.setBackgroundColor(ui.surface);
        ui.pad(nav, 8, rail ? 20 : 8);
        for (Page tab : Page.values()) {
            if (tab.icon == 0) continue;
            boolean active = tab == page;
            int color = active ? ui.accent : ui.secondary;
            Button b = ui.button(tab.label, color, active ? ui.highlight : ui.surface, () -> go(tab));
            b.setSelected(active);
            b.setTextSize(13);
            b.setCompoundDrawablesWithIntrinsicBounds(null, ui.icon(tab.icon, color), null, null);
            b.setCompoundDrawablePadding(ui.dp(4));
            ui.pad(b, 2, 8);
            ui.add(nav, b, tab == Page.STATUS ? 0 : 8);
        }
        if (!rail) return nav;
        ScrollView railScroll = new ScrollView(this);
        railScroll.setBackgroundColor(ui.surface);
        railScroll.addView(nav);
        return railScroll;
    }

    private void appBar(LinearLayout content) {
        LinearLayout bar = ui.group(true);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setMinimumHeight(ui.dp(48));
        if (page == Page.STATUS) {
            ImageView logo = ui.image(R.drawable.links);
            logo.setBackground(ui.shape(getColor(R.color.logo_bg), 10));
            bar.addView(logo, ui.dp(40), ui.dp(40));
            ui.add(bar, ui.text(getString(R.string.app_name), 22, ui.ink, true), 12);
        } else {
            if (page.icon == 0) {
                ImageButton up = new ImageButton(this);
                up.setContentDescription(getString(R.string.back));
                up.setImageDrawable(ui.icon(R.drawable.ic_back, ui.ink));
                ui.clickable(up, Color.TRANSPARENT, 24, this::back);
                bar.addView(up, ui.dp(48), ui.dp(48));
            }
            TextView title = ui.title(bar, page.label, page.icon == 0 ? 8 : 0);
            title.setTextSize(page.icon == 0 ? 22 : 28);
        }
        ui.add(content, bar, 0);
    }

    private void message(String text) {
        new AlertDialog.Builder(this).setMessage(text).setPositiveButton(android.R.string.ok, null).show();
    }

    private void connect(Profile profile) {
        if (pendingId != null || MeshVpnService.snapshot().id != null) return;
        pendingId = profile.id;
        try {
            Intent consent = VpnService.prepare(this);
            if (consent != null) startActivityForResult(consent, VPN_PERMISSION);
            else approved();
        } catch (ActivityNotFoundException | SecurityException e) {
            pendingId = null;
            message(getString(R.string.consent_unavailable));
        }
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != VPN_PERMISSION) return;
        if (result == RESULT_OK) approved();
        else {
            pendingId = null;
            message(getString(R.string.consent_required));
        }
    }

    private void approved() {
        if (Build.VERSION.SDK_INT >= 33 && !prefs.getBoolean("askedNotifications", false)
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            prefs.edit().putBoolean("askedNotifications", true).apply();
            requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, NOTIFICATION_PERMISSION);
        } else {
            startApproved();
        }
    }

    @Override public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        // Notifications are optional. VPN consent came from VpnService.prepare.
        if (request == NOTIFICATION_PERMISSION) startApproved();
    }

    private void startApproved() {
        Profile profile = profiles.find(pendingId);
        pendingId = null;
        if (profile == null || profile != profiles.selected || MeshVpnService.snapshot().id != null) return;
        attemptedId = profile.id;
        MeshVpnService.connect(this, profile.id);
        refresh();
    }

    private void disconnect() {
        MeshVpnService.disconnect(this);
        refresh();
    }

    private void share(Profile profile) {
        new AlertDialog.Builder(this).setTitle(getString(R.string.share_title, profile.name))
                .setMessage(R.string.share_warning).setNegativeButton(android.R.string.cancel, null)
                .setPositiveButton(R.string.share, (dialog, which) -> {
                    Snapshot current = MeshVpnService.snapshot();
                    if (!profile.id.equals(current.id) || !"running".equals(current.phase)) {
                        message(getString(R.string.share_stopped));
                        return;
                    }
                    try {
                        Intent send = new Intent(Intent.ACTION_SEND).setType("text/plain")
                                .putExtra(Intent.EXTRA_TEXT, MeshEngine.invite());
                        startActivity(Intent.createChooser(send, getString(R.string.share)));
                    } catch (IllegalArgumentException e) {
                        message(e.getMessage());
                    } catch (ActivityNotFoundException | SecurityException e) {
                        message(getString(R.string.share_unavailable));
                    }
                }).show();
    }

    private String connectionError() {
        return profiles.selected != null && profiles.selected.id.equals(attemptedId) ? snapshot.error : null;
    }

    private int phaseLabel() {
        switch (snapshot.phase) {
            case "running": return R.string.running;
            case "starting": return R.string.starting;
            case "stopping": return R.string.stopping;
            case "failed": return connectionError() == null ? R.string.disconnected : R.string.failed;
            default: return R.string.disconnected;
        }
    }

    private void status(LinearLayout content, boolean split) {
        Profile profile = snapshot.id == null ? profiles.selected : profiles.find(snapshot.id);
        boolean running = "running".equals(snapshot.phase);
        LinearLayout layout = ui.group(split);
        ui.add(content, layout, 24);
        LinearLayout state = ui.panel();
        state.setGravity(Gravity.CENTER_HORIZONTAL);
        if (snapshot.id == null) {
            ImageView art = ui.image(R.drawable.offline);
            art.setAdjustViewBounds(true);
            state.addView(art, WRAP_CONTENT, WRAP_CONTENT);
        }
        TextView heading = ui.title(state, phaseLabel(), snapshot.id == null ? 16 : 0);
        heading.setTextSize(26);
        heading.setGravity(Gravity.CENTER);
        heading.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        if (running) {
            TextView address = ui.text("", 18, ui.accent, true);
            address.setGravity(Gravity.CENTER);
            ui.add(state, address, 12);
            TextView count = ui.text("", 16, ui.secondary, false);
            count.setGravity(Gravity.CENTER);
            ui.add(state, count, 4);
            live = () -> {
                JSONObject status = snapshot.status;
                JSONArray peers = status.optJSONArray("peers");
                int connected = 0;
                for (int i = 0; i < peers.length(); i++) {
                    if ("connected".equals(peers.optJSONObject(i).optString("state"))) connected++;
                }
                ui.update(address, getString(R.string.live_address, status.optString("local_ip")));
                ui.update(count, getString(R.string.connected_count, connected));
            };
            live.run();
        } else {
            String failure = connectionError();
            String description = failure != null ? failure : profile == null
                    ? getString(R.string.offline_body) : getString(R.string.route, profile.subnet);
            TextView body = ui.text(description, 16, failure != null ? ui.error : ui.secondary, false);
            body.setGravity(Gravity.CENTER);
            ui.add(state, body, 6);
        }
        if (running || "starting".equals(snapshot.phase)) {
            ui.action(state, R.string.disconnect, 0, true, this::disconnect);
        } else if (snapshot.id == null && profile != null) {
            if (profiles.configured(profile)) {
                ui.action(state, R.string.connect, 0, true, () -> connect(profile));
            } else {
                restore(state, profile);
            }
        }
        ui.add(layout, state, 0);
        LinearLayout network = ui.group(false);
        ui.add(layout, network, 28);
        if (profile == null) {
            ui.title(network, R.string.setup, 0);
            ui.body(network, R.string.setup_body);
            setupActions(network);
        } else {
            ui.title(network, R.string.selected_profile, 0);
            profileRow(network, profile, false);
            if (running) ui.action(network, R.string.share, 0, true, () -> share(profile));
            ui.action(network, R.string.manage, 0, false, () -> go(Page.PROFILES));
        }
    }

    private void restore(LinearLayout parent, Profile profile) {
        ui.body(parent, profile.imported() ? R.string.reimport_body : R.string.restore_body);
        ui.action(parent, profile.imported() ? R.string.reimport : R.string.restore, 0, true, () -> {
            detail = profile;
            go(profile.imported() ? Page.JOIN : Page.EDIT);
        });
    }

    private void setupActions(LinearLayout content) {
        ui.action(content, R.string.create, R.drawable.ic_plus, true, () -> go(Page.CREATE));
        ui.action(content, R.string.join, R.drawable.ic_import_profile, false, () -> go(Page.JOIN));
    }

    private void profileRow(LinearLayout content, Profile p, boolean selected) {
        ui.row(content, p.name, p.hostname + "  ·  " + p.subnet, selected, () -> {
            detail = p;
            go(Page.DETAIL);
        });
    }

    private void profileList(LinearLayout content) {
        if (profiles.all.isEmpty()) {
            ui.title(content, R.string.empty_profiles, 24);
            ui.body(content, R.string.setup_body);
        } else {
            for (Profile p : profiles.all) profileRow(content, p, p == profiles.selected);
            ui.title(content, R.string.add_profile, 28);
        }
        setupActions(content);
    }

    private void peers(LinearLayout content) {
        if ("running".equals(snapshot.phase)) {
            Ui.PeerList list = ui.new PeerList(content);
            live = () -> list.update(snapshot.status.optJSONArray("peers"));
            live.run();
            Profile profile = profiles.find(snapshot.id);
            if (profile != null) ui.action(content, R.string.share, 0, true, () -> share(profile));
        } else {
            ui.title(content, phaseLabel(), 24);
            ui.body(content, R.string.peers_body);
            ui.action(content, R.string.status, R.drawable.ic_status, true, () -> go(Page.STATUS));
        }
    }

    private void details(LinearLayout content) {
        LinearLayout info = ui.panel();
        ui.add(content, info, 20);
        ui.fact(info, detail == profiles.selected ? R.string.selected_profile : R.string.name, detail.name);
        ui.fact(info, R.string.subnet, detail.subnet);
        ui.fact(info, R.string.hostname, detail.hostname);
        ui.fact(info, R.string.address, detail.ip.isEmpty() ? getString(R.string.automatic) : detail.ip);
        ui.fact(info, R.string.mtu, String.valueOf(detail.mtu));
        ui.fact(info, R.string.source, getString(!detail.imported() ? R.string.local
                : detail.hub ? R.string.hub : R.string.imported));
        if (detail.id.equals(snapshot.id)) {
            ui.body(content, R.string.disconnect_first);
            if (!"stopping".equals(snapshot.phase)) {
                ui.action(content, R.string.disconnect, 0, true, this::disconnect);
            }
            return;
        }
        if (!profiles.configured(detail)) {
            restore(content, detail);
        } else {
            if (detail != profiles.selected) {
                if (snapshot.id == null) {
                    ui.action(content, R.string.select, 0, true, () -> {
                        try {
                            profiles.select(detail);
                            go(Page.STATUS);
                        } catch (IllegalArgumentException e) {
                            message(e.getMessage());
                        }
                    });
                } else {
                    ui.body(content, R.string.disconnect_to_switch);
                }
            }
            ui.action(content, R.string.edit, 0, detail == profiles.selected, () -> go(Page.EDIT));
        }
        ui.add(content, ui.button(R.string.delete, ui.error, Color.TRANSPARENT, () ->
                new AlertDialog.Builder(this).setTitle(getString(R.string.confirm_delete, detail.name))
                        .setMessage(R.string.delete_body).setNegativeButton(android.R.string.cancel, null)
                        .setPositiveButton(R.string.delete, (dialog, which) -> {
                            try {
                                profiles.delete(detail);
                                go(Page.PROFILES);
                            } catch (IOException e) {
                                message(getString(R.string.delete_error));
                            } catch (IllegalArgumentException e) {
                                message(e.getMessage());
                            }
                        }).show()), 10);
    }

    private String defaultHost() {
        return prefs.getString("hostname", "android");
    }

    private void settings(LinearLayout content) {
        ui.title(content, R.string.theme, 20);
        RadioGroup choices = new RadioGroup(this);
        choices.setBackground(ui.shape(ui.surface, 14));
        ui.pad(choices, 12, 4);
        int[] labels = {R.string.system, R.string.light, R.string.dark};
        for (int i = 0; i < labels.length; i++) {
            RadioButton radio = new RadioButton(this);
            radio.setId(View.generateViewId());
            radio.setText(labels[i]);
            radio.setTextColor(ui.ink);
            radio.setTextSize(16);
            radio.setMinimumHeight(ui.dp(52));
            choices.addView(radio, MATCH_PARENT, WRAP_CONTENT);
            if (prefs.getInt("theme", 0) == i) choices.check(radio.getId());
        }
        choices.setOnCheckedChangeListener((group, id) -> {
            prefs.edit().putInt("theme", group.indexOfChild(group.findViewById(id))).apply();
            recreate();
        });
        ui.add(content, choices, 10);
        ui.row(content, getString(R.string.default_host), defaultHost(), false, () -> go(Page.HOST));
        ui.title(content, R.string.storage, 26);
        ui.body(content, R.string.storage_body);
    }

    private void hostname(LinearLayout content) {
        ui.body(content, R.string.host_body);
        EditText host = ui.field(content, R.id.hostname, R.string.hostname, defaultHost(), 0, PLAIN);
        ui.action(content, R.string.save_host, 0, true, () -> {
            String value = value(host);
            if (!Network.validHost(value)) {
                error(host, R.string.invalid_host);
                return;
            }
            prefs.edit().putString("hostname", value).apply();
            go(Page.SETTINGS);
        });
    }

    private void join(LinearLayout content) {
        ui.body(content, R.string.invite_body);
        EditText token = ui.field(content, R.id.invite, R.string.invite, "", R.string.invite_hint,
                PLAIN | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        token.setSaveEnabled(false);
        token.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        if (Build.VERSION.SDK_INT >= 30) token.setImportantForContentCapture(View.IMPORTANT_FOR_CONTENT_CAPTURE_NO);
        token.setImeOptions(EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        // Keep one extra character so an overlong paste is rejected, not silently truncated.
        token.setFilters(new InputFilter[] {new InputFilter.LengthFilter(Invite.MAX_LENGTH + 1)});
        ui.action(content, R.string.review, 0, true, () -> {
            try {
                if (token.length() > Invite.MAX_LENGTH) throw new IllegalArgumentException();
                invite = new Invite(value(token));
            } catch (IllegalArgumentException e) {
                error(token, R.string.invalid_invite);
                return;
            }
            token.getText().clear();
            go(Page.REVIEW);
        });
    }

    private void form(LinearLayout content) {
        Profile editing = page == Page.CREATE ? null : detail;
        boolean imported = invite != null || (editing != null && editing.imported());
        String initialName = invite != null ? invite.name : editing != null ? editing.name : "";
        String cidr = invite != null ? invite.subnet : editing != null ? editing.subnet : Network.DEFAULT_SUBNET;
        if (page == Page.CREATE) ui.body(content, R.string.create_body);
        if (page == Page.REVIEW) ui.body(content, R.string.review_body);
        EditText name = ui.field(content, R.id.name, R.string.name, initialName, R.string.name_hint, PLAIN);
        EditText subnet;
        if (imported) {
            subnet = null;
            ui.fact(content, R.string.subnet, cidr);
            int peers = invite != null ? invite.bootstrapCount : editing.bootstrapCount;
            ui.add(content, ui.text(getString(R.string.peer_count, peers), 14, ui.secondary, false), 6);
        } else {
            subnet = ui.field(content, R.id.subnet, R.string.subnet, cidr, 0, PLAIN);
        }
        EditText host = ui.field(content, R.id.hostname, R.string.hostname,
                editing != null ? editing.hostname : defaultHost(), 0, PLAIN);
        EditText ip = ui.field(content, R.id.ip, R.string.ip, editing != null ? editing.ip : "",
                R.string.automatic, PLAIN);
        EditText mtu = ui.field(content, R.id.mtu, R.string.mtu,
                String.valueOf(editing != null ? editing.mtu : 1280), 0, InputType.TYPE_CLASS_NUMBER);
        ui.action(content, editing == null ? R.string.save : R.string.save_changes, 0, true, () -> {
            String title = value(name);
            if (!Network.validName(title)) {
                error(name, R.string.invalid_name);
                return;
            }
            if (profiles.nameTaken(title, editing)) {
                error(name, R.string.duplicate);
                return;
            }
            Network network;
            try {
                network = Network.parse(imported ? cidr : value(subnet));
            } catch (IllegalArgumentException e) {
                if (subnet == null) message(getString(R.string.invalid_subnet));
                else error(subnet, R.string.invalid_subnet);
                return;
            }
            String hostname = value(host);
            if (!Network.validHost(hostname)) {
                error(host, R.string.invalid_host);
                return;
            }
            String address = value(ip);
            try {
                if (!address.isEmpty() && !network.assignable(address)) throw new IllegalArgumentException();
            } catch (IllegalArgumentException e) {
                error(ip, R.string.invalid_ip, network);
                return;
            }
            int size;
            try {
                size = Integer.parseInt(value(mtu));
                if (size < 576 || size > 9000) throw new NumberFormatException();
            } catch (NumberFormatException e) {
                error(mtu, R.string.invalid_mtu);
                return;
            }
            try {
                detail = profiles.save(editing, title, network.toString(), hostname, address, size, invite);
                go(page != Page.EDIT && detail == profiles.selected ? Page.STATUS : Page.DETAIL);
            } catch (IllegalArgumentException e) {
                message(e.getMessage());
            }
        });
    }

    private static String value(EditText input) {
        return input.getText().toString().trim();
    }

    private void error(EditText input, int message, Object... args) {
        input.requestFocus();
        input.setError(getString(message, args));
    }
}
