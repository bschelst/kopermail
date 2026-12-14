// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Runs the rust gateway, as long as the user wants it (a foreground service with one
 * notification). The session processes are bound from here and so stay alive too.
 */
public final class GatewayService extends Service {
    static final String STATUS = "gateway_status";
    static final String ALERTS = "gateway_sign_in";
    static final String DEFAULT_LISTEN = "0.0.0.0:9443";
    private static final int NOTIFICATION_ID = 1001;
    private static final String TAG = "kopermail-gateway";

    private static final String NOBODY = "Running, no Kopermail connected";

    static volatile SessionHost host;
    /** the running service, for a pause that changed (null when stopped) */
    private static volatile GatewayService self;
    static final String ACTION_PAUSE = "org.kopermail.gateway.PAUSE";
    static final String ACTION_RESUME = "org.kopermail.gateway.RESUME";
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable showWhoLater = this::showWho;
    /** the stats come from rust (a lock, json): not on the main thread */
    private final java.util.concurrent.ExecutorService statsWork =
            java.util.concurrent.Executors.newSingleThreadExecutor(r -> {
                Thread t = new Thread(r, "gateway-status");
                t.setDaemon(true);
                return t;
            });
    /** set in onDestroy: a showWho that was already queued then shows nothing anymore */
    private volatile boolean destroyed;
    /** what the notification shows now, no notify when nothing changed */
    private String shown = "";
    /** the last answer of start, for the screen */
    static volatile String startError;

    /** the address to listen on, kept so a restart by android uses it too */
    static String listen(Context c) {
        String l = c.getSharedPreferences("settings", Context.MODE_PRIVATE).getString("listen", null);
        return l == null || l.isEmpty() ? DEFAULT_LISTEN : l;
    }

    static void setListen(Context c, String listen) {
        c.getSharedPreferences("settings", Context.MODE_PRIVATE).edit().putString("listen", listen).apply();
    }

    static String dataDir(Context c) {
        return c.getFilesDir().getAbsolutePath() + "/gateway";
    }

    static void channels(Context c) {
        NotificationManager m = c.getSystemService(NotificationManager.class);
        m.createNotificationChannel(new NotificationChannel(
                STATUS, "Gateway status", NotificationManager.IMPORTANCE_LOW));
        m.createNotificationChannel(new NotificationChannel(
                ALERTS, "Sign-in needed", NotificationManager.IMPORTANCE_HIGH));
    }

    @Override public void onCreate() {
        super.onCreate();
        channels(this);
        Notification n = status(NOBODY, "Waiting for Kopermail", "", null);
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(NOTIFICATION_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
        } else {
            startForeground(NOTIFICATION_ID, n);
        }
    }

    /** The notification while it runs. Who is connected only when the phone is unlocked,
     *  the lock screen gets the public version without accounts or addresses. */
    private Notification status(String title, CharSequence rates, CharSequence who,
            android.graphics.Bitmap chart) {
        Intent open = new Intent(this, MainActivity.class);
        PendingIntent tap = PendingIntent.getActivity(
                this, 0, open, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
        Notification hidden = new Notification.Builder(this, STATUS)
                .setSmallIcon(R.drawable.ic_notify)
                .setContentTitle("Kopermail Gateway")
                .setContentText("Running")
                .build();
        Notification.Builder b = new Notification.Builder(this, STATUS)
                .setSmallIcon(R.drawable.ic_notify)
                .setContentTitle(title)
                .setContentText(rates)
                .setContentIntent(tap)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setShowWhen(false)
                .setVisibility(Notification.VISIBILITY_PRIVATE)
                .setPublicVersion(hidden)
                .setCategory(Notification.CATEGORY_SERVICE);
        // only by hand back on: a pause of mobile data ends by itself on wi-fi
        boolean byHand = TrafficPause.byHand(this);
        Intent flip = new Intent(this, GatewayService.class)
                .setAction(byHand ? ACTION_RESUME : ACTION_PAUSE);
        PendingIntent flipTap = PendingIntent.getService(
                this, 1, flip, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
        b.addAction(new Notification.Action.Builder((android.graphics.drawable.Icon) null, byHand ? "Resume" : "Pause", flipTap).build());
        if (chart != null) {
            // own layout in the frame of the system: app name and icon stay as android draws them
            android.widget.RemoteViews small = new android.widget.RemoteViews(getPackageName(), R.layout.notification_small);
            small.setTextViewText(R.id.title, title);
            small.setTextViewText(R.id.rates, rates);
            android.widget.RemoteViews big = new android.widget.RemoteViews(getPackageName(), R.layout.notification_big);
            big.setTextViewText(R.id.title, title);
            big.setTextViewText(R.id.rates, rates);
            big.setImageViewBitmap(R.id.chart, chart);
            big.setTextViewText(R.id.who, who);
            b.setStyle(new Notification.DecoratedCustomViewStyle())
                    .setCustomContentView(small)
                    .setCustomBigContentView(big);
        }
        return b.build();
    }

    /** "↓ 12 KB/s in   ↑ 340 KB/s out", each arrow in the color of its line */
    private static CharSequence rates(long in, long out) {
        android.text.SpannableStringBuilder t = new android.text.SpannableStringBuilder();
        arrow(t, "↓ ", TrafficGraph.IN_ANY);
        t.append(MainActivity.size(in)).append("/s in      ");
        arrow(t, "↑ ", TrafficGraph.OUT_ANY);
        t.append(MainActivity.size(out)).append("/s out");
        return t;
    }

    private static void arrow(android.text.SpannableStringBuilder t, String a, int color) {
        int from = t.length();
        t.append(a);
        t.setSpan(new android.text.style.ForegroundColorSpan(color), from, t.length(), 0);
        t.setSpan(new android.text.style.StyleSpan(android.graphics.Typeface.BOLD), from, t.length(), 0);
    }

    /** seconds of the graph in the notification */
    private static final int CHART_SECS = 60;
    /** how often the numbers change while kopermail is connected and the screen is on */
    private static final int TICK_MS = 5000;
    private final Runnable tick = this::showWho;
    /** the screen came on: the numbers in the notification go on (the timer stops when off) */
    private final android.content.BroadcastReceiver screenOn = new android.content.BroadcastReceiver() {
        @Override public void onReceive(Context c, Intent i) {
            showWho();
        }
    };
    private boolean screenOnRegistered;

    /**
     * Shows who uses the gateway now and how much goes through. When a session comes or
     * goes, and every 5 s while one is connected and the screen is on: with nobody
     * connected or the screen off there is no timer, so it costs nothing then. The
     * address of kopermail comes a moment later then the session, so once more after 3 s.
     */
    private void showWho() {
        main.removeCallbacks(tick);
        if (destroyed) return;
        try {
            statsWork.execute(this::showWhoNow);
        } catch (java.util.concurrent.RejectedExecutionException e) {
            // stopped meanwhile, nothing to show
        }
    }

    /** On the status thread: the numbers, then the notification. */
    private void showWhoNow() {
        SessionHost h = host;
        if (h == null || destroyed) return;
        String[] owners = h.owners();
        JSONObject traffic = null;
        try {
            traffic = new JSONObject(Native.stats()).optJSONObject("traffic");
        } catch (JSONException e) {
            Log.w(TAG, "no stats for the notification: " + e.getMessage());
        }
        JSONArray conns = traffic == null ? null : traffic.optJSONArray("conns");
        android.text.SpannableStringBuilder who = new android.text.SpannableStringBuilder();
        int n = 0;
        long inNow = 0, outNow = 0;
        for (int i = 1; i <= SessionHost.SLOTS; i++) {
            if (owners[i] == null || !h.connected(i)) continue;
            n++;
            if (who.length() > 0) who.append('\n');
            // the name kopermail sent ("RackSpace on Bart-laptop") as on the sessions tab,
            // only without one the owner: "gateway user/kopermail account"
            int from = who.length();
            String shown = h.shownName(i, owners[i]);
            who.append(shown.equals(owners[i]) ? owners[i].replaceFirst("/", " · ") : shown);
            who.setSpan(new android.text.style.StyleSpan(android.graphics.Typeface.BOLD), from, who.length(), 0);
            JSONObject conn = MainActivity.connOf(conns, owners[i]);
            if (conn == null) continue;
            String peer = conn.optString("peer");
            JSONObject r = conn.optJSONObject("rate");
            long ri = r == null ? 0 : Math.max(0, r.optLong("i"));
            long ro = r == null ? 0 : Math.max(0, r.optLong("o"));
            inNow += ri;
            outNow += ro;
            who.append("\n").append(peer.isEmpty() ? "" : "from " + peer + "    ");
            arrow(who, "↓ ", TrafficGraph.IN_ANY);
            who.append(MainActivity.size(ri)).append("/s   ");
            arrow(who, "↑ ", TrafficGraph.OUT_ANY);
            who.append(MainActivity.size(ro)).append("/s");
        }
        String title = n == 0 ? NOBODY : n + (n == 1 ? " session connected" : " sessions connected");
        CharSequence rates = n == 0 ? "Waiting for Kopermail" : rates(inNow, outNow);
        String paused = TrafficPause.why(this);
        if (paused != null) {
            title = paused;
            rates = n == 0 ? "Nothing goes through" : n + " connected, nothing goes through";
        }
        android.graphics.Bitmap chart = n == 0 ? null : chart(traffic);
        // the rates change all the time: only the text decides, the picture goes with it
        String key = title + "\n" + rates + "\n" + who;
        // with a session the graph moves on also when the text stays the same
        if (destroyed) return;
        if (n > 0 || !key.equals(shown)) {
            shown = key;
            getSystemService(NotificationManager.class).notify(NOTIFICATION_ID, status(title, rates, who, chart));
        }
        android.os.PowerManager pm = getSystemService(android.os.PowerManager.class);
        if (n > 0 && pm != null && pm.isInteractive()) main.postDelayed(tick, TICK_MS);
    }

    /** the last minute of all sessions together, as a picture the width of a notification */
    private android.graphics.Bitmap chart(JSONObject traffic) {
        JSONArray secs = traffic == null ? null : traffic.optJSONArray("per_second");
        int n = secs == null ? 0 : Math.min(CHART_SECS, secs.length());
        long[] in = new long[n], out = new long[n];
        for (int i = 0; i < n; i++) {
            JSONObject b = secs.optJSONObject(secs.length() - n + i);
            if (b == null) continue;
            in[i] = Math.max(0, b.optLong("i"));
            out[i] = Math.max(0, b.optLong("o"));
        }
        float d = getResources().getDisplayMetrics().density;
        return TrafficGraph.picture(in, out, Math.round(320 * d), Math.round(56 * d), d);
    }

    /** the pause changed: the notification shows it at once */
    static void pauseChanged() {
        GatewayService s = self;
        if (s != null) s.showWho();
    }

    private void sessionsChanged() {
        showWho();
        main.removeCallbacks(showWhoLater);
        main.postDelayed(showWhoLater, 3000);
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        self = this;
        String action = intent == null ? null : intent.getAction();
        if (ACTION_PAUSE.equals(action) || ACTION_RESUME.equals(action)) {
            // the button of the notification; the gateway runs already, start is a no-op then
            TrafficPause.setByHand(this, ACTION_PAUSE.equals(action));
        }
        TrafficPause.watch(this);
        String where = listen(this);
        if (host == null) host = new SessionHost(this);
        host.onChange = this::sessionsChanged;
        if (!screenOnRegistered) {
            registerReceiver(screenOn, new android.content.IntentFilter(Intent.ACTION_SCREEN_ON));
            screenOnRegistered = true;
        }
        String dir = dataDir(this);
        // rust binds a socket and loads files: not on the main thread
        new Thread(() -> {
            String answer = Native.start(dir, where, host);
            startError = Native.failed(answer) ? Native.why(answer) : null;
            // rust starts without a pause, also after a restart by android
            if (startError == null) TrafficPause.reapply(this);
            if (startError != null) {
                Log.w(TAG, "gateway did not start: " + startError);
                stopSelf();
            }
        }, "gateway-start").start();
        return START_STICKY;
    }

    @Override public void onDestroy() {
        destroyed = true;
        if (self == this) self = null;
        TrafficPause.unwatch(this);
        statsWork.shutdownNow();
        main.removeCallbacks(showWhoLater);
        main.removeCallbacks(tick);
        if (screenOnRegistered) {
            unregisterReceiver(screenOn);
            screenOnRegistered = false;
        }
        SessionHost h = host;
        if (h != null) {
            h.onChange = null;
            h.unbindAll();
        }
        new Thread(Native::stop, "gateway-stop").start();
        super.onDestroy();
    }

    @Override public IBinder onBind(Intent intent) { return null; }
}
