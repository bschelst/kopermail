// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Writing one message node: its PC, the recipient table, the attachment table and the
//! attachment objects as subnodes ([MS-PST] 2.4.5, 2.4.6).

use super::blocks::SubRef;
use super::ctx::{Ctx, NodeOut, local_nid};
use super::schema::*;
use super::tc::TcRow;
use super::types::{AttachmentContent, NewAttachment, NewMessage, NewRecipient};
use super::{pc, tc};
use crate::error::{Error, Result};
use crate::ltp::PropertyValue;
use crate::ltp::prop_type::tag;
use crate::ndb::nid;

/// attached mails in attached mails, at most this deep
const MAX_DEPTH: usize = 16;
/// PidTagObjectType of a mail user and of an attachment
const MAPI_MAILUSER: i32 = 6;
const MAPI_ATTACH: i32 = 7;
/// ATTACH_BY_VALUE and ATTACH_EMBEDDED_MSG
const BY_VALUE: i32 = 1;
const EMBEDDED: i32 = 5;
const UTF8: i32 = 65001;
/// PidTagAttachFlags bit: the attachment is referd to from the html ([MS-OXCMSG] 2.2.2.18)
const ATT_MHTML_REF: i32 = 4;

fn s(v: &str) -> PropertyValue {
    PropertyValue::String(v.to_owned())
}

fn i(v: i32) -> PropertyValue {
    PropertyValue::Integer32(v)
}

/// Writes a message node with everything under it. Gives the node and the properties
/// of the message (for its row in the contents table). The message is taken by value so
/// big attachments are moved in the file and not copied first.
pub(crate) fn write(ctx: &mut Ctx, mut m: NewMessage, depth: usize) -> Result<(NodeOut, Vec<(u16, PropertyValue)>)> {
    if depth > MAX_DEPTH {
        return Err(Error::Invalid("attached mails nested too deep"));
    }
    let attachments = std::mem::take(&mut m.attachments);
    let has_att = !attachments.is_empty();
    let mut subs = Vec::new();
    let rows: Vec<TcRow> = m.recipients.iter().enumerate().map(|(k, r)| recipient_row(k as u32, r)).collect();
    let mut cols: Vec<u32> = RECIPIENT_COLUMNS.to_vec();
    cols.extend(rows.iter().flat_map(|r| r.cells.iter().map(|c| c.0)));
    let out = tc::write(ctx, &cols, &rows)?;
    subs.push(SubRef { nid: nid::RECIPIENT_TABLE, bid_data: out.bid_data, bid_sub: out.bid_sub });
    let mut att_size = 0u64;
    if has_att {
        let mut att_rows = Vec::with_capacity(attachments.len());
        for a in attachments {
            let id = local_nid(&subs, nid::TYPE_ATTACHMENT)?;
            let (sub, row, size) = attachment(ctx, a, id, depth)?;
            att_size += size;
            subs.push(sub);
            att_rows.push(row);
        }
        let out = tc::write(ctx, ATTACHMENT_COLUMNS, &att_rows)?;
        subs.push(SubRef { nid: nid::ATTACHMENT_TABLE, bid_data: out.bid_data, bid_sub: out.bid_sub });
    }
    let props = message_props(m, has_att, att_size);
    let out = pc::write(ctx, &props, subs)?;
    Ok((out, props))
}

fn join_names(m: &NewMessage, kind: super::types::RecipientKind) -> String {
    let names: Vec<&str> = m
        .recipients
        .iter()
        .filter(|r| r.kind == kind)
        .map(|r| if r.name.trim().is_empty() { r.email.as_str() } else { r.name.as_str() })
        .collect();
    names.join("; ")
}

fn message_props(m: NewMessage, has_att: bool, att_size: u64) -> Vec<(u16, PropertyValue)> {
    let mut p = base_props(&m, has_att, att_size);
    p.extend(sender_props(&m));
    let NewMessage { html, message_id, properties, .. } = m;
    if let Some(h) = html {
        p.push((HTML, PropertyValue::Binary(h.into_bytes())));
    }
    if !message_id.is_empty() {
        p.push((INTERNET_MESSAGE_ID, PropertyValue::String(message_id)));
    }
    p.extend(properties);
    // flags given as a property too: the attachment bit has to stay right
    for (id, v) in p.iter_mut() {
        if *id == MESSAGE_FLAGS
            && let PropertyValue::Integer32(f) = v
        {
            *f = if has_att { *f | MSGFLAG_HASATTACH } else { *f & !MSGFLAG_HASATTACH };
        }
    }
    p
}

fn base_props(m: &NewMessage, has_att: bool, att_size: u64) -> Vec<(u16, PropertyValue)> {
    use super::types::RecipientKind as K;
    let class = if m.class.is_empty() { "IPM.Note" } else { m.class.as_str() };
    let flags = if has_att { m.flags | MSGFLAG_HASATTACH } else { m.flags };
    let body_size = m.body.len() + m.html.as_ref().map_or(0, String::len) + m.subject.len();
    let size = (body_size as u64 + att_size + 1024).min(i32::MAX as u64) as i32;
    let time = PropertyValue::Time(m.delivery_time);
    let mut p = vec![
        (MESSAGE_CLASS, s(class)),
        (MESSAGE_FLAGS, i(flags)),
        (MESSAGE_SIZE, i(size)),
        (MESSAGE_STATUS, i(0)),
        (IMPORTANCE, i(1)),
        (SENSITIVITY, i(0)),
        (CREATION_TIME, time.clone()),
        (LAST_MODIFICATION_TIME, time.clone()),
        (SEARCH_KEY, PropertyValue::Binary(uuid::Uuid::new_v4().as_bytes().to_vec())),
        (SUBJECT, s(&m.subject)),
        (CONVERSATION_TOPIC, s(&m.subject)),
        (DISPLAY_TO, s(&join_names(m, K::To))),
        (DISPLAY_CC, s(&join_names(m, K::Cc))),
        (DISPLAY_BCC, s(&join_names(m, K::Bcc))),
        (BODY, s(&m.body)),
        (MESSAGE_CODEPAGE, i(UTF8)),
        (INTERNET_CPID, i(UTF8)),
    ];
    if m.delivery_time != 0 {
        p.push((DELIVERY_TIME, time.clone()));
        p.push((CLIENT_SUBMIT_TIME, time));
    }
    p
}

fn sender_props(m: &NewMessage) -> Vec<(u16, PropertyValue)> {
    if m.sender_name.is_empty() && m.sender_email.is_empty() {
        return Vec::new();
    }
    let name = if m.sender_name.is_empty() { &m.sender_email } else { &m.sender_name };
    vec![
        (SENDER_NAME, s(name)),
        (SENDER_EMAIL, s(&m.sender_email)),
        (SENDER_ADDRTYPE, s("SMTP")),
        (SENT_REPRESENTING_NAME, s(name)),
        (SENT_REPRESENTING_EMAIL, s(&m.sender_email)),
        (SENT_REPRESENTING_ADDRTYPE, s("SMTP")),
    ]
}

fn recipient_row(id: u32, r: &NewRecipient) -> TcRow {
    let name = if r.name.trim().is_empty() { &r.email } else { &r.name };
    let key = format!("SMTP:{}", r.email.to_uppercase()).into_bytes();
    let mut cells = vec![
        (tag(RECIPIENT_TYPE, 0x0003), i(r.kind.value())),
        (tag(RESPONSIBILITY, 0x000B), PropertyValue::Boolean(false)),
        (tag(OBJECT_TYPE, 0x0003), i(MAPI_MAILUSER)),
        (tag(DISPLAY_NAME, 0x001F), s(name)),
        (tag(ADDRTYPE, 0x001F), s("SMTP")),
        (tag(EMAIL_ADDRESS, 0x001F), s(&r.email)),
        (tag(SEARCH_KEY, 0x0102), PropertyValue::Binary([key, vec![0]].concat())),
        (tag(DISPLAY_TYPE, 0x0003), i(0)),
        (tag(DISPLAY_NAME_7BIT, 0x001F), s(name)),
        (tag(SEND_RICH_INFO, 0x000B), PropertyValue::Boolean(false)),
        (tag(SMTP_ADDRESS, 0x001F), s(&r.email)),
    ];
    cells.extend(r.properties.iter().map(|(id, v)| (tag(*id, v.prop_type()), v.clone())));
    TcRow { id, cells }
}

/// One attachment object as subnode `id`, its row for the attachment table and its size.
fn attachment(ctx: &mut Ctx, a: NewAttachment, id: u32, depth: usize) -> Result<(SubRef, TcRow, u64)> {
    let mut subs = Vec::new();
    let NewAttachment { filename, mime_type, content_id, content, properties } = a;
    let (method, data, size) = match content {
        AttachmentContent::Bytes(b) => {
            let len = b.len() as u64;
            (BY_VALUE, PropertyValue::Binary(b), len)
        }
        AttachmentContent::Message(inner) => {
            let (out, props) = write(ctx, *inner, depth + 1)?;
            let sub = local_nid(&subs, nid::TYPE_LTP)?;
            subs.push(SubRef { nid: sub, bid_data: out.bid_data, bid_sub: out.bid_sub });
            let size = props.iter().find(|p| p.0 == MESSAGE_SIZE).and_then(|p| p.1.as_i32()).unwrap_or(0).max(0) as u64;
            (EMBEDDED, PropertyValue::Object { nid: sub, size: size as u32 }, size)
        }
    };
    let size32 = i(size.min(i32::MAX as u64) as i32);
    let mut props = vec![
        (ATTACH_SIZE, size32.clone()),
        (ATTACH_METHOD, i(method)),
        (RENDERING_POSITION, i(-1)),
        (OBJECT_TYPE, i(MAPI_ATTACH)),
        (ATTACH_FILENAME, s(&filename)),
        (ATTACH_LONG_FILENAME, s(&filename)),
        (DISPLAY_NAME, s(&filename)),
        (ATTACH_DATA, data),
    ];
    if !mime_type.is_empty() {
        props.push((ATTACH_MIME_TAG, s(&mime_type)));
    }
    if let Some(cid) = content_id {
        // referd from the html body: ATT_MHTML_REF, so a reader shows it inline
        props.push((ATTACH_FLAGS, i(ATT_MHTML_REF)));
        props.push((ATTACH_CONTENT_ID, PropertyValue::String(cid)));
    }
    props.extend(properties);
    let out = pc::write(ctx, &props, subs)?;
    let cells = vec![
        (tag(ATTACH_SIZE, 0x0003), size32),
        (tag(ATTACH_FILENAME, 0x001F), s(&filename)),
        (tag(ATTACH_METHOD, 0x0003), i(method)),
        (tag(RENDERING_POSITION, 0x0003), i(-1)),
        (tag(ATTACH_LONG_FILENAME, 0x001F), s(&filename)),
        (tag(ATTACH_MIME_TAG, 0x001F), PropertyValue::String(mime_type)),
    ];
    Ok((SubRef { nid: id, bid_data: out.bid_data, bid_sub: out.bid_sub }, TcRow { id, cells }, size))
}
