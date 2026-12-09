//! Native editor preferences persisted under `%APPDATA%\dev.lumien.editor\native-preferences-v1.json`.

use crate::layout_files::atomic_write;
use crate::scene::normalize_hex;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BgSubtab {
    #[default]
    Presets,
    Solid,
    Video,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativePrefs {
    pub version: u32,
    #[serde(default)]
    pub lumien_bg_subtab: BgSubtab,
    #[serde(default = "default_solid_color")]
    pub lumien_solid_color: String,
}

fn default_solid_color() -> String {
    "#000000".to_string()
}

impl Default for NativePrefs {
    fn default() -> Self {
        Self {
            version: 1,
            lumien_bg_subtab: BgSubtab::Presets,
            lumien_solid_color: default_solid_color(),
        }
    }
}

pub fn load_prefs(config_dir: &Path) -> NativePrefs {
    let path = config_dir.join("native-preferences-v1.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return NativePrefs::default();
    };
    let Ok(mut prefs) = serde_json::from_str::<NativePrefs>(raw.trim_start_matches('\u{feff}'))
    else {
        return NativePrefs::default();
    };
    if prefs.version != 1 {
        return NativePrefs::default();
    }
    prefs.lumien_solid_color = normalize_hex(&prefs.lumien_solid_color);
    prefs
}

pub fn save_prefs(config_dir: &Path, prefs: &NativePrefs) -> Result<(), String> {
    fs::create_dir_all(config_dir).map_err(|e| format!("Cannot create preferences dir: {e}"))?;
    let mut normalized = prefs.clone();
    normalized.version = 1;
    normalized.lumien_solid_color = normalize_hex(&normalized.lumien_solid_color);
    let json = serde_json::to_string(&normalized).map_err(|e| e.to_string())?;
    atomic_write(&config_dir.join("native-preferences-v1.json"), &json)
}
