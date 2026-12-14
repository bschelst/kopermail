// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.text.InputType;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.Switch;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.net.Inet4Address;
import java.util.Locale;

/** The screen of the gateway: status, how kopermail connects, users and the sessions. */
public final class MainActivity extends Activity {
    private static final int INK = Color.rgb(24, 31, 48);
    private static final int MUTED = Color.rgb(96, 104, 120);
    private static final int ACCENT = Color.rgb(184, 92, 36);
    private static final int REFRESH_MS = 2000;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable refresher = new Runnable() {
        @Override public void run() {
            refresh();
            main.postDelayed(this, REFRESH_MS);
        }
    };

    private TextView adbWarning;
    private TextView health;
    /** dot and label in the top of the gateway card: running, paused, stopped */
    private View statusDot;
    private TextView statusChip;
    private TextView addressValue;
    private TextView certValue;
    private Button toggle;
    /** pause or resume the traffic by hand, only while the gateway runs */
    private Button pause;
    /** without a user the gateway does not start, so start is off till there is one */
    private boolean hasUsers;
    private Button copyAddress;
    private Button copyFingerprint;
    private TextView batteryNote;
    private Button battery;
    /** what the copy buttons give, null when there is nothing (no wi-fi, no certificate) */
    private String address;
    private String fingerprint;
    private EditText listen;
    private TextView listenLabel;
    private LinearLayout userList;
    private LinearLayout sessionList;
    private TextView totals;
    /** the three numbers on top of the sessions tab */
    private TextView sumLive;
    private TextView sumIn;
    private TextView sumOut;
    private static final int LINE = Color.rgb(214, 218, 226);
    private static final int GOOD = Color.rgb(30, 132, 80);
    private static final int BAD = Color.rgb(176, 32, 32);

    // ---- tabs: gateway, sessions, users ----
    private static final String TAB = "tab";
    private static final String[] TAB_NAMES = {"Gateway", "Sessions", "Users"};
    private final View[] pages = new View[3];
    private final TextView[] tabs = new TextView[3];
    private final View[] marks = new View[3];
    private ScrollView scroll;
    private int tab;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        // users, adresses and the certificate are on this screen: no screenshot,
        // no screen recording, a blank thumbnail in the recent apps
        getWindow().setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE);
        GatewayService.channels(this);
        if (Build.VERSION.SDK_INT >= 33) {
            requestPermissions(new String[]{"android.permission.POST_NOTIFICATIONS"}, 7);
        }
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.rgb(245, 247, 251));
        root.addView(header(), full());
        root.addView(adbWarningView(), full());
        root.addView(tabBar(), full());

        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setPadding(dp(16), dp(8), dp(16), dp(24));
        pages[0] = gatewaySection();
        pages[1] = sessionSection();
        pages[2] = userSection();
        for (View p : pages) body.addView(p);
        scroll = new ScrollView(this);
        scroll.addView(body);
        root.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        showTab(state != null ? state.getInt(TAB, 0) : 0);

        if (Build.VERSION.SDK_INT >= 30) {
            // android 15 draws the app edge to edge, the header went under the status bar
            root.setOnApplyWindowInsetsListener((v, insets) -> {
                android.graphics.Insets bars = insets.getInsets(
                        android.view.WindowInsets.Type.systemBars()
                                | android.view.WindowInsets.Type.ime());
                v.setPadding(bars.left, bars.top, bars.right, bars.bottom);
                return android.view.WindowInsets.CONSUMED;
            });
        }
        setContentView(root);
    }

    @Override protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        out.putInt(TAB, tab);
    }

    // ---- layout ----

    /** three tabs under the header, a copper line under the one that is open */
    private View tabBar() {
        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.VERTICAL);
        bar.setBackgroundColor(Color.WHITE);
        LinearLayout row = new LinearLayout(this);
        TypedValue ripple = new TypedValue();
        boolean hasRipple = getTheme().resolveAttribute(android.R.attr.selectableItemBackground, ripple, true);
        for (int i = 0; i < 3; i++) {
            final int which = i;
            LinearLayout cell = new LinearLayout(this);
            cell.setOrientation(LinearLayout.VERTICAL);
            if (hasRipple) cell.setBackgroundResource(ripple.resourceId);
            TextView t = new TextView(this);
            t.setText(TAB_NAMES[i]);
            t.setTextSize(14);
            t.setGravity(Gravity.CENTER);
            t.setMaxLines(1);
            t.setPadding(dp(4), dp(14), dp(4), dp(12));
            cell.addView(t, full());
            View mark = new View(this);
            mark.setBackgroundColor(ACCENT);
            LinearLayout.LayoutParams m = new LinearLayout.LayoutParams(-1, dp(3));
            m.setMargins(dp(20), 0, dp(20), 0);
            cell.addView(mark, m);
            cell.setOnClickListener(v -> showTab(which));
            tabs[i] = t;
            marks[i] = mark;
            row.addView(cell, new LinearLayout.LayoutParams(0, -2, 1));
        }
        bar.addView(row, full());
        View rule = new View(this);
        rule.setBackgroundColor(Color.rgb(214, 218, 226));
        bar.addView(rule, new LinearLayout.LayoutParams(-1, Math.max(1, dp(1) / 2)));
        return bar;
    }

    private void showTab(int which) {
        tab = Math.max(0, Math.min(pages.length - 1, which));
        for (int i = 0; i < pages.length; i++) {
            boolean on = i == tab;
            pages[i].setVisibility(on ? View.VISIBLE : View.GONE);
            tabs[i].setTextColor(on ? INK : MUTED);
            tabs[i].setTypeface(null, on ? Typeface.BOLD : Typeface.NORMAL);
            marks[i].setVisibility(on ? View.VISIBLE : View.INVISIBLE);
            tabs[i].setSelected(on);
        }
        if (scroll != null) scroll.scrollTo(0, 0);
    }

    /** "Sessions 2" with the connected ones, "Users 3": what is behind a tab without opening it */
    private void tabCount(int i, int n) {
        String text = n > 0 ? TAB_NAMES[i] + "  " + n : TAB_NAMES[i];
        if (!text.contentEquals(tabs[i].getText())) tabs[i].setText(text);
    }

    /** a page of a tab: the tab says already what it is, so no heading */
    private LinearLayout page() {
        LinearLayout s = new LinearLayout(this);
        s.setOrientation(LinearLayout.VERTICAL);
        s.setPadding(0, dp(12), 0, dp(4));
        return s;
    }

    private View header() {
        LinearLayout header = new LinearLayout(this);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.setPadding(dp(16), dp(12), dp(16), dp(12));
        header.setBackgroundColor(INK);
        ImageView logo = new ImageView(this);
        logo.setImageResource(R.drawable.kopermail_gateway);
        header.addView(logo, new LinearLayout.LayoutParams(dp(32), dp(32)));
        TextView title = new TextView(this);
        title.setText("Kopermail Gateway");
        title.setTextColor(Color.WHITE);
        title.setTextSize(20);
        title.setTypeface(null, Typeface.BOLD);
        title.setPadding(dp(12), 0, 0, 0);
        header.addView(title, new LinearLayout.LayoutParams(0, -2, 1));
        TextView menu = new TextView(this);
        menu.setText("☰");
        menu.setTextColor(Color.WHITE);
        menu.setTextSize(24);
        menu.setPadding(dp(12), dp(4), dp(4), dp(4));
        menu.setContentDescription("Menu");
        menu.setOnClickListener(v -> AppMenu.show(this, v));
        header.addView(menu, wrap());
        return header;
    }

    private View gatewaySection() {
        LinearLayout s = page();

        // state of the gateway with start, stop and pause, the same look as a session card
        LinearLayout status = cardBox();
        LinearLayout top = row();
        statusDot = dot(MUTED);
        top.addView(statusDot, dotParams());
        top.addView(cardTitle("Gateway"), new LinearLayout.LayoutParams(0, -2, 1));
        statusChip = new TextView(this);
        top.addView(statusChip, chipParams());
        status.addView(top, full());
        health = line(status, "", 13, MUTED);
        health.setPadding(dp(20), dp(2), 0, 0);
        listenLabel = line(status, "Listen on (address:port, 0.0.0.0 = every network of the phone)", 12, MUTED);
        listenLabel.setPadding(0, dp(12), 0, 0);
        listen = new EditText(this);
        listen.setSingleLine(true);
        listen.setTextSize(14);
        listen.setText(GatewayService.listen(this));
        listen.setHint(GatewayService.DEFAULT_LISTEN);
        status.addView(listen, full());
        toggle = button("Start gateway", true);
        toggle.setOnClickListener(v -> startOrStop());
        pause = button("Pause traffic", false);
        pause.setOnClickListener(v -> {
            TrafficPause.setByHand(this, !TrafficPause.byHand(this));
            main.postDelayed(this::refresh, 300);
        });
        LinearLayout buttons = row();
        buttons.setGravity(Gravity.END | Gravity.CENTER_VERTICAL);
        buttons.setPadding(0, dp(14), 0, 0);
        buttons.addView(pause, gap(wrap()));
        buttons.addView(toggle, wrap());
        status.addView(buttons, full());
        s.addView(status, cardGap(full()));

        // what to type in kopermail, each value in its own grey box
        LinearLayout conn = cardBox();
        conn.addView(cardTitle("Connect Kopermail"), full());
        line(conn, "In Kopermail: Settings > Gateway", 13, MUTED);
        addressValue = field(conn, "Address");
        certValue = field(conn, "Certificate");
        LinearLayout copies = row();
        copies.setGravity(Gravity.END | Gravity.CENTER_VERTICAL);
        copies.setPadding(0, dp(14), 0, 0);
        copyAddress = button("Copy address", false);
        copyAddress.setOnClickListener(v -> copy("Address", address));
        copyFingerprint = button("Copy certificate", false);
        copyFingerprint.setOnClickListener(v -> copy("Certificate", fingerprint));
        copies.addView(copyAddress, gap(wrap()));
        copies.addView(copyFingerprint, wrap());
        conn.addView(copies, full());
        s.addView(conn, cardGap(full()));

        LinearLayout opts = cardBox();
        opts.addView(cardTitle("Options"), full());
        opts.addView(mobileSwitch(), spaced(full()));
        opts.addView(divider(), dividerParams());
        opts.addView(lockSwitch(), spaced(full()));
        opts.addView(divider(), dividerParams());
        opts.addView(bootSwitch(), spaced(full()));
        s.addView(opts, cardGap(full()));

        LinearLayout power = cardBox();
        power.addView(cardTitle("Battery"), full());
        power.addView(batteryRow(), full());
        s.addView(power, cardGap(full()));
        return s;
    }

    /** a white card as the sessions have, for one part of a page */
    private LinearLayout cardBox() {
        LinearLayout b = new LinearLayout(this);
        b.setOrientation(LinearLayout.VERTICAL);
        b.setPadding(dp(16), dp(14), dp(16), dp(14));
        b.setBackground(card());
        return b;
    }

    private LinearLayout.LayoutParams cardGap(LinearLayout.LayoutParams p) {
        p.setMargins(0, dp(10), 0, dp(2));
        return p;
    }

    private TextView cardTitle(String text) {
        TextView t = new TextView(this);
        t.setText(text);
        t.setTextSize(16);
        t.setTextColor(INK);
        t.setTypeface(null, Typeface.BOLD);
        t.setMaxLines(1);
        t.setEllipsize(android.text.TextUtils.TruncateAt.END);
        return t;
    }

    /** label small, the value under it in a grey box, selectable for a copy by hand */
    private TextView field(LinearLayout parent, String label) {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(10), dp(8), dp(10), dp(8));
        GradientDrawable g = new GradientDrawable();
        g.setColor(Color.rgb(245, 247, 251));
        g.setCornerRadius(dp(8));
        box.setBackground(g);
        TextView l = new TextView(this);
        l.setText(label);
        l.setTextSize(12);
        l.setTextColor(MUTED);
        box.addView(l, full());
        TextView v = new TextView(this);
        v.setTextSize(14);
        v.setTextColor(INK);
        v.setTypeface(Typeface.MONOSPACE);
        v.setTextIsSelectable(true);
        box.addView(v, full());
        LinearLayout.LayoutParams p = full();
        p.setMargins(0, dp(8), 0, 0);
        parent.addView(box, p);
        return v;
    }

    private View divider() {
        View r = new View(this);
        r.setBackgroundColor(LINE);
        return r;
    }

    private LinearLayout.LayoutParams dividerParams() {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
                Math.max(1, dp(1)));
        lp.setMargins(0, dp(4), 0, dp(4));
        return lp;
    }

    private View dot(int tone) {
        View d = new View(this);
        tint(d, tone);
        return d;
    }

    private static void tint(View dot, int tone) {
        GradientDrawable round = new GradientDrawable();
        round.setShape(GradientDrawable.OVAL);
        round.setColor(tone);
        dot.setBackground(round);
    }

    private LinearLayout.LayoutParams dotParams() {
        LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(dp(10), dp(10));
        p.setMarginEnd(dp(10));
        return p;
    }

    /** the small label right of a card title: the tone as text, a faint tone behind */
    private void chip(TextView chip, String text, int tone) {
        if (!text.contentEquals(chip.getText())) chip.setText(text);
        chip.setTextSize(12);
        chip.setTextColor(tone);
        chip.setTypeface(null, Typeface.BOLD);
        chip.setPadding(dp(10), dp(3), dp(10), dp(3));
        GradientDrawable pill = new GradientDrawable();
        pill.setCornerRadius(dp(12));
        pill.setColor(Color.argb(28, Color.red(tone), Color.green(tone), Color.blue(tone)));
        chip.setBackground(pill);
    }

    private LinearLayout.LayoutParams chipParams() {
        LinearLayout.LayoutParams cp = wrap();
        cp.setMarginStart(dp(8));
        return cp;
    }

    /**
     * Android stops apps with a restricted battery while the screen is off: the pages of
     * the sessions then answer kopermail no more. The button opens the place to set it to
     * unrestricted, the text says how it is now.
     */
    private View batteryRow() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        batteryNote = new TextView(this);
        batteryNote.setTextSize(14);
        box.addView(batteryNote, full());
        battery = button("Battery settings", false);
        battery.setOnClickListener(v -> openBatterySettings());
        LinearLayout r = row();
        r.setGravity(Gravity.END | Gravity.CENTER_VERTICAL);
        r.addView(battery, wrap());
        box.addView(r, spaced(full()));
        refreshBattery();
        return box;
    }

    private boolean batteryFree() {
        android.os.PowerManager pm = getSystemService(android.os.PowerManager.class);
        return pm != null && pm.isIgnoringBatteryOptimizations(getPackageName());
    }

    private void refreshBattery() {
        if (batteryNote == null) return;
        boolean free = batteryFree();
        batteryNote.setText(free
                ? "Battery: unrestricted. The gateway keeps running with the screen off."
                : "Battery: restricted. With the screen off Android can stop the gateway, "
                        + "mail in Kopermail then hangs. Set it to Unrestricted.");
        batteryNote.setTextColor(free ? MUTED : ACCENT);
        battery.setText(free ? "Battery settings" : "Allow unrestricted battery");
    }

    /** the question of android itself when it is restricted, else the app settings */
    private void openBatterySettings() {
        android.net.Uri me = android.net.Uri.parse("package:" + getPackageName());
        Intent ask = new Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, me);
        Intent app = new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, me);
        try {
            startActivity(batteryFree() ? app : ask);
        } catch (android.content.ActivityNotFoundException | SecurityException e) {
            try {
                startActivity(app);
            } catch (android.content.ActivityNotFoundException missing) {
                startActivity(new Intent(Settings.ACTION_SETTINGS));
            }
        }
    }

    /** off by default: on mobile data the gateway pauses itself, on wi-fi it goes on */
    private View mobileSwitch() {
        Switch mobile = new Switch(this);
        mobile.setText("Pause traffic on mobile data. Kopermail stays connected and "
                + "goes on by itself on wi-fi");
        mobile.setTextSize(14);
        mobile.setTextColor(INK);
        mobile.setChecked(TrafficPause.onMobileWanted(this));
        mobile.setOnCheckedChangeListener((v, on) -> {
            TrafficPause.setOnMobile(this, on);
            main.postDelayed(this::refresh, 300);
        });
        return mobile;
    }

    /** off by default. with the fingerprint lock on, the phone only asks to start it */
    private View bootSwitch() {
        Switch boot = new Switch(this);
        boot.setText("Start the gateway when the phone restarts. With the fingerprint lock on, "
                + "a notification asks to start it");
        boot.setTextSize(14);
        boot.setTextColor(INK);
        boot.setChecked(BootStart.wanted(this));
        boot.setOnCheckedChangeListener((v, on) -> {
            if (on == BootStart.wanted(this)) return;
            // the same lock as the start button: else a switch starts what the button guards
            v.setChecked(!on);
            guarded(on ? "Start the gateway after a restart" : "Stop starting after a restart",
                    () -> {
                        BootStart.setWanted(this, on);
                        v.setChecked(on);
                    });
        });
        return boot;
    }

    private View lockSwitch() {
        Switch lock = new Switch(this);
        lock.setText("Ask fingerprint or PIN before the gateway starts, a session page opens "
                + "or users and sessions change");
        lock.setTextSize(14);
        lock.setTextColor(INK);
        lock.setChecked(Unlock.wanted(this));
        lock.setOnCheckedChangeListener((v, on) -> {
            if (on == Unlock.wanted(this)) return;
            if (on) {
                String why = Unlock.cannotAsk(this);
                if (why != null) {
                    v.setChecked(false);
                    Toast.makeText(this, why, Toast.LENGTH_LONG).show();
                    return;
                }
                Unlock.setWanted(this, true);
                return;
            }
            // off only with the fingerprint, else the switch is no lock at all
            v.setChecked(true);
            guarded("Turn off the fingerprint lock", () -> {
                Unlock.setWanted(this, false);
                v.setChecked(false);
            });
        });
        return lock;
    }

    /** Runs `action` after fingerprint or pin when the lock is on, else at once. */
    private void guarded(String why, Runnable action) {
        Unlock.then(this, why, action, () -> { });
    }

    private View sessionSection() {
        LinearLayout s = page();
        LinearLayout summary = row();
        sumLive = stat(summary, "Connected");
        sumIn = stat(summary, "Received");
        sumOut = stat(summary, "Sent");
        s.addView(summary, full());
        totals = line(s, "", 12, MUTED);
        totals.setPadding(dp(2), dp(6), 0, 0);
        sessionList = new LinearLayout(this);
        sessionList.setOrientation(LinearLayout.VERTICAL);
        s.addView(sessionList, full());
        return s;
    }

    private View userSection() {
        LinearLayout s = page();
        line(s, "Kopermail signs in to the gateway with one of these (Settings > Gateway).", 13, MUTED);
        userList = new LinearLayout(this);
        userList.setOrientation(LinearLayout.VERTICAL);
        s.addView(userList, full());
        EditText name = new EditText(this);
        name.setHint("user name (a-z, 0-9, . - _)");
        name.setSingleLine(true);
        name.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        EditText pass = new EditText(this);
        pass.setHint("password");
        pass.setSingleLine(true);
        pass.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        TextView result = new TextView(this);
        result.setTextSize(13);
        Button add = button("Add user or set password", true);
        add.setOnClickListener(v -> guarded("Add a user or set a password", () -> {
            String n = name.getText().toString().trim();
            String p = pass.getText().toString();
            pass.setText("");
            String dir = GatewayService.dataDir(this);
            // argon2 takes a moment, not on the main thread
            new Thread(() -> {
                String answer = Native.setUser(dir, n, p);
                main.post(() -> {
                    result.setTextColor(Native.failed(answer) ? BAD : MUTED);
                    result.setText(Native.failed(answer) ? Native.why(answer) : "Saved " + n);
                    refreshUsers();
                    refresh();
                });
            }, "gateway-user").start();
        }));
        LinearLayout form = cardBox();
        form.addView(cardTitle("Add a user or change a password"), full());
        line(form, "The same name again sets a new password.", 13, MUTED);
        form.addView(name, full());
        form.addView(pass, full());
        form.addView(add, right(spaced(wrap())));
        form.addView(result, full());
        s.addView(form, cardGap(full()));
        return s;
    }

    /** one user as a card: first letter in a copper circle, the name, remove */
    private View userCard(String n, String dir) {
        LinearLayout c = cardBox();
        LinearLayout r = row();
        TextView initial = new TextView(this);
        initial.setText(n.isEmpty() ? "?" : n.substring(0, 1).toUpperCase(Locale.ROOT));
        initial.setTextSize(15);
        initial.setTypeface(null, Typeface.BOLD);
        initial.setTextColor(ACCENT);
        initial.setGravity(Gravity.CENTER);
        GradientDrawable round = new GradientDrawable();
        round.setShape(GradientDrawable.OVAL);
        round.setColor(Color.argb(28, Color.red(ACCENT), Color.green(ACCENT), Color.blue(ACCENT)));
        initial.setBackground(round);
        LinearLayout.LayoutParams ip = new LinearLayout.LayoutParams(dp(36), dp(36));
        ip.setMarginEnd(dp(12));
        r.addView(initial, ip);
        r.addView(cardTitle(n), new LinearLayout.LayoutParams(0, -2, 1));
        Button remove = button("Remove", false);
        remove.setOnClickListener(v -> guarded("Remove the user " + n, () -> {
            Native.removeUser(dir, n);
            refreshUsers();
            refresh();
        }));
        r.addView(remove, wrap());
        c.addView(r, full());
        return c;
    }

    // ---- buttons in the kopermail colour, flat with round corners ----

    /** primary: copper with white text, else a copper outline */
    private Button button(String text, boolean primary) {
        Button b = new Button(this);
        b.setText(text);
        b.setAllCaps(false);
        b.setTextSize(14);
        b.setTypeface(null, Typeface.BOLD);
        b.setTextColor(primary ? Color.WHITE : ACCENT);
        b.setMinHeight(0);
        b.setMinimumHeight(0);
        b.setMinWidth(0);
        b.setMinimumWidth(0);
        b.setPadding(dp(18), dp(10), dp(18), dp(10));
        // no grey shadow of the old theme
        b.setStateListAnimator(null);
        b.setElevation(0);
        GradientDrawable shape = new GradientDrawable();
        shape.setCornerRadius(dp(8));
        if (primary) {
            shape.setColor(ACCENT);
        } else {
            shape.setColor(Color.TRANSPARENT);
            shape.setStroke(Math.max(1, dp(1)), ACCENT);
        }
        int press = primary ? Color.argb(70, 0, 0, 0) : Color.argb(40, 184, 92, 36);
        b.setBackground(new RippleDrawable(ColorStateList.valueOf(press), shape, null));
        return b;
    }

    private LinearLayout row() {
        LinearLayout r = new LinearLayout(this);
        r.setOrientation(LinearLayout.HORIZONTAL);
        r.setGravity(Gravity.CENTER_VERTICAL);
        return r;
    }

    private LinearLayout.LayoutParams gap(LinearLayout.LayoutParams p) {
        p.setMarginEnd(dp(10));
        return p;
    }

    private LinearLayout.LayoutParams spaced(LinearLayout.LayoutParams p) {
        p.setMargins(0, dp(10), 0, dp(6));
        return p;
    }

    private static LinearLayout.LayoutParams right(LinearLayout.LayoutParams p) {
        p.gravity = Gravity.END;
        return p;
    }


    /** our own background does not grey out by itself, so a disabled button gets faint */
    private static void enable(Button b, boolean on) {
        b.setEnabled(on);
        b.setAlpha(on ? 1f : 0.4f);
    }

    private TextView line(LinearLayout parent, String text, int size, int color) {
        TextView v = new TextView(this);
        v.setText(text);
        v.setTextSize(size);
        v.setTextColor(color);
        v.setLineSpacing(dp(2), 1.0f);
        v.setPadding(0, dp(2), 0, dp(2));
        parent.addView(v, full());
        return v;
    }

    private static LinearLayout.LayoutParams full() {
        return new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT);
    }

    private static LinearLayout.LayoutParams wrap() {
        return new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT);
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    // ---- actions ----

    private void startOrStop() {
        if (running()) {
            stopService(new Intent(this, GatewayService.class));
            main.postDelayed(this::refresh, 700);
            return;
        }
        Unlock.then(this, "Start the gateway", () -> {
            GatewayService.setListen(this, listen.getText().toString().trim());
            GatewayService.startError = null;
            startForegroundService(new Intent(this, GatewayService.class));
            main.postDelayed(this::refresh, 700);
        }, () -> { });
    }

    private boolean running() {
        return GatewayService.host != null && !Native.failed(Native.stats())
                && Native.stats().contains("\"running\":true");
    }

    // ---- refresh ----

    private void refresh() {
        adbWarning.setVisibility(debuggingOn() ? View.VISIBLE : View.GONE);
        JSONObject stats;
        try {
            stats = new JSONObject(Native.stats());
        } catch (Exception e) {
            health.setText("The gateway gives no status: " + e.getMessage());
            tint(statusDot, BAD);
            chip(statusChip, "Unknown", BAD);
            return;
        }
        boolean on = stats.optBoolean("running");
        toggle.setText(on ? "Stop gateway" : "Start gateway");
        enable(toggle, on || hasUsers);
        pause.setVisibility(on ? View.VISIBLE : View.GONE);
        pause.setText(TrafficPause.byHand(this) ? "Resume traffic" : "Pause traffic");
        // the address only matters before the start, the line above says where it listens
        listen.setVisibility(on ? View.GONE : View.VISIBLE);
        listenLabel.setVisibility(on ? View.GONE : View.VISIBLE);
        String err = GatewayService.startError;
        String paused = on ? TrafficPause.why(this) : null;
        int tone = !on ? (err != null ? BAD : MUTED) : paused != null ? ACCENT : GOOD;
        tint(statusDot, tone);
        chip(statusChip, !on ? "Stopped" : paused != null ? "Paused" : "Running", tone);
        String said;
        if (!on && !hasUsers) {
            said = "First add a user under Users, Kopermail signs in to the gateway with it.";
        } else if (!on) {
            said = err != null ? err : "Kopermail can not connect while it is stopped.";
        } else {
            String last = stats.optString("last_error", "");
            said = (paused != null ? paused + ", Kopermail stays connected. " : "")
                    + stats.optString("health")
                    + (last.isEmpty() || "null".equals(last) ? "" : "\nLast problem: " + last);
        }
        if (!said.contentEquals(health.getText())) health.setText(said);
        showConnect();
        showSessions(stats.optJSONObject("traffic"));
    }

    private void showConnect() {
        String port = GatewayService.listen(this);
        port = port.substring(port.lastIndexOf(':') + 1);
        String ip = wifiAddress();
        String fp = Native.fingerprint(GatewayService.dataDir(this));
        address = ip == null ? null : ip + ":" + port;
        fingerprint = Native.failed(fp) ? null : fp;
        enable(copyAddress, address != null);
        enable(copyFingerprint, fingerprint != null);
        String a = address == null ? "No Wi-Fi" : address;
        String c = fingerprint == null ? Native.why(fp) : fingerprint;
        // only when it changed, else a selection in the text is gone every 2 seconds
        if (!a.contentEquals(addressValue.getText())) addressValue.setText(a);
        if (!c.contentEquals(certValue.getText())) certValue.setText(c);
    }

    private void copy(String label, String value) {
        if (value == null) return;
        ClipboardManager cb = getSystemService(ClipboardManager.class);
        cb.setPrimaryClip(ClipData.newPlainText(label, value));
        // android 13 and later shows its own "copied" bubble
        if (Build.VERSION.SDK_INT < 33) Toast.makeText(this, label + " copied", Toast.LENGTH_SHORT).show();
    }

    private String wifiAddress() {
        ConnectivityManager cm = getSystemService(ConnectivityManager.class);
        LinkProperties lp = cm.getLinkProperties(cm.getActiveNetwork());
        if (lp == null) return null;
        for (LinkAddress a : lp.getLinkAddresses()) {
            if (a.getAddress() instanceof Inet4Address && !a.getAddress().isLoopbackAddress()) {
                return a.getAddress().getHostAddress();
            }
        }
        return null;
    }

    private void showSessions(JSONObject traffic) {
        sessionList.removeAllViews();
        SessionHost host = GatewayService.host;
        String[] owners = host != null ? host.owners() : new String[SessionHost.SLOTS + 1];
        JSONArray conns = traffic != null ? traffic.optJSONArray("conns") : null;
        int free = 0, live = 0;
        for (int i = 1; i <= SessionHost.SLOTS; i++) {
            String owner = owners[i];
            if (owner == null) {
                free++;
                continue;
            }
            if (host != null && host.connected(i)) live++;
            sessionList.addView(sessionBlock(host, i, owner, connOf(conns, owner)), spaced(full()));
        }
        // one line for the free places, five times "free" said nothing
        TextView places = line(sessionList, free == SessionHost.SLOTS
                ? "No sessions yet. Kopermail opens one per account when it connects (at most "
                        + SessionHost.SLOTS + ")."
                : free + " of " + SessionHost.SLOTS + " places free", 13, MUTED);
        places.setGravity(free == SessionHost.SLOTS ? Gravity.START : Gravity.CENTER_HORIZONTAL);
        places.setPadding(0, dp(12), 0, 0);
        tabCount(1, live);
        sumLive.setText(live + " / " + SessionHost.SLOTS);
        // the json of the gateway calls bytes in "i" and out "o"
        JSONObject all = traffic != null ? traffic.optJSONObject("since_start") : null;
        sumIn.setText(all == null ? "–" : size(all.optLong("i")));
        sumOut.setText(all == null ? "–" : size(all.optLong("o")));
        String sum = traffic == null ? ""
                : traffic.optLong("served") + " connections served since the start";
        totals.setText(sum);
        // no empty line taking space when the gateway is off
        totals.setVisibility(sum.isEmpty() ? View.GONE : View.VISIBLE);
    }

    static JSONObject connOf(JSONArray conns, String owner) {
        if (conns == null) return null;
        // the owner has the account id itself, the stats only its pseudonym
        String key = statsKey(owner);
        for (int c = 0; c < conns.length(); c++) {
            JSONObject conn = conns.optJSONObject(c);
            if (conn != null && key.equals(conn.optString("user") + "/" + conn.optString("account"))) {
                return conn;
            }
        }
        return null;
    }

    /** "user/account id" as the stats of the gateway name it: "user/acct-1a2b3c4d" */
    static String statsKey(String owner) {
        int slash = owner.indexOf('/');
        if (slash < 0) return owner;
        return owner.substring(0, slash + 1) + pseudo(owner.substring(slash + 1));
    }

    /** The same as logging::pseudo in rust: fnv-1a over the utf-8 bytes, upper 32 bits. */
    static String pseudo(String id) {
        long h = 0xcbf29ce484222325L;
        for (byte b : id.getBytes(java.nio.charset.StandardCharsets.UTF_8)) {
            h ^= b & 0xff;
            h *= 0x100000001b3L;
        }
        return String.format(Locale.ROOT, "acct-%08x", h >>> 32);
    }

    /** One used session: state, its numbers, open its page, disconnect or allow again. */
    private View sessionBlock(SessionHost host, int slot, String owner, JSONObject conn) {
        LinearLayout b = new LinearLayout(this);
        b.setOrientation(LinearLayout.VERTICAL);
        b.setPadding(dp(16), dp(14), dp(16), dp(14));
        b.setBackground(new RippleDrawable(ColorStateList.valueOf(Color.argb(30, 0, 0, 0)), card(), null));
        boolean live = host != null && host.connected(slot);
        boolean blocked = host != null && host.blocked(slot);
        int tone = blocked ? BAD : live ? GOOD : MUTED;
        // the name kopermail sent ("RackSpace on Bart-laptop"), else user/account id
        String shown = host != null ? host.shownName(slot, owner) : owner;

        // top: dot, name, state label on the right
        LinearLayout top = row();
        top.addView(dot(tone), dotParams());
        top.addView(cardTitle(shown), new LinearLayout.LayoutParams(0, -2, 1));
        TextView label = new TextView(this);
        chip(label, blocked ? "Blocked" : live ? "Connected" : "Waiting", tone);
        top.addView(label, chipParams());
        b.addView(top, full());

        String peer = conn != null ? conn.optString("peer", "") : "";
        TextView sub = line(b, "Session " + slot + (peer.isEmpty() ? "" : "  ·  from " + peer), 13, MUTED);
        sub.setPadding(dp(20), dp(2), 0, 0);
        if (blocked) {
            TextView why = line(b, "Kopermail can not connect again until you allow it", 13, BAD);
            why.setPadding(dp(20), dp(2), 0, 0);
        }

        // traffic: two small blocks, in and out with the speed of now
        JSONObject total = conn != null ? conn.optJSONObject("bytes") : null;
        if (total != null) {
            JSONObject rate = conn.optJSONObject("rate");
            LinearLayout traffic = row();
            traffic.setPadding(0, dp(12), 0, 0);
            traffic.addView(flow("↓ " + size(total.optLong("i")),
                    rate == null ? "in" : "in  ·  " + size(rate.optLong("i")) + "/s"),
                    new LinearLayout.LayoutParams(0, -2, 1));
            LinearLayout.LayoutParams second = new LinearLayout.LayoutParams(0, -2, 1);
            second.setMarginStart(dp(8));
            traffic.addView(flow("↑ " + size(total.optLong("o")),
                    rate == null ? "out" : "out  ·  " + size(rate.optLong("o")) + "/s"), second);
            b.addView(traffic, full());
        }
        LinearLayout actions = row();
        actions.setGravity(Gravity.END | Gravity.CENTER_VERTICAL);
        actions.setPadding(0, dp(14), 0, 0);
        Button details = button("Details", false);
        details.setOnClickListener(v -> showDetails(slot));
        actions.addView(fit(details), gap(share()));
        // the whole block opens the details too, the buttons keep their own tap
        b.setOnClickListener(v -> showDetails(slot));
        if (host != null && blocked) {
            // disconnected: the page is of no use now, removing it is what one wants next
            Button allow = button("Allow again", false);
            allow.setOnClickListener(v -> guarded("Let Kopermail use this session again", () -> {
                host.allow(slot);
                refresh();
            }));
            actions.addView(fit(allow), gap(share()));
            Button remove = button("Remove", true);
            remove.setOnClickListener(v -> confirmRemove(this, host, slot, owner, this::refresh));
            actions.addView(fit(remove), share());
        } else {
            Button open = button("Open page", false);
            // the session page asks the fingerprint itself, also when opened from the notification
            open.setOnClickListener(v -> startActivity(new Intent(this, SessionActivity.activityFor(slot))
                    .putExtra(SessionActivity.EXTRA_TITLE, shown)));
            actions.addView(fit(open), host != null ? gap(share()) : share());
        }
        if (host != null && !blocked) {
            Button cut = button("Disconnect", true);
            // no fingerprint here: cutting access off must always work in one tap
            cut.setOnClickListener(v -> {
                host.disconnect(slot);
                main.postDelayed(this::refresh, 500);
            });
            actions.addView(fit(cut), share());
        }
        b.addView(actions, full());
        return b;
    }

    /** white card with a thin line and round corners, the page behind is light grey */
    private GradientDrawable card() {
        GradientDrawable g = new GradientDrawable();
        g.setColor(Color.WHITE);
        g.setCornerRadius(dp(12));
        g.setStroke(Math.max(1, dp(1)), LINE);
        return g;
    }

    /** a big number with a small label under it, in a card, an equal part of the row */
    private TextView stat(LinearLayout parent, String label) {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(12), dp(10), dp(12), dp(10));
        box.setBackground(card());
        TextView value = new TextView(this);
        value.setText("–");
        value.setTextSize(18);
        value.setTextColor(INK);
        value.setTypeface(null, Typeface.BOLD);
        value.setMaxLines(1);
        box.addView(value, full());
        TextView l = new TextView(this);
        l.setText(label);
        l.setTextSize(12);
        l.setTextColor(MUTED);
        box.addView(l, full());
        LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(0, -2, 1);
        if (parent.getChildCount() > 0) p.setMarginStart(dp(8));
        parent.addView(box, p);
        return value;
    }

    /** in or out of one session: the amount big, the speed of now small under it */
    private View flow(String amount, String label) {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(10), dp(8), dp(10), dp(8));
        GradientDrawable g = new GradientDrawable();
        g.setColor(Color.rgb(245, 247, 251));
        g.setCornerRadius(dp(8));
        box.setBackground(g);
        TextView a = new TextView(this);
        a.setText(amount);
        a.setTextSize(15);
        a.setTextColor(INK);
        a.setTypeface(null, Typeface.BOLD);
        a.setMaxLines(1);
        box.addView(a, full());
        TextView l = new TextView(this);
        l.setText(label);
        l.setTextSize(12);
        l.setTextColor(MUTED);
        l.setMaxLines(1);
        box.addView(l, full());
        return box;
    }

    /** an equal part of the row, so three buttons fit next to each other on a small phone */
    private LinearLayout.LayoutParams share() {
        // fixed height: autosize only shrinks when the box has a limit both ways
        return new LinearLayout.LayoutParams(0, dp(44), 1);
    }

    /**
     * One line always: on a narrow screen the text gets a bit smaller in stead of
     * breaking as "Disconne / ct".
     */
    private Button fit(Button b) {
        // maxLines, not singleLine: single line scrolls sideways and then autosize never shrinks
        b.setMaxLines(1);
        b.setPadding(dp(6), dp(4), dp(6), dp(4));
        b.setAutoSizeTextTypeUniformWithConfiguration(10, 14, 1, android.util.TypedValue.COMPLEX_UNIT_SP);
        return b;
    }

    private void showDetails(int slot) {
        startActivity(new Intent(this, SessionStatsActivity.class)
                .putExtra(SessionStatsActivity.EXTRA_SLOT, slot));
    }

    /**
     * Asks first, the sign-in of that account is gone after it: Microsoft wants a new one
     * (with passkey or app) when kopermail comes back. Then fingerprint or pin when the
     * lock is on, like every change of users and sessions.
     */
    static void confirmRemove(Activity a, SessionHost host, int slot, String owner, Runnable after) {
        String shown = owner == null ? null : host.shownName(slot, owner);
        String who = owner == null ? "this session"
                : shown.equals(owner) ? owner.replaceFirst("/", " · ") : shown;
        android.app.AlertDialog d = new android.app.AlertDialog.Builder(a)
                .setTitle("Remove session " + slot + "?")
                .setMessage("The sign-in of " + who + " is wiped from this phone and the place "
                        + "is free again. If Kopermail connects for this account later, "
                        + "Microsoft asks to sign in again.")
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Remove", (dialog, which) -> Unlock.then(a,
                        "Remove session " + slot, () -> {
                            // only the account the dialog showed, not who has the place now
                            if (!host.remove(slot, owner)) {
                                Toast.makeText(a, "Session " + slot + " changed meanwhile, nothing removed",
                                        Toast.LENGTH_LONG).show();
                            }
                            if (after != null) after.run();
                        }, () -> { }))
                .create();
        // the account name is in it: no screenshot of this one either
        d.getWindow().setFlags(WindowManager.LayoutParams.FLAG_SECURE,
                WindowManager.LayoutParams.FLAG_SECURE);
        d.show();
        // the colors of the app, not the teal of the system dialog
        d.getButton(android.app.AlertDialog.BUTTON_POSITIVE).setTextColor(Color.rgb(176, 32, 32));
        d.getButton(android.app.AlertDialog.BUTTON_NEGATIVE).setTextColor(ACCENT);
    }

    private void refreshUsers() {
        userList.removeAllViews();
        String dir = GatewayService.dataDir(this);
        String answer = Native.users(dir);
        hasUsers = false;
        if (Native.failed(answer)) {
            line(userList, Native.why(answer), 13, Color.rgb(176, 32, 32));
            return;
        }
        try {
            JSONArray names = new JSONArray(answer);
            hasUsers = names.length() > 0;
            tabCount(2, names.length());
            if (names.length() == 0) {
                TextView none = line(userList, "No users yet, add one below.", 13, MUTED);
                none.setPadding(dp(2), dp(10), 0, 0);
            }
            for (int i = 0; i < names.length(); i++) {
                userList.addView(userCard(names.getString(i), dir), cardGap(full()));
            }
        } catch (Exception e) {
            line(userList, "Cannot read the users: " + e.getMessage(), 13, Color.rgb(176, 32, 32));
        }
    }

    static String size(long bytes) {
        if (bytes < 1024) return bytes + " B";
        if (bytes < 1024 * 1024) return String.format(Locale.ROOT, "%.1f KB", bytes / 1024.0);
        if (bytes < 1024L * 1024 * 1024) return String.format(Locale.ROOT, "%.1f MB", bytes / 1048576.0);
        return String.format(Locale.ROOT, "%.2f GB", bytes / 1073741824.0);
    }

    // ---- usb debugging warning ----

    // the devtools socket of a session is open for adb too: with usb or wireless
    // debugging on, a person with the unlocked phone can read the microsoft session
    private TextView adbWarningView() {
        adbWarning = new TextView(this);
        adbWarning.setText("⚠ USB debugging is on: anyone with this phone unlocked can "
                + "read your Microsoft session. Tap to turn it off in Developer options.");
        adbWarning.setTextColor(Color.WHITE);
        adbWarning.setTextSize(14);
        adbWarning.setLineSpacing(2, 1.0f);
        adbWarning.setPadding(dp(16), dp(10), dp(16), dp(10));
        adbWarning.setBackgroundColor(Color.rgb(176, 32, 32));
        adbWarning.setVisibility(View.GONE);
        adbWarning.setOnClickListener(v -> openDeveloperOptions());
        return adbWarning;
    }

    private boolean debuggingOn() {
        // adb_wifi_enabled has no public constant, it is there since Android 11
        return Settings.Global.getInt(getContentResolver(), Settings.Global.ADB_ENABLED, 0) == 1
                || Settings.Global.getInt(getContentResolver(), "adb_wifi_enabled", 0) == 1;
    }

    private void openDeveloperOptions() {
        try {
            startActivity(new Intent(Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS));
        } catch (android.content.ActivityNotFoundException missing) {
            startActivity(new Intent(Settings.ACTION_SETTINGS));
        }
    }

    @Override protected void onResume() {
        super.onResume();
        // checked again each time, the user comes back from the settings
        refreshUsers();
        refreshBattery();
        main.post(refresher);
    }

    @Override protected void onPause() {
        main.removeCallbacks(refresher);
        super.onPause();
    }
}
