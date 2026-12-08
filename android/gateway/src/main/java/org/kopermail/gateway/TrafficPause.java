// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

import android.content.Context;
import android.content.SharedPreferences;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.util.Log;

import java.util.HashMap;
import java.util.Map;

/**
 * Pausing the traffic. Kopermail stays connected, but its commands get a error answer
 * and the WebViews stop their timers, so outlook in them does not poll either. Paused by
 * hand, or by itself on mobile data when the user turned that on (off by default).
 */
final class TrafficPause {
    private static final String TAG = "kopermail-gateway";
    private static final String PREFS = "settings";
    private static final String BY_HAND = "paused";
    private static final String ON_MOBILE = "pause_on_mobile";

    /** the phone has only mobile data now (no wi-fi, no cable) */
    private static volatile boolean mobile;
    /** what rust and the WebViews got last, so a change of network gives no work */
    private static Boolean given;
    private static ConnectivityManager.NetworkCallback watch;
    /** the networks with internet and their kind, a VPN not: it runs over one of these */
    private static final Map<Network, NetworkCapabilities> networks = new HashMap<>();
    /** one thread, so a pause and a resume right after never pass each other */
    private static final java.util.concurrent.ExecutorService work =
            java.util.concurrent.Executors.newSingleThreadExecutor(r -> {
                Thread t = new Thread(r, "gateway-pause");
                t.setDaemon(true);
                return t;
            });

    private TrafficPause() { }

    private static SharedPreferences prefs(Context c) {
        return c.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    static boolean byHand(Context c) {
        return prefs(c).getBoolean(BY_HAND, false);
    }

    static boolean onMobileWanted(Context c) {
        return prefs(c).getBoolean(ON_MOBILE, false);
    }

    static boolean onMobileNow() {
        return mobile;
    }

    /** paused now, for whatever reason */
    static boolean paused(Context c) {
        return byHand(c) || (onMobileWanted(c) && mobile);
    }

    /** for the screen and the notification, null when not paused */
    static String why(Context c) {
        if (byHand(c)) return "Traffic paused";
        if (onMobileWanted(c) && mobile) return "Traffic paused on mobile data";
        return null;
    }

    static void setByHand(Context c, boolean on) {
        prefs(c).edit().putBoolean(BY_HAND, on).apply();
        apply(c);
    }

    static void setOnMobile(Context c, boolean on) {
        prefs(c).edit().putBoolean(ON_MOBILE, on).apply();
        apply(c);
    }

    /** Runs on the pause thread, after every pause or resume that was given before. */
    static void inOrder(Runnable r) {
        work.execute(r);
    }

    /** After a start of the gateway: rust starts unpaused, so give it again. */
    static void reapply(Context c) {
        synchronized (TrafficPause.class) { given = null; }
        apply(c);
    }

    /**
     * Gives the pause to rust and to the session processes, off the main thread (a
     * binder call per session). Nothing when it did not change.
     */
    static void apply(Context c) {
        Context app = c.getApplicationContext();
        boolean on = paused(app);
        synchronized (TrafficPause.class) {
            if (given != null && given == on) return;
            given = on;
        }
        work.execute(() -> {
            String answer = Native.pause(on);
            if (Native.failed(answer)) Log.w(TAG, "pause not given: " + Native.why(answer));
            SessionHost h = GatewayService.host;
            if (h != null) h.pauseAll(on);
            GatewayService.pauseChanged();
        });
    }

    /** Follows the networks while the gateway runs. */
    static synchronized void watch(Context c) {
        if (watch != null) return;
        Context app = c.getApplicationContext();
        ConnectivityManager cm = app.getSystemService(ConnectivityManager.class);
        if (cm == null) return;
        // a request leaves VPNs out by default: the network under it counts
        NetworkRequest all = new NetworkRequest.Builder()
                .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .build();
        watch = new ConnectivityManager.NetworkCallback() {
            @Override public void onCapabilitiesChanged(Network n, NetworkCapabilities caps) {
                synchronized (networks) { networks.put(n, caps); }
                changed(app);
            }

            @Override public void onLost(Network n) {
                synchronized (networks) { networks.remove(n); }
                changed(app);
            }
        };
        try {
            cm.registerNetworkCallback(all, watch);
        } catch (RuntimeException e) {
            // too many callbacks or no permission: then no pause on mobile, the rest works
            Log.w(TAG, "no network watch: " + e);
            watch = null;
        }
    }

    static synchronized void unwatch(Context c) {
        if (watch == null) return;
        ConnectivityManager cm = c.getApplicationContext().getSystemService(ConnectivityManager.class);
        try {
            if (cm != null) cm.unregisterNetworkCallback(watch);
        } catch (RuntimeException e) {
            Log.w(TAG, "network watch not removed: " + e);
        }
        watch = null;
        synchronized (networks) { networks.clear(); }
        mobile = false;
    }

    /** mobile = some mobile network and no wi-fi or cable at all */
    private static void changed(Context app) {
        boolean cell = false, other = false;
        synchronized (networks) {
            for (NetworkCapabilities caps : networks.values()) {
                if (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                        || caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) {
                    other = true;
                } else if (caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) {
                    cell = true;
                }
            }
        }
        mobile = cell && !other;
        apply(app);
    }
}
