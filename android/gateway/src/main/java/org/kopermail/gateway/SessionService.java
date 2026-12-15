// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.MutableContextWrapper;
import android.os.Binder;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Parcel;
import android.os.Process;
import android.view.ViewGroup;
import android.webkit.ConsoleMessage;
import android.webkit.CookieManager;
import android.webkit.WebSettings;
import android.webkit.WebStorage;
import android.webkit.WebResourceRequest;
import android.webkit.WebView;
import android.webkit.WebChromeClient;
import android.webkit.WebViewClient;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/**
 * One session: a WebView in its own process (a WebView shares its cookies with the whole
 * process). The gateway service binds to it, so this process gets the same priority. Only
 * here the devtools of the WebView are on, the rust gateway connects to them.
 */
public class SessionService extends Service {
    static final int PID = 1;
    static final int RESET = 2;
    static final int LOAD = 3;
    static final int QUIT = 4;
    static final int SIGNED_IN = 5;
    static final int PAUSE = 6;

    /** the WebView of this process, the activity of the same process shows it */
    static WebView web;
    /** the page opened from the sign-in notification, it goes away after the sign-in */
    static volatile SessionActivity signInPage;
    /** the sign-in page saw a microsoft login page, so outlook after it means done */
    static volatile boolean sawLogin;

    /**
     * Closes the sign-in page as soon as outlook is back after a login page, else the
     * whole inbox stays on screen till kopermail comes back without window (that takes
     * some 30 s). The WebView itself goes on in this service, only the page closes.
     * SIGNED_IN stays as the fallback, for a sign-in without any login page.
     */
    static void closeAfterSignIn(String url) {
        SessionActivity page = signInPage;
        if (page == null || url == null) return;
        String host = android.net.Uri.parse(url).getHost();
        if (host == null) return;
        if (host.equals("login.microsoftonline.com") || host.equals("login.live.com")
                || host.equals("login.microsoft.com")) {
            sawLogin = true;
        } else if (sawLogin && isApp(host) && !page.isFinishing()) {
            page.finish();
        }
    }

    private static boolean isOutlook(String host) {
        return host.equals("outlook.office.com") || host.equals("outlook.office365.com")
                || host.equals("outlook.cloud.microsoft") || host.equals("outlook.live.com")
                // outlook behind defender for cloud apps (outlook.office.com.mcas.ms)
                || (host.startsWith("outlook.") && host.endsWith(".mcas.ms"));
    }

    /** teams (rusty teams uses the gateway too): after the sign-in it stays on
     *  teams.cloud.microsoft/v2/, the page in it keeps working in the background */
    private static boolean isTeams(String host) {
        return host.equals("teams.cloud.microsoft") || host.equals("teams.microsoft.com")
                || host.equals("teams.live.com");
    }

    /** outlook or teams: the app itself, never shown on the phone */
    private static boolean isApp(String host) {
        return isOutlook(host) || isTeams(host);
    }

    /** the session page in view, it gets every new address of the WebView */
    static volatile SessionActivity visible;

    // ---- passkeys ----
    // A passkey can not work in this WebView: android gives it only to a app the site
    // trusts (assetlinks.json of login.microsoft.com), and that is never this app. So when
    // the page asks one, the user gets a hint to take a other way. The page tells it over
    // the console, so no java object is opened to the page (no addJavascriptInterface).

    static final String PASSKEY_MARK = "kopermail:passkey";
    /** wraps navigator.credentials once per page. A "conditional" get is the quiet
     *  autofill of the user name field, that one asks nothing of the user */
    // Mostly microsoft asks nothing: it sees there is no PublicKeyCredential in a WebView
    // and shows "requires additional sign in methods" without any choice (seen with a
    // account that only allows a passkey). So that text counts too, after the page is
    // drawn (it is a script page). Only the english text, other languages get no hint.
    private static final String WATCH_PASSKEY = "(function(){"
            + "var mark=function(){console.log('" + PASSKEY_MARK + "');};"
            + "if(!window.__kopermailNoPk){window.__kopermailNoPk=1;"
            + "var look=function(){if(window.PublicKeyCredential)return;"
            + "var t=(document.body&&document.body.innerText)||'';"
            + "if(/requires additional sign.in methods/i.test(t))mark();};"
            + "[1500,4000,10000].forEach(function(ms){setTimeout(look,ms);});}"
            + "var c=navigator.credentials;"
            + "if(!c||c.__kopermail)return;c.__kopermail=1;"
            + "['get','create'].forEach(function(n){var f=c[n];if(typeof f!=='function')return;"
            + "c[n]=function(o){if(o&&o.publicKey&&o.mediation!=='conditional')"
            + "mark();return f.apply(c,arguments);};});})();";
    // ---- a stuck service worker ----
    // Seen on the phone with teams: the page was controlled by a service worker that was
    // not running any more, every fetch of the page failed at once with "Failed to
    // fetch" (same origin too), a reload did not help. Only unregister + reload did, the
    // app made a new worker then that worked. So after each load of outlook or teams:
    // one small fetch, and when that one fails like that while online the workers go.
    // Once in 10 minutes at most, so a real network problem never makes a reload loop.
    private static final String HEAL_WORKER = "(function(){"
            + "var sw=navigator.serviceWorker;if(!sw||!sw.controller||!navigator.onLine)return;"
            + "var k='__kopermailSwHeal',last=+(sessionStorage.getItem(k)||0);"
            + "if(Date.now()-last<600000)return;"
            + "fetch(location.origin+'/favicon.ico',{cache:'no-store'}).catch(function(e){"
            + "if(!(e instanceof TypeError)||!navigator.onLine)return;"
            + "sessionStorage.setItem(k,String(Date.now()));"
            + "sw.getRegistrations().then(function(rs){"
            + "return Promise.all(rs.map(function(r){return r.unregister();}));"
            + "}).then(function(){location.reload();});});})();";

    /** the page asked a passkey since the last sign-in, also when no page was open */
    static volatile boolean passkeyAsked;

    private static void passkeyAsked() {
        passkeyAsked = true;
        SessionActivity page = visible;
        if (page != null) page.showPasskeyHint();
    }

    /** An address of outlook or teams: that is mail or chat, the phone does not show it. */
    static boolean showsMail(String url) {
        String host = url == null ? null : android.net.Uri.parse(url).getHost();
        return host != null && isApp(host);
    }

    private static void pageChanged(String url) {
        // back on outlook: signed in, a old passkey question is over
        if (showsMail(url)) passkeyAsked = false;
        lastUrl = url;
        SessionActivity page = visible;
        if (page != null) page.show(url);
        else if (isLogin(url)) noticeLater();
    }

    // ---- a login nobody asked for ----
    // The login came by itself (expired sign-in, teams reloaded). Kopermail asks a window
    // only from its sign in button, so no notification came and the status one opened
    // the main screen. The page tells it now itself.

    /** a normal load passes the login and comes back at once, that is no sign-in */
    private static final long LOGIN_STAYS_MS = 8_000;
    /** a page that keeps reloading gives no notification every few seconds */
    private static final long NOTICE_GAP_MS = 5 * 60_000;
    private static volatile String lastUrl;
    private static long lastNotice;
    private static Context appContext;
    private static int ownSlot = 1;
    private static final Handler later = new Handler(Looper.getMainLooper());

    private static boolean isLogin(String url) {
        String host = url == null ? null : android.net.Uri.parse(url).getHost();
        return host != null && (host.equals("login.microsoftonline.com")
                || host.equals("login.live.com") || host.equals("login.microsoft.com"));
    }

    private static void noticeLater() {
        later.removeCallbacksAndMessages(null);
        later.postDelayed(() -> {
            if (visible != null || !isLogin(lastUrl) || appContext == null) return;
            long now = android.os.SystemClock.elapsedRealtime();
            if (lastNotice != 0 && now - lastNotice < NOTICE_GAP_MS) return;
            lastNotice = now;
            SessionHost.postSignIn(appContext, ownSlot, SessionHost.savedName(appContext, ownSlot));
        }, LOGIN_STAYS_MS);
    }
    static MutableContextWrapper webContext;
    /** the traffic pause of kopermail, the webview is in onPause then (main thread) */
    static boolean paused;

    // the manifest needs a own class per process
    public static final class S1 extends SessionService { }
    public static final class S2 extends SessionService { }
    public static final class S3 extends SessionService { }
    public static final class S4 extends SessionService { }
    public static final class S5 extends SessionService { }

    static Class<?> serviceFor(int slot) {
        switch (slot) {
            case 1: return S1.class;
            case 2: return S2.class;
            case 3: return S3.class;
            case 4: return S4.class;
            default: return S5.class;
        }
    }

    private final Handler main = new Handler(Looper.getMainLooper());

    @Override public void onCreate() {
        super.onCreate();
        int slot = slotOf(this);
        ownSlot = slot;
        appContext = getApplicationContext();
        // before any WebView in this process: own cookies and storage per session
        WebView.setDataDirectorySuffix("s" + slot);
        // must stay on: the gateway talks to the page over this devtools socket. the risk
        // (adb can read it too) is why the main screen warns while usb debugging is on
        WebView.setWebContentsDebuggingEnabled(true);
        webContext = new MutableContextWrapper(getApplicationContext());
        web = new WebView(webContext);
        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        settings.setUserAgentString(chromeAgent(settings.getUserAgentString()));
        // without this a window.open loads in this same webview, a token popup of teams
        // (brk-multihub://) took the whole page over. Now onCreateWindow says no to it
        settings.setSupportMultipleWindows(true);
        // this webview hangs in no window, so android sees the renderer as not visible and
        // lets it drop, then it gets frozen: no timers, fetches hang, teams can not renew
        // its token. Keep it as important as this foreground service self
        web.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_IMPORTANT, false);
        CookieManager cookies = CookieManager.getInstance();
        cookies.setAcceptCookie(true);
        // outlook refreshes its token in a hidden iframe of login.microsoftonline.com,
        // without third party cookies that one is "login_required" and outlook hangs on the logo
        cookies.setAcceptThirdPartyCookies(web, true);
        // without a client android opens each redirect (outlook -> login.microsoftonline.com)
        // in a other browser, and this one stays on the outlook logo
        web.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
                // https stays here, other schemes (intent:, msauth:) go nowhere
                return !"https".equals(r.getUrl().getScheme());
            }

            @Override public void onPageStarted(WebView v, String url, android.graphics.Bitmap icon) {
                // at the start already, so the inbox is gone before it is drawn
                pageChanged(url);
            }

            @Override public void onPageFinished(WebView v, String url) {
                pageChanged(url);
                closeAfterSignIn(url);
                // only on sign-in pages, outlook itself never needs it
                if (!showsMail(url)) v.evaluateJavascript(WATCH_PASSKEY, null);
                else v.evaluateJavascript(HEAL_WORKER, null);
            }

            @Override public void doUpdateVisitedHistory(WebView v, String url, boolean reload) {
                // a page script can change the address without a new page
                pageChanged(url);
            }
        });
        web.setWebChromeClient(new WebChromeClient() {
            @Override public boolean onConsoleMessage(ConsoleMessage m) {
                if (PASSKEY_MARK.equals(m.message())) passkeyAsked();
                // the rest of the console is of no use here, and never in the log
                return true;
            }

            @Override public boolean onCreateWindow(WebView v, boolean dialog, boolean user,
                    android.os.Message result) {
                // no popups: window.open gives null to the page, the session stays where it is
                return false;
            }
        });
        web.loadUrl("about:blank");
    }

    /**
     * The webview as plain chrome on android, the same as the browser of the phone.
     * Sign-in policies look at the user agent: as a linux pc it wants a managed device
     * (intune), with "; wv" it is a embedded browser that some policies block.
     */
    static String chromeAgent(String webView) {
        return webView.replace("; wv)", ")").replace("Version/4.0 ", "");
    }

    static int slotOf(Context c) {
        String name = c.getClass().getSimpleName();
        char last = name.charAt(name.length() - 1);
        return Character.isDigit(last) ? last - '0' : 1;
    }

    @Override public IBinder onBind(Intent intent) {
        return new Binder() {
            @Override protected boolean onTransact(int code, Parcel data, Parcel reply, int flags)
                    throws android.os.RemoteException {
                // not exported, but still: only this app itself may steer a session
                if (Binder.getCallingUid() != Process.myUid()) return false;
                switch (code) {
                    case QUIT:
                        // the disconnect button: the sign-in stays on disk, the process goes,
                        // with it the devtools socket and so the connection of kopermail
                        onMain(() -> CookieManager.getInstance().flush());
                        reply.writeInt(0);
                        main.postDelayed(() -> Process.killProcess(Process.myPid()), 300);
                        return true;
                    case PID:
                        reply.writeInt(Process.myPid());
                        return true;
                    case SIGNED_IN:
                        // kopermail came back without window, so the sign-in is done: the
                        // page of the notification closes, a page opened by hand stays
                        main.post(() -> {
                            SessionActivity page = signInPage;
                            if (page != null && !page.isFinishing()) page.finish();
                        });
                        reply.writeInt(0);
                        return true;
                    case RESET:
                        // a other account gets this place, or the user removed it: nothing
                        // of the old one may stay. 0 only when all of it is really gone
                        reply.writeInt(wipe() ? 0 : 1);
                        return true;
                    case PAUSE:
                        // the timers of the page stop, so outlook does not poll on its own
                        boolean on = "1".equals(data.readString());
                        onMain(() -> {
                            paused = on;
                            if (web == null) return;
                            if (on) {
                                web.onPause();
                                web.pauseTimers();
                            } else {
                                web.resumeTimers();
                                web.onResume();
                            }
                        });
                        reply.writeInt(0);
                        return true;
                    case LOAD:
                        String url = data.readString();
                        // only https, kopermail navigates further itself over devtools
                        if (url != null && url.startsWith("https://")) {
                            onMain(() -> {
                                // a new process: about:blank of onCreate is not committed yet,
                                // getUrl gives null then. Without this the start page never
                                // came, kopermail did not see it (it navigates itself) but teams
                                // waits for a tab on its start page
                                String now = web.getUrl();
                                if (now == null || now.isEmpty() || "about:blank".equals(now)) {
                                    web.loadUrl(url);
                                }
                            });
                        }
                        reply.writeInt(0);
                        return true;
                    default:
                        return super.onTransact(code, data, reply, flags);
                }
            }
        };
    }

    /** Run on the main thread and wait for it, a binder call comes on a pool thread. */
    /** Runs r on the main thread and waits for it; false when it did not run in 5 s. */
    private boolean onMain(Runnable r) {
        CountDownLatch done = new CountDownLatch(1);
        main.post(() -> {
            try { r.run(); } finally { done.countDown(); }
        });
        try {
            return done.await(5, TimeUnit.SECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return false;
        }
    }

    /**
     * Wipes all of the account in this place: cookies, storage, cache, history, form and
     * http auth data. Waits till the cookie store reports them gone and wrote that to disk,
     * so a QUIT right after can not leave them. False when a part did not finish.
     */
    private boolean wipe() {
        CountDownLatch cookiesGone = new CountDownLatch(1);
        boolean ran = onMain(() -> {
            CookieManager.getInstance().removeAllCookies(removed -> {
                CookieManager.getInstance().flush();
                cookiesGone.countDown();
            });
            WebStorage.getInstance().deleteAllData();
            android.webkit.WebViewDatabase.getInstance(this).clearHttpAuthUsernamePassword();
            web.clearCache(true);
            web.clearFormData();
            web.clearHistory();
            web.loadUrl("about:blank");
        });
        try {
            return ran && cookiesGone.await(5, TimeUnit.SECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return false;
        }
    }

    @Override public void onDestroy() {
        if (web != null) {
            if (web.getParent() instanceof ViewGroup) ((ViewGroup) web.getParent()).removeView(web);
            web.destroy();
            web = null;
        }
        super.onDestroy();
    }
}
