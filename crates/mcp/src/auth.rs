// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::fmt;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use rand::RngCore;
use subtle::ConstantTimeEq;

const TOKEN_BYTES: usize = 32;

#[derive(Clone, PartialEq, Eq)]
pub struct AccessToken(String);

impl AccessToken {
    pub fn generate() -> Self {
        let mut bytes = [0u8; TOKEN_BYTES];
        rand::rng().fill_bytes(&mut bytes);
        Self(bytes.iter().map(|b| format!("{b:02x}")).collect())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// constant time, so the token cannot be guessed byte by byte from timing
    pub fn matches_header(&self, header: Option<&str>) -> bool {
        let Some(value) = header.and_then(|h| h.strip_prefix("Bearer ")) else {
            return false;
        };
        bool::from(value.trim().as_bytes().ct_eq(self.0.as_bytes()))
    }
}

impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccessToken(***)")
    }
}

fn is_valid(text: &str) -> bool {
    text.len() == TOKEN_BYTES * 2 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The token lives in its own file with 0600, so agent configs keep working after a restart.
pub fn load_or_create_token(path: &Path) -> Result<AccessToken> {
    tighten(path);
    if let Ok(text) = fs::read_to_string(path) {
        let text = text.trim();
        if is_valid(text) {
            return Ok(AccessToken(text.to_owned()));
        }
        tracing::warn!("mcp token file is invalid, making a new one");
    }
    let token = AccessToken::generate();
    write_private(path, token.as_str())?;
    Ok(token)
}

/// A secret file others can read gets 0600 again. On windows the user profile acl
/// protects it, there is nothing to do.
fn tighten(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Ok(meta) = fs::metadata(path)
            && meta.permissions().mode() & 0o077 != 0
        {
            tracing::warn!("{} was readable by others, set to 0600", path.display());
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Writes a fresh temp file with 0600 next to the target and renames it over, so the
/// result is always 0600, also when the old file had looser rights.
fn write_private(path: &Path, text: &str) -> Result<()> {
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("token");
    let tmp = dir.join(format!(".{name}.{:016x}.tmp", rand::random::<u64>()));
    let written = write_new_private(&tmp, text).and_then(|()| {
        fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))
    });
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written?;
    // the rename itself on disk too, a failure here is not worth a error
    #[cfg(unix)]
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// a new file (never an existing one), 0600 on unix, synced to disk
fn write_new_private(tmp: &Path, text: &str) -> Result<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(tmp)
        .with_context(|| format!("cannot write {}", tmp.display()))?;
    #[cfg(unix)]
    {
        // umask can only take bits away, still set it hard
        use std::os::unix::fs::PermissionsExt as _;
        f.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    std::io::Write::write_all(&mut f, text.as_bytes())?;
    f.sync_all()?;
    Ok(())
}

/// A token with the name the user gave it (which agent uses it) and when it was made.
#[derive(Clone, Debug)]
pub struct NamedToken {
    pub name: String,
    /// unix seconds
    pub created: i64,
    pub token: AccessToken,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct TokenFile {
    name: String,
    created: i64,
    token: String,
}

/// the tokens the server takes, shared so a delete counts at once
pub type TokenSet = std::sync::Arc<std::sync::RwLock<Vec<AccessToken>>>;

/// a name of at most this many characters, no control characters
const MAX_NAME: usize = 60;

pub fn clean_name(name: &str) -> String {
    let n: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect();
    let n = n.trim().to_owned();
    if n.is_empty() { "Agent".into() } else { n }
}

/// The named tokens from their file (0600). The one token of before is kept as
/// "Default", so agent configs that have it keep working.
pub fn load_tokens(path: &Path, legacy: &Path) -> Result<Vec<NamedToken>> {
    tighten(path);
    if let Ok(text) = fs::read_to_string(path) {
        let list: Vec<TokenFile> =
            serde_json::from_str(&text).context("the mcp token list is broken")?;
        return Ok(list
            .into_iter()
            .filter(|t| is_valid(&t.token))
            .take(50)
            .map(|t| NamedToken {
                name: clean_name(&t.name),
                created: t.created,
                token: AccessToken(t.token),
            })
            .collect());
    }
    let mut list = Vec::new();
    if let Ok(text) = fs::read_to_string(legacy)
        && is_valid(text.trim())
    {
        list.push(NamedToken {
            name: "Default".into(),
            created: 0,
            token: AccessToken(text.trim().to_owned()),
        });
    }
    save_tokens(path, &list)?;
    Ok(list)
}

pub fn save_tokens(path: &Path, list: &[NamedToken]) -> Result<()> {
    let file: Vec<TokenFile> = list
        .iter()
        .map(|t| TokenFile {
            name: t.name.clone(),
            created: t.created,
            token: t.token.as_str().to_owned(),
        })
        .collect();
    write_private(path, &serde_json::to_string_pretty(&file)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_check() {
        let t = AccessToken::generate();
        assert!(t.matches_header(Some(&format!("Bearer {}", t.as_str()))));
        assert!(!t.matches_header(Some("Bearer nope")));
        assert!(!t.matches_header(Some(t.as_str())));
        assert!(!t.matches_header(None));
        assert_eq!(format!("{t:?}"), "AccessToken(***)");
    }

    #[test]
    fn token_file_is_reused_and_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mcp-token");
        let a = load_or_create_token(&path).unwrap();
        assert_eq!(load_or_create_token(&path).unwrap(), a);
        fs::write(&path, "garbage").unwrap();
        assert_ne!(load_or_create_token(&path).unwrap(), a);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn saving_over_a_0644_file_ends_with_0600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mcp-tokens.json");
        fs::write(&path, "[]").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let list = vec![NamedToken {
            name: "x".into(),
            created: 1,
            token: AccessToken::generate(),
        }];
        save_tokens(&path, &list).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert!(fs::read_to_string(&path).unwrap().contains(list[0].token.as_str()));
        // no temp files left behind
        let left = fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(left, 1);
    }

    #[test]
    fn named_tokens_keep_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let (list_path, legacy) = (
            dir.path().join("mcp-tokens.json"),
            dir.path().join("mcp-token"),
        );
        let old = load_or_create_token(&legacy).unwrap();
        let list = load_tokens(&list_path, &legacy).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Default");
        assert_eq!(list[0].token, old);
        let mut list = list;
        list.push(NamedToken {
            name: clean_name("  claude\ncode  "),
            created: 5,
            token: AccessToken::generate(),
        });
        save_tokens(&list_path, &list).unwrap();
        let back = load_tokens(&list_path, &legacy).unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back[1].name, "claudecode");
        assert_eq!(clean_name("   "), "Agent");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&list_path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
