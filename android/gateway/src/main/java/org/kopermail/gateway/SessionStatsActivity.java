// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

import android.app.Activity;
import android.graphics.Color;
import android.graphics.Typeface;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.format.DateFormat;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.WindowManager;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.Arrays;
import java.util.Date;
import java.util.LinkedHashSet;
import java.util.Locale;
import java.util.Set;

/** One session in detail: who, from where, since when, and a live graph of its traffic. */
public final class SessionStatsActivity extends Activity {
    static final String EXTRA_SLOT = "slot";
    private static final int INK = Color.rgb(24, 31, 48);
    private static final int MUTED = Color.rgb(96, 104, 120);
    private static final int RED = Color.rgb(176, 32, 32);
    private static final int RULE = Color.rgb(222, 226, 234);
    private static final int REFRESH_MS = 1000;
    /** a fresh connection still gets a graph of this many seconds, else it is two points */
    private static final int MIN_SPAN = 30;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable refresher = new Runnable() {
        @Override public void run() {
            refresh();
            main.postDelayed(this, REFRESH_MS);
        }
    };

    private int slot;
    private TextView subtitle;
    private TextView state;
    private TextView rateIn;
    private TextView rateOut;
    private TrafficGraph graph;
    private TextView window;
    private LinearLayout facts;
    private android.widget.Button remove;
    /** unix second of the last numbers, to know how far the graph moved */
    private long lastNow;
    /** one at a time: a slow answer is not passed by a newer one */
    private final java.util.concurrent.ExecutorService numbers =
            java.util.concurrent.Executors.newSingleThreadExecutor(r -> {
                Thread t = new Thread(r, "session-numbers");
                t.setDaemon(true);
                return t;
            });

    @Override protected void onDestroy() {
        numbers.shutdownNow();
        super.onDestroy();
    }

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        // who uses the gateway and from where: no screenshot of it
        getWindow().setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE);
        slot = getIntent().getIntExtra(EXTRA_SLOT, 0);
        if (slot < 1 || slot > SessionHost.SLOTS) {
            finish();
            return;
        }
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.rgb(245, 247, 251));
        root.addView(header(), new LinearLayout.LayoutParams(-1, -2));

        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setPadding(dp(20), dp(20), dp(20), dp(24));
        state = text(body, "", 15, INK, true);

        // the two numbers of now, big, each in the color of its line
        LinearLayout rates = new LinearLayout(this);
        rates.setPadding(0, dp(16), 0, dp(4));
        rateIn = rate(rates, "in, from Kopermail", TrafficGraph.IN);
        rateOut = rate(rates, "out, to Kopermail", TrafficGraph.OUT);
        body.addView(rates);

        graph = new TrafficGraph(this);
        LinearLayout.LayoutParams g = new LinearLayout.LayoutParams(-1, dp(200));
        g.topMargin = dp(12);
        body.addView(graph, g);
        window = text(body, "", 13, MUTED, false);
        window.setPadding(0, dp(10), 0, dp(20));
        window.setLineSpacing(0, 1.15f);

        facts = new LinearLayout(this);
        facts.setOrientation(LinearLayout.VERTICAL);
        body.addView(facts);
        remove = removeButton();
        LinearLayout.LayoutParams r = new LinearLayout.LayoutParams(-1, dp(48));
        r.topMargin = dp(28);
        body.addView(remove, r);

        ScrollView scroll = new ScrollView(this);
        scroll.addView(body);
        root.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        if (Build.VERSION.SDK_INT >= 30) {
            // edge to edge on android 15, the same as the main screen
            root.setOnApplyWindowInsetsListener((v, insets) -> {
                android.graphics.Insets bars = insets.getInsets(
                        android.view.WindowInsets.Type.systemBars());
                v.setPadding(bars.left, bars.top, bars.right, bars.bottom);
                return android.view.WindowInsets.CONSUMED;
            });
        }
        setContentView(root);
    }

    private View header() {
        LinearLayout bar = new LinearLayout(this);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setBackgroundColor(INK);
        bar.setPadding(dp(4), dp(10), dp(20), dp(10));
        TextView back = new TextView(this);
        back.setText("‹");
        back.setTextSize(32);
        back.setTextColor(Color.WHITE);
        back.setGravity(Gravity.CENTER);
        back.setContentDescription("Back");
        TypedValue ripple = new TypedValue();
        if (getTheme().resolveAttribute(android.R.attr.selectableItemBackgroundBorderless, ripple, true)) {
            back.setBackgroundResource(ripple.resourceId);
        }
        back.setOnClickListener(v -> finish());
        bar.addView(back, new LinearLayout.LayoutParams(dp(48), dp(48)));
        LinearLayout titles = new LinearLayout(this);
        titles.setOrientation(LinearLayout.VERTICAL);
        titles.setPadding(dp(8), 0, 0, 0);
        text(titles, "Session " + slot, 20, Color.WHITE, true);
        subtitle = text(titles, "", 13, Color.rgb(190, 198, 214), false);
        bar.addView(titles, new LinearLayout.LayoutParams(0, -2, 1));
        return bar;
    }

    /** red outline at the end of the page: it wipes a sign-in, so not the first thing one sees */
    private android.widget.Button removeButton() {
        android.widget.Button b = new android.widget.Button(this);
        b.setText("Remove this session");
        b.setAllCaps(false);
        b.setTextSize(14);
        b.setTypeface(null, android.graphics.Typeface.BOLD);
        b.setTextColor(RED);
        b.setStateListAnimator(null);
        android.graphics.drawable.GradientDrawable shape = new android.graphics.drawable.GradientDrawable();
        shape.setCornerRadius(dp(8));
        shape.setColor(Color.TRANSPARENT);
        shape.setStroke(Math.max(1, dp(1)), RED);
        b.setBackground(new android.graphics.drawable.RippleDrawable(
                android.content.res.ColorStateList.valueOf(Color.argb(40, 176, 32, 32)), shape, null));
        b.setOnClickListener(v -> {
            SessionHost host = GatewayService.host;
            if (host == null) return;
            MainActivity.confirmRemove(this, host, slot, host.owners()[slot], () -> {
                // the place is free, nothing left to show here
                main.postDelayed(this::finish, 300);
            });
        });
        return b;
    }

    private TextView rate(LinearLayout parent, String label, int color) {
        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        TextView value = text(col, "–", 24, color, true);
        TextView l = text(col, label, 12, MUTED, false);
        l.setPadding(0, dp(2), 0, 0);
        parent.addView(col, new LinearLayout.LayoutParams(0, -2, 1));
        return value;
    }

    @Override protected void onResume() {
        super.onResume();
        main.post(refresher);
    }

    @Override protected void onPause() {
        // only while it is in view, else it costs battery for nothing
        main.removeCallbacks(refresher);
        super.onPause();
    }

    private void refresh() {
        SessionHost host = GatewayService.host;
        String owner = host != null ? host.owners()[slot] : null;
        remove.setVisibility(owner == null ? View.GONE : View.VISIBLE);
        if (owner == null) {
            subtitle.setText("");
            state.setText("This place is free now.");
            state.setTextColor(MUTED);
            rateIn.setText("–");
            rateOut.setText("–");
            window.setText("");
            facts.removeAllViews();
            graph.set(new long[0], new long[0], 0, "");
            return;
        }
        boolean blocked = host.blocked(slot);
        boolean live = host.connected(slot);
        state.setText(blocked ? "Disconnected on the phone, Kopermail may not come back"
                : live ? "● Connected" : "Waiting for Kopermail");
        state.setTextColor(blocked ? RED : live ? Color.rgb(30, 130, 76) : MUTED);

        int slash = owner.indexOf('/');
        String user = slash < 0 ? owner : owner.substring(0, slash);
        String account = slash < 0 ? "" : owner.substring(slash + 1);
        String shown = host.shownName(slot, owner);
        subtitle.setText(shown.equals(owner) ? user + "  ·  " + account : user + "  ·  " + shown);
        String pseudo = MainActivity.pseudo(account);
        // rust takes a lock and makes json: not on the main thread, the answer comes back here
        try {
            numbers.execute(() -> {
                String answer = Native.session(user, pseudo);
                main.post(() -> {
                    if (!isFinishing() && !isDestroyed()) showNumbers(user, account, pseudo, answer);
                });
            });
        } catch (java.util.concurrent.RejectedExecutionException e) {
            // the screen closes
        }
    }

    private void showNumbers(String user, String account, String pseudo, String answer) {
        JSONObject s = null;
        if (!Native.failed(answer)) {
            try {
                s = new JSONObject(answer);
            } catch (org.json.JSONException e) {
                s = null;
            }
        }
        JSONArray conns = s != null ? s.optJSONArray("conns") : null;
        long now = s != null ? s.optLong("now") : 0;
        long since = firstSince(conns);
        showGraph(s != null ? s.optJSONArray("per_second") : null, now, since);
        showFacts(user, account, pseudo, conns, since, s != null && s.optBoolean("running"));
    }

    private static long firstSince(JSONArray conns) {
        long since = 0;
        for (int i = 0; conns != null && i < conns.length(); i++) {
            JSONObject c = conns.optJSONObject(i);
            long t = c == null ? 0 : c.optLong("since");
            if (t > 0 && (since == 0 || t < since)) since = t;
        }
        return since;
    }

    private void showGraph(JSONArray seconds, long now, long since) {
        int n = seconds == null ? 0 : seconds.length();
        if (n == 0) {
            rateIn.setText("–");
            rateOut.setText("–");
            window.setText("No numbers: the gateway is not running.");
            graph.set(new long[0], new long[0], 0, "");
            lastNow = 0;
            return;
        }
        long[] in = new long[n], out = new long[n];
        for (int i = 0; i < n; i++) {
            JSONObject b = seconds.optJSONObject(i);
            if (b == null) continue;
            // the json of the gateway calls bytes in "i" and out "o"
            in[i] = Math.max(0, b.optLong("i"));
            out[i] = Math.max(0, b.optLong("o"));
        }
        // only the time it is connected: a young connection fills the width, not a corner
        int span = n;
        if (since > 0 && now >= since) span = (int) Math.max(MIN_SPAN, Math.min(n, now - since + 1));
        in = Arrays.copyOfRange(in, n - span, n);
        out = Arrays.copyOfRange(out, n - span, n);
        long sumIn = 0, sumOut = 0, peakIn = 0, peakOut = 0;
        for (int i = 0; i < span; i++) {
            sumIn += in[i];
            sumOut += out[i];
            peakIn = Math.max(peakIn, in[i]);
            peakOut = Math.max(peakOut, out[i]);
        }
        int moved = lastNow > 0 && now > lastNow ? (int) Math.min(span, now - lastNow) : 0;
        lastNow = now;
        String ago = duration(span) + " ago";
        graph.set(in, out, moved, ago);

        // the last 3 seconds, the same as the rate on the main screen
        int k = Math.min(3, span);
        long lastIn = 0, lastOut = 0;
        for (int i = span - k; i < span; i++) {
            lastIn += in[i];
            lastOut += out[i];
        }
        rateIn.setText(MainActivity.size(lastIn / k) + "/s");
        rateOut.setText(MainActivity.size(lastOut / k) + "/s");
        String length = span >= 60 ? "last " + SessionStatsActivity.duration(span) : "last " + span + " s";
        window.setText("In the " + length + ": " + MainActivity.size(sumIn) + " in, "
                + MainActivity.size(sumOut) + " out\nPeak: " + MainActivity.size(peakIn) + "/s in, "
                + MainActivity.size(peakOut) + "/s out");
    }

    private void showFacts(String user, String account, String pseudo, JSONArray conns,
            long since, boolean running) {
        facts.removeAllViews();
        heading("Session");
        fact("Gateway user", user);
        fact("Kopermail account", account.isEmpty() ? "?" : account);
        fact("In the logs as", pseudo);
        heading("Connection");
        int count = conns == null ? 0 : conns.length();
        if (count == 0) {
            fact("Kopermail", running ? "not connected now" : "gateway stopped");
            return;
        }
        Set<String> peers = new LinkedHashSet<>();
        long totalIn = 0, totalOut = 0;
        for (int i = 0; i < count; i++) {
            JSONObject c = conns.optJSONObject(i);
            if (c == null) continue;
            peers.add(c.optString("peer", "?"));
            JSONObject b = c.optJSONObject("bytes");
            if (b != null) {
                totalIn += Math.max(0, b.optLong("i"));
                totalOut += Math.max(0, b.optLong("o"));
            }
        }
        fact(peers.size() == 1 ? "IP address of Kopermail" : "IP addresses of Kopermail", String.join("\n", peers));
        fact("Connections open", String.valueOf(count));
        if (since > 0) {
            Date d = new Date(since * 1000);
            fact("Connected since", DateFormat.getTimeFormat(this).format(d) + ", "
                    + DateFormat.getMediumDateFormat(this).format(d));
            fact("Connected for", duration(System.currentTimeMillis() / 1000 - since));
        }
        fact("Since connected", MainActivity.size(totalIn) + " in\n" + MainActivity.size(totalOut) + " out");
    }

    static String duration(long secs) {
        if (secs < 0) secs = 0;
        long h = secs / 3600, m = secs / 60 % 60, s = secs % 60;
        if (h > 0) return String.format(Locale.ROOT, "%d h %02d min", h, m);
        if (m > 0) return String.format(Locale.ROOT, "%d min %02d s", m, s);
        return s + " s";
    }

    private void heading(String title) {
        TextView t = text(facts, title.toUpperCase(Locale.ROOT), 12, Color.rgb(184, 92, 36), true);
        t.setLetterSpacing(0.08f);
        t.setPadding(0, dp(facts.getChildCount() == 1 ? 0 : 16), 0, dp(6));
    }

    /** label left, value right, a thin line under it */
    private void fact(String label, String value) {
        LinearLayout row = new LinearLayout(this);
        row.setPadding(0, dp(10), 0, dp(10));
        TextView l = new TextView(this);
        l.setText(label);
        l.setTextSize(14);
        l.setTextColor(MUTED);
        row.addView(l, new LinearLayout.LayoutParams(0, -2, 1));
        TextView v = new TextView(this);
        v.setText(value);
        v.setTextSize(14);
        v.setTextColor(INK);
        v.setGravity(Gravity.END);
        // an ip or a account id may be copied with a long press
        v.setTextIsSelectable(true);
        row.addView(v, new LinearLayout.LayoutParams(0, -2, 1.4f));
        facts.addView(row);
        View rule = new View(this);
        rule.setBackgroundColor(RULE);
        facts.addView(rule, new LinearLayout.LayoutParams(-1, Math.max(1, dp(1) / 2)));
    }

    private TextView text(LinearLayout parent, String s, int sp, int color, boolean bold) {
        TextView t = new TextView(this);
        t.setText(s);
        t.setTextSize(sp);
        t.setTextColor(color);
        if (bold) t.setTypeface(Typeface.DEFAULT_BOLD);
        parent.addView(t);
        return t;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }
}
