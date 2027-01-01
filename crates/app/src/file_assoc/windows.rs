// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Windows: Kopermail registers for the user (HKCU, no admin) as a program that opens
//! .eml files and mailto links. The choice itself is protected by Windows, so then the
//! Default apps page opens and the user picks Kopermail there.

use lang::{tk, tr};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW};

use super::Made;

const EML_PROGID: &str = "Kopermail.eml";
const MAILTO_PROGID: &str = "Kopermail.mailto";
const CLASSES: &str = "Software\\Classes";
const CAPABILITIES: &str = "Software\\Kopermail\\Capabilities";
const APP_NAME: &str = "Kopermail";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// a text value, `name` None is the (Default) value of the key; the key is made
fn set(key: &str, name: Option<&str>, data: &str) -> Result<(), String> {
    let (k, d) = (wide(key), wide(data));
    let n = name.map(wide);
    let n_ptr = n.as_ref().map_or(std::ptr::null(), |n| n.as_ptr());
    // SAFETY: nul ended utf-16 strings that live over the call, the size is in bytes
    // with the nul, a null value name is the default value
    let rc = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n_ptr, REG_SZ, d.as_ptr().cast(), (d.len() * 2) as u32)
    };
    if rc == ERROR_SUCCESS { Ok(()) } else { Err(tr!("cannot write {key} (error {rc})", key = key, rc = rc)) }
}

/// a text value, None when it is not there
fn get(key: &str, name: Option<&str>) -> Option<String> {
    let k = wide(key);
    let n = name.map(wide);
    let n_ptr = n.as_ref().map_or(std::ptr::null(), |n| n.as_ptr());
    let mut buf = vec![0u16; 1024];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: nul ended strings, the buffer and its size in bytes belong together;
    // RRF_RT_REG_SZ makes windows end the text with a nul
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            n_ptr,
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let len = (bytes as usize / 2).min(buf.len());
    let text = String::from_utf16_lossy(&buf[..len]);
    Some(text.trim_end_matches('\0').to_owned())
}

/// the line windows runs, the exe and the file (or link) each in quotes
fn open_line(exe: &str) -> String {
    format!("\"{exe}\" \"%1\"")
}

fn exe() -> Result<String, String> {
    let p = std::env::current_exe().map_err(|e| tr!("where is kopermail.exe: {e}", e = e))?;
    let s = p.to_str().ok_or(tr!("the path of kopermail.exe is no text"))?.to_owned();
    // a quote in the path would break the open line
    if s.contains('"') {
        return Err(tr!("the path of kopermail.exe has a quote").into());
    }
    Ok(s)
}

fn register(exe: &str) -> Result<(), String> {
    let line = open_line(exe);
    let eml = format!("{CLASSES}\\{EML_PROGID}");
    set(&eml, None, tr!("E-mail message"))?;
    set(&format!("{eml}\\DefaultIcon"), None, &format!("\"{exe}\",0"))?;
    set(&format!("{eml}\\shell\\open\\command"), None, &line)?;
    // listed under Open with, without taking the choice of the user
    set(&format!("{CLASSES}\\.eml\\OpenWithProgids"), Some(EML_PROGID), "")?;
    let mailto = format!("{CLASSES}\\{MAILTO_PROGID}");
    set(&mailto, None, "URL:MailTo Protocol")?;
    set(&mailto, Some("URL Protocol"), "")?;
    set(&format!("{mailto}\\shell\\open\\command"), None, &line)?;
    // so Default apps shows Kopermail as a program with its types
    set(CAPABILITIES, Some("ApplicationName"), APP_NAME)?;
    set(CAPABILITIES, Some("ApplicationDescription"), tr!("Mail client"))?;
    set(&format!("{CAPABILITIES}\\FileAssociations"), Some(".eml"), EML_PROGID)?;
    set(&format!("{CAPABILITIES}\\URLAssociations"), Some("mailto"), MAILTO_PROGID)?;
    set("Software\\RegisteredApplications", Some(APP_NAME), CAPABILITIES)?;
    // explorer reads the types again
    // SAFETY: SHCNE_ASSOCCHANGED takes no items, both pointers may be null
    unsafe {
        windows_sys::Win32::UI::Shell::SHChangeNotify(
            windows_sys::Win32::UI::Shell::SHCNE_ASSOCCHANGED as i32,
            windows_sys::Win32::UI::Shell::SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
    }
    Ok(())
}

/// The choice of the user: windows 11 24H2 keeps a newer key next to the old one.
pub(super) fn is_default() -> bool {
    let base = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.eml";
    ["UserChoiceLatest", "UserChoice"]
        .iter()
        .find_map(|k| get(&format!("{base}\\{k}"), Some("ProgId")))
        .is_some_and(|p| is_ours(&p))
}

/// our ProgID, or the exe picked in the classic Open with (Applications\kopermail.exe)
fn is_ours(prog_id: &str) -> bool {
    if prog_id.eq_ignore_ascii_case(EML_PROGID) {
        return true;
    }
    let exe = std::env::current_exe().ok();
    let name = exe.as_ref().and_then(|p| p.file_name()).and_then(|n| n.to_str()).unwrap_or("kopermail.exe");
    prog_id
        .to_ascii_lowercase()
        .strip_prefix("applications\\")
        .is_some_and(|rest| rest.eq_ignore_ascii_case(name))
}

pub(super) fn make_default() -> Result<Made, String> {
    register(&exe()?)?;
    if is_default() {
        return Ok(Made::Done);
    }
    // windows 11 opens the page of Kopermail itself, older ones the general page
    let uri = wide("ms-settings:defaultapps?registeredAppUser=Kopermail");
    let verb = wide("open");
    // SAFETY: nul ended strings that live over the call, the rest may be null
    let r = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            uri.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    // more than 32 is ok, else a error code
    if r as isize > 32 { Ok(Made::UserPicks) } else { Err(tr!("Default apps did not open").into()) }
}

/// Only when we registered before: the lines point to this exe again.
pub(super) fn refresh() {
    let key = format!("{CLASSES}\\{EML_PROGID}\\shell\\open\\command");
    let Some(now) = get(&key, None) else {
        return;
    };
    let Ok(exe) = exe() else {
        return;
    };
    if now != open_line(&exe)
        && let Err(e) = register(&exe)
    {
        tracing::warn!("the .eml registration was not updated: {e}");
    }
}

/// HKCU\Software\Classes\AppUserModelId\<id>: the name and logo a toast shows
pub(super) fn register_note_app(id: &str, icon_png: &str) -> Result<(), String> {
    let key = format!("{CLASSES}\\AppUserModelId\\{id}");
    set(&key, Some("DisplayName"), APP_NAME)?;
    // only a real file, the theme name fallback means no logo was written
    if std::path::Path::new(icon_png).is_file() {
        set(&key, Some("IconUri"), icon_png)?;
    }
    Ok(())
}
