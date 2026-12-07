// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

import android.app.Activity;
import android.app.KeyguardManager;
import android.content.Context;
import android.hardware.biometrics.BiometricManager;
import android.hardware.biometrics.BiometricPrompt;
import android.os.CancellationSignal;

/**
 * Fingerprint, face or the pin of the phone before the gateway starts or a session page
 * opens (that page shows the mail). Off by default, a switch on the main screen.
 */
final class Unlock {
    private static final String PREFS = "settings";
    private static final String KEY = "ask_unlock";
    private static final int WAYS = BiometricManager.Authenticators.BIOMETRIC_STRONG
            | BiometricManager.Authenticators.DEVICE_CREDENTIAL;

    private Unlock() { }

    static boolean wanted(Context c) {
        return c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY, false);
    }

    static void setWanted(Context c, boolean on) {
        c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(KEY, on).apply();
    }

    /** null when the phone can ask, else why not (no screen lock set). */
    static String cannotAsk(Context c) {
        KeyguardManager k = c.getSystemService(KeyguardManager.class);
        if (k == null || !k.isDeviceSecure()) {
            return "Set a screen lock (pin, pattern or password) in the Android settings first.";
        }
        BiometricManager b = c.getSystemService(BiometricManager.class);
        if (b != null && b.canAuthenticate(WAYS) != BiometricManager.BIOMETRIC_SUCCESS) {
            return "This phone cannot ask for a fingerprint or pin right now.";
        }
        return null;
    }

    /** Runs `ok` right away when the switch is off, else after a good unlock. */
    static void then(Activity a, String why, Runnable ok, Runnable cancelled) {
        if (!wanted(a)) {
            ok.run();
            return;
        }
        if (cannotAsk(a) != null) {
            // the screen lock was removed after the switch went on: better closed then open
            cancelled.run();
            return;
        }
        BiometricPrompt prompt = new BiometricPrompt.Builder(a)
                .setTitle("Kopermail Gateway")
                .setSubtitle(why)
                .setAllowedAuthenticators(WAYS)
                .build();
        prompt.authenticate(new CancellationSignal(), a.getMainExecutor(),
                new BiometricPrompt.AuthenticationCallback() {
                    @Override public void onAuthenticationSucceeded(BiometricPrompt.AuthenticationResult r) {
                        ok.run();
                    }

                    @Override public void onAuthenticationError(int code, CharSequence msg) {
                        cancelled.run();
                    }
                });
    }
}
