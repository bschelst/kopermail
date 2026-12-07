// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

import android.app.Notification;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.util.Log;

/**
 * Starts the gateway after the phone restarted, when the user turned that on (off by
 * default). With the fingerprint lock on nobody is there to unlock, so then it only
 * shows a notification that opens the app.
 */
public final class BootStart extends BroadcastReceiver {
    private static final String TAG = "kopermail-gateway";
    private static final String KEY = "start_on_boot";
    static final int NOTIFICATION = 1002;

    static boolean wanted(Context c) {
        return c.getSharedPreferences("settings", Context.MODE_PRIVATE).getBoolean(KEY, false);
    }

    static void setWanted(Context c, boolean on) {
        c.getSharedPreferences("settings", Context.MODE_PRIVATE).edit().putBoolean(KEY, on).apply();
    }

    @Override public void onReceive(Context c, Intent intent) {
        // the action is checked: a exported receiver can get anything from anybody
        if (intent == null || !Intent.ACTION_BOOT_COMPLETED.equals(intent.getAction())) return;
        if (!wanted(c)) return;
        if (Unlock.wanted(c)) {
            askToStart(c);
            return;
        }
        try {
            GatewayService.startError = null;
            c.startForegroundService(new Intent(c, GatewayService.class));
        } catch (RuntimeException e) {
            // android can refuse a foreground start, then the user can still tap
            Log.w(TAG, "gateway did not start after boot: " + e);
            askToStart(c);
        }
    }

    private static void askToStart(Context c) {
        GatewayService.channels(c);
        PendingIntent open = PendingIntent.getActivity(c, 0, new Intent(c, MainActivity.class),
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
        Notification n = new Notification.Builder(c, GatewayService.ALERTS)
                .setSmallIcon(R.drawable.ic_notify)
                .setContentTitle("Kopermail Gateway is not running")
                .setContentText("The phone restarted. Tap to start the gateway.")
                .setContentIntent(open)
                .setAutoCancel(true)
                .build();
        c.getSystemService(NotificationManager.class).notify(NOTIFICATION, n);
    }
}
