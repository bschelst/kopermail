// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! How deep the tags of a mail go. The layout calls itself for each level, a full stack ends
//! the whole app. And reading a very deep page takes minutes, so the text is counted first.
//! In doubt it counts too much: such a mail is drawn by the browser, that is no loss.

use blitz_dom::BaseDocument;

/// tags inside each other in the text
pub(crate) const MAX_NESTED: usize = 200;
/// the same in the parsed page, there tr, td and the text count too
const MAX_DEPTH: usize = 256;

/// These close themselves in html, or are forgotten often. In xhtml they do count.
const FLAT: [&str; 24] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr",
    "p", "li", "td", "th", "tr", "option", "dt", "dd", "tbody", "thead",
];
/// A close of these also closes what is still open in them. Any other tag (b, font, a name
/// nobody knows) leaves the blocks inside open.
const BLOCKS: [&str; 22] = [
    "div", "table", "center", "blockquote", "ul", "ol", "dl", "section", "article", "header", "footer", "main",
    "nav", "aside", "form", "fieldset", "pre", "figure", "object", "marquee", "applet", "template",
];
/// A close tag does not reach outside of these, only their own does.
const WALLS: [&str; 5] = ["table", "object", "marquee", "applet", "template"];
/// What is in these is no html.
const RAW: [&str; 7] = ["style", "script", "title", "textarea", "xmp", "iframe", "noframes"];

fn one_of(list: &[&str], name: &str) -> bool {
    list.iter().any(|x| x.eq_ignore_ascii_case(name))
}

/// Will the parser read it as xml? The same questions as `parse_into_mutator` of blitz-html.
fn is_xhtml(html: &str) -> bool {
    let first = html.lines().next().unwrap_or_default();
    let root = html.trim_start_matches('\u{feff}').trim_start().strip_prefix("<html");
    let root = root.and_then(|r| r.split_once('>')).map_or("", |(tag, _)| tag);
    html.starts_with("<?xml")
        || (html.starts_with("<!DOCTYPE") && (first.contains("XHTML") || first.contains("xhtml")))
        || root.contains("=\"http://www.w3.org/1999/xhtml\"")
        || root.contains("='http://www.w3.org/1999/xhtml'")
}

/// Where the tag ends (the >), a > in a quoted value does not count.
fn tag_end(tag: &str) -> Option<usize> {
    let (mut quote, mut before) = (None, b' ');
    for (i, b) in tag.bytes().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'>' => return Some(i),
            None if (b == b'"' || b == b'\'') && before == b'=' => quote = Some(b),
            None => {}
        }
        if !b.is_ascii_whitespace() {
            before = b;
        }
    }
    None
}

/// More then MAX_NESTED tags open at the same time.
pub(crate) fn nested_deep(html: &str) -> bool {
    let xml = is_xhtml(html);
    let mut open: Vec<&str> = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            // <!--> and <!---> are whole comments too
            let from = comment.strip_prefix('>').or_else(|| comment.strip_prefix("->"));
            rest = match from.or_else(|| comment.split_once("-->").map(|(_, r)| r)) {
                Some(r) => r,
                None => return false,
            };
            continue;
        }
        let (closes, tag) = match rest.strip_prefix('/') {
            Some(t) => (true, t),
            None => (false, rest),
        };
        if !tag.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        // the parser takes all up to a space, / or > as the name: "div:x" is no div
        let name_end = tag.find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>').unwrap_or(tag.len());
        let name = &tag[..name_end];
        // a tag without end is no tag, and nothing comes after it
        let Some(end) = tag_end(&tag[name_end..]).map(|e| e + name_end) else {
            return false;
        };
        rest = &tag[end + 1..];
        if !xml && one_of(&FLAT, name) {
            continue;
        }
        if closes {
            close(&mut open, name, xml);
            continue;
        }
        if xml && tag[..end].ends_with('/') {
            continue;
        }
        if !xml && one_of(&RAW, name) {
            match crate::find_ci(rest, &format!("</{}", name.to_ascii_lowercase())) {
                Some(i) => rest = &rest[i + 2..],
                None => return false,
            }
            continue;
        }
        open.push(name);
        if open.len() > MAX_NESTED {
            return true;
        }
    }
    false
}

fn close(open: &mut Vec<&str>, name: &str, xml: bool) {
    let wall = !xml && !one_of(&WALLS, name);
    let found = open
        .iter()
        .enumerate()
        .rev()
        .take_while(|(_, o)| !(wall && one_of(&WALLS, o)))
        .find(|(_, o)| o.eq_ignore_ascii_case(name))
        .map(|(i, _)| i);
    match found {
        Some(i) if xml || one_of(&BLOCKS, name) => open.truncate(i),
        Some(i) => {
            open.remove(i);
        }
        None => {}
    }
}

/// The parsed page is deeper then MAX_DEPTH, for what the count above did not see. With a
/// list and not a function that calls itself, that would be the same crash.
pub(crate) fn tree_deep(doc: &BaseDocument) -> bool {
    let mut todo = vec![(doc.root_node().id, 0usize)];
    while let Some((id, depth)) = todo.pop() {
        if depth > MAX_DEPTH {
            return true;
        }
        if let Some(node) = doc.get_node(id) {
            todo.extend(node.children.iter().map(|c| (*c, depth + 1)));
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_close_tag_does_not_fool_the_count() {
        let many = |s: &str| s.repeat(100_000);
        for one in [
            "<div a=\"</div>\">",
            "<div a = '</div>'>",
            "<div><!--</div>-->",
            "<div></x>",
            "<div></div:x>",
            "<b><div></b>",
            "<div><table></div>",
            "<div><style></div></style>",
        ] {
            assert!(nested_deep(&many(one)), "{one}");
        }
        let xhtml = |s: &str| format!("<html xmlns=\"http://www.w3.org/1999/xhtml\"><body>{}", s.repeat(1000));
        assert!(nested_deep(&xhtml("<p>")));
        assert!(!nested_deep(&xhtml("<p>x<br/></p>")));
    }

    #[test]
    fn a_normal_long_mail_is_not_deep() {
        for one in [
            "<div><b>x</b></div>",
            "<p>x<br><li>y",
            "<table><tr><td><font size=2>a > b</font></td></tr></table>",
            "<div title=\"it's\"><i>x</div>",
            "<!--[if mso]><table><![endif]-->",
            "<STYLE>a<b{}</style><!-- <div> -->",
        ] {
            let n = if one.contains("<i>") { 150 } else { 5000 };
            assert!(!nested_deep(&one.repeat(n)), "{one}");
        }
    }
}
