// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

/** The rust gateway (crates/gateway-jni). Every call gives "" or the answer, or "error: ...". */
final class Native {
    static {
        System.loadLibrary("gateway_jni");
    }

    private Native() { }

    /** The host is called from a rust thread: open(user, label, window, start) gives a pid. */
    static native String start(String dataDir, String listen, Object host);
    static native String stop();
    static native String stats();
    /** pause or resume the traffic, kopermail stays connected meanwhile */
    static native String pause(boolean on);
    /** one session (user, account pseudonym): its connections and bytes per second */
    static native String session(String user, String account);
    static native String fingerprint(String dataDir);
    static native String users(String dataDir);
    static native String setUser(String dataDir, String name, String password);
    static native String removeUser(String dataDir, String name);

    static boolean failed(String answer) {
        return answer == null || answer.startsWith("error: ");
    }

    static String why(String answer) {
        if (answer == null) return "no answer from the gateway";
        return answer.startsWith("error: ") ? answer.substring(7) : answer;
    }
}
