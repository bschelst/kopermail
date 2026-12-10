// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The look of an inline picture: border, shadow, 3d frame, round corners and size. It
//! lives in the style of the picture run, so it goes along with undo, copy and paste, and
//! it goes in and out of html as one `data-kfx` attribute (a draft opens again with it).

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Border {
    #[default]
    None,
    /// 1px
    Thin,
    /// 3px
    Thick,
}

impl Border {
    pub fn px(self) -> u32 {
        match self {
            Border::None => 0,
            Border::Thin => 1,
            Border::Thick => 3,
        }
    }
}

/// the sizes in the Size menu, a pulled corner gives any size from MIN_SCALE up
pub const SCALES: [u8; 4] = [25, 50, 75, 100];
pub const MIN_SCALE: u8 = 1;
pub const DEFAULT_BORDER_COLOR: u32 = 0x808080;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageFx {
    pub border: Border,
    /// 0xRRGGBB
    pub border_color: u32,
    pub shadow: bool,
    /// raised 3d frame
    pub bevel: bool,
    pub rounded: bool,
    /// percent of its own width, MIN_SCALE..=100
    pub scale: u8,
}

impl Default for ImageFx {
    fn default() -> Self {
        Self {
            border: Border::None,
            border_color: DEFAULT_BORDER_COLOR,
            shadow: false,
            bevel: false,
            rounded: false,
            scale: 100,
        }
    }
}

impl ImageFx {
    /// Nothing drawn on the pixels: no border, shadow, frame or corners.
    pub fn draws(&self) -> bool {
        self.border != Border::None || self.shadow || self.bevel || self.rounded
    }

    /// The same as no format at all.
    pub fn is_plain(&self) -> bool {
        !self.draws() && self.scale == 100
    }

    /// `b1;cff8800;s;3d;r;z50`, only what differs from plain.
    pub fn to_attr(&self) -> String {
        let mut parts = Vec::new();
        match self.border {
            Border::None => {}
            Border::Thin => parts.push("b1".to_owned()),
            Border::Thick => parts.push("b3".to_owned()),
        }
        if self.border != Border::None {
            parts.push(format!("c{:06x}", self.border_color & 0xff_ffff));
        }
        if self.shadow {
            parts.push("s".into());
        }
        if self.bevel {
            parts.push("3d".into());
        }
        if self.rounded {
            parts.push("r".into());
        }
        if self.scale != 100 {
            parts.push(format!("z{}", self.scale));
        }
        parts.join(";")
    }

    /// Reads `to_attr` back. Unknown or odd parts are skipped, a value that comes from
    /// a mail can never be more than these few switches.
    pub fn from_attr(s: &str) -> Option<Self> {
        if s.len() > 64 {
            return None;
        }
        let mut fx = Self::default();
        for part in s.split(';').map(str::trim) {
            match part {
                "b1" => fx.border = Border::Thin,
                "b3" => fx.border = Border::Thick,
                "s" => fx.shadow = true,
                "3d" => fx.bevel = true,
                "r" => fx.rounded = true,
                _ => {
                    if let Some(hex) = part.strip_prefix('c')
                        && hex.len() == 6
                        && let Ok(c) = u32::from_str_radix(hex, 16)
                    {
                        fx.border_color = c;
                    } else if let Some(z) = part.strip_prefix('z')
                        && let Ok(z) = z.parse::<u8>()
                        && (MIN_SCALE..=100).contains(&z)
                    {
                        fx.scale = z;
                    }
                }
            }
        }
        (!fx.is_plain()).then_some(fx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attr_round_trip() {
        let fx = ImageFx {
            border: Border::Thick,
            border_color: 0x0f6cbd,
            shadow: true,
            bevel: true,
            rounded: true,
            scale: 50,
        };
        assert_eq!(fx.to_attr(), "b3;c0f6cbd;s;3d;r;z50");
        assert_eq!(ImageFx::from_attr(&fx.to_attr()), Some(fx));
        let only_size = ImageFx {
            scale: 75,
            ..ImageFx::default()
        };
        assert_eq!(ImageFx::from_attr("z75"), Some(only_size));
    }

    #[test]
    fn junk_is_no_format() {
        assert_eq!(ImageFx::from_attr(""), None);
        assert_eq!(ImageFx::from_attr("z0;z101;z999;cxyz;b9;javascript:x"), None);
        // a pulled corner gives any size, not only the menu ones
        assert_eq!(ImageFx::from_attr("z33").map(|f| f.scale), Some(33));
        assert_eq!(ImageFx::from_attr(&"s;".repeat(40)), None);
        // a bad colour keeps the default, the rest stays
        let fx = ImageFx::from_attr("b1;cnothex").unwrap();
        assert_eq!(
            (fx.border, fx.border_color),
            (Border::Thin, DEFAULT_BORDER_COLOR)
        );
    }
}
