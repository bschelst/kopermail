// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Links, pictures and text with their place, out of a snapshot of the page.

use super::*;

/// The four corners of a box model quad to x, y, w, h.
pub(super) fn quad_box(q: &[Value]) -> Option<(f32, f32, f32, f32)> {
    let n: Vec<f32> = q
        .iter()
        .filter_map(Value::as_f64)
        .map(|v| v as f32)
        .collect();
    if n.len() < 8 {
        return None;
    }
    let xs = [n[0], n[2], n[4], n[6]];
    let ys = [n[1], n[3], n[5], n[7]];
    let (x0, x1) = (
        xs.iter().cloned().fold(f32::MAX, f32::min),
        xs.iter().cloned().fold(f32::MIN, f32::max),
    );
    let (y0, y1) = (
        ys.iter().cloned().fold(f32::MAX, f32::min),
        ys.iter().cloned().fold(f32::MIN, f32::max),
    );
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// The links out of a DOMSnapshot: nodes have a name and attributes as string indexes,
/// the layout lists the boxes by node index.
pub(super) fn links_from_snapshot(snap: &Value, height: u32) -> Vec<LinkBox> {
    let strings: Vec<&str> = snap["strings"]
        .as_array()
        .map(|l| l.iter().map(|v| v.as_str().unwrap_or_default()).collect())
        .unwrap_or_default();
    let text = |v: &Value| -> &str {
        v.as_u64()
            .and_then(|i| strings.get(i as usize).copied())
            .unwrap_or_default()
    };
    let Some(doc) = snap["documents"].as_array().and_then(|d| d.first()) else {
        return Vec::new();
    };
    let names = doc["nodes"]["nodeName"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let attrs = doc["nodes"]["attributes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    // node index -> href, only for <a href>
    let mut href_of = std::collections::HashMap::new();
    for (i, name) in names.iter().enumerate() {
        if !text(name).eq_ignore_ascii_case("a") {
            continue;
        }
        let list = attrs
            .get(i)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let href = list
            .chunks(2)
            .find(|kv| text(&kv[0]).eq_ignore_ascii_case("href"))
            .and_then(|kv| kv.get(1))
            .map(|v| text(v).trim().to_owned())
            .unwrap_or_default();
        if !href.is_empty() && href.len() <= 2048 {
            href_of.insert(i as u64, href);
        }
    }
    let layout = &doc["layout"];
    let nodes = layout["nodeIndex"].as_array().cloned().unwrap_or_default();
    let bounds = layout["bounds"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for (n, b) in nodes.iter().zip(bounds.iter()) {
        let Some(href) = n.as_u64().and_then(|n| href_of.get(&n)) else {
            continue;
        };
        let f = |k: usize| b.get(k).and_then(Value::as_f64).unwrap_or(0.) as f32;
        let (x, y, w, h) = (f(0), f(1), f(2), f(3));
        if w > 0. && h > 0. && y < height as f32 && x.is_finite() && y.is_finite() {
            out.push(LinkBox {
                x,
                y,
                w,
                h,
                url: href.clone(),
            });
            if out.len() >= MAX_LINKS {
                break;
            }
        }
    }
    out
}

/// The <img> boxes out of a DOMSnapshot, in document order. Same tables as the links:
/// node names are string indexes, the layout lists boxes by node index.
pub(super) fn pictures_from_snapshot(snap: &Value, height: u32) -> Vec<PictureBox> {
    let strings: Vec<&str> = snap["strings"]
        .as_array()
        .map(|l| l.iter().map(|v| v.as_str().unwrap_or_default()).collect())
        .unwrap_or_default();
    let Some(doc) = snap["documents"].as_array().and_then(|d| d.first()) else {
        return Vec::new();
    };
    let names = doc["nodes"]["nodeName"].as_array().cloned().unwrap_or_default();
    let is_img = |n: u64| {
        names
            .get(n as usize)
            .and_then(Value::as_u64)
            .and_then(|i| strings.get(i as usize))
            .is_some_and(|s| s.eq_ignore_ascii_case("img"))
    };
    let layout = &doc["layout"];
    let nodes = layout["nodeIndex"].as_array().cloned().unwrap_or_default();
    let bounds = layout["bounds"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for (n, b) in nodes.iter().zip(bounds.iter()) {
        if !n.as_u64().is_some_and(is_img) {
            continue;
        }
        let f = |k: usize| b.get(k).and_then(Value::as_f64).unwrap_or(0.) as f32;
        let (x, y, w, h) = (f(0), f(1), f(2), f(3));
        let fine = [x, y, w, h].iter().all(|v| v.is_finite());
        if fine && w > 0. && h > 0. && y < height as f32 {
            out.push(PictureBox { x, y, w, h });
            if out.len() >= MAX_PICTURES {
                break;
            }
        }
    }
    out
}

/// A font-weight that is drawn bold: 600 and up, or the word.
pub(super) fn is_bold(weight: &str) -> bool {
    match weight.trim() {
        "bold" | "bolder" => true,
        w => w.parse::<f32>().is_ok_and(|n| n >= 600.),
    }
}

/// Is the first font of a font-family one where every letter is equally wide?
pub(super) fn is_mono(family: &str) -> bool {
    let first = family.split(',').next().unwrap_or_default().to_ascii_lowercase();
    ["mono", "courier", "consolas", "menlo", "lucida console", "cascadia", "fixed"]
        .iter()
        .any(|m| first.contains(m))
}

/// The text pieces of a DOMSnapshot: textBoxes point to a layout node (its text) with a
/// start and a length, and have their own box. In document order already.
pub(super) fn text_from_snapshot(snap: &Value, height: u32) -> Vec<TextBox> {
    let strings: Vec<&str> = snap["strings"]
        .as_array()
        .map(|l| l.iter().map(|v| v.as_str().unwrap_or_default()).collect())
        .unwrap_or_default();
    let Some(doc) = snap["documents"].as_array().and_then(|d| d.first()) else {
        return Vec::new();
    };
    let layout_text = doc["layout"]["text"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let styles = doc["layout"]["styles"].as_array().cloned().unwrap_or_default();
    // the styles asked: font, weight, style. Each a index in the strings
    let style_at = |layout: usize, k: usize| {
        styles
            .get(layout)
            .and_then(|s| s.get(k))
            .and_then(Value::as_u64)
            .and_then(|i| strings.get(i as usize))
            .copied()
    };
    let tb = &doc["textBoxes"];
    let idx = tb["layoutIndex"].as_array().cloned().unwrap_or_default();
    let bounds = tb["bounds"].as_array().cloned().unwrap_or_default();
    let starts = tb["start"].as_array().cloned().unwrap_or_default();
    let lens = tb["length"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    // one text node has many boxes: its utf-16 form is made once, not once per box
    let mut units_of: std::collections::HashMap<usize, Vec<u16>> = std::collections::HashMap::new();
    for (i, li) in idx.iter().enumerate() {
        let Some(si) = li
            .as_u64()
            .and_then(|l| layout_text.get(l as usize))
            .and_then(Value::as_i64)
            .and_then(|s| usize::try_from(s).ok())
        else {
            continue;
        };
        let Some(full) = strings.get(si) else {
            continue;
        };
        let start = starts.get(i).and_then(Value::as_u64).unwrap_or(0) as usize;
        let len = lens.get(i).and_then(Value::as_u64).unwrap_or(0) as usize;
        // start and length count utf-16 units in chromium
        let units = units_of
            .entry(si)
            .or_insert_with(|| full.encode_utf16().collect());
        let Some(part) = units.get(start..start.saturating_add(len).min(units.len())) else {
            continue;
        };
        let text = String::from_utf16_lossy(part);
        if text.trim().is_empty() {
            continue;
        }
        let b = bounds.get(i).cloned().unwrap_or_default();
        let f = |k: usize| b.get(k).and_then(Value::as_f64).unwrap_or(0.) as f32;
        let (x, y, w, h) = (f(0), f(1), f(2), f(3));
        if w > 0. && h > 0. && y < height as f32 {
            let l = li.as_u64().map_or(usize::MAX, |l| l as usize);
            out.push(TextBox {
                x,
                y,
                w,
                h,
                text,
                mono: style_at(l, 0).is_some_and(is_mono),
                bold: style_at(l, 1).is_some_and(is_bold),
                italic: style_at(l, 2).is_some_and(|s| s == "italic" || s == "oblique"),
            });
            if out.len() >= MAX_TEXT_BOXES {
                break;
            }
        }
    }
    out
}

/// Link hints open connections without a request the Fetch check would see (a
/// preconnect is only a tcp connect). They have no use in a mail, so they go.
/// The html cut before a row, block or line break after about TRIM_AT bytes, and
/// whether it was cut. The browser closes the open tags itself.
pub(super) fn trim_for_shot(html: &str, trim_at: usize) -> (&str, bool) {
    if html.len() <= trim_at {
        return (html, false);
    }
    let mut end = trim_at;
    while !html.is_char_boundary(end) {
        end -= 1;
    }
    let head = html[..end].to_ascii_lowercase();
    let at = ["<tr", "<div", "<p", "<li", "<br", "<table"]
        .iter()
        .filter_map(|t| head.rfind(t))
        .max()
        .filter(|&i| i > trim_at / 2);
    match at {
        Some(i) => (&html[..i], true),
        // no good place in the second half (one huge picture): all of it
        None => (html, false),
    }
}
