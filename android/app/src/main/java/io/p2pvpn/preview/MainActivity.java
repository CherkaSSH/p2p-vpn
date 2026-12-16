package io.p2pvpn.preview;

import android.animation.ValueAnimator;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.SharedPreferences;
import android.content.res.Configuration;
import android.graphics.Color;
import android.graphics.Insets;
import android.os.Build;
import android.os.Bundle;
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
        profiles = new Profiles(prefs);
        if (state != null) {
            page = Page.valueOf(state.getString("page"));
            origin = Page.valueOf(state.getString("origin"));
            detail = profiles.find(state.getString("detail"));
            if ((page == Page.DETAIL || page == Page.EDIT) && detail == null) page = Page.PROFILES;
            if (page == Page.REVIEW) {
                invite = new Invite(state.getString("name"), state.getString("subnet"),
                        state.getInt("peers"), state.getBoolean("hub"));
            }
        }
        root = ui.group(false);
        root.setBackgroundColor(ui.canvas);
        root.setFocusableInTouchMode(true);
        setContentView(root);
        if (Build.VERSION.SDK_INT >= 30) edgeToEdge(dark);
        render(false);
    }

    private void edgeToEdge(boolean dark) {
        Window window = getWindow();
        window.setDecorFitsSystemWindows(false);
        window.setStatusBarColor(Color.TRANSPARENT);
        window.setNavigationBarColor(Color.TRANSPARENT);
        int light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
        window.getInsetsController().setSystemBarsAppearance(dark ? 0 : light, light);
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            Insets safe = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout()
                    | WindowInsets.Type.ime());
            view.setPadding(safe.left, safe.top, safe.right, safe.bottom);
            return WindowInsets.CONSUMED;
        });
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        state.putString("page", page.name());
        state.putString("origin", origin.name());
        if (detail != null) state.putString("detail", detail.id);
        if (page == Page.REVIEW) {
            state.putString("name", invite.name);
            state.putString("subnet", invite.subnet);
            state.putInt("peers", invite.bootstrapCount);
            state.putBoolean("hub", invite.hub);
        }
        super.onSaveInstanceState(state);
    }

    @Override public void onBackPressed() {
        if (page == Page.STATUS) super.onBackPressed();
        else back();
    }

    private void back() {
        switch (page) {
            case CREATE: case JOIN: case DETAIL: go(origin); break;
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
        if (next != Page.REVIEW) invite = null;
        getSystemService(InputMethodManager.class).hideSoftInputFromWindow(root.getWindowToken(), 0);
        page = next;
        render(true);
    }

    private void render(boolean transition) {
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
        if (!rail && page.icon != 0) root.addView(navigation(false), MATCH_PARENT, WRAP_CONTENT);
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
            ui.add(bar, ui.text(getString(R.string.product), 22, ui.ink, true), 12);
            TextView preview = ui.text(getString(R.string.preview), 14, ui.secondary, true);
            preview.setGravity(Gravity.END);
            ui.add(bar, preview, 4);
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

    private void status(LinearLayout content, boolean split) {
        LinearLayout layout = ui.group(split);
        ui.add(content, layout, 24);
        LinearLayout state = ui.panel();
        state.setGravity(Gravity.CENTER_HORIZONTAL);
        ImageView art = ui.image(R.drawable.offline);
        art.setAdjustViewBounds(true);
        state.addView(art, WRAP_CONTENT, WRAP_CONTENT);
        TextView heading = ui.title(state, R.string.disconnected, 16);
        heading.setTextSize(26);
        heading.setGravity(Gravity.CENTER);
        TextView body = ui.text(getString(R.string.offline_body), 16, ui.secondary, false);
        body.setGravity(Gravity.CENTER);
        ui.add(state, body, 6);
        ui.add(layout, state, 0);
        LinearLayout network = ui.group(false);
        ui.add(layout, network, 28);
        if (profiles.selected == null) {
            ui.title(network, R.string.setup, 0);
            ui.body(network, R.string.setup_body);
            setupActions(network);
        } else {
            ui.title(network, R.string.selected_profile, 0);
            profileRow(network, profiles.selected, false);
            ui.action(network, R.string.manage, 0, true, () -> go(Page.PROFILES));
        }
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
        ui.title(content, R.string.empty_peers, 24);
        ui.body(content, R.string.peers_body);
        Profile p = profiles.selected;
        if (p != null) {
            ui.title(content, R.string.selected_profile, 28);
            profileRow(content, p, false);
            if (p.bootstrapCount > 0) {
                ui.add(content, ui.text(getString(R.string.peer_count, p.bootstrapCount), 16, ui.ink, true), 20);
                ui.body(content, R.string.peer_body);
            }
        }
        ui.action(content, R.string.manage, 0, true, () -> go(Page.PROFILES));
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
        if (detail != profiles.selected) {
            ui.action(content, R.string.select, 0, true, () -> {
                profiles.select(detail);
                go(Page.STATUS);
            });
        }
        ui.action(content, R.string.edit, 0, detail == profiles.selected, () -> go(Page.EDIT));
        ui.add(content, ui.button(R.string.delete, ui.error, Color.TRANSPARENT, () ->
                new AlertDialog.Builder(this).setTitle(getString(R.string.confirm_delete, detail.name))
                        .setMessage(R.string.delete_body).setNegativeButton(android.R.string.cancel, null)
                        .setPositiveButton(R.string.delete, (dialog, which) -> {
                            profiles.delete(detail);
                            detail = null;
                            go(Page.PROFILES);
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
                invite = Invite.read(value(token));
            } catch (IllegalArgumentException e) {
                error(token, R.string.invalid_invite);
                return;
            }
            token.getText().clear();
            go(Page.REVIEW);
        });
    }

    private void form(LinearLayout content) {
        Profile editing = page == Page.EDIT ? detail : null;
        boolean imported = invite != null || (editing != null && editing.imported());
        String initialName = editing != null ? editing.name : invite != null ? invite.name : "";
        String cidr = editing != null ? editing.subnet : invite != null ? invite.subnet : Network.DEFAULT_SUBNET;
        int peers = editing != null ? editing.bootstrapCount : invite != null ? invite.bootstrapCount : -1;
        boolean hub = editing != null ? editing.hub : invite != null && invite.hub;
        if (page == Page.CREATE) ui.body(content, R.string.create_body);
        if (page == Page.REVIEW) ui.body(content, R.string.review_body);
        EditText name = ui.field(content, R.id.name, R.string.name, initialName, R.string.name_hint, PLAIN);
        EditText subnet;
        if (imported) {
            subnet = null;
            ui.fact(content, R.string.subnet, cidr);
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
                error(subnet, R.string.invalid_subnet);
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
            detail = profiles.save(editing, title, network.toString(), hostname, address, size, peers, hub);
            go(editing == null ? Page.STATUS : Page.DETAIL);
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
