// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.Typeface;
import android.net.Uri;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.WindowManager;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.PopupMenu;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

/** The menu of the header: about, user guide, website, github. */
final class AppMenu {
    static final String WEBSITE = "https://kopermail.com";
    static final String GITHUB = "https://github.com/bschelst/kopermail";
    static final String GUIDE = WEBSITE + "/guide";
    static final String LICENSE = "https://www.gnu.org/licenses/gpl-3.0.html";

    // same colors as the main screen
    private static final int INK = Color.rgb(24, 31, 48);
    private static final int MUTED = Color.rgb(96, 104, 120);
    private static final int ACCENT = Color.rgb(184, 92, 36);

    private static final int ABOUT = 1, GUIDE_ID = 2, SITE = 3, CODE = 4;

    private AppMenu() { }

    static void show(Activity a, View anchor) {
        PopupMenu m = new PopupMenu(a, anchor);
        m.getMenu().add(0, ABOUT, 0, "About");
        m.getMenu().add(0, GUIDE_ID, 1, "User guide");
        m.getMenu().add(0, SITE, 2, "Website");
        m.getMenu().add(0, CODE, 3, "Source code on GitHub");
        m.setOnMenuItemClickListener(item -> {
            switch (item.getItemId()) {
                case ABOUT: about(a); return true;
                case GUIDE_ID: open(a, GUIDE); return true;
                case SITE: open(a, WEBSITE); return true;
                case CODE: open(a, GITHUB); return true;
                default: return false;
            }
        });
        m.show();
    }

    private static void about(Activity a) {
        String version;
        try {
            version = a.getPackageManager().getPackageInfo(a.getPackageName(), 0).versionName;
        } catch (PackageManager.NameNotFoundException e) {
            version = "?";
        }
        float d = a.getResources().getDisplayMetrics().density;
        int pad = Math.round(24 * d);
        LinearLayout box = new LinearLayout(a);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(pad, pad, pad, Math.round(8 * d));

        // icon and name side by side, the version under the name
        LinearLayout head = new LinearLayout(a);
        head.setOrientation(LinearLayout.HORIZONTAL);
        head.setGravity(Gravity.CENTER_VERTICAL);
        ImageView icon = new ImageView(a);
        icon.setImageDrawable(a.getApplicationInfo().loadIcon(a.getPackageManager()));
        int size = Math.round(56 * d);
        head.addView(icon, new LinearLayout.LayoutParams(size, size));
        LinearLayout names = new LinearLayout(a);
        names.setOrientation(LinearLayout.VERTICAL);
        names.setPadding(Math.round(16 * d), 0, 0, 0);
        names.addView(text(a, "Kopermail Gateway", 22, INK, true));
        names.addView(text(a, "Version " + version, 14, MUTED, false));
        head.addView(names);
        box.addView(head);

        TextView what = text(a, "Lets Kopermail on your computer use the Microsoft sign-in "
                + "of this phone. Your mail is read on the computer, never shown here.", 15, INK, false);
        what.setPadding(0, Math.round(20 * d), 0, Math.round(16 * d));
        box.addView(what);

        box.addView(link(a, "User guide", GUIDE, d));
        box.addView(link(a, "Website", WEBSITE, d));
        box.addView(link(a, "Source code on GitHub", GITHUB, d));
        box.addView(link(a, "License", LICENSE, d));

        TextView free = text(a, "Free software under the GPL 3.0 license.", 13, MUTED, false);
        free.setPadding(0, Math.round(16 * d), 0, 0);
        box.addView(free);

        ScrollView scroll = new ScrollView(a);
        scroll.addView(box);
        AlertDialog dialog = new AlertDialog.Builder(a)
                .setView(scroll)
                .setPositiveButton("Close", null)
                .create();
        // a dialog is a own window, the secure flag of the activity does not count for it
        dialog.getWindow().setFlags(WindowManager.LayoutParams.FLAG_SECURE,
                WindowManager.LayoutParams.FLAG_SECURE);
        dialog.show();
    }

    private static TextView text(Activity a, String s, int sp, int color, boolean bold) {
        TextView t = new TextView(a);
        t.setText(s);
        t.setTextSize(sp);
        t.setTextColor(color);
        if (bold) t.setTypeface(Typeface.DEFAULT_BOLD);
        return t;
    }

    /** a row to tap, big enough for a finger, opens in the browser of the phone */
    private static TextView link(Activity a, String label, String url, float d) {
        TextView t = text(a, label + "  ›", 16, ACCENT, true);
        t.setMinHeight(Math.round(48 * d));
        t.setGravity(Gravity.CENTER_VERTICAL);
        t.setContentDescription(label + ", opens " + url);
        TypedValue ripple = new TypedValue();
        if (a.getTheme().resolveAttribute(android.R.attr.selectableItemBackground, ripple, true)) {
            t.setBackgroundResource(ripple.resourceId);
        }
        t.setOnClickListener(v -> open(a, url));
        return t;
    }

    /** In the browser of the phone, never in a session WebView. */
    private static void open(Activity a, String url) {
        try {
            a.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
        } catch (ActivityNotFoundException e) {
            Toast.makeText(a, "No browser on this phone for " + url, Toast.LENGTH_LONG).show();
        }
    }
}
