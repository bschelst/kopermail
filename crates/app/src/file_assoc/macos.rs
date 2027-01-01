// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! macOS: Launch Services keeps the program per type. The bundle says in its
//! Info.plist that it opens mail (scripts/build-macos.sh), here we ask to be the one.

use lang::tr;
use core_foundation::base::TCFType as _;
use core_foundation::string::{CFString, CFStringRef};

use super::Made;

/// the type Mail gives to .eml files
const EML_UTI: &str = "com.apple.mail.email";
const BUNDLE_ID: &str = "io.github.bschelst.Kopermail";
/// kLSRolesAll
const ROLES_ALL: u32 = 0xFFFF_FFFF;

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSSetDefaultRoleHandlerForContentType(content_type: CFStringRef, role: u32, handler: CFStringRef) -> i32;
    fn LSCopyDefaultRoleHandlerForContentType(content_type: CFStringRef, role: u32) -> CFStringRef;
}

pub(super) fn is_default() -> bool {
    let uti = CFString::new(EML_UTI);
    // SAFETY: a valid CFString, the answer is a +1 string (Copy rule) or null
    let r = unsafe { LSCopyDefaultRoleHandlerForContentType(uti.as_concrete_TypeRef(), ROLES_ALL) };
    if r.is_null() {
        return false;
    }
    // SAFETY: not null and we own it, the wrapper releases it
    let id = unsafe { CFString::wrap_under_create_rule(r) };
    id.to_string().eq_ignore_ascii_case(BUNDLE_ID)
}

pub(super) fn make_default() -> Result<Made, String> {
    let (uti, id) = (CFString::new(EML_UTI), CFString::new(BUNDLE_ID));
    // SAFETY: two valid CFStrings that live over the call
    let rc = unsafe {
        LSSetDefaultRoleHandlerForContentType(uti.as_concrete_TypeRef(), ROLES_ALL, id.as_concrete_TypeRef())
    };
    if rc != 0 {
        // -10814: the bundle is not known, a binary that was not started from the .app
        return Err(tr!("macOS did not take it (error {rc}), start Kopermail from its app", rc = rc));
    }
    if is_default() { Ok(Made::Done) } else { Err(tr!("macOS kept the other program").into()) }
}

#[cfg(test)]
mod tests {
    // on the mac runner of CI: Launch Services links and answers, without a bundle
    // installed it is simply not the default
    #[test]
    fn launch_services_answers() {
        let _ = super::is_default();
        let uti = core_foundation::string::CFString::new(super::EML_UTI);
        assert_eq!(uti.to_string(), "com.apple.mail.email");
    }
}
