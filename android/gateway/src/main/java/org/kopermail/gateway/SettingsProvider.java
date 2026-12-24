// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.Process;

/**
 * Runs in the main process and tells the session processes a setting as it is now. They
 * can not read it themselves: SharedPreferences are cached per process, a change made in
 * the main one never comes there. Not exported, and it only answers this one question.
 */
public final class SettingsProvider extends ContentProvider {
    static final Uri ADDRESS = Uri.parse("content://org.kopermail.gateway.settings");
    static final String ASK_UNLOCK = "ask_unlock";

    @Override public Bundle call(String method, String arg, Bundle extras) {
        Context c = getContext();
        if (c == null || Binder.getCallingUid() != Process.myUid() || !ASK_UNLOCK.equals(method)) {
            return null;
        }
        Bundle answer = new Bundle();
        answer.putBoolean(ASK_UNLOCK, Unlock.wanted(c));
        return answer;
    }

    @Override public boolean onCreate() { return true; }

    // no tables here, only the call above

    @Override public Cursor query(Uri u, String[] columns, String where, String[] args, String order) {
        return null;
    }

    @Override public String getType(Uri u) { return null; }

    @Override public Uri insert(Uri u, ContentValues v) { return null; }

    @Override public int delete(Uri u, String where, String[] args) { return 0; }

    @Override public int update(Uri u, ContentValues v, String where, String[] args) { return 0; }
}
