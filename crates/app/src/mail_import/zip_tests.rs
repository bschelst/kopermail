// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// a stored zip: (name, data, unix mode or 0)
fn make_zip(items: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cen = Vec::new();
    for (name, data, mode) in items {
        let off = out.len() as u32;
        let mut c = flate2::Crc::new();
        c.update(data);
        let crc = c.sum();
        out.extend(LOC_SIG.to_le_bytes());
        out.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend(crc.to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend((name.len() as u16).to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(name.as_bytes());
        out.extend(*data);
        cen.extend(CEN_SIG.to_le_bytes());
        cen.extend(((3u16 << 8) | 20).to_le_bytes());
        cen.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        cen.extend(crc.to_le_bytes());
        cen.extend((data.len() as u32).to_le_bytes());
        cen.extend((data.len() as u32).to_le_bytes());
        cen.extend((name.len() as u16).to_le_bytes());
        cen.extend([0, 0, 0, 0, 0, 0, 0, 0]);
        cen.extend((mode << 16).to_le_bytes());
        cen.extend(off.to_le_bytes());
        cen.extend(name.as_bytes());
    }
    let cen_off = out.len() as u32;
    out.extend(&cen);
    out.extend(EOCD_SIG.to_le_bytes());
    out.extend([0, 0, 0, 0]);
    out.extend((items.len() as u16).to_le_bytes());
    out.extend((items.len() as u16).to_le_bytes());
    out.extend((cen.len() as u32).to_le_bytes());
    out.extend(cen_off.to_le_bytes());
    out.extend([0, 0]);
    out
}

fn run(zip: &[u8], limits: Limits) -> (tempfile::TempDir, Result<Report>) {
    let t = tempfile::tempdir().unwrap();
    let z = t.path().join("a.zip");
    fs::write(&z, zip).unwrap();
    let into = t.path().join("out");
    fs::create_dir(&into).unwrap();
    let r = extract(&z, &into, limits, &AtomicBool::new(false));
    (t, r)
}

#[test]
fn names_are_checked() {
    assert_eq!(
        safe_name(b"Takeout/Mail/All.mbox"),
        Some(PathBuf::from("Takeout/Mail/All.mbox"))
    );
    assert_eq!(safe_name(b"a\\b.eml"), Some(PathBuf::from("a/b.eml")));
    assert_eq!(safe_name(b"./x/./y"), Some(PathBuf::from("x/y")));
    assert_eq!(safe_name(b"../evil"), None);
    assert_eq!(safe_name(b"a/../../evil"), None);
    assert_eq!(safe_name(b"/etc/passwd"), None);
    assert_eq!(safe_name(b"\\\\server\\x"), None);
    assert_eq!(safe_name(b"C:/Windows/x"), None);
    assert_eq!(safe_name(b"a/\x07b"), None);
    assert_eq!(safe_name(b"a/b:c"), Some(PathBuf::from("a/b_c")));
}

#[test]
fn windows_device_names_are_refused_everywhere() {
    for bad in [
        &b"CON"[..],
        b"con",
        b"a/Nul.txt",
        b"prn.eml",
        b"aux.tar.gz",
        b"x/COM1",
        b"com9.mbox",
        b"LPT1",
        b"lpt5.eml",
        b"NUL .txt",
        b"conout$",
        b"nul/inbox.mbox",
    ] {
        assert_eq!(safe_name(bad), None, "{}", String::from_utf8_lossy(bad));
    }
    for good in [
        &b"console.eml"[..],
        b"com10",
        b"com0",
        b"lpt",
        b"nully/a.eml",
        b"a.con",
    ] {
        assert!(
            safe_name(good).is_some(),
            "{}",
            String::from_utf8_lossy(good)
        );
    }
}

#[test]
fn unpacks_good_and_refuses_bad_entries() {
    let zip = make_zip(&[
        ("box/Inbox", b"From x 10:00\n", 0o100644),
        ("../escape", b"evil", 0o100644),
        ("/abs", b"evil", 0o100644),
        ("link", b"/etc/passwd", 0o120777),
        ("dir/", b"", 0o040755),
    ]);
    let (t, r) = run(&zip, LIMITS);
    assert_eq!(
        r.unwrap(),
        Report {
            files: 1,
            refused: 3
        }
    );
    assert_eq!(
        fs::read(t.path().join("out/box/Inbox")).unwrap(),
        b"From x 10:00\n"
    );
    assert!(!t.path().join("escape").exists());
    assert!(fs::symlink_metadata(t.path().join("out/link")).is_err());
}

#[test]
fn caps_on_count_and_size() {
    let zip = make_zip(&[("a", b"12345", 0), ("b", b"67890", 0), ("c", b"x", 0)]);
    let (_t, r) = run(
        &zip,
        Limits {
            entries: 2,
            total: MAX_TOTAL,
            ..LIMITS
        },
    );
    assert!(r.unwrap_err().to_string().contains("too many entries"));
    let (_t, r) = run(
        &zip,
        Limits {
            entries: 10,
            total: 6,
            ..LIMITS
        },
    );
    assert!(r.unwrap_err().to_string().contains("refused"));
    let (_t, r) = run(
        &zip,
        Limits {
            entries: 10,
            total: 11,
            ..LIMITS
        },
    );
    assert_eq!(r.unwrap().files, 3);
}

#[test]
fn junk_is_no_zip() {
    let (_t, r) = run(b"this is not a zip at all, just text", LIMITS);
    assert!(r.is_err());
    let mut zip = make_zip(&[("a", b"x", 0)]);
    let n = zip.len();
    zip[n - 6..n - 2].copy_from_slice(&999_999u32.to_le_bytes());
    let (_t, r) = run(&zip, LIMITS);
    assert!(r.is_err());
}

#[test]
fn a_path_can_not_be_too_deep() {
    assert!(safe_name("d/".repeat(MAX_DEPTH - 1).as_bytes()).is_some());
    assert!(safe_name(format!("{}f", "d/".repeat(MAX_DEPTH - 1)).as_bytes()).is_some());
    assert_eq!(safe_name(format!("{}f", "d/".repeat(MAX_DEPTH)).as_bytes()), None);
}

#[test]
fn folders_are_counted_once() {
    let zip = make_zip(&[("a/b/x", b"1", 0), ("a/b/y", b"2", 0), ("a/c/z", b"3", 0)]);
    let (t, r) = run(&zip, Limits { dirs: 3, ..LIMITS });
    assert_eq!(r.unwrap().files, 3);
    assert_eq!(fs::read(t.path().join("out/a/c/z")).unwrap(), b"3");
    let (_t, r) = run(&zip, Limits { dirs: 2, ..LIMITS });
    assert!(r.unwrap_err().to_string().contains("folders"));
}

#[test]
fn entries_on_the_same_bytes_are_left_out() {
    assert_eq!(data_ends(&[50, 0, 20], 90), vec![90, 20, 50]);
    let mut zip = make_zip(&[("a", b"same", 0), ("b", b"same", 0)]);
    let n = zip.len();
    let cen = u32::from_le_bytes(zip[n - 6..n - 2].try_into().unwrap()) as usize;
    // the second one points to the data of the first
    let at = cen + 46 + 1 + 42;
    zip[at..at + 4].copy_from_slice(&0u32.to_le_bytes());
    let (_t, r) = run(&zip, LIMITS);
    assert_eq!(
        r.unwrap(),
        Report {
            files: 1,
            refused: 1
        }
    );
}

#[test]
fn packed_bytes_have_a_budget() {
    let zip = make_zip(&[("a", b"12345", 0), ("b", b"67890", 0)]);
    let (_t, r) = run(&zip, Limits { packed: 9, ..LIMITS });
    assert!(r.unwrap_err().to_string().contains("refused"));
    let (_t, r) = run(&zip, Limits { packed: 10, ..LIMITS });
    assert_eq!(r.unwrap().files, 2);
}

#[test]
fn cancel_stops_reading_and_folders() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("data");
    fs::write(&p, b"12345").unwrap();
    let mut f = fs::File::open(&p).unwrap();
    let cancel = AtomicBool::new(true);
    let mut left = 100;
    let mut packed = Packed {
        from: (&mut f).take(5),
        left: &mut left,
        cancel: &cancel,
    };
    let err = anyhow::Error::from(packed.read(&mut [0u8; 8]).unwrap_err());
    assert!(crate::mail_import::is_cancelled(&err));
    let mut work = Work {
        total: 1,
        packed: 1,
        max_dirs: 10,
        dirs: HashSet::new(),
        cancel: &cancel,
    };
    let err = work.make_dirs(t.path(), Path::new("x/y")).unwrap_err();
    assert!(crate::mail_import::is_cancelled(&err));
    assert!(!t.path().join("x").exists());
}
