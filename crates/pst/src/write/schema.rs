// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Property tags the writer uses and the columns of the table templates
//! ([MS-PST] 2.4.4.4.1, 2.4.4.5.1, 2.4.4.6.1, 2.4.5.3.1, 2.4.6.1.1, 2.4.8.6.2.1).

pub(crate) const DISPLAY_NAME: u16 = 0x3001;
pub(crate) const CONTENT_COUNT: u16 = 0x3602;
pub(crate) const CONTENT_UNREAD: u16 = 0x3603;
pub(crate) const SUBFOLDERS: u16 = 0x360A;
pub(crate) const CONTAINER_CLASS: u16 = 0x3613;
pub(crate) const RECORD_KEY: u16 = 0x0FF9;
pub(crate) const IPM_SUBTREE_ENTRY_ID: u16 = 0x35E0;
pub(crate) const WASTEBASKET_ENTRY_ID: u16 = 0x35E3;
pub(crate) const FINDER_ENTRY_ID: u16 = 0x35E7;
pub(crate) const VALID_FOLDER_MASK: u16 = 0x35DF;
pub(crate) const PST_PASSWORD: u16 = 0x67FF;
pub(crate) const NAMEID_BUCKET_COUNT: u16 = 0x0001;

pub(crate) const MESSAGE_CLASS: u16 = 0x001A;
pub(crate) const MESSAGE_FLAGS: u16 = 0x0E07;
pub(crate) const MESSAGE_SIZE: u16 = 0x0E08;
pub(crate) const MESSAGE_STATUS: u16 = 0x0E17;
pub(crate) const CREATION_TIME: u16 = 0x3007;
pub(crate) const LAST_MODIFICATION_TIME: u16 = 0x3008;
pub(crate) const SEARCH_KEY: u16 = 0x300B;
pub(crate) const IMPORTANCE: u16 = 0x0017;
pub(crate) const SENSITIVITY: u16 = 0x0036;
pub(crate) const SUBJECT: u16 = 0x0037;
pub(crate) const CLIENT_SUBMIT_TIME: u16 = 0x0039;
pub(crate) const SENT_REPRESENTING_NAME: u16 = 0x0042;
pub(crate) const SENT_REPRESENTING_ADDRTYPE: u16 = 0x0064;
pub(crate) const SENT_REPRESENTING_EMAIL: u16 = 0x0065;
pub(crate) const CONVERSATION_TOPIC: u16 = 0x0070;
pub(crate) const SENDER_NAME: u16 = 0x0C1A;
pub(crate) const SENDER_ADDRTYPE: u16 = 0x0C1E;
pub(crate) const SENDER_EMAIL: u16 = 0x0C1F;
pub(crate) const DISPLAY_BCC: u16 = 0x0E02;
pub(crate) const DISPLAY_CC: u16 = 0x0E03;
pub(crate) const DISPLAY_TO: u16 = 0x0E04;
pub(crate) const DELIVERY_TIME: u16 = 0x0E06;
pub(crate) const BODY: u16 = 0x1000;
pub(crate) const HTML: u16 = 0x1013;
pub(crate) const INTERNET_MESSAGE_ID: u16 = 0x1035;
pub(crate) const INTERNET_CPID: u16 = 0x3FDE;
pub(crate) const MESSAGE_CODEPAGE: u16 = 0x3FFD;

pub(crate) const RECIPIENT_TYPE: u16 = 0x0C15;
pub(crate) const RESPONSIBILITY: u16 = 0x0E0F;
pub(crate) const OBJECT_TYPE: u16 = 0x0FFE;
pub(crate) const ADDRTYPE: u16 = 0x3002;
pub(crate) const EMAIL_ADDRESS: u16 = 0x3003;
pub(crate) const DISPLAY_TYPE: u16 = 0x3900;
pub(crate) const SMTP_ADDRESS: u16 = 0x39FE;
pub(crate) const DISPLAY_NAME_7BIT: u16 = 0x39FF;
pub(crate) const SEND_RICH_INFO: u16 = 0x3A40;

pub(crate) const ATTACH_SIZE: u16 = 0x0E20;
pub(crate) const ATTACH_DATA: u16 = 0x3701;
pub(crate) const ATTACH_FILENAME: u16 = 0x3704;
pub(crate) const ATTACH_METHOD: u16 = 0x3705;
pub(crate) const ATTACH_LONG_FILENAME: u16 = 0x3707;
pub(crate) const RENDERING_POSITION: u16 = 0x370B;
pub(crate) const ATTACH_MIME_TAG: u16 = 0x370E;
pub(crate) const ATTACH_CONTENT_ID: u16 = 0x3712;
pub(crate) const ATTACH_FLAGS: u16 = 0x3714;

/// MSGFLAG_HASATTACH ([MS-OXCMSG] 2.2.1.6)
pub(crate) const MSGFLAG_HASATTACH: i32 = 0x10;
pub(crate) const MSGFLAG_READ: i32 = 0x01;

pub(crate) const HIERARCHY_COLUMNS: &[u32] = &[
    0x0E30_0003, 0x0E33_0014, 0x0E34_0102, 0x0E38_0003, 0x3001_001F, 0x3602_0003, 0x3603_0003, 0x360A_000B,
    0x3613_001F, 0x6635_0003, 0x6636_0003, 0x67F2_0003, 0x67F3_0003,
];

pub(crate) const CONTENTS_COLUMNS: &[u32] = &[
    0x0017_0003, 0x001A_001F, 0x0036_0003, 0x0037_001F, 0x0039_0040, 0x0042_001F, 0x0057_000B, 0x0058_000B,
    0x0070_001F, 0x0071_0102, 0x0E03_001F, 0x0E04_001F, 0x0E06_0040, 0x0E07_0003, 0x0E08_0003, 0x0E17_0003,
    0x0E30_0003, 0x0E33_0014, 0x0E34_0102, 0x0E38_0003, 0x0E3C_0102, 0x0E3D_0102, 0x1097_0003, 0x3008_0040,
    0x65C6_0003, 0x67F2_0003, 0x67F3_0003,
    // more then the template: the sender address and the follow up flag
    0x0C1F_001F, 0x1090_0003,
];

pub(crate) const ASSOC_COLUMNS: &[u32] = &[
    0x001A_001F, 0x0E07_0003, 0x0E17_0003, 0x3001_001F, 0x67F2_0003, 0x67F3_0003, 0x6800_001F, 0x6803_000B,
    0x6805_1003, 0x7003_0003, 0x7004_0102, 0x7005_0102, 0x7006_001F, 0x7007_0003,
];

pub(crate) const SEARCH_CONTENTS_COLUMNS: &[u32] = &[
    0x0017_0003, 0x001A_001F, 0x0036_0003, 0x0037_001F, 0x0042_001F, 0x0057_000B, 0x0E03_001F, 0x0E04_001F,
    0x0E05_001F, 0x0E06_0040, 0x0E07_0003, 0x0E08_0003, 0x0E17_0003, 0x0E2A_000B, 0x3008_0040, 0x67F1_0003,
    0x67F2_0003, 0x67F3_0003,
];

pub(crate) const RECIPIENT_COLUMNS: &[u32] = &[
    0x0C15_0003, 0x0E0F_000B, 0x0FF9_0102, 0x0FFE_0003, 0x0FFF_0102, 0x3001_001F, 0x3002_001F, 0x3003_001F,
    0x300B_0102, 0x3900_0003, 0x39FF_001F, 0x3A40_000B, 0x67F2_0003, 0x67F3_0003,
    // the plain smtp address too
    0x39FE_001F,
];

pub(crate) const ATTACHMENT_COLUMNS: &[u32] = &[
    0x0E20_0003, 0x3704_001F, 0x3705_0003, 0x370B_0003, 0x67F2_0003, 0x67F3_0003,
    // the long name and the mime type too
    0x3707_001F, 0x370E_001F,
];
