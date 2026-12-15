//! Safe layout file registry, validation, recent-layout tracking, and atomic writes.

use serde::Serialize;
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

const MAX_BYTES: usize = crate::scene::MAX_SCENE_BYTES;
const RESERVED_CONFIG_FILES: &[&str] = &[
    "layout-catalog.json",
    "recent-layout.json",
    "native-preferences-v1.json",
    "monitor-power-restore",
];
const RESERVED_PRESET_FILES: &[&str] = &["catalog.json", "active_preset.txt"];

fn normalize_for_compare(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut existing = abs.clone();
    let mut tail = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        if !existing.pop() {
            break;
        }
    }
    let mut resolved = fs::canonicalize(&existing).unwrap_or(existing);
    for part in tail.into_iter().rev() {
        resolved.push(part);
    }
    resolved
}

fn same_path_ci(a: &Path, b: &Path) -> bool {
    let a = normalize_for_compare(a);
    let b = normalize_for_compare(b);
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

fn is_reserved_app_file(config_dir: &Path, target: &Path) -> bool {
    let matches_dir = |dir: &Path, names: &[&str]| {
        let parent_match = target.parent().is_some_and(|parent| same_path_ci(parent, dir))
            && target
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| names.iter().any(|r| name.eq_ignore_ascii_case(r)));
        parent_match || names.iter().any(|r| same_path_ci(target, &dir.join(r)))
    };
    matches_dir(config_dir, RESERVED_CONFIG_FILES)
        || matches_dir(&config_dir.join("presets"), RESERVED_PRESET_FILES)
}

#[derive(Default)]
pub struct LayoutStore(Mutex<HashSet<PathBuf>>);

#[derive(Clone, Debug, Serialize)]
pub struct OpenedLayout {
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LayoutOption {
    pub path: String,
    pub name: String,
}

impl LayoutStore {
    pub fn contains(&self, path: &Path) -> Result<bool, String> {
        Ok(self
            .0
            .lock()
            .map_err(|_| "Layout file lock failed")?
            .contains(path))
    }

    pub fn insert(&self, path: PathBuf) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|_| "Layout file lock failed")?
            .insert(path);
        Ok(())
    }
}

pub fn register(config_dir: &Path, store: &LayoutStore, path: &Path) -> Result<(), String> {
    let mut known = store.0.lock().map_err(|_| "Layout file lock failed")?;
    known.insert(path.to_path_buf());
    fs::create_dir_all(config_dir).map_err(|e| format!("Cannot create layout settings: {e}"))?;
    let catalog = config_dir.join("layout-catalog.json");
    let mut paths: HashSet<PathBuf> = fs::read_to_string(&catalog)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    paths.extend(known.iter().cloned());
    atomic_write(&catalog, &serde_json::to_string(&paths).map_err(|e| e.to_string())?)
}

fn read_validated(path: &Path) -> Result<(OpenedLayout, serde_json::Value), String> {
    let mut content = String::new();
    fs::File::open(path)
        .map_err(|e| format!("Cannot open {}: {e}", path.display()))?
        .take((MAX_BYTES + 1) as u64)
        .read_to_string(&mut content)
        .map_err(|e| format!("Cannot read layout: {e}"))?;
    let value = validate(content.trim_start_matches('\u{feff}'))?;
    Ok((
        OpenedLayout {
            path: path.to_string_lossy().into_owned(),
            content,
        },
        value,
    ))
}

pub fn read_layout(path: &Path) -> Result<OpenedLayout, String> {
    read_validated(path).map(|(layout, _)| layout)
}

pub fn read_recent(config_path: &Path) -> Result<Option<OpenedLayout>, String> {
    let file = match fs::File::open(config_path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot read recent layout: {e}")),
    };
    let mut recent = String::new();
    file.take(16_385)
        .read_to_string(&mut recent)
        .map_err(|e| e.to_string())?;
    if recent.len() > 16_384 {
        return Err("Recent layout path is too long".into());
    }
    let path: PathBuf =
        serde_json::from_str(&recent).map_err(|e| format!("Invalid recent layout path: {e}"))?;
    read_layout(&path).map(Some)
}

pub fn restore_layout(
    config_dir: &Path,
    store: &LayoutStore,
) -> Result<Option<OpenedLayout>, String> {
    let config = config_dir.join("recent-layout.json");
    let layout = read_recent(&config)?;
    if let Some(layout) = &layout {
        register(config_dir, store, Path::new(&layout.path))?;
    }
    Ok(layout)
}

pub fn remember_layout(
    config_dir: &Path,
    store: &LayoutStore,
    path: &Path,
) -> Result<(), String> {
    if !store.contains(path)? {
        return Err("Only a saved layout can be remembered".into());
    }
    fs::create_dir_all(config_dir).map_err(|e| format!("Cannot create layout settings: {e}"))?;
    atomic_write(
        &config_dir.join("recent-layout.json"),
        &serde_json::to_string(path).map_err(|e| e.to_string())?,
    )?;
    register(config_dir, store, path)
}

pub fn list_layouts(
    config_dir: &Path,
    store: &LayoutStore,
) -> Result<Vec<LayoutOption>, String> {
    let catalog = config_dir.join("layout-catalog.json");
    let mut paths: HashSet<PathBuf> = fs::read_to_string(catalog)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    paths.extend(
        store
            .0
            .lock()
            .map_err(|_| "Layout file lock failed")?
            .iter()
            .cloned(),
    );
    if let Ok(Some(recent)) = read_recent(&config_dir.join("recent-layout.json")) {
        paths.insert(PathBuf::from(recent.path));
    }
    let mut listed = Vec::new();
    let mut layouts: Vec<_> = paths
        .into_iter()
        .filter_map(|path| {
            let (layout, value) = read_validated(&path).ok()?;
            listed.push(path);
            Some(LayoutOption {
                path: layout.path,
                name: value["name"].as_str()?.to_string(),
            })
        })
        .collect();
    store
        .0
        .lock()
        .map_err(|_| "Layout file lock failed")?
        .extend(listed);
    layouts.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.path.cmp(&b.path))
    });
    Ok(layouts)
}

pub fn load_layout(store: &LayoutStore, path: &Path) -> Result<OpenedLayout, String> {
    if !store.contains(path)? {
        return Err("Choose a layout from the saved layouts list".into());
    }
    read_layout(path)
}

pub fn validate(content: &str) -> Result<serde_json::Value, String> {
    if content.len() > MAX_BYTES {
        return Err("Layout exceeds 15 MB".into());
    }
    let value: serde_json::Value =
        serde_json::from_str(content).map_err(|e| format!("Invalid layout JSON: {e}"))?;
    if value["version"] != 2
        || value["width"] != 2240
        || value["height"] != 1080
        || !value["name"].is_string()
        || !value["widgets"].is_array()
        || value["widgets"].as_array().unwrap().len() > 100
    {
        return Err("Unsupported layout document".into());
    }
    if let Some(file) = value.get("bgFile") {
        if !file.as_str().is_some_and(is_valid_media_name) {
            return Err("Invalid background media file".into());
        }
    }
    Ok(value)
}

/// Device media file names: bounded, LCD stream suffix, no path separators or control characters.
pub fn is_valid_media_name(name: &str) -> bool {
    name.len() <= 255
        && name.ends_with(".mp4.h264_2240x1080")
        && !name
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
}

pub fn atomic_write(path: &Path, content: &str) -> Result<(), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temporary = path.with_file_name(format!(
        ".lumien-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|e| format!("Cannot create layout file: {e}"))?;
    let result = (|| {
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|e| format!("Could not save layout; previous file preserved: {e}"))
}

pub fn save_layout_to_path(
    config_dir: &Path,
    store: &LayoutStore,
    content: &str,
    path: PathBuf,
    overwrite_existing: bool,
) -> Result<String, String> {
    let value = validate(content)?;
    if is_reserved_app_file(config_dir, &path) {
        return Err("This filename is used by Lumien settings".into());
    }
    if overwrite_existing && !store.contains(&path)? {
        return Err("Choose a saved layout before overwriting it".into());
    }
    let output = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    // R2-07: Enforce MAX_BYTES on the exact pretty-printed bytes that will be written and reopened.
    if output.len() > MAX_BYTES {
        return Err("Layout exceeds 15 MB".into());
    }
    atomic_write(&path, &output)?;
    register(config_dir, store, &path)?;
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overwrite_is_complete_and_failure_preserves_old_file() {
        let root = std::env::temp_dir().join(format!("lumien-layout-files-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("layout.json");
        fs::write(&path, "original").unwrap();
        atomic_write(&path, "replacement").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "replacement");
        assert!(atomic_write(&root, "cannot replace directory").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "replacement");
        assert!(validate("{bad").is_err());
        assert!(
            validate(r#"{"version":1,"width":2240,"height":1080,"name":"old","widgets":[]}"#)
                .is_err()
        );
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn recent_layout_reads_current_file_and_reports_missing_or_invalid_files() {
        let root =
            std::env::temp_dir().join(format!("lumien-recent-layout-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let config = root.join("recent-layout.json");
        let layout = root.join("dashboard.json");
        assert!(read_recent(&config).unwrap().is_none());
        let content =
            r#"{"version":2,"width":2240,"height":1080,"name":"Remember me","widgets":[]}"#;
        fs::write(&layout, content).unwrap();
        atomic_write(&config, &serde_json::to_string(&layout).unwrap()).unwrap();
        let restored = read_recent(&config).unwrap().unwrap();
        assert_eq!(restored.path, layout.to_string_lossy());
        assert_eq!(restored.content, content);
        fs::write(&layout, "invalid").unwrap();
        assert!(read_recent(&config).is_err());
        fs::remove_file(&layout).unwrap();
        assert!(read_recent(&config).is_err());
        fs::remove_file(config).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn save_as_rejects_lumien_settings_filenames_inside_config_dir_only() {
        let root = std::env::temp_dir().join(format!("lumien-reserved-names-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let config_dir = root.join("config");
        let presets_dir = config_dir.join("presets");
        let other_dir = root.join("layouts");
        // R2-09: Create config_dir and config_dir/presets BEFORE negative assertions so the test
        // cannot pass due to missing-parent I/O errors.
        fs::create_dir_all(&presets_dir).unwrap();
        fs::create_dir_all(&other_dir).unwrap();
        let store = LayoutStore::default();
        let content =
            r#"{"version":2,"width":2240,"height":1080,"name":"Test","widgets":[]}"#;

        // Fresh (not yet existing) reserved names inside config_dir must fail with the exact guard error.
        for name in [
            "layout-catalog.json",
            "recent-layout.json",
            "RECENT-LAYOUT.JSON",
            "native-preferences-v1.json",
            "monitor-power-restore",
        ] {
            let target = config_dir.join(name);
            let err = save_layout_to_path(&config_dir, &store, content, target.clone(), false)
                .unwrap_err();
            assert_eq!(err, "This filename is used by Lumien settings", "name={name}");
            assert!(!target.exists(), "reserved target must not be written");
            assert!(!store.contains(&target).unwrap(), "reserved target must not be registered");
        }

        // Pre-existing sentinel metadata files inside config_dir and presets/ must stay intact.
        for target in [
            config_dir.join("recent-layout.json"),
            config_dir.join("layout-catalog.json"),
            presets_dir.join("catalog.json"),
            presets_dir.join("active_preset.txt"),
        ] {
            fs::write(&target, b"sentinel").unwrap();
            let err = save_layout_to_path(&config_dir, &store, content, target.clone(), false)
                .unwrap_err();
            assert_eq!(err, "This filename is used by Lumien settings");
            assert_eq!(fs::read(&target).unwrap(), b"sentinel");
            assert!(!store.contains(&target).unwrap());
            fs::remove_file(&target).unwrap();
        }

        // Ordinary filename in config_dir succeeds.
        let normal = config_dir.join("my-layout.json");
        let saved = save_layout_to_path(&config_dir, &store, content, normal.clone(), false).unwrap();
        assert_eq!(PathBuf::from(&saved), normal);

        // Reserved basename outside config_dir remains valid.
        let outside = other_dir.join("recent-layout.json");
        assert!(save_layout_to_path(&config_dir, &store, content, outside.clone(), false).is_ok());
        assert!(read_layout(&outside).is_ok());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn r2_07_compact_json_expanding_past_15mb_on_pretty_print_is_rejected_preserving_old_file() {
        let root = std::env::temp_dir().join(format!("lumien-pretty-cap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let config_dir = root.join("config");
        fs::create_dir_all(&config_dir).unwrap();
        let store = LayoutStore::default();
        let target = config_dir.join("existing.lumien.json");
        fs::write(&target, "previous-good-file").unwrap();
        store.insert(target.clone()).unwrap();

        // Compact JSON just under 15 MB whose pretty-printed whitespace pushes it past 15 MB.
        let blob = "x".repeat(MAX_BYTES - 120);
        let compact = format!(
            r#"{{"version":2,"width":2240,"height":1080,"name":"Big","widgets":[],"a":1,"b":2,"c":3,"d":4,"e":5,"blob":"{blob}"}}"#
        );
        assert!(compact.len() < MAX_BYTES, "input must be under 15 MB compact");

        let err = save_layout_to_path(&config_dir, &store, &compact, target.clone(), true)
            .unwrap_err();
        assert_eq!(err, "Layout exceeds 15 MB");
        assert_eq!(fs::read_to_string(&target).unwrap(), "previous-good-file");

        let _ = fs::remove_dir_all(&root);
    }
}
