// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A small made-up PDF (A4 pages, a coloured bar, some lines of text), for the tests
//! and the demo. Written by hand so no file has to come from somewhere else.

/// A PDF with `pages` pages (at least one, at most 50) and `title` on top of each.
pub fn sample_pdf(title: &str, pages: usize) -> Vec<u8> {
    let pages = pages.clamp(1, 50);
    let title = pdf_text(title);
    // objects: 1 catalog, 2 pages, 3 font, then per page a page and its content
    let mut objects: Vec<String> = Vec::new();
    objects.push("<< /Type /Catalog /Pages 2 0 R >>".into());
    let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", 4 + i * 2)).collect();
    objects.push(format!("<< /Type /Pages /Kids [{}] /Count {pages} >>", kids.join(" ")));
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    for i in 0..pages {
        let content = page_content(&title, i + 1, pages);
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            5 + i * 2
        ));
        objects.push(format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()));
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (n, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", n + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes(),
    );
    out
}

fn page_content(title: &str, n: usize, of: usize) -> String {
    let mut s = String::new();
    // the bar on top
    s.push_str("0.82 0.20 0.22 rg 0 772 595 70 re f\n");
    s.push_str(&format!("BT /F1 24 Tf 1 1 1 rg 40 795 Td ({title}) Tj ET\n"));
    s.push_str(&format!("BT /F1 12 Tf 0 0 0 rg 40 740 Td (Page {n} of {of}) Tj ET\n"));
    let lines = [
        "Berth planning and crane hours for the coming weeks.",
        "All numbers are made up for the demo of the preview.",
        "Crane North: 42 hours, Crane South: 37 hours.",
        "Open points: night shift cover, the new tug contract.",
    ];
    for (i, l) in lines.iter().enumerate() {
        s.push_str(&format!("BT /F1 11 Tf 0.1 0.1 0.1 rg 40 {} Td ({l}) Tj ET\n", 700 - i * 18));
    }
    // a small table of boxes
    for row in 0..6 {
        let y = 560 - row * 24;
        s.push_str(&format!("0.6 0.6 0.6 RG 40 {y} 515 24 re S\n"));
        s.push_str(&format!("BT /F1 10 Tf 0 0 0 rg 48 {} Td (Week {}) Tj ET\n", y + 8, 49 + row));
    }
    s
}

/// ascii only, the characters that mean something in a pdf string escaped
fn pdf_text(t: &str) -> String {
    t.chars()
        .filter(|c| c.is_ascii() && !c.is_ascii_control())
        .take(80)
        .flat_map(|c| match c {
            '(' | ')' | '\\' => vec!['\\', c],
            c => vec![c],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_has_a_header_and_an_end() {
        let pdf = sample_pdf("Report (draft) \\ é", 2);
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        let text = String::from_utf8(pdf).unwrap();
        assert!(text.contains("(Report \\(draft\\) \\\\ ) Tj"));
        assert!(text.contains("/Count 2"));
    }
}
