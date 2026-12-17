package io.p2pvpn.preview;

import android.app.Activity;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.os.Build;
import android.text.InputType;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.HashMap;
import java.util.Iterator;
import java.util.Map;

import static android.view.ViewGroup.LayoutParams.MATCH_PARENT;
import static android.view.ViewGroup.LayoutParams.WRAP_CONTENT;

/** Android controls with the desktop Daylight and Obsidian color roles. */
final class Ui {
    private final Activity activity;
    final int canvas, surface, ink, secondary, accent, onAccent, highlight, error;
    private final int outline;
    private final ColorStateList ripple;
    private static final Typeface MEDIUM = Typeface.create("sans-serif-medium", Typeface.NORMAL);

    Ui(Activity activity, boolean dark) {
        this.activity = activity;
        canvas = activity.getColor(dark ? R.color.obsidian_canvas : R.color.daylight_canvas);
        accent = activity.getColor(dark ? R.color.obsidian_primary : R.color.daylight_primary);
        surface = dark ? 0xff141822 : Color.WHITE;
        ink = dark ? 0xffeef2fa : 0xff111827;
        secondary = dark ? 0xffa8b3c7 : 0xff4b5563;
        onAccent = dark ? 0xff0a1322 : Color.WHITE;
        highlight = dark ? 0xff182236 : 0xffe8f0fe;
        outline = dark ? 0xff64748b : 0xff778397;
        error = dark ? 0xfff87171 : 0xffb42318;
        ripple = ColorStateList.valueOf(dark ? 0x36ffffff : 0x240a1322);
    }

    int dp(int value) {
        return Math.round(activity.getResources().getDisplayMetrics().density * value);
    }

    LinearLayout group(boolean horizontal) {
        LinearLayout group = new LinearLayout(activity);
        group.setOrientation(horizontal ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        return group;
    }

    void add(LinearLayout parent, View child, int gap) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT);
        if (parent.getOrientation() == LinearLayout.HORIZONTAL) {
            params.width = 0;
            params.weight = 1;
            params.setMarginStart(dp(gap));
        } else {
            params.topMargin = dp(gap);
        }
        parent.addView(child, params);
    }

    void pad(View v, int x, int y) {
        v.setPadding(dp(x), dp(y), dp(x), dp(y));
    }

    GradientDrawable shape(int color, int radius) {
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(color);
        bg.setCornerRadius(dp(radius));
        return bg;
    }

    void clickable(View view, int color, int radius, Runnable action) {
        view.setBackground(new RippleDrawable(ripple, shape(color, radius), null));
        view.setMinimumHeight(dp(48));
        view.setFocusable(true);
        view.setOnClickListener(v -> action.run());
    }

    LinearLayout panel() {
        LinearLayout group = group(false);
        group.setBackground(shape(surface, 18));
        pad(group, 20, 20);
        return group;
    }

    TextView text(CharSequence text, int sp, int color, boolean medium) {
        TextView v = new TextView(activity);
        v.setText(text);
        v.setTextSize(sp);
        v.setTextColor(color);
        v.setLineSpacing(dp(2), 1f);
        if (medium) v.setTypeface(MEDIUM);
        return v;
    }

    void update(TextView view, String value) {
        if (!TextUtils.equals(view.getText(), value)) view.setText(value);
    }

    TextView title(LinearLayout parent, int label, int gap) {
        TextView v = text(activity.getString(label), 20, ink, true);
        if (Build.VERSION.SDK_INT >= 28) v.setAccessibilityHeading(true);
        add(parent, v, gap);
        return v;
    }

    void body(LinearLayout parent, int label) {
        add(parent, text(activity.getString(label), 16, secondary, false), 6);
    }

    Drawable icon(int res, int color) {
        Drawable d = activity.getDrawable(res).mutate();
        d.setTint(color);
        return d;
    }

    ImageView image(int res) {
        ImageView v = new ImageView(activity);
        v.setImageResource(res);
        v.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        return v;
    }

    Button button(int label, int fg, int bg, Runnable action) {
        Button v = new Button(activity);
        v.setText(label);
        v.setTextSize(16);
        v.setAllCaps(false);
        v.setSingleLine(false);
        v.setLetterSpacing(0);
        v.setTypeface(MEDIUM);
        v.setMinWidth(0);
        v.setMinimumWidth(0);
        v.setStateListAnimator(null);
        v.setElevation(0f);
        v.setBackgroundTintList(null);
        v.setTextColor(fg);
        clickable(v, bg, 14, action);
        pad(v, 16, 13);
        return v;
    }

    void action(LinearLayout parent, int label, int icon, boolean primary, Runnable click) {
        int color = primary ? onAccent : accent;
        Button v = button(label, color, primary ? accent : surface, click);
        if (icon != 0) {
            v.setCompoundDrawablesRelativeWithIntrinsicBounds(icon(icon, color), null, null, null);
            v.setCompoundDrawablePadding(dp(12));
            v.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
        }
        add(parent, v, primary ? 20 : 10);
    }

    void fact(LinearLayout parent, int label, String value) {
        add(parent, text(activity.getString(label), 14, secondary, false),
                parent.getChildCount() == 0 ? 0 : 14);
        add(parent, text(value, 16, ink, true), 1);
    }

    void row(LinearLayout parent, String label, String detail, boolean selected, Runnable click) {
        LinearLayout row = group(true);
        row.setGravity(Gravity.CENTER_VERTICAL);
        clickable(row, selected ? highlight : surface, 14, click);
        pad(row, 16, 14);
        LinearLayout lines = group(false);
        add(lines, text(label, 18, ink, true), 0);
        add(lines, text(detail, 14, secondary, false), 2);
        if (selected) add(lines, text(activity.getString(R.string.selected), 14, accent, true), 4);
        add(row, lines, 0);
        ImageView arrow = image(R.drawable.ic_next);
        arrow.setColorFilter(secondary);
        row.addView(arrow, dp(24), dp(24));
        add(parent, row, 10);
    }

    /** Keep rows in place across polls, even if the registry returns peers in a different order. */
    final class PeerList {
        private final LinearLayout list = group(false);
        private final LinearLayout empty = group(false);
        private final Map<String, PeerRow> rows = new HashMap<>();

        PeerList(LinearLayout parent) {
            title(empty, R.string.empty_peers, 24);
            body(empty, R.string.discovering);
            add(parent, empty, 0);
            add(parent, list, 0);
        }

        void update(JSONArray peers) {
            empty.setVisibility(peers.length() == 0 ? View.VISIBLE : View.GONE);
            for (int i = 0; i < peers.length(); i++) {
                JSONObject peer = peers.optJSONObject(i);
                String id = peer.optString("endpoint_id");
                PeerRow row = rows.get(id);
                if (row == null) {
                    row = new PeerRow(id);
                    add(list, row.layout, 12);
                    rows.put(id, row);
                }
                row.bind(peer);
                row.seen = true;
            }
            Iterator<PeerRow> it = rows.values().iterator();
            while (it.hasNext()) {
                PeerRow row = it.next();
                if (!row.seen) {
                    list.removeView(row.layout);
                    it.remove();
                }
                row.seen = false;
            }
        }
    }

    private final class PeerRow {
        final LinearLayout layout = panel();
        final TextView name = text("", 18, ink, true);
        final TextView status = text("", 16, secondary, true);
        final TextView path = text("", 14, secondary, false);
        boolean seen;
        private String ip;
        private boolean online;
        private long latency;

        PeerRow(String id) {
            add(layout, name, 0);
            add(layout, status, 4);
            add(layout, path, 6);
            add(layout, text(activity.getString(R.string.peer_id, id), 14, secondary, false), 6);
        }

        void bind(JSONObject peer) {
            String host = peer.optString("hostname");
            update(name, host.isEmpty() ? activity.getString(R.string.unknown_peer) : host);
            String route = peer.isNull("path") ? "" : peer.optString("path");
            update(path, route);
            path.setVisibility(route.isEmpty() ? View.GONE : View.VISIBLE);
            String address = peer.isNull("ip") ? "" : peer.optString("ip");
            boolean connected = "connected".equals(peer.optString("state"));
            long rtt = peer.isNull("rtt_ms") ? -1 : Math.round(peer.optDouble("rtt_ms"));
            if (address.equals(ip) && connected == online && rtt == latency) return;
            ip = address;
            online = connected;
            latency = rtt;
            String line = activity.getString(online ? R.string.peer_online : R.string.peer_offline);
            if (!ip.isEmpty()) line += "  ·  " + ip;
            if (latency >= 0) line += "  ·  " + activity.getString(R.string.peer_rtt, latency);
            status.setTextColor(online ? accent : secondary);
            status.setText(line);
        }
    }

    EditText field(LinearLayout parent, int id, int label, String value, int hint, int type) {
        TextView caption = text(activity.getString(label), 14, ink, true);
        caption.setLabelFor(id);
        add(parent, caption, 18);
        EditText edit = new EditText(activity);
        edit.setId(id);
        edit.setSingleLine(true);
        edit.setInputType(type);
        edit.setTextColor(ink);
        edit.setHintTextColor(secondary);
        edit.setTypeface(type == InputType.TYPE_CLASS_NUMBER ? Typeface.MONOSPACE : Typeface.DEFAULT);
        edit.setTextSize(16);
        edit.setText(value);
        if (hint != 0) edit.setHint(hint);
        edit.setMinimumHeight(dp(52));
        GradientDrawable bg = shape(surface, 10);
        ColorStateList stroke = new ColorStateList(new int[][] {
                {android.R.attr.state_focused}, {}}, new int[] {accent, outline});
        bg.setStroke(dp(1), stroke);
        edit.setBackground(bg);
        pad(edit, 14, 12);
        add(parent, edit, 6);
        return edit;
    }
}
