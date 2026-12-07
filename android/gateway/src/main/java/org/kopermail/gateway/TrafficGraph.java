// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

package org.kopermail.gateway;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.View;
import android.view.animation.LinearInterpolator;

/**
 * Bytes per second of one session, in and out, the newest second on the right. A new
 * second slides in from the right and the scale grows or shrinks smooth, so the graph
 * moves like a live one and does not jump each refresh.
 */
final class TrafficGraph extends View {
    static final int IN = Color.rgb(184, 92, 36);
    static final int OUT = Color.rgb(46, 110, 190);
    private static final int GRID = Color.rgb(222, 226, 234);
    private static final int LABEL = Color.rgb(96, 104, 120);
    private static final long SLIDE_MS = 900;

    private final Paint line = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint dot = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint grid = new Paint();
    private final Paint text = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path path = new Path();
    private final float density;
    private long[] in = new long[0];
    private long[] out = new long[0];
    private String since = "";
    /** 1 just after a new second came, 0 when it slid in */
    private float slide;
    private float scale = 1;
    private float scaleFrom = 1;
    private float scaleTo = 1;
    private ValueAnimator anim;
    /** false till the first numbers came: those are shown at once */
    private boolean drawn;

    TrafficGraph(Context c) {
        super(c);
        density = c.getResources().getDisplayMetrics().density;
        line.setStyle(Paint.Style.STROKE);
        line.setStrokeWidth(2 * density);
        line.setStrokeJoin(Paint.Join.ROUND);
        line.setStrokeCap(Paint.Cap.ROUND);
        fill.setStyle(Paint.Style.FILL);
        dot.setStyle(Paint.Style.FILL);
        grid.setColor(GRID);
        grid.setStrokeWidth(Math.max(1, density));
        text.setColor(LABEL);
        text.setTextSize(11 * density);
        setContentDescription("Traffic of this session, per second");
    }

    /**
     * Both the same length, oldest first; copies are kept. {@code shifted} is how many
     * seconds are new since the last call (0 for a first or a other session), {@code since}
     * the text under the left side ("52 s ago").
     */
    void set(long[] newIn, long[] newOut, int shifted, String since) {
        in = newIn.clone();
        out = newOut.clone();
        this.since = since;
        long max = 1;
        for (long v : in) max = Math.max(max, v);
        for (long v : out) max = Math.max(max, v);
        float target = niceAbove(max);
        if (anim != null) anim.cancel();
        if (!drawn || !isShown()) {
            drawn = true;
            scale = scaleFrom = scaleTo = target;
            slide = 0;
            invalidate();
            return;
        }
        scaleFrom = scale;
        scaleTo = target;
        slide = shifted > 0 ? 1 : 0;
        anim = ValueAnimator.ofFloat(1, 0);
        anim.setDuration(SLIDE_MS);
        anim.setInterpolator(new LinearInterpolator());
        anim.addUpdateListener(a -> {
            float p = (float) a.getAnimatedValue();
            if (shifted > 0) slide = p;
            scale = scaleTo + (scaleFrom - scaleTo) * p;
            invalidate();
        });
        anim.start();
    }

    @Override protected void onDetachedFromWindow() {
        if (anim != null) anim.cancel();
        super.onDetachedFromWindow();
    }

    @Override protected void onDraw(Canvas c) {
        int w = getWidth(), h = getHeight();
        float top = 18 * density, bottom = h - 20 * density;
        float textUp = 4 * density;
        // top line, middle line and the floor, each with what it stands for
        for (int i = 0; i <= 2; i++) {
            float y = top + (bottom - top) * i / 2f;
            c.drawLine(0, y, w, y, grid);
            if (i < 2) {
                long v = (long) (scaleTo * (2 - i) / 2);
                c.drawText(scaleText(v) + "/s", 0, y - textUp, text);
            }
        }
        float base = h - textUp;
        c.drawText(since, 0, base, text);
        String now = "now";
        c.drawText(now, w - text.measureText(now), base, text);
        c.save();
        c.clipRect(0, 0, w, bottom + line.getStrokeWidth());
        draw(c, out, OUT, w, top, bottom);
        draw(c, in, IN, w, top, bottom);
        c.restore();
    }

    private void draw(Canvas c, long[] values, int color, int w, float top, float bottom) {
        int n = values.length;
        if (n < 2) return;
        float step = (float) w / (n - 1);
        // the newest point starts one step right of the edge and slides to it
        float shift = slide * step;
        path.reset();
        float x = 0, y = bottom;
        for (int i = 0; i < n; i++) {
            x = i * step + shift;
            y = bottom - (bottom - top) * Math.min(1f, values[i] / scale);
            // the oldest value goes on to the left edge, else a gap shows while it slides
            if (i == 0) {
                path.moveTo(0, y);
                path.lineTo(x, y);
            } else {
                path.lineTo(x, y);
            }
        }
        line.setColor(color);
        c.drawPath(path, line);
        path.lineTo(x, bottom);
        path.lineTo(0, bottom);
        path.close();
        fill.setColor(Color.argb(36, Color.red(color), Color.green(color), Color.blue(color)));
        c.drawPath(path, fill);
        dot.setColor(color);
        c.drawCircle(Math.min(x, w - 3 * density), y, 3 * density, dot);
    }

    /** For the notification: a bit lighter, so both lines read on a dark panel too. */
    static final int IN_ANY = Color.rgb(214, 120, 58);
    static final int OUT_ANY = Color.rgb(74, 144, 226);

    /**
     * The same graph as a picture, for a notification (no live view there). Colors that
     * read on a light and a dark panel, the scale written small at the top left.
     */
    static android.graphics.Bitmap picture(long[] in, long[] out, int w, int h, float density) {
        android.graphics.Bitmap bmp = android.graphics.Bitmap.createBitmap(
                Math.max(1, w), Math.max(1, h), android.graphics.Bitmap.Config.ARGB_8888);
        Canvas c = new Canvas(bmp);
        long max = 1;
        for (long v : in) max = Math.max(max, v);
        for (long v : out) max = Math.max(max, v);
        long top = niceAbove(max);
        Paint grid = new Paint();
        grid.setColor(Color.argb(70, 128, 128, 128));
        grid.setStrokeWidth(Math.max(1, density / 2));
        float t = 1, b = h - density;
        c.drawLine(0, t, w, t, grid);
        c.drawLine(0, (t + b) / 2, w, (t + b) / 2, grid);
        c.drawLine(0, b, w, b, grid);
        Paint label = new Paint(Paint.ANTI_ALIAS_FLAG);
        label.setColor(Color.argb(200, 128, 128, 128));
        label.setTextSize(10 * density);
        c.drawText(scaleText(top) + "/s", 2 * density, t + 11 * density, label);
        plot(c, out, OUT_ANY, top, w, t, b, density);
        plot(c, in, IN_ANY, top, w, t, b, density);
        return bmp;
    }

    private static void plot(Canvas c, long[] v, int color, long top, int w, float t, float b, float density) {
        int n = v.length;
        if (n < 2) return;
        float step = (float) w / (n - 1);
        Path p = new Path();
        for (int i = 0; i < n; i++) {
            float y = b - (b - t) * Math.min(1f, (float) v[i] / top);
            if (i == 0) p.moveTo(0, y); else p.lineTo(i * step, y);
        }
        Paint line = new Paint(Paint.ANTI_ALIAS_FLAG);
        line.setStyle(Paint.Style.STROKE);
        line.setStrokeWidth(1.6f * density);
        line.setStrokeJoin(Paint.Join.ROUND);
        line.setColor(color);
        c.drawPath(p, line);
        p.lineTo(w, b);
        p.lineTo(0, b);
        p.close();
        Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
        fill.setColor(Color.argb(50, Color.red(color), Color.green(color), Color.blue(color)));
        c.drawPath(p, fill);
    }

    /** a scale value, already round: "200 KB", "2 MB", without the ".0" */
    static String scaleText(long v) {
        return MainActivity.size(v).replace(".0 ", " ").replace(".00 ", " ");
    }

    /**
     * A round top for the scale in the units the labels use (1024): 1, 2 or 5 times a
     * power of ten of B, KB or MB, so the label reads "2 MB/s" and not "1.9 MB/s".
     */
    static long niceAbove(long v) {
        long unit = 1;
        while (unit <= Long.MAX_VALUE / 1024 && v >= unit * 1024) unit *= 1024;
        long n = (v + unit - 1) / unit;
        long p = 1;
        while (p * 10 < n) p *= 10;
        long nice = n <= p ? p : n <= 2 * p ? 2 * p : n <= 5 * p ? 5 * p : 10 * p;
        return nice * unit;
    }
}
