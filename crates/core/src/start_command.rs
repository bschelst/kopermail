// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The quoting of a start command for the autostart of the app and of the gateway:
//! a .desktop file, a LaunchAgent and the Run key each have their own rules.

use std::path::Path;

/// A path as text for a start command, refused when it could break out of its quotes.
pub fn path_text(p: &Path) -> Result<String, String> {
    let s = p
        .to_str()
        .ok_or_else(|| format!("{} is not valid text", p.display()))?;
    if s.chars().any(char::is_control) || s.contains('"') {
        return Err(format!(
            "{} has characters that can not go in a start command",
            p.display()
        ));
    }
    Ok(s.to_owned())
}

/// The command line of a .desktop file: every argument quoted, the specials escaped.
/// The spec first unescapes the value as a string (`\\` to `\`), the quoting after:
/// so every backslash of the quoting is doubled once more, `\\$` for a `$`.
pub fn desktop_command_line(args: &[String]) -> String {
    let quoted = args
        .iter()
        .map(|a| {
            let mut q = String::from("\"");
            for c in a.chars() {
                match c {
                    '"' | '`' | '$' | '\\' => {
                        q.push('\\');
                        q.push(c);
                    }
                    '%' => q.push_str("%%"),
                    _ => q.push(c),
                }
            }
            q.push('"');
            q
        })
        .collect::<Vec<_>>()
        .join(" ");
    quoted.replace('\\', "\\\\")
}

/// Text that goes in the xml of a LaunchAgent.
pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// One argument in double quotes the way CommandLineToArgvW reads it back: backslashes
/// before a quote (also the closing one) are doubled, else `C:\data\` eats its quote.
pub fn windows_quote(a: &str) -> String {
    let mut q = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        let n = if c == '"' { slashes * 2 + 1 } else { slashes };
        q.extend(std::iter::repeat_n('\\', n));
        q.push(c);
        slashes = 0;
    }
    q.extend(std::iter::repeat_n('\\', slashes * 2));
    q.push('"');
    q
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_paths_are_refused() {
        assert!(path_text(Path::new("/a\nb")).is_err());
        assert!(path_text(Path::new("/a\"b")).is_err());
        assert!(path_text(Path::new("/ok/path")).is_ok());
    }

    #[test]
    fn a_closing_backslash_does_not_eat_the_quote() {
        assert_eq!(windows_quote("C:\\gw data\\"), "\"C:\\gw data\\\\\"");
        assert_eq!(windows_quote("a\\\"b"), "\"a\\\\\\\"b\"");
    }

    #[test]
    fn xml_signs_are_escaped() {
        assert_eq!(xml_escape("a&<b>'\""), "a&amp;&lt;b&gt;&apos;&quot;");
    }
}
