// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Linux: the desktop entry says it can open .eml, xdg-mime makes it the default.

use lang::tr;
const DESKTOP_FILE: &str = "kopermail.desktop";
const EML_TYPE: &str = "message/rfc822";

/// is Kopermail now the program for .eml files
pub(super) fn is_default() -> bool {
    std::process::Command::new("xdg-mime")
        .args(["query", "default", EML_TYPE])
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == DESKTOP_FILE)
}

/// The MimeType line with the .eml type added, None when it is there already or the
/// file has no MimeType line (then it is not our entry, leave it).
fn with_eml_type(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len() + EML_TYPE.len() + 1);
    let mut added = false;
    // only the main group, a [Desktop Action x] can have its own keys
    let mut main = false;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        if body.starts_with('[') {
            main = body.trim() == "[Desktop Entry]";
        }
        match body.strip_prefix("MimeType=") {
            Some(list) if main && !added => {
                if list.split(';').any(|t| t.trim() == EML_TYPE) {
                    return None;
                }
                let list = list.trim_end();
                let sep = if list.is_empty() || list.ends_with(';') { "" } else { ";" };
                out.push_str("MimeType=");
                out.push_str(list);
                out.push_str(sep);
                out.push_str(EML_TYPE);
                out.push(';');
                out.push_str(&line[body.len()..]);
                added = true;
            }
            _ => out.push_str(line),
        }
    }
    added.then_some(out)
}

/// A older install has a desktop entry without the .eml type: then the desktop does
/// not list Kopermail under Open with. Add it to the entry of this user, only when it
/// is a plain file (no link to somewhere else).
fn add_eml_type() {
    let Some(base) = directories::BaseDirs::new() else {
        return;
    };
    let dir = base.data_dir().join("applications");
    let path = dir.join(DESKTOP_FILE);
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return;
    };
    if !meta.file_type().is_file() {
        return;
    }
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let Some(new) = with_eml_type(&text) else {
        return;
    };
    // via a temp file and rename, a half written entry would lose the mailto link too
    let tmp = dir.join(format!(".{DESKTOP_FILE}.{}.tmp", std::process::id()));
    if write_new(&tmp, new.as_bytes(), meta.permissions()).and_then(|()| std::fs::rename(&tmp, &path)).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    // the cache of the menu, without it some desktops see the new type only after a login
    let _ = std::process::Command::new("update-desktop-database")
        .arg(&dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// a new file only (no link that was put there), same rights as the old entry, on
/// disk before the rename so a crash does not leave a empty one
fn write_new(path: &std::path::Path, bytes: &[u8], perms: std::fs::Permissions) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?;
    f.set_permissions(perms)?;
    f.sync_all()
}

pub(super) fn make_default() -> Result<super::Made, String> {
    add_eml_type();
    let out = std::process::Command::new("xdg-mime")
        .args(["default", DESKTOP_FILE, EML_TYPE])
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| tr!("xdg-mime did not run: {e}", e = e))?;
    if out.status.success() {
        Ok(super::Made::Done)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().chars().take(200).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::with_eml_type;

    #[test]
    fn the_eml_type_is_added_once() {
        let old = "[Desktop Entry]\nName=Kopermail\nMimeType=x-scheme-handler/mailto;\nIcon=k\n";
        let new = with_eml_type(old).unwrap();
        assert!(new.contains("MimeType=x-scheme-handler/mailto;message/rfc822;\n"));
        assert!(new.ends_with("Icon=k\n"));
        assert_eq!(with_eml_type(&new), None, "there already");
        let crlf = with_eml_type("[Desktop Entry]\r\nMimeType=a/b\r\n").unwrap();
        assert_eq!(crlf, "[Desktop Entry]\r\nMimeType=a/b;message/rfc822;\r\n");
        assert_eq!(with_eml_type("Name=x\n"), None, "no MimeType line: not touched");
        assert_eq!(with_eml_type("[Desktop Entry]\nMimeType=").unwrap(), "[Desktop Entry]\nMimeType=message/rfc822;");
        assert_eq!(
            with_eml_type("[Desktop Entry]\nMimeType=a/b  \n").unwrap(),
            "[Desktop Entry]\nMimeType=a/b;message/rfc822;\n"
        );
        // a action group is not the main one
        assert_eq!(with_eml_type("[Desktop Entry]\nName=k\n[Desktop Action new]\nMimeType=a/b;\n"), None);
    }
}
