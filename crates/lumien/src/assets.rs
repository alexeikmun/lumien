//! Embedded assets (bundled Lucide icons, preset cover PNGs, and LCD preview fonts) + thumbnail cache.

use gpui_kit::assets::AllAssets;
use gpui_kit::{App, AssetSource, Image, ImageFormat, ImageSource, Result, SharedString};
use lumien_core::presets::decode_data_url;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

const DEFAULT_01_PNG: &[u8] = include_bytes!("../assets/presets/default_01.png");
const DEFAULT_02_PNG: &[u8] = include_bytes!("../assets/presets/default_02.png");
const DEFAULT_03_PNG: &[u8] = include_bytes!("../assets/presets/default_03.png");
const DEFAULT_04_PNG: &[u8] = include_bytes!("../assets/presets/default_04.png");

const ROBOTO_WOFF2: &[u8] = include_bytes!("../assets/fonts/roboto.woff2");
const ROBOTO_ITALIC_WOFF2: &[u8] = include_bytes!("../assets/fonts/roboto-italic.woff2");
const BITCOUNT_SINGLE_WOFF2: &[u8] = include_bytes!("../assets/fonts/bitcount-single.woff2");
const RUBIK_GLITCH_WOFF2: &[u8] = include_bytes!("../assets/fonts/rubik-glitch.woff2");
const ORBITRON_TTF: &[u8] = include_bytes!("../assets/fonts/orbitron.ttf");

pub struct LumienAssets;

impl AssetSource for LumienAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            "presets/default_01.mp4.h264_2240x1080" => Ok(Some(Cow::Borrowed(DEFAULT_01_PNG))),
            "presets/default_02.mp4.h264_2240x1080" => Ok(Some(Cow::Borrowed(DEFAULT_02_PNG))),
            "presets/default_03.mp4.h264_2240x1080" => Ok(Some(Cow::Borrowed(DEFAULT_03_PNG))),
            "presets/default_04.mp4.h264_2240x1080" => Ok(Some(Cow::Borrowed(DEFAULT_04_PNG))),
            _ => AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = AllAssets.list(path)?;
        for name in [
            "presets/default_01.mp4.h264_2240x1080",
            "presets/default_02.mp4.h264_2240x1080",
            "presets/default_03.mp4.h264_2240x1080",
            "presets/default_04.mp4.h264_2240x1080",
        ] {
            if name.starts_with(path) {
                items.push(name.into());
            }
        }
        Ok(items)
    }
}

pub fn load_bundled_fonts(cx: &mut App) {
    let mut fonts: Vec<Cow<'static, [u8]>> = vec![Cow::Borrowed(ORBITRON_TTF)];
    for woff2 in [
        ROBOTO_WOFF2,
        ROBOTO_ITALIC_WOFF2,
        BITCOUNT_SINGLE_WOFF2,
        RUBIK_GLITCH_WOFF2,
    ] {
        if let Ok(ttf) = wuff::decompress_woff2(woff2) {
            fonts.push(Cow::Owned(ttf));
        }
    }
    let _ = cx.text_system().add_fonts(fonts);
}

#[derive(Default)]
pub struct ThumbnailCache {
    entries: HashMap<String, Option<ImageSource>>,
}

impl ThumbnailCache {
    pub fn builtin(file_name: &str) -> Option<ImageSource> {
        let bytes = match file_name {
            "default_01.mp4.h264_2240x1080" => DEFAULT_01_PNG,
            "default_02.mp4.h264_2240x1080" => DEFAULT_02_PNG,
            "default_03.mp4.h264_2240x1080" => DEFAULT_03_PNG,
            "default_04.mp4.h264_2240x1080" => DEFAULT_04_PNG,
            _ => return None,
        };
        Some(ImageSource::Image(Arc::new(Image::from_bytes(
            ImageFormat::Png,
            bytes.to_vec(),
        ))))
    }

    pub fn get(&self, key: &str) -> Option<ImageSource> {
        self.entries.get(key).cloned().flatten()
    }

    pub fn get_or_insert(&mut self, key: &str, data_url: &str) -> Option<ImageSource> {
        if let Some(cached) = self.entries.get(key) {
            return cached.clone();
        }
        let decoded = Self::builtin(key).or_else(|| {
            let (mime, bytes) = decode_data_url(data_url)?;
            let fmt = match mime {
                "image/png" => ImageFormat::Png,
                "image/jpeg" => ImageFormat::Jpeg,
                "image/webp" => ImageFormat::Webp,
                _ => return None,
            };
            Some(ImageSource::Image(Arc::new(Image::from_bytes(fmt, bytes))))
        });
        self.entries.insert(key.to_string(), decoded.clone());
        decoded
    }
}
