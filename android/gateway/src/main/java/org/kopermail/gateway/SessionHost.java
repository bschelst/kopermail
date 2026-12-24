// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

import android.app.Notification;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.content.SharedPreferences;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import android.net.wifi.WifiManager;
import android.os.Parcel;
import android.util.Log;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;

/**
 * The host the rust gateway calls (from its own threads): which session process serves
 * which kopermail account. A account keeps its place, so its sign-in stays. A place that
 * goes to a other account is wiped first.
 */
final class SessionHost {
    static final int SLOTS = 5;
    /** answer of open for a account the user disconnected, rust tells kopermail why */
    static final int BLOCKED = -2;
    private static final String TAG = "kopermail-gateway";
    private static final String PREFS = "sessions";
    private static final int SIGN_IN_NOTIFICATION = 2000;
    /** how long forget waits for the wipe, kopermail hears a error after it (45 s there) */
    private static final int FORGET_WAIT_S = 30;

    private final Context app;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final IBinder[] binders = new IBinder[SLOTS + 1];
    private final ServiceConnection[] connections = new ServiceConnection[SLOTS + 1];
    /** the account a place serves right now, null when kopermail is not connected */
    private final String[] busy = new String[SLOTS + 1];

    /** in busy[]: the place is being wiped, nobody may take it till that is done */
    private static final String WIPING = "\u0000wiping";
    /** in busy[]: disconnected, its process still has to quit */
    private static final String CLOSING = "\u0000closing";
    /** goes up when a place is given out or taken away: a open that is still busy with
     *  the old number may not go on (locked with this object) */
    private final long[] generation = new long[SLOTS + 1];
    /** who starts or stops the process of a place holds this, one at a time. Never take it
     *  on the main thread or with this object locked: a bind waits for the main thread */
    private final Object[] bindLocks = new Object[SLOTS + 1];
    /** disconnect and remove run here, one after the other, never two at once */
    private final ExecutorService work = Executors.newSingleThreadExecutor(r -> {
        Thread t = new Thread(r, "session-work");
        t.setDaemon(true);
        return t;
    });

    /** runs on the main thread when a session comes or goes (the status notification) */
    volatile Runnable onChange;

    SessionHost(Context context) {
        app = context.getApplicationContext();
        for (int i = 0; i <= SLOTS; i++) bindLocks[i] = new Object();
    }

    /** A place given to a account, and if it must be wiped before use. */
    private static final class Claim {
        final int slot;
        final boolean wipe;
        final long generation;

        Claim(int slot, boolean wipe, long generation) {
            this.slot = slot;
            this.wipe = wipe;
            this.generation = generation;
        }
    }

    private void changed() {
        keepAwake();
        Runnable r = onChange;
        if (r != null) main.post(r);
    }

    private PowerManager.WakeLock cpu;
    private WifiManager.WifiLock wifi;

    /**
     * While a computer uses a session the cpu and wifi stay on. Locked, the phone let them
     * sleep and the WebView answered nothing: a picture sent from the computer stayed on
     * the clock. Released when no session is in use, so a idle gateway costs no battery.
     */
    private synchronized void keepAwake() {
        boolean used = false;
        for (int i = 1; i <= SLOTS; i++) used |= connected(i);
        try {
            if (cpu == null) {
                cpu = app.getSystemService(PowerManager.class)
                        .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "kopermail:sessions");
                cpu.setReferenceCounted(false);
                wifi = app.getSystemService(WifiManager.class)
                        .createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "kopermail:sessions");
                wifi.setReferenceCounted(false);
            }
            if (used && !cpu.isHeld()) {
                cpu.acquire();
                wifi.acquire();
                Log.i(TAG, "sessions in use: cpu and wifi kept on");
            } else if (!used && cpu.isHeld()) {
                cpu.release();
                if (wifi.isHeld()) wifi.release();
                Log.i(TAG, "no session in use: cpu and wifi may sleep");
            }
        } catch (RuntimeException e) {
            Log.w(TAG, "wake lock not changed: " + e);
        }
    }

    /** Called by rust. Gives the pid of the session process, -1 when all are in use, or
     *  BLOCKED when the user disconnected this account on the phone. {@code name} is
     *  only to show ("RackSpace on Bart-laptop"), the place stays on user/label. */
    public int open(String user, String label, boolean window, String start, String name) {
        String key = user + "/" + label;
        Claim c = isBlocked(key) ? null : claim(key);
        if (c == null) return refused(key);
        int pid;
        synchronized (bindLocks[c.slot]) {
            // disconnected before it even started
            if (stale(c)) return refused(key);
            setName(c.slot, name);
            pid = start(c, window, start, name == null || name.isEmpty() ? key : name);
            if (stale(c)) {
                // disconnected meanwhile. A newer open waits on this lock, so the process
                // is still ours to stop
                cancelSignIn(c.slot);
                quit(c.slot);
                return refused(key);
            }
        }
        if (pid <= 0) {
            // no process to give: the place goes back, else it stays "in use"
            release(c);
            return -1;
        }
        Log.i(TAG, "session " + c.slot + " open (" + (window ? "window" : "hidden") + ")");
        changed();
        return pid;
    }

    /** Why there is no session: the user disconnected it, or no place is free now. */
    private int refused(String key) {
        return isBlocked(key) ? BLOCKED : -1;
    }

    private synchronized boolean stale(Claim c) {
        return generation[c.slot] != c.generation;
    }

    /** The process of a claimed place, ready for kopermail. Its pid, or -1. */
    private int start(Claim c, boolean window, String start, String shown) {
        int slot = c.slot;
        // binding waits on the main thread: never with the lock of this object held
        IBinder b = bind(slot);
        if (b == null || stale(c)) return -1;
        if (c.wipe) {
            // the dirty mark stays on disk when this fails, the next claim tries again
            if (call(b, SessionService.RESET, null) != 0) {
                Log.w(TAG, "session " + slot + " not wiped, not given out");
                return -1;
            }
            synchronized (this) {
                if (!stale(c)) prefs().edit().remove("dirty" + slot).commit();
            }
        }
        if (start != null) call(b, SessionService.LOAD, start);
        int pid = call(b, SessionService.PID, null);
        if (pid <= 0) return -1;
        if (window) {
            askSignIn(slot, shown);
        } else {
            // without window means signed in: the page of the sign-in goes, and the
            // sign-in notification of this place to
            call(b, SessionService.SIGNED_IN, null);
            cancelSignIn(slot);
        }
        return pid;
    }

    /** Called by rust when kopermail went away. The process stays, with its sign-in. */
    public void closed(String user, String label) {
        String key = user + "/" + label;
        synchronized (this) {
            for (int i = 1; i <= SLOTS; i++) {
                if (!key.equals(busy[i])) continue;
                busy[i] = null;
                // only the notification of this place: a other account may still wait
                cancelSignIn(i);
            }
        }
        changed();
    }

    /**
     * The place of this account: its own one, a free one, or one of a account not
     * connected now. Only decides and marks it busy, the wipe and the bind come after
     * without this lock (they wait on the main thread). Null when all are in use.
     */
    private synchronized Claim claim(String key) {
        SharedPreferences p = prefs();
        int own = -1, free = -1, idle = -1;
        for (int i = 1; i <= SLOTS; i++) {
            String owner = p.getString("slot" + i, null);
            if (key.equals(owner)) {
                own = i;
            } else if (busy[i] != null) {
                // in use, or being wiped
                continue;
            } else if (owner == null) {
                if (free < 0) free = i;
            } else if (idle < 0 && !p.getBoolean("block" + i, false)) {
                // a disconnected one keeps its place, else a other account wipes it
                idle = i;
            }
        }
        if (own > 0) {
            if (busy[own] != null || p.getBoolean("block" + own, false)) return null;
            busy[own] = key;
            // dirty with its own name: a wipe for a other account failed before
            return new Claim(own, p.getBoolean("dirty" + own, false), ++generation[own]);
        }
        int slot = free > 0 ? free : idle;
        if (slot < 0) return null;
        // a other account was here, or a earlier wipe did not finish
        boolean wipe = free < 0 || p.getBoolean("dirty" + slot, false);
        busy[slot] = key;
        SharedPreferences.Editor e = p.edit().putString("slot" + slot, key);
        // on disk before the wipe: a crash half way still wipes next time
        if (wipe) e.putBoolean("dirty" + slot, true);
        e.commit();
        return new Claim(slot, wipe, ++generation[slot]);
    }

    private synchronized void release(Claim c) {
        // not when it was taken away meanwhile, then it is of somebody else
        if (!stale(c)) busy[c.slot] = null;
        keepAwake();
    }

    /**
     * Bind to the session service; the binding gives its process our priority. Waits for
     * the main thread, so never call it on the main thread or with this object locked.
     */
    private IBinder bind(int slot) {
        synchronized (bindLocks[slot]) {
            synchronized (this) {
                if (binders[slot] != null && binders[slot].isBinderAlive()) return binders[slot];
            }
            CountDownLatch up = new CountDownLatch(1);
            ServiceConnection c = new ServiceConnection() {
                @Override public void onServiceConnected(ComponentName n, IBinder b) {
                    synchronized (SessionHost.this) { binders[slot] = b; }
                    up.countDown();
                    // the pause as it is now: a resume given while this process was not
                    // bound never came there, and its page kept the timers stopped
                    TrafficPause.inOrder(() -> call(b, SessionService.PAUSE,
                            TrafficPause.paused(app) ? "1" : "0"));
                }
                @Override public void onServiceDisconnected(ComponentName n) {
                    // the process died; android binds again when it comes back
                    synchronized (SessionHost.this) { binders[slot] = null; }
                }
            };
            main.post(() -> {
                Intent i = new Intent(app, SessionService.serviceFor(slot));
                int flags = Context.BIND_AUTO_CREATE | Context.BIND_IMPORTANT;
                if (connections[slot] != null) app.unbindService(connections[slot]);
                connections[slot] = c;
                if (!app.bindService(i, c, flags)) up.countDown();
            });
            try {
                up.await(15, TimeUnit.SECONDS);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
            synchronized (this) { return binders[slot]; }
        }
    }

    /** Lets the process of a place go, and waits till the main thread did it. */
    private void unbind(int slot) {
        CountDownLatch done = new CountDownLatch(1);
        main.post(() -> {
            if (connections[slot] != null) {
                app.unbindService(connections[slot]);
                connections[slot] = null;
            }
            synchronized (this) { binders[slot] = null; }
            done.countDown();
        });
        try {
            done.await(5, TimeUnit.SECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }

    /** Ends the process of a place, with its lock in bindLocks held. */
    private void quit(int slot) {
        IBinder b;
        synchronized (this) { b = binders[slot]; }
        boolean alive = b != null && b.isBinderAlive();
        if (alive) call(b, SessionService.QUIT, null);
        // unbind after, else BIND_AUTO_CREATE starts the process again at once
        unbind(slot);
        // it quits a moment after its answer, a new open may not get the dying one
        for (int i = 0; alive && i < 40 && b.pingBinder(); i++) SystemClock.sleep(50);
    }

    private static int call(IBinder b, int code, String arg) {
        Parcel data = Parcel.obtain();
        Parcel reply = Parcel.obtain();
        try {
            if (arg != null) data.writeString(arg);
            b.transact(code, data, reply, 0);
            return reply.readInt();
        } catch (Exception e) {
            Log.w(TAG, "session call " + code + " failed: " + e);
            return -1;
        } finally {
            data.recycle();
            reply.recycle();
        }
    }

    /** A app may not open a screen from the background: a notification to tap. */
    private void askSignIn(int slot, String key) {
        postSignIn(app, slot, key);
    }

    /** Also from the session process, when its page lands on a login by itself. */
    static void postSignIn(Context app, int slot, String key) {
        Intent show = new Intent(app, SessionActivity.activityFor(slot))
                .putExtra(SessionActivity.EXTRA_TITLE, key)
                .putExtra(SessionActivity.EXTRA_SIGN_IN, true)
                // a page of this place still open gets the tap in onNewIntent, not a stale screen
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        PendingIntent tap = PendingIntent.getActivity(app, slot, show,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
        Notification n = new Notification.Builder(app, GatewayService.ALERTS)
                .setSmallIcon(R.drawable.ic_notify)
                .setContentTitle("Microsoft wants a sign-in")
                .setContentText("Tap to sign in for " + key)
                .setContentIntent(tap)
                .setAutoCancel(true)
                .setCategory(Notification.CATEGORY_CALL)
                // on the lock screen without the account name
                .setVisibility(Notification.VISIBILITY_PRIVATE)
                .setPublicVersion(new Notification.Builder(app, GatewayService.ALERTS)
                        .setSmallIcon(R.drawable.ic_notify)
                        .setContentTitle("Microsoft wants a sign-in")
                        .build())
                .build();
        app.getSystemService(NotificationManager.class).notify(SIGN_IN_NOTIFICATION + slot, n);
    }

    /** One notification per place, so closing one account does not take a others away. */
    private void cancelSignIn(int slot) {
        app.getSystemService(NotificationManager.class).cancel(SIGN_IN_NOTIFICATION + slot);
    }

    /** Pause or resume the WebViews of every place that has a process now. Not on the
     *  main thread: a binder call each. */
    void pauseAll(boolean on) {
        for (int i = 1; i <= SLOTS; i++) {
            IBinder b;
            synchronized (this) { b = binders[i]; }
            if (b != null && b.isBinderAlive()) call(b, SessionService.PAUSE, on ? "1" : "0");
        }
    }

    /** The gateway stops: let the session processes go (their sign-in stays on disk). */
    void unbindAll() {
        main.post(() -> {
            for (int i = 1; i <= SLOTS; i++) {
                if (connections[i] != null) {
                    app.unbindService(connections[i]);
                    connections[i] = null;
                }
                synchronized (this) {
                    binders[i] = null;
                    busy[i] = null;
                    generation[i]++;
                }
            }
        });
    }

    /** For the screen: the account of each place, null when free. */
    synchronized String[] owners() {
        SharedPreferences p = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
        String[] out = new String[SLOTS + 1];
        for (int i = 1; i <= SLOTS; i++) out[i] = p.getString("slot" + i, null);
        return out;
    }

    /** The name kopermail sent for this place, kept till a other account takes it. */
    private synchronized void setName(int slot, String name) {
        SharedPreferences.Editor e = prefs().edit();
        if (name == null || name.isEmpty()) e.remove("name" + slot);
        else e.putString("name" + slot, name);
        e.apply();
    }

    /** The name kopermail sent for a place, read from a other process (the session). */
    static String savedName(Context c, int slot) {
        String name = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                .getString("name" + slot, null);
        return name == null || name.isEmpty() ? "session " + slot : name;
    }

    /** For the screen: the name kopermail sent, else {@code owner} (user/account id). */
    synchronized String shownName(int slot, String owner) {
        String name = prefs().getString("name" + slot, null);
        return name == null || name.isEmpty() ? owner : name;
    }

    synchronized boolean connected(int slot) {
        return busy[slot] != null && !WIPING.equals(busy[slot]) && !CLOSING.equals(busy[slot]);
    }

    // ---- disconnect from the phone ----

    synchronized boolean blocked(int slot) {
        return prefs().getBoolean("block" + slot, false);
    }

    private synchronized boolean isBlocked(String key) {
        SharedPreferences p = prefs();
        for (int i = 1; i <= SLOTS; i++) {
            if (key.equals(p.getString("slot" + i, null)) && p.getBoolean("block" + i, false)) return true;
        }
        return false;
    }

    /**
     * Ends the session now: its process quits, so the devtools socket closes and the
     * gateway drops the connection. Blocked till "Allow again", else kopermail is back in
     * a few seconds. The sign-in stays on disk.
     */
    void disconnect(int slot) {
        if (slot < 1 || slot > SLOTS) return;
        synchronized (this) {
            // also in the middle of a sign out: its owner stays blocked. A removed one has
            // no owner anymore, the block would hit who gets the place next
            if (prefs().getString("slot" + slot, null) != null) {
                prefs().edit().putBoolean("block" + slot, true).commit();
            }
            // a wipe ends the process itself
            if (WIPING.equals(busy[slot])) return;
            generation[slot]++;
            busy[slot] = CLOSING;
        }
        cancelSignIn(slot);
        changed();
        work.execute(() -> {
            try {
                // waits for a open that is still busy, that one sees it is stale
                synchronized (bindLocks[slot]) { quit(slot); }
            } finally {
                synchronized (this) {
                    if (CLOSING.equals(busy[slot])) busy[slot] = null;
                }
            }
        });
    }

    synchronized void allow(int slot) {
        prefs().edit().remove("block" + slot).commit();
    }

    /**
     * Removes the session from the phone: the sign-in of that account is wiped (cookies,
     * storage, cache) and its place is free again. When kopermail comes back for it later
     * it starts from nothing and Microsoft asks a new sign-in.
     *
     * Only when the place still has {@code owner}: the screen asked for that one. The place
     * stays "being wiped" till it is done, so a kopermail that comes back meanwhile gets a
     * other place and not this one half wiped. A wipe that fails stays marked on disk and
     * is done before the place is given out again.
     *
     * @return false when the place changed in between, nothing was done then
     */
    boolean remove(int slot, String owner) {
        if (slot < 1 || slot > SLOTS || owner == null) return false;
        final long gen;
        synchronized (this) {
            if (!owner.equals(prefs().getString("slot" + slot, null)) || WIPING.equals(busy[slot])) {
                return false;
            }
            gen = ++generation[slot];
            busy[slot] = WIPING;
            prefs().edit().remove("slot" + slot).remove("block" + slot).remove("name" + slot)
                    .putBoolean("dirty" + slot, true).commit();
        }
        cancelSignIn(slot);
        changed();
        work.execute(() -> wipe(slot, gen));
        return true;
    }

    /**
     * Called by rust: kopermail signed out of this account. Waits till its sign-in is wiped
     * from the phone and the place is free again. A account the user disconnected here is
     * wiped too but stays blocked, only the phone may allow it again.
     *
     * @return 0 when the sign-in is gone (or there was none), else not wiped (yet)
     */
    public int forget(String user, String label) {
        String key = user + "/" + label;
        int found = 0;
        // removed on the phone before but the wipe failed: whose it was is not known any
        // more, it can be this one, so it is wiped too
        int left = 0;
        // given to a other account but its wipe did not work yet: same story, only that
        // account can be signing in there now, so it is not touched
        boolean unsure = false;
        final long gen;
        synchronized (this) {
            SharedPreferences p = prefs();
            for (int i = 1; i <= SLOTS; i++) {
                String owner = p.getString("slot" + i, null);
                if (key.equals(owner)) found = i;
                // removed on the phone just now, that can be this one: not done yet
                else if (owner == null && WIPING.equals(busy[i])) return 1;
                else if (owner == null && busy[i] == null && p.getBoolean("dirty" + i, false)) left = i;
                else if (owner != null && p.getBoolean("dirty" + i, false)) unsure = true;
            }
            if (found == 0) found = left;
            else unsure = false;
            if (found == 0) return unsure ? 1 : 0;
            if (WIPING.equals(busy[found])) return 1;
            gen = ++generation[found];
            busy[found] = WIPING;
            // the owner stays till it is wiped, so a next try finds the place again
            p.edit().putBoolean("dirty" + found, true).commit();
        }
        int slot = found;
        cancelSignIn(slot);
        changed();
        Future<Boolean> done = work.submit(() -> wipe(slot, gen));
        try {
            if (!done.get(FORGET_WAIT_S, TimeUnit.SECONDS)) return 1;
            // one more like that: the answer is no, trying again takes the next
            return leftOver() || unsure ? 1 : 0;
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return 1;
        } catch (ExecutionException | TimeoutException e) {
            Log.w(TAG, "session " + slot + " not wiped in time: " + e);
            return 1;
        }
    }

    /** A place without owner that still has a sign-in on it. */
    private synchronized boolean leftOver() {
        SharedPreferences p = prefs();
        for (int i = 1; i <= SLOTS; i++) {
            if (p.getString("slot" + i, null) == null && p.getBoolean("dirty" + i, false)) return true;
        }
        return false;
    }

    /**
     * On the work thread, for a place marked WIPING: wipes it and frees it. When the gateway
     * stopped meanwhile the place can be of a new account already: then nothing is written,
     * it stays dirty and is wiped again before its next use.
     */
    private boolean wipe(int slot, long gen) {
        boolean wiped = false;
        try {
            synchronized (bindLocks[slot]) {
                // waited in the row while the gateway stopped: can be a new sign-in by now
                synchronized (this) {
                    if (generation[slot] != gen) return false;
                }
                // the wipe needs the process, after a disconnect it is gone: bind starts it
                IBinder b = bind(slot);
                // RESET answers only when the cookies are gone and on disk
                wiped = b != null && call(b, SessionService.RESET, null) == 0;
                quit(slot);
            }
        } finally {
            synchronized (this) {
                boolean mine = generation[slot] == gen;
                if (wiped && mine) {
                    SharedPreferences.Editor e = prefs().edit().remove("dirty" + slot);
                    if (!prefs().getBoolean("block" + slot, false)) {
                        e.remove("slot" + slot).remove("name" + slot);
                    }
                    e.commit();
                }
                if (mine) busy[slot] = null;
            }
            if (!wiped) Log.w(TAG, "session " + slot + " not wiped now, it is before the next use");
            changed();
        }
        return wiped;
    }

    private SharedPreferences prefs() {
        return app.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }
}
