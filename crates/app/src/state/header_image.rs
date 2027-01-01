// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The own picture in the header and the checks before a picture is drawn.

use lang::tr;
use super::*;

/// The top bar picture of the settings, None when there is none or it can not be read.
pub(crate) fn settings_header_image(s: &Settings) -> Option<std::sync::Arc<gpui::Image>> {
    let path = s.appearance.header_image.as_ref()?;
    // only the strip the app made itself, small and a png
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_STRIP_FILE {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if mail::attachments::image_type(&bytes) != Some("image/png") {
        return None;
    }
    Some(std::sync::Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        bytes,
    )))
}

/// What kind of picture the first bytes say, only the ones we decode.
fn picture_format(head: &[u8]) -> Option<image::ImageFormat> {
    match mail::attachments::image_type(head)? {
        "image/png" => Some(image::ImageFormat::Png),
        "image/jpeg" => Some(image::ImageFormat::Jpeg),
        "image/gif" => Some(image::ImageFormat::Gif),
        _ => None,
    }
}

/// A wide strip from the middle of a picture, 1920 wide, as png. The file is checked
/// first: a plain file, not too big, a real png, jpeg or gif by its bytes (not its
/// name), and not too many pixels, before the whole picture is decoded.
fn make_header_strip(src: &std::path::Path, target: &std::path::Path) -> anyhow::Result<()> {
    const W: u32 = 1920;
    const H: u32 = 120;
    let img = decode_checked_picture(src)?;
    let scaled = img.resize_to_fill(W, H, image::imageops::FilterType::Lanczos3);
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    scaled.save_with_format(target, image::ImageFormat::Png)?;
    Ok(())
}

/// A picture from outside (the user, a theme), decoded with care: a plain file (no
/// link), not too big, a real png, jpeg or gif by its bytes (not its name), and not too
/// many pixels, before the whole picture is decoded. The caller saves it again as a
/// new png, only that one is ever shown.
fn decode_checked_picture(src: &std::path::Path) -> anyhow::Result<image::DynamicImage> {
    decode_with_limits(src, MAX_PICTURE_SIDE, 256 * 1024 * 1024)
}

/// A theme picture comes from a stranger and is made small anyway: a lower roof, so a
/// gallery full of big pictures can not push the laptop into swap (4000 px is 64 MB
/// of pixels at most)
pub(crate) fn decode_theme_picture(src: &std::path::Path) -> anyhow::Result<image::DynamicImage> {
    decode_with_limits(src, 4000, 96 * 1024 * 1024)
}

fn decode_with_limits(
    src: &std::path::Path,
    side: u32,
    alloc: u64,
) -> anyhow::Result<image::DynamicImage> {
    use std::io::Read as _;
    let meta = std::fs::symlink_metadata(src)?;
    if !meta.is_file() {
        anyhow::bail!("that is no normal file");
    }
    if meta.len() > MAX_PICTURE_FILE {
        anyhow::bail!("the file is bigger than 10 MB");
    }
    let mut head = [0u8; 16];
    let n = std::fs::File::open(src)?.read(&mut head)?;
    let format = picture_format(&head[..n])
        .ok_or_else(|| anyhow::anyhow!("only PNG, JPEG or GIF pictures can be used"))?;
    let mut reader = image::ImageReader::open(src)?;
    reader.set_format(format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    limits.max_alloc = Some(alloc);
    reader.limits(limits);
    reader
        .decode()
        .map_err(|e| anyhow::anyhow!("the picture can not be read ({e})"))
}

impl Shell {
    /// Pick a picture, cut it to a wide strip and keep a copy next to the cache.
    pub fn choose_header_image(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Use as background").into()),
        });
        let target = self
            .paths
            .database
            .parent()
            .map(|d| d.join("header.png"))
            .unwrap_or_default();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(src) = paths.into_iter().next() else {
                return;
            };
            let made = cx
                .background_executor()
                .spawn({
                    let target = target.clone();
                    async move { make_header_strip(&src, &target) }
                })
                .await;
            let _ = this.update(cx, |s, cx| match made {
                Ok(()) => {
                    s.update_settings(|st| st.appearance.header_image = Some(target), cx);
                    s.header_image = settings_header_image(&s.settings);
                    cx.notify();
                }
                Err(e) => {
                    s.notice = Some(tr!("That picture can not be used: {e}", e = e));
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    #[test]
    fn only_real_pictures_and_not_too_big() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("strip.png");
        // a text file named .png is refused by its bytes
        let fake = dir.path().join("fake.png");
        std::fs::write(&fake, b"<svg onload=x>").unwrap();
        assert!(make_header_strip(&fake, &out).is_err());
        // a folder is no picture
        assert!(make_header_strip(dir.path(), &out).is_err());
        // a real small png works and gives the strip
        let ok = dir.path().join("ok.png");
        image::RgbaImage::new(40, 30).save(&ok).unwrap();
        make_header_strip(&ok, &out).unwrap();
        let strip = image::open(&out).unwrap();
        assert_eq!((strip.width(), strip.height()), (1920, 120));
        // too many pixels is refused before it is decoded
        let huge = dir.path().join("huge.png");
        image::GrayImage::new(9000, 2).save(&huge).unwrap();
        assert!(make_header_strip(&huge, &out).is_err());
    }
}
