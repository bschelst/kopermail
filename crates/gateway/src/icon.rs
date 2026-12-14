// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The tray icon, the gateway logo (Kg on the tile), in three looks: grey (no
//! connections), the normal logo (a browser is in use) and the logo with a red dot
//! (something is wrong).

use image::imageops::FilterType;

use crate::status::{Health, Snapshot};

const PNG: &[u8] = include_bytes!("../../../assets/icons/kopermail-gateway-64.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Idle,
    Active,
    Error,
}

impl Look {
    pub fn of(snap: &Snapshot) -> Self {
        match snap.health {
            Health::Error(_) => Self::Error,
            _ if !snap.conns.is_empty() => Self::Active,
            _ => Self::Idle,
        }
    }
}

/// RGBA pixels, `size` x `size`. None only when the embedded png is broken.
pub fn rgba(look: Look, size: u32) -> Option<Vec<u8>> {
    let img = image::load_from_memory(PNG).ok()?;
    let mut px = img
        .resize_exact(size, size, FilterType::Lanczos3)
        .to_rgba8();
    match look {
        Look::Active => {}
        Look::Idle => {
            for p in px.pixels_mut() {
                let [r, g, b, a] = p.0;
                let l = ((u32::from(r) * 30 + u32::from(g) * 59 + u32::from(b) * 11) / 100) as u8;
                p.0 = [l, l, l, a];
            }
        }
        Look::Error => {
            // a red dot in the corner, a quarter of the size
            let r = (size / 4).max(2) as i64;
            let (cx, cy) = (size as i64 - r - 1, size as i64 - r - 1);
            for (x, y, p) in px.enumerate_pixels_mut() {
                let (dx, dy) = (x as i64 - cx, y as i64 - cy);
                if dx * dx + dy * dy <= r * r {
                    p.0 = [220, 38, 38, 255];
                }
            }
        }
    }
    Some(px.into_raw())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_look_has_pixels() {
        for look in [Look::Idle, Look::Active, Look::Error] {
            let px = rgba(look, 32).unwrap();
            assert_eq!(px.len(), 32 * 32 * 4);
        }
        assert_ne!(rgba(Look::Idle, 32), rgba(Look::Active, 32));
    }

    #[test]
    fn look_follows_the_status() {
        let mut snap = Snapshot {
            health: Health::Starting,
            last_error: None,
            conns: vec![],
        };
        assert_eq!(Look::of(&snap), Look::Idle);
        snap.conns.push(crate::status::ConnInfo {
            id: 1,
            user: "a".into(),
            label: "b".into(),
            name: String::new(),
            peer: "127.0.0.1:1".parse().unwrap(),
            since: std::time::SystemTime::now(),
        });
        assert_eq!(Look::of(&snap), Look::Active);
        snap.health = Health::Error("x".into());
        assert_eq!(Look::of(&snap), Look::Error);
    }
}
