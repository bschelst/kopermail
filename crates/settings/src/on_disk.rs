// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Who changed settings.json last. The app keeps a fingerprint of the file like it
//! read or wrote it. Is the file on disk a other one at the next save, then somebody
//! else changed it (by hand, kopermail-tui, a script) and the app takes that file as
//! base in stead of writing its old copy over it. That lost signatures before.

use std::path::Path;

use crate::{Settings, SettingsError, write_atomic};

/// fnv-1a over the bytes, only to see a change, it is not for security
pub fn fingerprint_bytes(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// the fingerprint of the file like it is now, None when it is not there or not readable
pub fn fingerprint(path: &Path) -> Option<u64> {
    std::fs::read(path).ok().map(|b| fingerprint_bytes(&b))
}

#[derive(Debug)]
pub enum OnDisk {
    /// like the app left it, or not there (then the save makes it again)
    Same,
    /// changed outside the app: the new settings and the fingerprint of that file
    Changed(Box<Settings>, u64),
    /// changed outside, but no valid json (half a edit). The app goes on with its own
    Broken,
    /// there but not readable now (on windows a editor can hold it without share-read).
    /// Not saving then, else a edit we can not see gets overwritten
    Unreadable,
}

/// What is on disk now, against `seen`: the fingerprint of the last read or write
pub fn check(path: &Path, seen: Option<u64>) -> OnDisk {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return OnDisk::Same,
        Err(e) => {
            tracing::warn!("settings file {} can not be read now: {e}", path.display());
            return OnDisk::Unreadable;
        }
    };
    let now = fingerprint_bytes(&bytes);
    if seen == Some(now) {
        return OnDisk::Same;
    }
    match serde_json::from_slice::<Settings>(&bytes) {
        Ok(fresh) => OnDisk::Changed(Box::new(fresh.sanitized()), now),
        Err(e) => {
            tracing::warn!("settings file {} is changed but not valid: {e}", path.display());
            OnDisk::Broken
        }
    }
}

/// The file changed outside the app as new base, but the lock (pin, pattern) stays the
/// one of the app: a edit outside may not take it away
pub fn outside_base(fresh: Settings, ours: &Settings) -> Settings {
    Settings {
        lock: ours.lock.clone(),
        ..fresh
    }
}

/// Written in the last seconds: a editor that is still busy with it, invalid json
/// is then most likely half a write and not a broken file. A time up to a minute in the
/// future (clock of a network share) counts as just written too
pub fn just_written(path: &Path) -> bool {
    let Some(modified) = std::fs::metadata(path).and_then(|m| m.modified()).ok() else {
        return false;
    };
    match modified.elapsed() {
        Ok(age) => age < std::time::Duration::from_secs(3),
        // a little in the future: a other clock, count it as now. Far in the future
        // is a wrong clock, then it would wait for ever
        Err(e) => e.duration() < std::time::Duration::from_secs(60),
    }
}

/// What a change did to the settings, as json: only the values that differ. Kept when
/// a save had to wait, so it can go on top of the file once that is valid again
pub fn change_patch(before: &Settings, after: &Settings) -> Option<serde_json::Value> {
    let before = serde_json::to_value(before).ok()?;
    let after = serde_json::to_value(after).ok()?;
    diff(&before, &after)
}

fn diff(before: &serde_json::Value, after: &serde_json::Value) -> Option<serde_json::Value> {
    use serde_json::Value;
    if before == after {
        return None;
    }
    match (before, after) {
        (Value::Object(b), Value::Object(a)) => {
            // keys that are only in before are left alone, serde writes every field
            let changed: serde_json::Map<String, Value> = a
                .iter()
                .filter_map(|(k, v)| match b.get(k) {
                    Some(old) => diff(old, v).map(|d| (k.clone(), d)),
                    None => Some((k.clone(), v.clone())),
                })
                .collect();
            (!changed.is_empty()).then_some(Value::Object(changed))
        }
        _ => Some(after.clone()),
    }
}

/// Put `patch` on `target`: objects go deeper, every other value replaces. A null is a
/// value (an Option that is None), not a remove
pub fn apply_patch(target: &mut serde_json::Value, patch: &serde_json::Value) {
    use serde_json::Value;
    match (target, patch) {
        (Value::Object(t), Value::Object(p)) => {
            for (k, v) in p {
                match t.get_mut(k) {
                    Some(slot) => apply_patch(slot, v),
                    None => {
                        t.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (t, p) => *t = p.clone(),
    }
}

/// The file of outside with the waiting change of the app on top. When that does not
/// fit any more the file wins, it is the newer one
pub fn with_patch(fresh: Settings, patch: Option<&serde_json::Value>) -> Settings {
    let Some(patch) = patch else { return fresh };
    let Ok(mut value) = serde_json::to_value(&fresh) else { return fresh };
    apply_patch(&mut value, patch);
    match serde_json::from_value::<Settings>(value) {
        Ok(merged) => merged.sanitized(),
        Err(e) => {
            tracing::warn!("settings: the waiting change does not fit the new file: {e}");
            fresh
        }
    }
}

/// Save like `crate::save`, and give the fingerprint of what is on disk now
pub fn save_seen(path: &Path, settings: &Settings) -> Result<u64, SettingsError> {
    let json = serde_json::to_vec_pretty(settings)?;
    write_atomic(path, &json)?;
    Ok(fingerprint_bytes(&json))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_write_is_the_same_and_a_edit_outside_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut ours = Settings::default();
        ours.general.show_photos = false;
        let seen = save_seen(&path, &ours).unwrap();
        assert!(matches!(check(&path, Some(seen)), OnDisk::Same));

        // an other program writes the file, with one change of its own
        let mut theirs = ours.clone();
        theirs.general.show_photos = true;
        crate::save(&path, &theirs).unwrap();
        match check(&path, Some(seen)) {
            OnDisk::Changed(fresh, now) => {
                assert!(fresh.general.show_photos);
                assert_eq!(Some(now), fingerprint(&path));
                assert!(matches!(check(&path, Some(now)), OnDisk::Same));
            }
            other => panic!("not seen as changed: {other:?}"),
        }
    }

    #[test]
    fn half_a_edit_is_broken_and_a_missing_file_is_same() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert!(matches!(check(&path, Some(1)), OnDisk::Same));
        std::fs::write(&path, b"{ \"general\": ").unwrap();
        assert!(matches!(check(&path, Some(1)), OnDisk::Broken));
    }

    // the lock copy in the keyring has this hash in its name: it may never change
    #[test]
    fn the_hash_is_plain_fnv1a() {
        assert_eq!(fingerprint_bytes(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fingerprint_bytes(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn the_lock_of_the_app_stays_and_the_rest_comes_from_the_file() {
        let mut ours = Settings::default();
        ours.lock.lock_on_start = true;
        let mut fresh = Settings::default();
        fresh.general.show_photos = false;
        let base = outside_base(fresh, &ours);
        assert!(base.lock.lock_on_start);
        assert!(!base.general.show_photos);
    }

    #[test]
    fn a_file_of_now_is_just_written_and_a_missing_one_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert!(!just_written(&path));
        std::fs::write(&path, b"{").unwrap();
        assert!(just_written(&path));
    }

    #[test]
    fn a_file_made_after_the_start_counts_as_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        crate::save(&path, &Settings::default()).unwrap();
        assert!(matches!(check(&path, None), OnDisk::Changed(..)));
    }

    #[test]
    fn a_waiting_change_goes_on_top_of_a_file_changed_outside() {
        let before = Settings::default();
        let mut ours = before.clone();
        ours.general.headless = !before.general.headless;
        let patch = change_patch(&before, &ours).expect("a change");
        // only the changed field is in it, not the whole settings
        assert_eq!(patch.as_object().map(|o| o.len()), Some(1));
        let mut outside = before.clone();
        outside.general.show_photos = !before.general.show_photos;
        let merged = with_patch(outside, Some(&patch));
        assert_eq!(merged.general.headless, ours.general.headless);
        assert_eq!(merged.general.show_photos, !before.general.show_photos);
        assert!(change_patch(&before, &before).is_none());
    }

    #[test]
    fn a_null_in_a_patch_is_a_value() {
        let mut target = serde_json::json!({"a": {"b": 1, "c": 2}});
        apply_patch(&mut target, &serde_json::json!({"a": {"b": null}}));
        assert_eq!(target, serde_json::json!({"a": {"b": null, "c": 2}}));
    }
}
