// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Color;
import android.os.Build;
import android.os.Bundle;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.webkit.WebView;
import android.widget.LinearLayout;
import android.widget.TextView;

/** Shows the WebView of one session, when microsoft wants a sign-in. Runs in its process. */
public class SessionActivity extends Activity {
    public static final class A1 extends SessionActivity { }
    public static final class A2 extends SessionActivity { }
    public static final class A3 extends SessionActivity { }
    public static final class A4 extends SessionActivity { }
    public static final class A5 extends SessionActivity { }

    static Class<?> activityFor(int slot) {
        switch (slot) {
            case 1: return A1.class;
            case 2: return A2.class;
            case 3: return A3.class;
            case 4: return A4.class;
            default: return A5.class;
        }
    }

    static final String EXTRA_TITLE = "title";
    /** opened from the sign-in notification: closes by itself once the sign-in is done */
    static final String EXTRA_SIGN_IN = "sign_in";

    private LinearLayout root;
    /** in place of the page while it is on outlook */
    private TextView note;
    /** under the note: back to the gateway, without hunting for the back gesture */
    private android.widget.Button close;
    /** above the page when it asks a passkey, that can not work in a WebView */
    private TextView passkeyHint;
    /** the page shows mail: only after fingerprint or pin, when the user wants that */
    private boolean unlocked;
    private boolean isResumed;
    /** opened for a sign-in: teams or outlook on screen is then no "signed in" */
    private boolean signIn;
    /** the page was loaded again once for this sign-in */
    private boolean reloaded;
    private TextView bar;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        // the page shows mail: no screenshot, no screen recording, no thumbnail
        getWindow().setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE);
        root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        bar = new TextView(this);
        bar.setTextColor(Color.WHITE);
        bar.setTextSize(16);
        bar.setBackgroundColor(Color.rgb(24, 31, 48));
        int pad = Math.round(12 * getResources().getDisplayMetrics().density);
        bar.setPadding(pad, pad, pad, pad);
        root.addView(bar, new LinearLayout.LayoutParams(-1, -2));
        note = new TextView(this);
        note.setText("Signed in. Mail and chats are not shown on the phone, they are read on "
                + "your computer. When Microsoft wants a sign-in again, that page shows here.");
        note.setTextSize(16);
        note.setTextColor(Color.rgb(24, 31, 48));
        note.setPadding(pad * 2, pad * 2, pad * 2, pad * 2);
        note.setVisibility(View.GONE);
        root.addView(note, new LinearLayout.LayoutParams(-1, -2));
        close = new android.widget.Button(this);
        close.setText("Close");
        close.setVisibility(View.GONE);
        // only this screen closes, the session goes on in its service
        close.setOnClickListener(v -> finish());
        LinearLayout.LayoutParams at = new LinearLayout.LayoutParams(-2, -2);
        at.setMargins(pad * 2, 0, pad * 2, pad * 2);
        root.addView(close, at);
        passkeyHint = new TextView(this);
        passkeyHint.setText("This account wants a passkey, and passkeys do not work in this "
                + "app, only in a browser. If the page offers \"Sign in another way\", pick the "
                + "Authenticator app, a code or a password. If it offers nothing, this account "
                + "can not use the phone as gateway: use a gateway on a computer for it.");
        passkeyHint.setTextSize(15);
        passkeyHint.setTextColor(Color.rgb(24, 31, 48));
        passkeyHint.setBackgroundColor(Color.rgb(255, 224, 178));
        passkeyHint.setPadding(pad, pad, pad, pad);
        passkeyHint.setVisibility(View.GONE);
        root.addView(passkeyHint, new LinearLayout.LayoutParams(-1, -2));
        if (Build.VERSION.SDK_INT >= 30) {
            root.setOnApplyWindowInsetsListener((v, insets) -> {
                android.graphics.Insets b = insets.getInsets(
                        android.view.WindowInsets.Type.systemBars() | android.view.WindowInsets.Type.ime());
                v.setPadding(b.left, b.top, b.right, b.bottom);
                return android.view.WindowInsets.CONSUMED;
            });
        }
        setContentView(root);
        takeIntent(getIntent());
    }

    /** a tap on the notification while this page still lives comes here, not in onCreate */
    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        takeIntent(intent);
        if (isResumed && unlocked) attach();
    }

    private void takeIntent(Intent intent) {
        String title = intent.getStringExtra(EXTRA_TITLE);
        bar.setText("Sign in for " + (title == null ? "Kopermail" : title));
        signIn = intent.getBooleanExtra(EXTRA_SIGN_IN, false);
        reloaded = false;
        if (signIn) {
            SessionService.signInPage = this;
            SessionService.sawLogin = false;
            // mostly the login page is there already, before this page opens
            WebView web = SessionService.web;
            if (web != null) SessionService.closeAfterSignIn(web.getUrl());
        }
    }

    @Override protected void onDestroy() {
        if (SessionService.signInPage == this) SessionService.signInPage = null;
        super.onDestroy();
    }

    @Override protected void onStart() {
        super.onStart();
        // each time the page comes back in view, not only the first time
        if (unlocked) return;
        Unlock.then(this, "Open the sign-in page of this session", () -> {
            unlocked = true;
            if (isResumed) attach();
        }, this::finish);
    }

    @Override protected void onStop() {
        // in onStop and not onPause: the fingerprint dialog itself pauses this activity
        unlocked = false;
        super.onStop();
    }

    @Override protected void onResume() {
        super.onResume();
        isResumed = true;
        SessionService.visible = this;
        if (unlocked) attach();
    }

    private void attach() {
        WebView web = SessionService.web;
        if (web == null) {
            // the session process was restarted without its service: nothing to show
            finish();
            return;
        }
        show(web.getUrl());
    }

    /** The page went to url (also before it is loaded): the WebView for a sign-in page,
     *  the note for outlook. Mail is never on this screen, kopermail reads it on the pc. */
    void show(String url) {
        WebView web = SessionService.web;
        if (web == null || !isResumed || !unlocked) return;
        boolean mail = SessionService.showsMail(url);
        // asked for a sign-in but the page is on teams or outlook: after the daily sign-in
        // check (AADSTS70045) teams stays there with a dead token. That is no "Signed in",
        // the page is loaded once more so it can go to the microsoft login
        boolean waiting = mail && signIn;
        note.setText(waiting
                ? "Waiting for the Microsoft sign-in page. When it does not come, press "
                        + "Sign in again on your computer."
                : "Signed in. Mail and chats are not shown on the phone, they are read on "
                        + "your computer. When Microsoft wants a sign-in again, that page shows here.");
        if (waiting && !reloaded) {
            reloaded = true;
            web.reload();
        }
        note.setVisibility(mail ? View.VISIBLE : View.GONE);
        close.setVisibility(mail ? View.VISIBLE : View.GONE);
        passkeyHint.setVisibility(!mail && SessionService.passkeyAsked ? View.VISIBLE : View.GONE);
        if (mail) {
            detach(web);
            return;
        }
        if (web.getParent() == root) return;
        if (web.getParent() instanceof ViewGroup) ((ViewGroup) web.getParent()).removeView(web);
        // a select box or a dialog of the page needs a activity context
        SessionService.webContext.setBaseContext(this);
        root.addView(web, new LinearLayout.LayoutParams(-1, 0, 1));
        // a thaw of kopermail (lifecycle frozen, then active) leaves the page hidden in
        // chromium, also on screen: it stayed white. onPause + onResume shows it again
        if (!SessionService.paused) {
            web.onPause();
            web.onResume();
        }
    }

    /** the page asked a passkey just now */
    void showPasskeyHint() {
        if (isResumed && unlocked) passkeyHint.setVisibility(View.VISIBLE);
    }

    private void detach(WebView web) {
        if (web != null && web.getParent() == root) {
            root.removeView(web);
            SessionService.webContext.setBaseContext(getApplicationContext());
        }
    }

    @Override protected void onPause() {
        isResumed = false;
        if (SessionService.visible == this) SessionService.visible = null;
        detach(SessionService.web);
        super.onPause();
    }
}
