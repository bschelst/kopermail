// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Property types ([MS-OXCDATA] 2.11.1) and how big their values are.

pub const INTEGER16: u16 = 0x0002;
pub const INTEGER32: u16 = 0x0003;
pub const FLOATING32: u16 = 0x0004;
pub const FLOATING64: u16 = 0x0005;
pub const CURRENCY: u16 = 0x0006;
pub const FLOATING_TIME: u16 = 0x0007;
pub const ERROR_CODE: u16 = 0x000A;
pub const BOOLEAN: u16 = 0x000B;
pub const OBJECT: u16 = 0x000D;
pub const INTEGER64: u16 = 0x0014;
pub const STRING8: u16 = 0x001E;
pub const STRING: u16 = 0x001F;
pub const TIME: u16 = 0x0040;
pub const GUID: u16 = 0x0048;
pub const SERVER_ID: u16 = 0x00FB;
pub const RESTRICTION: u16 = 0x00FD;
pub const RULE_ACTION: u16 = 0x00FE;
pub const BINARY: u16 = 0x0102;
/// or-ed into a base type for a multi valued one
pub const MULTIPLE: u16 = 0x1000;

/// Size of a fixed size type, None for the variable ones (and the unknown).
pub fn fixed_size(ptype: u16) -> Option<usize> {
    match ptype {
        INTEGER16 => Some(2),
        BOOLEAN => Some(1),
        INTEGER32 | FLOATING32 | ERROR_CODE => Some(4),
        FLOATING64 | CURRENCY | FLOATING_TIME | INTEGER64 | TIME => Some(8),
        GUID => Some(16),
        _ => None,
    }
}

/// The type is one we can read or write at all.
pub fn is_known(ptype: u16) -> bool {
    let base = ptype & !MULTIPLE;
    if ptype & MULTIPLE != 0 {
        return fixed_size(base).is_some() || matches!(base, STRING8 | STRING | BINARY);
    }
    fixed_size(ptype).is_some() || matches!(ptype, STRING8 | STRING | BINARY | OBJECT | SERVER_ID | RESTRICTION | RULE_ACTION)
}

/// A tag (id in the high word, type in the low word) from its parts.
pub fn tag(id: u16, ptype: u16) -> u32 {
    (u32::from(id) << 16) | u32::from(ptype)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_tags() {
        assert_eq!(fixed_size(BOOLEAN), Some(1));
        assert_eq!(fixed_size(TIME), Some(8));
        assert_eq!(fixed_size(STRING), None);
        assert!(is_known(MULTIPLE | STRING));
        assert!(!is_known(MULTIPLE | OBJECT));
        assert!(!is_known(0x0999));
        assert_eq!(tag(0x3001, STRING), 0x3001_001F);
    }
}
