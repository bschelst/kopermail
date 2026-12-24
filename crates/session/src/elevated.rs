// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Do we run as administrator on windows? Edge and chrome dont stay in that mode: they
//! start themself again as the normal user and quit. The new one has not our devtools
//! pipe, so for us the browser is gone at once.

/// Started with "run as administrator" by somebody who has also a normal mode. With UAC
/// off, or as the system user, there is no normal mode to go back to and the browser just
/// starts, so that is false. Also false outside windows, or when windows does not tell it.
#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

#[cfg(windows)]
pub fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, FALSE, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION_TYPE, TOKEN_QUERY, TokenElevationType,
        TokenElevationTypeFull,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: GetCurrentProcess gives a fixed handle that needs no close, token is a
    // out pointer to a local
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == FALSE {
        return false;
    }
    let mut kind: TOKEN_ELEVATION_TYPE = 0;
    let mut len = 0u32;
    // SAFETY: token is open, kind is a local with exactly the size we give
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevationType,
            (&raw mut kind).cast(),
            size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut len,
        )
    };
    // SAFETY: we opened this token and nobody uses it after this
    unsafe { CloseHandle(token) };
    ok != FALSE && kind == TokenElevationTypeFull
}
