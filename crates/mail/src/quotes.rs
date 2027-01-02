// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Where the old mail under a reply starts, so the reader can fold it away. Only when
//! we are sure: text between or under the quoted lines (a answer per line) means no
//! fold, else you would miss what somebody wrote.

/// bigger then this is not looked at, the mail is shown whole
const MAX_HTML: usize = 2 * 1024 * 1024;
/// how far after a line the "From:" of the old mail may be
const HEADER_REACH: usize = 3000;
/// places we try before giving up, a nasty mail can have thousands that look like one
const MAX_TRIES: usize = 200;
/// "On monday Ann wrote:" is not longer then this
const MAX_INTRO: usize = 300;
/// words that say the answer is further down, between the old lines
const LOOK_DOWN: &[&str] = &[
    "below", "inline", "in-line", "in line", "between the lines", "in red", "in blue", "in green", "hieronder",
    "onderaan", "zie onder", "in het rood", "in het blauw", "ci-dessous", "unten",
    "abaixo", "qui sotto", "vedi sotto", "in rosso", "poniżej", "na czerwono", "красным", "见下",
];
/// the first word of the old mail header, in the languages outlook writes it. "От" twice: a html
/// mail is only made lower case for ascii
const FROM_LABELS: &[&str] =
    &["from:", "van:", "von:", "de :", "de:", "da:", "från:", "fra:", "od:", "от:", "От:", "发件人:", "发件人："];

struct Tag<'a> {
    start: usize,
    end: usize,
    name: &'a str,
    close: bool,
    raw: &'a str,
}

/// What is in these is no text to read and has no tags.
fn raw_text(name: &str) -> bool {
    matches!(name, "style" | "script" | "title")
}

/// All tags of a lower case page. Comments are in it too, with the name "!".
fn tags(low: &str) -> Vec<Tag<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(p) = low[at..].find('<').map(|p| p + at) {
        let rest = &low[p..];
        let close = rest.starts_with("</");
        let name_at = p + 1 + usize::from(close);
        let len = low[name_at..].bytes().take_while(u8::is_ascii_alphanumeric).count();
        let end = if rest.starts_with("<!--") {
            rest.find("-->").map_or(low.len(), |e| p + e + 3)
        } else if rest.starts_with("<!") {
            rest.find('>').map_or(low.len(), |e| p + e + 1)
        } else if len > 0 {
            p + tag_len(rest)
        } else {
            // a lone <, that is text
            at = p + 1;
            continue;
        };
        let name = if rest.starts_with("<!") { "!" } else { &low[name_at..name_at + len] };
        out.push(Tag { start: p, end, name, close, raw: &low[p..end] });
        at = end;
        if !close && raw_text(name) {
            let stop = format!("</{name}");
            at = low[at..].find(&stop).map_or(low.len(), |e| at + e);
        }
    }
    out
}

/// The length of the tag at the start of `rest`, a > inside a value does not end it.
fn tag_len(rest: &str) -> usize {
    let mut quote = None;
    for (i, b) in rest.bytes().enumerate() {
        match (quote, b) {
            (None, b'>') => return i + 1,
            (None, b'"' | b'\'') => quote = Some(b),
            (Some(q), _) if q == b => quote = None,
            _ => {}
        }
    }
    // a quote that never closes eats the rest, like in a browser
    rest.len()
}

/// The value of an attribute of a lower case tag.
fn attr<'a>(tag: &'a str, name: &str) -> &'a str {
    let mut from = 0;
    while let Some(p) = tag[from..].find(name).map(|p| p + from) {
        from = p + name.len();
        let before = tag[..p].chars().next_back();
        if !before.is_some_and(|c| c.is_ascii_whitespace()) {
            continue;
        }
        let Some(v) = tag[from..].trim_start().strip_prefix('=') else {
            continue;
        };
        let v = v.trim_start();
        return match v.chars().next() {
            Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or(""),
            _ => v.split([' ', '>', '\n', '\t']).next().unwrap_or(""),
        };
    }
    ""
}

/// Something to read in a piece between two tags.
fn readable(text: &str) -> bool {
    let t = text.replace("&nbsp;", "").replace("&#160;", "").replace("&zwnj;", "");
    t.chars().any(|c| !c.is_whitespace() && !matches!(c, '\u{200b}' | '\u{200c}' | '\u{feff}'))
}

/// The text pieces (and pictures as "img") between two places.
fn pieces<'a>(low: &'a str, tags: &[Tag<'a>], from: usize, to: usize) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut pos = from;
    let mut skip = false;
    let first = tags.partition_point(|t| t.start < from);
    for t in tags[first..].iter().take_while(|t| t.start < to) {
        if !skip && t.start > pos {
            out.push(&low[pos..t.start]);
        }
        if t.name == "img" {
            out.push("img");
        }
        skip = !t.close && raw_text(t.name);
        pos = t.end;
    }
    if !skip && pos < to {
        out.push(&low[pos..to]);
    }
    out
}

fn any_text(low: &str, tags: &[Tag], from: usize, to: usize) -> bool {
    pieces(low, tags, from, to).into_iter().any(readable)
}

/// The next text is the header of an old mail ("From: ...").
fn header_follows(low: &str, tags: &[Tag], from: usize) -> bool {
    let mut to = (from + HEADER_REACH).min(low.len());
    while !low.is_char_boundary(to) {
        to -= 1;
    }
    let text = pieces(low, tags, from, to).concat();
    let text = text.replace("&nbsp;", " ").replace('\u{a0}', " ");
    old_header(text.trim_start())
}

/// The lower case text starts with the "From:" of an old mail.
fn old_header(text: &str) -> bool {
    // "Od: 9:00 Do: 17:00" are opening hours in polish, a mail has more then that
    let sure = || {
        let near: String = text.chars().take(MAX_INTRO).collect();
        ["@", "wysłan", "temat:"].iter().any(|w| near.contains(w))
    };
    FROM_LABELS.iter().any(|l| text.starts_with(l)) && (!text.starts_with("od:") || sure())
}

/// How a quote starts: outlook puts the answer above it, where an old mail has no end we
/// can see. The others can have an answer between the lines and are looked at first.
enum Start {
    Outlook,
    Quoted,
}

fn quote_start(low: &str, tags: &[Tag], k: usize) -> Option<Start> {
    let t = &tags[k];
    if t.close || t.name == "!" {
        return None;
    }
    let id = attr(t.raw, "id");
    let id = id.strip_prefix("x_").unwrap_or(id);
    let class = attr(t.raw, "class");
    let has = |want: &str| {
        class.split_whitespace().any(|c| c.strip_prefix("x_").unwrap_or(c).starts_with(want))
    };
    if matches!(
        id,
        "divrplyfwdmsg"
            | "appendonsend"
            | "mail-editor-reference-message-container"
            | "ms-outlook-mobile-reference-message"
    ) || has("ms-outlook-mobile-reference-message")
        || has("yahoo_quoted")
    {
        // a sender can put this on his own text too, so the header must be there
        return header_follows(low, tags, t.start).then_some(Start::Outlook);
    }
    let style = attr(t.raw, "style").replace(' ', "");
    if t.name == "div" && style.contains("border-top:solid") && header_follows(low, tags, t.end) {
        return Some(Start::Outlook);
    }
    // the line of underscores, our own replies have it
    let next = tags.get(k + 1).map_or(low.len(), |n| n.start);
    let line = low[t.end.min(next)..next].trim();
    if line.len() >= 20 && line.bytes().all(|b| b == b'_') && header_follows(low, tags, next) {
        return Some(Start::Outlook);
    }
    let cite = t.name == "blockquote" && attr(t.raw, "type") == "cite";
    (cite || has("gmail_quote") || has("moz-cite-prefix") || has("protonmail_quote"))
        .then_some(Start::Quoted)
}

/// The cheap look before `quote_start`: this one can ask for a header after it.
fn maybe_start(low: &str, tags: &[Tag], k: usize) -> bool {
    let t = &tags[k];
    let next = tags.get(k + 1).map_or(low.len(), |n| n.start);
    (t.name == "div" && t.raw.contains("border-top"))
        || low[t.end.min(next)..next].contains("________")
        || ["divrplyfwdmsg", "appendonsend", "reference-message", "yahoo_quoted"].iter().any(|w| t.raw.contains(w))
}

/// The writer says the answers are between the old lines.
fn looks_down(text: &str) -> bool {
    // the html is only lower case for ascii, "Ниже" is not
    let low = text.to_lowercase();
    LOOK_DOWN.iter().any(|w| low.contains(w))
        // whole words, they sit also in "trabajo" and "снижение"
        || low.split(|c: char| !c.is_alphabetic()).any(|w| matches!(w, "abajo" | "ниже"))
}

/// Where the blockquote opened by tag `k` ends.
fn close_of(low: &str, tags: &[Tag], k: usize) -> usize {
    let mut depth = 0usize;
    for t in tags[k..].iter().filter(|t| t.name == "blockquote") {
        if !t.close {
            depth += 1;
        } else {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return t.end;
            }
        }
    }
    low.len()
}

/// The mail up to the old mail under it. None: nothing to fold, or not sure.
pub fn fold_html(html: &str) -> Option<&str> {
    if html.len() > MAX_HTML {
        return None;
    }
    // ascii only, so every place in it is the same place in the mail
    let low = html.to_ascii_lowercase();
    let tags = tags(&low);
    let mut tries = 0;
    let (k, kind) = (0..tags.len())
        .take_while(|&k| {
            tries += usize::from(maybe_start(&low, &tags, k));
            tries <= MAX_TRIES
        })
        .find_map(|k| quote_start(&low, &tags, k).map(|s| (k, s)))?;
    let mut cut = tags[k].start;
    if matches!(kind, Start::Quoted) {
        let q = (k..tags.len()).find(|&i| tags[i].name == "blockquote" && !tags[i].close)?;
        let end = close_of(&low, &tags, q);
        if any_text(&low, &tags, end, low.len()) {
            return None;
        }
        // only "Ann wrote:" may be above the quote, longer is a text of somebody
        let intro = pieces(&low, &tags, tags[k].start, tags[q].start).concat();
        if intro.trim().chars().count() > MAX_INTRO || intro.contains("forwarded message") {
            return None;
        }
    } else if [" ", ""].iter().any(|gap| looks_down(&pieces(&low, &tags, 0, cut).join(gap))) {
        // with a space too, else the last word sticks to teh name on the next line
        return None;
    }
    // the line outlook draws above it goes along
    if let Some(hr) = tags[..k].iter().rfind(|t| t.name == "hr")
        && !any_text(&low, &tags, hr.end, cut)
    {
        cut = hr.start;
    }
    any_text(&low, &tags, 0, cut).then(|| &html[..cut])
}

/// The same for a mail that is only text.
pub fn fold_text(text: &str) -> Option<&str> {
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut at = 0;
    for l in text.split_inclusive('\n') {
        lines.push((at, l.trim()));
        at += l.len();
    }
    let header = lines.iter().enumerate().position(|(i, (_, l))| {
        let low = l.to_lowercase();
        let from_after = || {
            let next = lines[i + 1..].iter().map(|(_, l)| l.to_lowercase()).filter(|l| !l.is_empty());
            old_header(&next.take(6).collect::<Vec<_>>().join("\n"))
        };
        (low.starts_with("-----") && low.contains("original message") && from_after())
            || (l.len() >= 20 && l.bytes().all(|b| b == b'_') && from_after())
    });
    let first = match header {
        Some(i) => i,
        None => quoted_tail(&lines)?,
    };
    let head = &text[..lines[first].0];
    if header.is_some() && looks_down(head) {
        return None;
    }
    (!head.trim().is_empty()).then_some(head)
}

/// The line where the > lines at the end start. None when something comes after them.
fn quoted_tail(lines: &[(usize, &str)]) -> Option<usize> {
    let q = lines.iter().position(|(_, l)| l.starts_with('>'))?;
    if lines[q..].iter().any(|(_, l)| !l.is_empty() && !l.starts_with('>')) {
        return None;
    }
    // "On monday Ann wrote:" goes along
    let intro = lines[..q].iter().rposition(|(_, l)| !l.is_empty());
    Some(intro.filter(|&i| lines[i].1.ends_with(':')).unwrap_or(q))
}

/// A forwarded mail by its subject: what is under the line is the mail itself there,
/// it must not be folded.
pub fn is_forward(subject: &str) -> bool {
    let s = subject.trim().to_lowercase();
    ["fw:", "fwd:", "wg:", "tr:", "doorst:", "rv:", "i:", "pd:", "enc:", "转发:", "转发："].iter().any(|p| s.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outlook_web_reply_folds_with_its_line() {
        let h = "<div>Fine for me</div><div id=\"appendonsend\"></div><hr><div id=\"divRplyFwdMsg\"><b>From:</b> Ann</div><div>old</div>";
        assert_eq!(fold_html(h), Some("<div>Fine for me</div>"));
        let h = "<div>Ok</div><hr style='x'><div id='x_divRplyFwdMsg'>From: Ann</div>";
        assert_eq!(fold_html(h), Some("<div>Ok</div>"));
    }

    #[test]
    fn outlook_desktop_reply_folds() {
        let h = "<p>Dank u</p><div style='border:none;border-top:solid #E1E1E1 1.0pt;padding:3pt'><p><b>Van:</b> Ann</p></div><p>old</p>";
        assert_eq!(fold_html(h), Some("<p>Dank u</p>"));
        // a line with no header of a mail after it is only a line
        assert_eq!(fold_html("<p>a</p><div style='border-top:solid red'>Total: 5</div>"), None);
    }

    #[test]
    fn replies_in_other_languages_fold() {
        for from in ["Da:", "Od: ann@x.pl", "От:", "发件人:", "发件人："] {
            let h = format!("<p>Ok</p><div style='border-top:solid #E1E1E1 1.0pt'><p><b>{from}</b> Ann</p></div><p>old</p>");
            assert_eq!(fold_html(&h), Some("<p>Ok</p>"), "{from}");
            let t = format!("Ok\n________________________________\n{from} Ann\nold");
            assert_eq!(fold_text(&t), Some("Ok\n"), "{from}");
        }
        for (from, down) in [("Da:", "Vedi sotto"), ("Od: a@x.pl", "Poniżej odpowiedzi"), ("De:", "Mira abajo"), ("От:", "Ниже мои ответы"), ("От:", "Мои ответы ниже<br>Иван"), ("От:", "Красным отметил ответы")] {
            let h = format!("<p>{down}</p><div style='border-top:solid red'><b>{from}</b> Ann</div><p>old</p>");
            assert_eq!(fold_html(&h), None, "{down}");
        }
        for (from, text) in [("От:", "Снижение цен"), ("De:", "Gracias por el trabajo"), ("发件人:", "会议安排如下：")] {
            let h = format!("<p>{text}</p><div style='border-top:solid red'><b>{from}</b> Ann</div><p>old</p>");
            assert!(fold_html(&h).is_some(), "{text}");
        }
        let line = "________________________________";
        let sent = "<p>Ok</p><div style='border-top:solid red'><b>Od:</b> Ann<br><b>Wysłano:</b> 4 stycznia</div><p>old</p>";
        assert_eq!(fold_html(sent), Some("<p>Ok</p>"));
        assert_eq!(fold_text(&format!("Ok\n{line}\nOd: Ann\nWysłano: 4 stycznia\nold")), Some("Ok\n"));
        // opening hours are no old mail
        assert_eq!(fold_html("<p>Godziny</p><div style='border-top:solid red'>Od: 9:00<br>Do: 17:00</div>"), None);
        assert_eq!(fold_text(&format!("Godziny\n{line}\nOd: 9:00\nDo: 17:00")), None);
    }

    #[test]
    fn our_own_reply_folds() {
        let h = "<div>Yes</div><div>________________________________</div><div><b>From:</b> Ann</div><div>old</div>";
        assert_eq!(fold_html(h), Some("<div>Yes</div>"));
        let h = "<div>Yes</div><div>________________________________</div><p>sign here</p>";
        assert_eq!(fold_html(h), None);
    }

    #[test]
    fn gmail_reply_folds() {
        let h = "<div>Hé, yes ✓</div><div class=\"gmail_quote\"><div class=\"gmail_attr\">On Mon Ann wrote:</div><blockquote>old<blockquote>older</blockquote></blockquote></div>";
        assert_eq!(fold_html(h), Some("<div>Hé, yes ✓</div>"));
    }

    #[test]
    fn answers_between_the_lines_stay() {
        let h = "<p>See below</p><blockquote type='cite'>one?</blockquote><p>yes</p><blockquote type='cite'>two?</blockquote>";
        assert_eq!(fold_html(h), None);
        let h = "<p>Hi</p><div class='gmail_quote'><blockquote>q</blockquote><div>my answer</div></div>";
        assert_eq!(fold_html(h), None);
    }

    #[test]
    fn a_mail_that_is_only_a_quote_stays() {
        let h = "<style>p{color:red}</style><p>&nbsp;</p><div class='gmail_quote'>On x wrote:<blockquote>old</blockquote></div>";
        assert_eq!(fold_html(h), None);
        assert_eq!(fold_html("<blockquote>a saying</blockquote><p>x</p>"), None);
        // a picture above it is something too
        let h = "<img src='a.png'><div id='divRplyFwdMsg'>From: x</div>";
        assert_eq!(fold_html(h), Some("<img src='a.png'>"));
    }

    #[test]
    fn answers_further_down_are_not_hidden() {
        let h = "<p>My answers are below</p><div id='divRplyFwdMsg'>From: x</div><p>old</p><p>yes</p>";
        assert_eq!(fold_html(h), None);
        // the id alone is no proof
        assert_eq!(fold_html("<p>a</p><div id='divRplyFwdMsg'>Pay here</div>"), None);
        let h = "<p>a</p><div class='gmail_quote'>---------- Forwarded message ---------<blockquote>x</blockquote></div>";
        assert_eq!(fold_html(h), None);
        let long = "word ".repeat(100);
        let h = format!("<p>a</p><div class='gmail_quote'>{long}<blockquote>x</blockquote></div>");
        assert_eq!(fold_html(&h), None);
        assert_eq!(fold_text("See inline\n-----Original Message-----\nFrom: x\nold\nyes"), None);
        assert_eq!(fold_text("a\n-----Original Message-----\nbuy now"), None);
    }

    #[test]
    fn a_nasty_mail_does_not_hang() {
        let t = std::time::Instant::now();
        for piece in ["<div style='border-top:solid'>", "<p>____________________</p>", "<a href=\"", "<div id=appendonsend>"] {
            let h = format!("<p>x</p>{}", piece.repeat(MAX_HTML / piece.len() - 1));
            assert_eq!(fold_html(&h), None);
        }
        assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
    }

    #[test]
    fn strange_html_is_no_crash() {
        for h in [
            "",
            "<",
            "<div",
            "<div id='",
            "<!-- <div id='divRplyFwdMsg'>",
            "a<b é <p é",
            "<div id=\"divrplyfwdmsg",
            "<blockquote type=cite>",
            "<style>",
        ] {
            let _ = fold_html(h);
        }
        assert_eq!(fold_html("<p>a</p><!-- <div id='divRplyFwdMsg'>From: x</div> -->"), None);
        // a > in a value
        let h = "<p title='a > b'>x</p><div id='divRplyFwdMsg'>From: y</div>";
        assert_eq!(fold_html(h), Some("<p title='a > b'>x</p>"));
    }

    #[test]
    fn plain_text_folds_at_the_end_only() {
        let t = "Sure.\n\nOn 1 Dec 2026 Ann wrote:\n> can you?\n>\n> Ann\n";
        assert_eq!(fold_text(t), Some("Sure.\n\n"));
        assert_eq!(fold_text("> can you?\nyes\n> and this?\nno\n"), None);
        assert_eq!(fold_text("> only this\n"), None);
        assert_eq!(fold_text("Ok\n-----Original Message-----\nFrom: x\nold"), Some("Ok\n"));
        assert_eq!(fold_text("just a mail\n"), None);
    }

    #[test]
    fn forwards_by_subject() {
        assert!(is_forward("FW: x") && is_forward(" Fwd: x"));
        assert!(!is_forward("RE: FW: x") && !is_forward("Forward plan"));
    }
}
