// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The photo and the Teams presence of a contact. The photo is drawn with what the
//! terminal can: kitty, sixel or iterm2 pictures, else colored half blocks. Presence is a
//! dot: green free, red busy, yellow away, grey offline. Work accounts only, both.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use mail::presence::{Availability, Presence};
use ratatui::layout::Size;
use ratatui::style::Color;
use ratatui_image::Resize;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::Protocol;

use crate::app::App;
use crate::jobs::{Out, shown};
use crate::ui::DIM;

/// the photo in cells, the picture fits in it
pub const PHOTO_W: u16 = 16;
pub const PHOTO_H: u16 = 8;
/// a photo bigger than this is not decoded
const MAX_PHOTO_BYTES: usize = 2 * 1024 * 1024;
/// presence older than this is asked again when the contact is selected
const PRESENCE_FRESH: Duration = Duration::from_secs(120);

pub enum Photo {
    Loading,
    None,
    Shown(Box<Protocol>),
}

#[derive(Default)]
pub struct Faces {
    /// how this terminal draws pictures, none before the start (tests)
    pub picker: Option<Picker>,
    /// per lower case address
    pub photos: HashMap<String, Photo>,
    /// per lower case address: the presence and when it came; none when there is none
    pub presence: HashMap<String, (Option<Presence>, Instant)>,
}

/// How the terminal draws pictures. Konsole says it has sixel but draws it wrong, so
/// there the half blocks. KOPERMAIL_PICTURES=blocks or off overrules.
pub fn picker() -> Option<Picker> {
    match std::env::var("KOPERMAIL_PICTURES").ok().as_deref() {
        Some("off") => return None,
        Some("blocks") => return Some(Picker::halfblocks()),
        _ => {}
    }
    let mut p = Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks());
    if std::env::var_os("KONSOLE_VERSION").is_some() && p.protocol_type() == ProtocolType::Sixel {
        p.set_protocol_type(ProtocolType::Halfblocks);
    }
    Some(p)
}

pub fn dot_color(p: &Presence) -> Color {
    match p.availability {
        Availability::Available => Color::Rgb(92, 178, 96),
        Availability::Busy | Availability::DoNotDisturb => Color::Rgb(214, 82, 72),
        Availability::Away | Availability::BeRightBack => Color::Rgb(230, 184, 64),
        Availability::Offline | Availability::Unknown => DIM,
    }
}

pub fn presence_word(p: &Presence) -> &'static str {
    match p.availability {
        Availability::Available => "available",
        Availability::Busy => "busy",
        Availability::DoNotDisturb => "do not disturb",
        Availability::Away => "away",
        Availability::BeRightBack => "be right back",
        Availability::Offline => "offline",
        Availability::Unknown => "unknown",
    }
}

fn key(addr: &str) -> String {
    addr.trim().to_lowercase()
}

impl App {
    /// The photo and presence of `addr`, asked when not known yet (or presence too old).
    pub fn want_face(&mut self, addr: &str) {
        let k = key(addr);
        if mail::bare_address(&k).is_none() {
            return;
        }
        if self.demo {
            return self.demo_face(&k);
        }
        // a imap or pop server has no photos or teams, nothing to ask
        if !self.can(crate::accounts::Feature::Faces) {
            return;
        }
        if !self.faces.photos.contains_key(&k) && self.faces.picker.is_some() {
            let who = k.clone();
            if self.run(move |api| async move {
                let result = shown(mail::user_photo(&api, &who).await);
                Out::Photo { addr: who, result }
            }) {
                self.faces.photos.insert(k.clone(), Photo::Loading);
            }
        }
        let fresh = self.faces.presence.get(&k).is_some_and(|(_, at)| at.elapsed() < PRESENCE_FRESH);
        if !fresh {
            // marked now, so a second select does not ask again while this one runs
            let old = self.faces.presence.get(&k).and_then(|(p, _)| p.clone());
            self.faces.presence.insert(k.clone(), (old, Instant::now()));
            let who = k;
            self.run(move |api| async move {
                let result = async {
                    let Some(id) = mail::org::object_id(&api, &who).await? else {
                        // a outside address: no teams
                        return anyhow::Ok(None);
                    };
                    Ok(Some(mail::presence::presence(&api, &who, &id).await?))
                }
                .await;
                Out::Presence { addr: who, result: shown(result) }
            });
        }
    }

    pub fn got_photo(&mut self, addr: String, result: Result<Option<Vec<u8>>, String>) {
        let photo = match result {
            Ok(Some(bytes)) => self.picture(&bytes).map_or(Photo::None, |p| Photo::Shown(Box::new(p))),
            Ok(None) => Photo::None,
            Err(e) => {
                tracing::debug!("photo not loaded: {e}");
                Photo::None
            }
        };
        self.faces.photos.insert(addr, photo);
    }

    pub fn got_presence(&mut self, addr: String, result: Result<Option<Presence>, String>) {
        match result {
            Ok(p) => {
                self.faces.presence.insert(addr, (p, Instant::now()));
            }
            Err(e) => tracing::debug!("presence not loaded: {e}"),
        }
    }

    /// The bytes of a photo as a picture for this terminal.
    fn picture(&self, bytes: &[u8]) -> Option<Protocol> {
        if bytes.len() > MAX_PHOTO_BYTES {
            return None;
        }
        let picker = self.faces.picker.as_ref()?;
        let img = image::load_from_memory(bytes).ok()?;
        picker.new_protocol(img, Size::new(PHOTO_W, PHOTO_H), Resize::Fit(None)).ok()
    }

    /// The demo: a made-up photo (a colored circle) and presence, no server.
    fn demo_face(&mut self, k: &str) {
        let n = k.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(u32::from(b)));
        if !self.faces.photos.contains_key(k) {
            let photo = self.faces.picker.as_ref().and_then(|p| {
                let img = demo_photo(n);
                p.new_protocol(img, Size::new(PHOTO_W, PHOTO_H), Resize::Fit(None)).ok()
            });
            self.faces.photos.insert(k.to_owned(), photo.map_or(Photo::None, |p| Photo::Shown(Box::new(p))));
        }
        let availability = [Availability::Available, Availability::Busy, Availability::Away][n as usize % 3];
        let p = Presence { availability, activity: String::new(), out_of_office: false, last_active: None };
        self.faces.presence.insert(k.to_owned(), (Some(p), Instant::now()));
    }
}

/// A round face in a color of its own, for the demo.
fn demo_photo(seed: u32) -> image::DynamicImage {
    let hue = [(217, 138, 78), (90, 140, 200), (120, 170, 110)][seed as usize % 3];
    let img = image::RgbImage::from_fn(96, 96, |x, y| {
        let (dx, dy) = (x as f32 - 48.0, y as f32 - 48.0);
        let d = (dx * dx + dy * dy).sqrt();
        // a head and shoulders, the rest the background
        let head = ((dx * dx) + (dy + 12.0) * (dy + 12.0)).sqrt() < 20.0;
        let body = y > 66 && dx.abs() < 34.0 - (96.0 - y as f32) * 0.3;
        if d > 47.0 {
            image::Rgb([22, 26, 32])
        } else if head || body {
            image::Rgb([235, 230, 222])
        } else {
            image::Rgb([hue.0, hue.1, hue.2])
        }
    });
    image::DynamicImage::ImageRgb8(img)
}
