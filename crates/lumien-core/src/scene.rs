//! Transport-independent Scene v2 document model, validation, and widget defaults.

use lumien_telemetry::{format_metric, is_network};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const CANVAS_WIDTH: i64 = 2240;
pub const CANVAS_HEIGHT: i64 = 1080;
pub const DIVISION_X: i64 = 1120;
pub const BEND_RANGE: [i64; 2] = [1060, 1180];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WidgetKind {
    #[serde(rename = "Metric value")]
    MetricValue,
    #[serde(rename = "Text")]
    Text,
    #[serde(rename = "Disk usage")]
    DiskUsage,
    #[serde(rename = "CPU history")]
    CpuHistory,
    #[serde(rename = "GPU history")]
    GpuHistory,
    #[serde(rename = "Memory bar")]
    MemoryBar,
}

impl WidgetKind {
    pub const ALL: [WidgetKind; 6] = [
        WidgetKind::MetricValue,
        WidgetKind::Text,
        WidgetKind::DiskUsage,
        WidgetKind::CpuHistory,
        WidgetKind::GpuHistory,
        WidgetKind::MemoryBar,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::MetricValue => "Metric value",
            Self::Text => "Text",
            Self::DiskUsage => "Disk usage",
            Self::CpuHistory => "CPU history",
            Self::GpuHistory => "GPU history",
            Self::MemoryBar => "Memory bar",
        }
    }

    pub fn tile_title(self) -> &'static str {
        match self {
            Self::MetricValue => "Live metric",
            _ => self.label(),
        }
    }

    pub fn tile_subtitle(self) -> &'static str {
        match self {
            Self::MetricValue => "Sensor reading",
            Self::Text => "Title or label",
            Self::DiskUsage => "Drive space and fill bar",
            Self::CpuHistory | Self::GpuHistory => "Recent load",
            Self::MemoryBar => "Used RAM",
        }
    }

    pub fn history_key(self) -> Option<&'static str> {
        match self {
            Self::CpuHistory => Some("cpu_load"),
            Self::GpuHistory => Some("gpu_load"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SensorOption {
    pub name: &'static str,
    pub binding: &'static str,
    pub text: &'static str,
    pub key: &'static str,
}

pub const SENSORS: [SensorOption; 7] = [
    SensorOption { name: "CPU Load", binding: "CPU load", text: "CPU LOAD", key: "cpu_load" },
    SensorOption { name: "CPU Temp", binding: "CPU temperature", text: "CPU TEMP", key: "cpu_temp" },
    SensorOption { name: "GPU Load", binding: "GPU load", text: "GPU LOAD", key: "gpu_load" },
    SensorOption { name: "GPU Temp", binding: "GPU temperature", text: "GPU TEMP", key: "gpu_temp" },
    SensorOption { name: "Memory Usage", binding: "Memory usage", text: "MEMORY", key: "ram" },
    SensorOption { name: "Download Speed", binding: "Network download", text: "DOWNLOAD", key: "network_download" },
    SensorOption { name: "Upload Speed", binding: "Network upload", text: "UPLOAD", key: "network_upload" },
];

pub fn sensor_key_for_binding(binding: &str) -> Option<&'static str> {
    SENSORS.iter().find(|s| s.binding == binding).map(|s| s.key)
}

pub fn metric_max(binding: &str) -> f64 {
    if is_network(binding) {
        9_007_199_254_740_991.0
    } else {
        100.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontFamilyOption {
    pub id: &'static str,
    pub name: &'static str,
}

pub const FONT_FAMILIES: [FontFamilyOption; 5] = [
    FontFamilyOption { id: "roboto", name: "Roboto" },
    FontFamilyOption { id: "roboto-black", name: "Roboto Black (Heavy Bold)" },
    FontFamilyOption { id: "orbitron", name: "Orbitron" },
    FontFamilyOption { id: "bitcount-single", name: "Bitcount Single" },
    FontFamilyOption { id: "rubik-glitch", name: "Rubik Glitch" },
];

pub fn is_single_weight_font(family: &str) -> bool {
    matches!(
        family.to_ascii_lowercase().as_str(),
        "orbitron" | "bitcount-single" | "rubik-glitch"
    )
}

pub fn resolve_device_font(family: &str, bold: bool, italic: bool) -> String {
    match family.to_ascii_lowercase().as_str() {
        "orbitron" => "Orbitron-Regular".to_string(),
        "bitcount-single" | "bitcount" => "BitcountSingle-Regular".to_string(),
        "rubik-glitch" | "rubik" => "RubikGlitch-Regular".to_string(),
        "roboto-black" => {
            if italic {
                "roboto-blackitalic".to_string()
            } else {
                "roboto-black".to_string()
            }
        }
        _ => match (bold, italic) {
            (true, true) => "roboto-bolditalic".to_string(),
            (true, false) => "roboto-bold".to_string(),
            (false, true) => "roboto-italic".to_string(),
            (false, false) => "roboto-regular".to_string(),
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SolidSwatch {
    pub name: &'static str,
    pub hex: &'static str,
    pub note: &'static str,
}

pub const SOLID_SWATCHES: [SolidSwatch; 16] = [
    SolidSwatch { name: "Pure Black", hex: "#000000", note: "AMOLED Off" },
    SolidSwatch { name: "Charcoal", hex: "#0c151d", note: "Lumien Slate" },
    SolidSwatch { name: "Surface", hex: "#18262e", note: "Widget Deep" },
    SolidSwatch { name: "Cyber Navy", hex: "#0a192f", note: "Dark Blue" },
    SolidSwatch { name: "Emerald", hex: "#062826", note: "Deep Green" },
    SolidSwatch { name: "Indigo", hex: "#1f1638", note: "Cyber Purple" },
    SolidSwatch { name: "Burgundy", hex: "#2b0b18", note: "Deep Red" },
    SolidSwatch { name: "Pure White", hex: "#ffffff", note: "Bright Light" },
    SolidSwatch { name: "Red", hex: "#ef4444", note: "Warm red" },
    SolidSwatch { name: "Orange", hex: "#f97316", note: "Orange" },
    SolidSwatch { name: "Gold", hex: "#eab308", note: "Golden yellow" },
    SolidSwatch { name: "Green", hex: "#22c55e", note: "Fresh green" },
    SolidSwatch { name: "Cyan", hex: "#06b6d4", note: "Cyan blue" },
    SolidSwatch { name: "Blue", hex: "#3b82f6", note: "Bright blue" },
    SolidSwatch { name: "Violet", hex: "#8b5cf6", note: "Violet" },
    SolidSwatch { name: "Pink", hex: "#ec4899", note: "Pink" },
];

pub const DISK_DEFAULT_DRIVE: &str = "C";
pub const DISK_DEFAULT_BAR_COLOR: &str = "#67e8d0";
pub const DISK_DEFAULT_TRACK_COLOR: &str = "#394650";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Widget {
    pub id: String,
    pub kind: WidgetKind,
    pub name: String,
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
    pub visible: bool,
    pub locked: bool,
    pub text: String,
    pub color: String,
    pub background: String,
    #[serde(rename = "fontSize")]
    pub font_size: i64,
    pub value: f64,
    pub binding: String,
    pub image: String,
    #[serde(default = "default_font_family", rename = "fontFamily", alias = "font_family")]
    pub font_family: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drive: Option<String>,
    #[serde(default, rename = "barColor", skip_serializing_if = "Option::is_none")]
    pub bar_color: Option<String>,
    #[serde(default, rename = "trackColor", skip_serializing_if = "Option::is_none")]
    pub track_color: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn default_font_family() -> String {
    "roboto".to_string()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub version: u32,
    pub name: String,
    pub width: i64,
    pub height: i64,
    pub widgets: Vec<Widget>,
    #[serde(default = "default_true")]
    pub grid: bool,
    #[serde(default)]
    pub snap: bool,
    #[serde(default = "default_true")]
    pub split: bool,
    #[serde(default = "default_true")]
    pub bend: bool,
    #[serde(default = "default_bg_type", rename = "bgType", alias = "bg_type")]
    pub bg_type: String,
    #[serde(default = "default_bg_color", rename = "bgColor", alias = "bg_color")]
    pub bg_color: String,
    #[serde(default, rename = "bgFile", skip_serializing_if = "Option::is_none")]
    pub bg_file: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn default_true() -> bool {
    true
}

fn default_bg_type() -> String {
    "preset".to_string()
}

fn default_bg_color() -> String {
    "#000000".to_string()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiskBarMetrics {
    pub gap: i64,
    pub size: i64,
    pub advance: f64,
    pub steps: usize,
    pub filled: usize,
}

pub fn disk_bar(w: &Widget, fraction: f64) -> DiskBarMetrics {
    let family = w.font_family.to_ascii_lowercase();
    let ratio = match family.as_str() {
        "orbitron" => 0.928,
        "bitcount-single" | "bitcount" => 0.600,
        "rubik-glitch" | "rubik" => 0.856,
        "roboto-black" => 0.90,
        _ if w.bold || w.italic => 0.90,
        _ => 0.873,
    };
    let gap = (w.height / 16).min(8);
    let max_h = (w.height - gap * 3) / 5;
    let max_w = (w.width as f64 / ratio).floor() as i64;
    let size = w.font_size.min(max_h).min(max_w).clamp(1, 300);
    let advance = size as f64 * ratio;
    let steps = (w.width as f64 / advance).floor().clamp(1.0, 500.0) as usize;
    let clamped = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = (steps as f64 * clamped).round() as usize;
    DiskBarMetrics {
        gap,
        size,
        advance,
        steps,
        filled,
    }
}

pub fn empty_scene() -> Scene {
    Scene {
        version: 2,
        name: "Untitled layout".to_string(),
        width: CANVAS_WIDTH,
        height: CANVAS_HEIGHT,
        widgets: Vec::new(),
        grid: true,
        snap: false,
        split: true,
        bend: true,
        bg_type: "preset".to_string(),
        bg_color: "#000000".to_string(),
        bg_file: None,
        extra: Map::new(),
    }
}

pub fn clamp_geometry(mut w: Widget) -> Widget {
    w.width = w.width.clamp(40, CANVAS_WIDTH);
    w.height = w.height.clamp(40, CANVAS_HEIGHT);
    w.x = w.x.clamp(0, CANVAS_WIDTH - w.width);
    w.y = w.y.clamp(0, CANVAS_HEIGHT - w.height);
    w
}

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptGenRandom(
        h_algorithm: *mut std::ffi::c_void,
        pb_buffer: *mut u8,
        cb_buffer: u32,
        dw_flags: u32,
    ) -> i32;
}

/// Generates an RFC 4122 v4 UUID using Windows `BCryptGenRandom` (BCRYPT_USE_SYSTEM_PREFERRED_RNG).
pub fn new_uuid_v4() -> String {
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x00000002;
    let mut b = [0u8; 16];
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), 16, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status != 0 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static FALLBACK: AtomicU64 = AtomicU64::new(1);
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let c = FALLBACK.fetch_add(1, Ordering::Relaxed);
        b[..8].copy_from_slice(&t.to_le_bytes());
        b[8..].copy_from_slice(&(c ^ (std::process::id() as u64)).to_le_bytes());
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

pub fn create_widget(kind: WidgetKind, x: i64, y: i64) -> Widget {
    let disk = kind == WidgetKind::DiskUsage;
    let memory_bar = kind == WidgetKind::MemoryBar;
    let history = kind.history_key();
    let w = Widget {
        id: new_uuid_v4(),
        kind,
        name: if disk || history.is_some() || memory_bar {
            kind.label().to_string()
        } else if kind == WidgetKind::Text {
            "Label Text".to_string()
        } else {
            "Metric Value".to_string()
        },
        x,
        y,
        width: if memory_bar {
            320
        } else if history.is_some() {
            840
        } else if disk || kind == WidgetKind::Text {
            600
        } else {
            440
        },
        height: if memory_bar {
            560
        } else if history.is_some() {
            100
        } else if disk {
            260
        } else if kind == WidgetKind::Text {
            120
        } else {
            220
        },
        visible: true,
        locked: false,
        text: if history.is_some() || disk || memory_bar {
            String::new()
        } else if kind == WidgetKind::Text {
            "SYSTEM OVERVIEW".to_string()
        } else {
            "CPU TEMP".to_string()
        },
        color: if memory_bar {
            "#67e8d0".to_string()
        } else {
            "#ffffff".to_string()
        },
        background: "#18262e".to_string(),
        font_size: if memory_bar {
            80
        } else if history.is_some() || disk {
            32
        } else if kind == WidgetKind::Text {
            42
        } else {
            64
        },
        value: if history.is_some() || disk || memory_bar {
            0.0
        } else {
            42.0
        },
        binding: if memory_bar {
            "Memory usage".to_string()
        } else if let Some(h) = history {
            if h == "cpu_load" {
                "CPU load".to_string()
            } else {
                "GPU load".to_string()
            }
        } else if disk {
            String::new()
        } else {
            "CPU temperature".to_string()
        },
        image: String::new(),
        font_family: "roboto".to_string(),
        bold: false,
        italic: false,
        drive: disk.then(|| DISK_DEFAULT_DRIVE.to_string()),
        bar_color: disk.then(|| DISK_DEFAULT_BAR_COLOR.to_string()),
        track_color: disk.then(|| DISK_DEFAULT_TRACK_COLOR.to_string()),
        extra: Map::new(),
    };
    clamp_geometry(w)
}

pub fn sample_scene() -> Scene {
    let mut title = create_widget(WidgetKind::Text, 100, 70);
    title.name = "Header".to_string();
    title.text = "PANORAMA SE MONITOR".to_string();
    title.width = 800;
    title.height = 100;
    title.font_size = 42;
    title.color = "#ffffff".to_string();

    let mut cpu_load = create_widget(WidgetKind::MetricValue, 100, 200);
    cpu_load.name = "CPU Load".to_string();
    cpu_load.text = "CPU LOAD".to_string();
    cpu_load.binding = "CPU load".to_string();
    cpu_load.width = 420;
    cpu_load.height = 220;
    cpu_load.value = 15.0;
    cpu_load.color = "#ffffff".to_string();

    let mut cpu_temp = create_widget(WidgetKind::MetricValue, 560, 200);
    cpu_temp.name = "CPU Temperature".to_string();
    cpu_temp.text = "CPU TEMP".to_string();
    cpu_temp.binding = "CPU temperature".to_string();
    cpu_temp.width = 420;
    cpu_temp.height = 220;
    cpu_temp.value = 42.0;
    cpu_temp.color = "#ffffff".to_string();

    let mut gpu_temp = create_widget(WidgetKind::MetricValue, 1240, 200);
    gpu_temp.name = "GPU Temperature".to_string();
    gpu_temp.text = "GPU TEMP".to_string();
    gpu_temp.binding = "GPU temperature".to_string();
    gpu_temp.width = 420;
    gpu_temp.height = 220;
    gpu_temp.value = 46.0;
    gpu_temp.color = "#ffffff".to_string();

    Scene {
        name: "System Overview".to_string(),
        widgets: vec![title, cpu_load, cpu_temp, gpu_temp],
        ..empty_scene()
    }
}

pub fn is_valid_hex_color(value: &str) -> bool {
    let Some(hex) = value.strip_prefix('#') else {
        return false;
    };
    hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn parse_hex_color(hex: &str) -> u32 {
    let clean = hex.trim_start_matches('#');
    u32::from_str_radix(clean, 16).unwrap_or(0xFFFFFF)
}

pub fn normalize_hex(hex: &str) -> String {
    let trimmed = hex.trim();
    let clean = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if clean.len() == 6 && clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        return format!("#{}", clean.to_ascii_lowercase());
    }
    if clean.len() == 3 && clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut out = String::with_capacity(7);
        out.push('#');
        for ch in clean.chars() {
            let lower = ch.to_ascii_lowercase();
            out.push(lower);
            out.push(lower);
        }
        return out;
    }
    "#000000".to_string()
}

pub fn is_library_video(filename: Option<&str>) -> bool {
    let Some(name) = filename else {
        return false;
    };
    let Some(stem) = name.strip_suffix(".mp4.h264_2240x1080") else {
        return false;
    };
    if let Some(id) = stem.strip_prefix("youtube_") {
        return id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    }
    stem.strip_prefix("local_")
        .is_some_and(|id| !id.is_empty() && id.len() <= 39 && id.bytes().all(|b| b.is_ascii_digit()))
}

pub fn with_background_file(mut layout: Scene, filename: &str) -> Scene {
    if let Some(stem) = filename.strip_suffix(".mp4.h264_2240x1080") {
        if let Some(hex) = stem.strip_prefix("solid_") {
            if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                layout.bg_type = "solid".to_string();
                layout.bg_color = format!("#{}", hex.to_ascii_lowercase());
                layout.bg_file = None;
                return layout;
            }
        }
    }
    layout.bg_type = "preset".to_string();
    layout.bg_file = Some(filename.to_string());
    layout
}

pub fn format_sensor_unit(binding: &str) -> &'static str {
    format_metric(binding, None).1
}

pub const MAX_SCENE_BYTES: usize = 15_000_000;

struct CountingWriter {
    written: usize,
    limit: usize,
}

impl std::io::Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.written = self.written.saturating_add(buf.len());
        if self.written > self.limit {
            return Err(std::io::Error::other("exceeds limit"));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Checks whether pretty-printed JSON fits within `MAX_SCENE_BYTES` without allocating the output.
pub fn check_scene_byte_limit(scene: &Scene) -> Result<usize, String> {
    check_scene_byte_limit_with(scene, MAX_SCENE_BYTES)
}

pub fn check_scene_byte_limit_with(scene: &Scene, limit: usize) -> Result<usize, String> {
    let mut counter = CountingWriter { written: 0, limit };
    serde_json::to_writer_pretty(&mut counter, scene).map_err(|_| {
        format!(
            "Layout exceeds {} MB save limit",
            MAX_SCENE_BYTES / 1_000_000
        )
    })?;
    Ok(counter.written)
}

/// Fast structural heap-byte estimate for undo/redo memory budgeting without serializing.
pub fn estimated_scene_bytes(scene: &Scene) -> usize {
    fn value_bytes(v: &Value) -> usize {
        match v {
            Value::Null | Value::Bool(_) | Value::Number(_) => 16,
            Value::String(s) => s.len() + 24,
            Value::Array(arr) => 24 + arr.iter().map(value_bytes).sum::<usize>(),
            Value::Object(map) => {
                24 + map
                    .iter()
                    .map(|(k, v)| k.len() + 24 + value_bytes(v))
                    .sum::<usize>()
            }
        }
    }
    let base = std::mem::size_of::<Scene>()
        + scene.name.len()
        + scene.bg_type.len()
        + scene.bg_color.len()
        + scene.bg_file.as_ref().map_or(0, String::len)
        + scene
            .extra
            .iter()
            .map(|(k, v)| k.len() + 24 + value_bytes(v))
            .sum::<usize>();
    let widgets: usize = scene
        .widgets
        .iter()
        .map(|w| {
            std::mem::size_of::<Widget>()
                + w.id.len()
                + w.name.len()
                + w.text.len()
                + w.color.len()
                + w.background.len()
                + w.binding.len()
                + w.image.len()
                + w.font_family.len()
                + w.drive.as_ref().map_or(0, String::len)
                + w.bar_color.as_ref().map_or(0, String::len)
                + w.track_color.as_ref().map_or(0, String::len)
                + w.extra
                    .iter()
                    .map(|(k, v)| k.len() + 24 + value_bytes(v))
                    .sum::<usize>()
        })
        .sum();
    base + widgets
}

/// Validates and parses Scene v2 JSON.
pub fn parse_scene(text: &str) -> Result<Scene, String> {
    if text.len() > MAX_SCENE_BYTES {
        return Err("Layout exceeds 15 MB".into());
    }
    let clean = text.trim_start_matches('\u{feff}');
    let mut raw: Value =
        serde_json::from_str(clean).map_err(|e| format!("Invalid layout JSON: {e}"))?;
    let obj = raw
        .as_object_mut()
        .ok_or_else(|| "Unsupported layout".to_string())?;

    let version = obj.get("version").and_then(|v| v.as_u64());
    let width = obj.get("width").and_then(|v| v.as_i64());
    let height = obj.get("height").and_then(|v| v.as_i64());
    let name_len = obj.get("name").and_then(|v| v.as_str()).map(|s| s.len());
    let widget_count = obj.get("widgets").and_then(|v| v.as_array()).map(|a| a.len());

    if version != Some(2)
        || width != Some(CANVAS_WIDTH)
        || height != Some(CANVAS_HEIGHT)
        || name_len.is_none_or(|len| len > 120)
        || widget_count.is_none_or(|len| len > 100)
    {
        return Err("Unsupported layout".into());
    }

    if !obj.get("grid").is_some_and(Value::is_boolean) {
        obj.insert("grid".into(), Value::Bool(true));
    }
    if !obj.get("snap").is_some_and(Value::is_boolean) {
        obj.insert("snap".into(), Value::Bool(false));
    }
    if !obj.get("split").is_some_and(Value::is_boolean) {
        let div = obj
            .get("division")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        obj.insert("split".into(), Value::Bool(div));
    }
    obj.remove("division");
    if !obj.get("bend").is_some_and(Value::is_boolean) {
        obj.insert("bend".into(), Value::Bool(true));
    }
    if obj.get("bgType").and_then(Value::as_str) != Some("solid") {
        obj.insert("bgType".into(), Value::String("preset".into()));
    }
    let bg_color = match obj.get("bgColor").and_then(Value::as_str) {
        Some(c) if is_valid_hex_color(c) => c.to_ascii_lowercase(),
        _ => "#000000".to_string(),
    };
    obj.insert("bgColor".into(), Value::String(bg_color));

    if let Some(bg_file) = obj.get("bgFile") {
        let valid = bg_file
            .as_str()
            .is_some_and(crate::layout_files::is_valid_media_name);
        if !valid {
            return Err("Invalid background media file".into());
        }
    }

    let widgets_val = obj
        .get_mut("widgets")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "Unsupported layout".to_string())?;

    let mut ids = std::collections::HashSet::with_capacity(widgets_val.len());
    for item in widgets_val.iter_mut() {
        let w = item
            .as_object_mut()
            .ok_or_else(|| "Invalid widget ID/type".to_string())?;
        let kind_str = w
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| "Invalid widget ID/type".to_string())?;
        let kind = match kind_str {
            "Metric value" => WidgetKind::MetricValue,
            "Text" => WidgetKind::Text,
            "Disk usage" => WidgetKind::DiskUsage,
            "CPU history" => WidgetKind::CpuHistory,
            "GPU history" => WidgetKind::GpuHistory,
            "Memory bar" => WidgetKind::MemoryBar,
            _ => return Err("Invalid widget ID/type".into()),
        };
        let id = w
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "Invalid widget ID/type".to_string())?
            .to_string();
        if !ids.insert(id) {
            return Err("Invalid widget ID/type".into());
        }
        if !w.get("fontFamily").is_some_and(Value::is_string) {
            w.insert("fontFamily".into(), Value::String("roboto".into()));
        }
        if !w.get("bold").is_some_and(Value::is_boolean) {
            w.insert("bold".into(), Value::Bool(false));
        }
        if !w.get("italic").is_some_and(Value::is_boolean) {
            w.insert("italic".into(), Value::Bool(false));
        }
        for k in ["x", "y", "width", "height", "fontSize", "value"] {
            if !w.get(k).and_then(Value::as_f64).is_some_and(f64::is_finite) {
                return Err("Invalid number".into());
            }
        }
        for k in [
            "name",
            "text",
            "binding",
            "image",
            "color",
            "background",
            "fontFamily",
        ] {
            if !w.get(k).is_some_and(Value::is_string) {
                return Err("Invalid text".into());
            }
        }
        if kind == WidgetKind::DiskUsage {
            let drive = match w.get("drive") {
                None => DISK_DEFAULT_DRIVE.to_string(),
                Some(v) => {
                    let s = v
                        .as_str()
                        .ok_or_else(|| "Invalid disk drive letter".to_string())?;
                    if s.len() != 1 || !s.bytes().all(|b| b.is_ascii_alphabetic()) {
                        return Err("Invalid disk drive letter".into());
                    }
                    s.to_ascii_uppercase()
                }
            };
            w.insert("drive".into(), Value::String(drive));
            for (key, default) in [
                ("barColor", DISK_DEFAULT_BAR_COLOR),
                ("trackColor", DISK_DEFAULT_TRACK_COLOR),
            ] {
                match w.get(key) {
                    None => {
                        w.insert(key.into(), Value::String(default.into()));
                    }
                    Some(v) => {
                        if !v.as_str().is_some_and(is_valid_hex_color) {
                            return Err("Invalid disk bar color".into());
                        }
                    }
                }
            }
            let text_val = w.get("text").and_then(Value::as_str).unwrap_or("");
            if text_val.bytes().any(|b| !(0x20..=0x7e).contains(&b)) {
                return Err("Disk widget titles must use printable ASCII text.".into());
            }
        }
        let text_len = w["text"].as_str().unwrap().len();
        let w_name_len = w["name"].as_str().unwrap().len();
        let fam_len = w["fontFamily"].as_str().unwrap().len();
        let font_size = w["fontSize"].as_f64().unwrap();
        let value = w["value"].as_f64().unwrap();
        let binding = w["binding"].as_str().unwrap();
        if text_len > 500
            || w_name_len > 120
            || fam_len > 50
            || !(12.0..=200.0).contains(&font_size)
            || value < 0.0
            || value > metric_max(binding)
            || !w.get("visible").is_some_and(Value::is_boolean)
            || !w.get("locked").is_some_and(Value::is_boolean)
            || !w.get("bold").is_some_and(Value::is_boolean)
            || !w.get("italic").is_some_and(Value::is_boolean)
            || !is_valid_hex_color(w["color"].as_str().unwrap())
            || !is_valid_hex_color(w["background"].as_str().unwrap())
        {
            return Err("Invalid settings".into());
        }
        for k in ["x", "y", "width", "height", "fontSize"] {
            if !w[k].is_i64() && !w[k].is_u64() {
                let num = w[k].as_f64().unwrap();
                w.insert(k.into(), Value::from(num.round() as i64));
            }
        }
    }

    let scene: Scene =
        serde_json::from_value(raw).map_err(|e| format!("Invalid layout JSON: {e}"))?;
    for w in &scene.widgets {
        let g = clamp_geometry(w.clone());
        if (g.x, g.y, g.width, g.height) != (w.x, w.y, w.width, w.height) {
            return Err("Geometry outside canvas".into());
        }
    }
    Ok(scene)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_roundtrip_bounds_and_trust_boundary() {
        let s = sample_scene();
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(parse_scene(&json).unwrap(), s);

        // Whole-number floats (e.g. from JS/Python JSON serializers) must coerce cleanly to ints.
        let mut raw: serde_json::Value = serde_json::from_str(&json).unwrap();
        raw["widgets"][0]["width"] = serde_json::json!(420.0);
        raw["widgets"][0]["fontSize"] = serde_json::json!(48.0);
        let parsed = parse_scene(&raw.to_string()).unwrap();
        assert_eq!(parsed.widgets[0].width, 420);
        assert_eq!(parsed.widgets[0].font_size, 48);

        let mut moved = create_widget(WidgetKind::Text, 0, 0);
        moved.x = 9999;
        assert_eq!(clamp_geometry(moved).x, 1640);

        let mut dup = s.clone();
        dup.widgets.push(s.widgets[0].clone());
        assert!(parse_scene(&serde_json::to_string(&dup).unwrap()).is_err());

        let mut val: Value = serde_json::to_value(&s).unwrap();
        val["widgets"][0]["x"] = Value::Null;
        assert!(parse_scene(&val.to_string()).is_err());
    }

    #[test]
    fn sample_layout_is_100_percent_hardware_supported() {
        let s = sample_scene();
        for w in &s.widgets {
            assert!(matches!(w.kind, WidgetKind::MetricValue | WidgetKind::Text));
            assert!(w.x + w.width <= CANVAS_WIDTH);
            assert!(w.y + w.height <= CANVAS_HEIGHT);
        }
    }

    #[test]
    fn bom_is_stripped_on_parse() {
        let s = sample_scene();
        let saved = serde_json::to_string(&s).unwrap();
        assert_eq!(parse_scene(&format!("\u{feff}{saved}")).unwrap(), s);
    }

    #[test]
    fn network_byte_rates_persist_above_percentage_limits() {
        let mut s = empty_scene();
        let mut w = create_widget(WidgetKind::MetricValue, 100, 100);
        w.binding = "Network download".to_string();
        w.value = 1_250_000.5;
        s.widgets.push(w);
        assert_eq!(
            parse_scene(&serde_json::to_string(&s).unwrap()).unwrap(),
            s
        );
        let mut bad = s.clone();
        bad.widgets[0].value = -1.0;
        assert!(parse_scene(&serde_json::to_string(&bad).unwrap()).is_err());
        let mut bad_binding = s;
        bad_binding.widgets[0].binding = "CPU load".to_string();
        assert!(parse_scene(&serde_json::to_string(&bad_binding).unwrap()).is_err());
    }

    #[test]
    fn disk_card_settings_roundtrip_and_legacy_widgets_keep_shape() {
        let old = sample_scene();
        let mut disk = create_widget(WidgetKind::DiskUsage, 100, 100);
        disk.drive = Some("D".into());
        disk.bar_color = Some("#aabbcc".into());
        disk.track_color = Some("#203040".into());
        let mut scene = old.clone();
        scene.widgets.push(disk.clone());
        assert_eq!(parse_scene(&serde_json::to_string(&scene).unwrap()).unwrap(), scene);
        assert_eq!(parse_scene(&serde_json::to_string(&old).unwrap()).unwrap(), old);
        for (fraction, filled) in [(0.0, 0), (0.5, 11), (1.0, 21), (f64::NAN, 0)] {
            let res = disk_bar(&disk, fraction);
            assert_eq!(res.steps, 21);
            assert_eq!(res.filled, filled);
        }
        let mut bad = scene;
        bad.widgets.last_mut().unwrap().drive = Some("D:\\".into());
        assert!(parse_scene(&serde_json::to_string(&bad).unwrap())
            .unwrap_err()
            .contains("drive letter"));
    }

    #[test]
    fn cpu_and_gpu_history_widgets_save_geometry_and_bold() {
        let mut cpu = create_widget(WidgetKind::CpuHistory, 120, 240);
        let mut gpu = create_widget(WidgetKind::GpuHistory, 120, 360);
        cpu.bold = true;
        gpu.bold = true;
        let mut scene = empty_scene();
        scene.widgets = vec![cpu.clone(), gpu.clone()];
        assert_eq!(parse_scene(&serde_json::to_string(&scene).unwrap()).unwrap(), scene);
        assert_eq!(cpu.kind.history_key(), Some("cpu_load"));
        assert_eq!(gpu.kind.history_key(), Some("gpu_load"));
    }

    #[test]
    fn memory_bar_stays_bound_to_ram_and_roundtrips_vertical() {
        let widget = create_widget(WidgetKind::MemoryBar, 240, 120);
        let mut scene = empty_scene();
        scene.widgets.push(widget.clone());
        assert_eq!(widget.binding, "Memory usage");
        assert!(widget.height > widget.width);
        assert_eq!(parse_scene(&serde_json::to_string(&scene).unwrap()).unwrap(), scene);
    }

    #[test]
    fn font_family_and_styles_default_gracefully_and_persist() {
        let mut scene = empty_scene();
        let mut w = create_widget(WidgetKind::Text, 100, 100);
        w.font_family = "orbitron".into();
        w.bold = true;
        w.italic = true;
        scene.widgets.push(w);
        let rt = parse_scene(&serde_json::to_string(&scene).unwrap()).unwrap();
        assert_eq!(rt.widgets[0].font_family, "orbitron");
        assert!(rt.widgets[0].bold);
        assert!(rt.widgets[0].italic);

        let mut val: Value = serde_json::to_value(&scene).unwrap();
        let obj = val["widgets"][0].as_object_mut().unwrap();
        obj.remove("fontFamily");
        obj.remove("bold");
        obj.remove("italic");
        let parsed = parse_scene(&val.to_string()).unwrap();
        assert_eq!(parsed.widgets[0].font_family, "roboto");
        assert!(!parsed.widgets[0].bold);
        assert!(!parsed.widgets[0].italic);
    }

    #[test]
    fn snap_grid_split_bend_persist_and_default_gracefully() {
        let mut scene = empty_scene();
        scene.snap = true;
        scene.grid = false;
        scene.split = false;
        scene.bend = false;
        let rt = parse_scene(&serde_json::to_string(&scene).unwrap()).unwrap();
        assert!(rt.snap);
        assert!(!rt.grid);
        assert!(!rt.split);
        assert!(!rt.bend);

        let mut val: Value = serde_json::to_value(&scene).unwrap();
        let obj = val.as_object_mut().unwrap();
        obj.remove("snap");
        obj.remove("grid");
        obj.remove("split");
        obj.remove("bend");
        let parsed = parse_scene(&val.to_string()).unwrap();
        assert!(!parsed.snap);
        assert!(parsed.grid);
        assert!(parsed.split);
        assert!(parsed.bend);
    }

    #[test]
    fn solid_background_color_and_mode_persist_and_validate() {
        let mut scene = empty_scene();
        scene.bg_type = "solid".into();
        scene.bg_color = "#000000".into();
        let rt = parse_scene(&serde_json::to_string(&scene).unwrap()).unwrap();
        assert_eq!(rt.bg_type, "solid");
        assert_eq!(rt.bg_color, "#000000");

        scene.bg_color = "#1A2127".into();
        let custom = parse_scene(&serde_json::to_string(&scene).unwrap()).unwrap();
        assert_eq!(custom.bg_color, "#1a2127");

        scene.bg_color = "invalid-color".into();
        let fallback = parse_scene(&serde_json::to_string(&scene).unwrap()).unwrap();
        assert_eq!(fallback.bg_color, "#000000");

        let mut val: Value = serde_json::to_value(empty_scene()).unwrap();
        let obj = val.as_object_mut().unwrap();
        obj.remove("bgType");
        obj.remove("bgColor");
        let parsed = parse_scene(&val.to_string()).unwrap();
        assert_eq!(parsed.bg_type, "preset");
        assert_eq!(parsed.bg_color, "#000000");
    }

    #[test]
    fn lum_011_byte_limit_short_circuits_and_matches_pretty_size() {
        let mut scene = empty_scene();
        let mut w = create_widget(WidgetKind::Text, 100, 100);
        w.extra
            .insert("blob".into(), Value::String("x".repeat(1_000_000)));
        scene.widgets.push(w);

        let exact = serde_json::to_string_pretty(&scene).unwrap().len();
        assert_eq!(check_scene_byte_limit(&scene).unwrap(), exact);
        assert!(check_scene_byte_limit_with(&scene, exact).is_ok());
        assert!(check_scene_byte_limit_with(&scene, exact - 1).is_err());

        // 16 copies of a 1 MB extension exceed MAX_SCENE_BYTES (15 MB) despite < 100 widgets.
        let base = scene.widgets[0].clone();
        for i in 1..16 {
            let mut copy = base.clone();
            copy.id = format!("copy-{i}");
            scene.widgets.push(copy);
        }
        assert!(check_scene_byte_limit(&scene).is_err());
        assert!(estimated_scene_bytes(&scene) >= 16_000_000);
    }
}
