// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The windows side of the link (link.rs): a named pipe in stead of a socket in a
//! folder. All users of a pc share the pipe names, so:
//! - the name has the id (SID) of the user in it, and the first pipe must be new, so
//!   nobody else can have it already
//! - only that user may open it (the default lets everyone read), never over the network
//! - who opens it checks that the pipe is owned by the same user, before one byte of a
//!   question goes out. Not by the process id behind it: windows uses those again

use std::io;
use std::os::windows::io::AsRawHandle as _;
use std::time::Duration;

use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_PIPE_BUSY, ERROR_SUCCESS, FALSE, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// all places of the pipe are taken: look again after this
const BUSY_WAIT: Duration = Duration::from_millis(50);

/// A handle that is closed when it goes out of scope.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: only made from a handle that was just opened and is ours
        unsafe { CloseHandle(self.0) };
    }
}

/// The user we run as, like S-1-5-21-...
pub(crate) fn my_sid() -> io::Result<String> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: GetCurrentProcess gives a fixed handle that needs no close, token is a
    // out pointer to a local
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    let token = Owned(token);
    let mut len = 0u32;
    // SAFETY: no buffer, this only asks how big it must be
    unsafe { GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut len) };
    if (len as usize) < size_of::<TOKEN_USER>() {
        return Err(io::Error::last_os_error());
    }
    // u64: TOKEN_USER has pointers in it, the buffer must be aligned for that
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: buf has room for len bytes
    let ok =
        unsafe { GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) };
    if ok == FALSE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: windows filled buf with a TOKEN_USER, its sid points in buf, which lives
    // longer then this call
    unsafe { sid_text((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid) }
}

/// A SID as text.
///
/// # Safety
/// `sid` points to a valid SID that lives over the call.
unsafe fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: sid is valid (see above), text is a out pointer to a local
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: text is a nul ended string windows made for us, freed once after the copy
    unsafe {
        let mut n = 0;
        while *text.add(n) != 0 {
            n += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        Ok(sid)
    }
}

pub(crate) fn pipe_name(sid: &str) -> String {
    format!(r"\\.\pipe\kopermail-link-{sid}")
}

/// One place on the pipe, only for the user `sid`. `first`: it fails when a pipe with
/// this name is there already, of who ever.
pub(crate) fn create(name: &str, sid: &str, first: bool) -> io::Result<NamedPipeServer> {
    // O: the owner is the user, also when we run as administrator (then it would be the
    // group of them). P: nothing inherited, and one rule: this user may do all
    let rule: Vec<u16> = format!("O:{sid}D:P(A;;GA;;;{sid})")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: rule is a nul ended string that lives over the call, sd a out pointer
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            rule.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        )
    };
    if ok == FALSE {
        return Err(io::Error::last_os_error());
    }
    let mut attrs = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: FALSE,
    };
    // SAFETY: attrs and the descriptor in it are valid until after the call
    let made = unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, (&raw mut attrs).cast())
    };
    // SAFETY: made by the convert call above, windows has its own copy on the pipe
    unsafe { LocalFree(sd) };
    made
}

/// Opens the pipe of the app. Waits while all places are taken, the caller has the time
/// limit. Fails when the pipe is not of the user `sid`.
pub(crate) async fn connect(name: &str, sid: &str) -> io::Result<NamedPipeClient> {
    let pipe = loop {
        match ClientOptions::new().open(name) {
            Ok(p) => break p,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                tokio::time::sleep(BUSY_WAIT).await;
            }
            Err(e) => return Err(e),
        }
    };
    if owner_sid(&pipe)? != sid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the link is of an other user, it is not used",
        ));
    }
    Ok(pipe)
}

/// Who owns the pipe. Windows lets nobody make a pipe in the name of an other user.
fn owner_sid(pipe: &NamedPipeClient) -> io::Result<String> {
    let mut owner: PSID = std::ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the pipe is open, owner and sd are out pointers to locals, the rest is
    // not asked
    let code = unsafe {
        GetSecurityInfo(
            pipe.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    if code != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    let sid = if owner.is_null() {
        Err(io::Error::other("the pipe has no owner"))
    } else {
        // SAFETY: owner points in sd, that is freed only after this
        unsafe { sid_text(owner) }
    };
    // SAFETY: made by GetSecurityInfo for us, freed once
    unsafe { LocalFree(sd) };
    sid
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    fn test_name(what: &str) -> String {
        format!(r"\\.\pipe\kopermail-test-{what}-{}", std::process::id())
    }

    #[tokio::test]
    async fn the_same_user_gets_through() {
        let sid = my_sid().unwrap();
        assert!(sid.starts_with("S-1-"), "{sid}");
        let name = test_name("ok");
        let mut server = create(&name, &sid, true).unwrap();
        let (client, up) = tokio::join!(connect(&name, &sid), server.connect());
        up.unwrap();
        let mut client = client.unwrap();
        client.write_all(b"hi").await.unwrap();
        let mut got = [0u8; 2];
        server.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hi");
    }

    #[tokio::test]
    async fn a_pipe_of_an_other_user_is_not_used() {
        let sid = my_sid().unwrap();
        let name = test_name("other");
        let _server = create(&name, &sid, true).unwrap();
        let e = connect(&name, "S-1-5-7").await.unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    }

    #[tokio::test]
    async fn a_name_that_is_taken_is_refused() {
        let sid = my_sid().unwrap();
        let name = test_name("taken");
        let _first = create(&name, &sid, true).unwrap();
        assert!(create(&name, &sid, true).is_err());
        assert!(create(&name, &sid, false).is_ok());
    }
}
