//! Complete Lumien GPUI desktop editor view, actions, async hardware orchestration, and inspector.

use crate::assets::ThumbnailCache;
use crate::canvas::{render_stage, CanvasGesture, StageProps};
use crate::preview::TelemetrySnapshot;
use crate::tray::{hide_hwnd, is_hwnd_active, show_hwnd};
use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::dialog::{DialogClose, DialogFooter};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Colorize as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    WindowExt as _,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    actions, div, img, px, rgb, AnyElement, App, Context, Entity, FocusHandle, Hsla, ImageSource,
    IntoElement, KeyBinding, MouseButton, MouseMoveEvent, PathPromptOptions, Pixels, Point, Render,
    SharedString, Subscription, Task, TestSupportExt as _, Window,
};
use lumien_core::history::{
    move_widgets, with_telemetry, History, StartupApply, StartupApplyGate,
};
use lumien_core::layout_files::{self, LayoutOption, LayoutStore};
use lumien_core::monitor_power;
use lumien_core::prefs::{load_prefs, save_prefs, BgSubtab, NativePrefs};
use lumien_core::presets::PresetItem;
use lumien_core::scene::{
    check_scene_byte_limit, clamp_geometry, create_widget, empty_scene, estimated_scene_bytes,
    format_sensor_unit, is_library_video, is_single_weight_font, is_valid_hex_color, metric_max,
    new_uuid_v4, normalize_hex, parse_hex_color, parse_scene, sample_scene,
    sensor_key_for_binding, with_background_file, Scene, Widget, WidgetKind, CANVAS_HEIGHT,
    CANVAS_WIDTH, DISK_DEFAULT_BAR_COLOR, DISK_DEFAULT_DRIVE, DISK_DEFAULT_TRACK_COLOR,
    FONT_FAMILIES, MAX_SCENE_BYTES, SENSORS, SOLID_SWATCHES,
};
use lumien_core::video_gallery::Video;
use lumien_core::worker::{self, Sensor};
use lumien_telemetry::is_network;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

actions!(
    lumien,
    [
        Save,
        SaveAs,
        NewLayout,
        Undo,
        Redo,
        Duplicate,
        DeleteSelected,
        ZoomIn,
        ZoomOut,
        ZoomFit,
        ClearSelection,
        NudgeLeft,
        NudgeRight,
        NudgeUp,
        NudgeDown,
        NudgeFastLeft,
        NudgeFastRight,
        NudgeFastUp,
        NudgeFastDown,
    ]
);

pub fn register_key_bindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-s", Save, Some("LumienEditor")),
        KeyBinding::new("ctrl-shift-s", SaveAs, Some("LumienEditor")),
        KeyBinding::new("ctrl-n", NewLayout, Some("LumienEditor")),
        KeyBinding::new("ctrl-z", Undo, Some("LumienCanvas")),
        KeyBinding::new("ctrl-shift-z", Redo, Some("LumienCanvas")),
        KeyBinding::new("ctrl-y", Redo, Some("LumienCanvas")),
        KeyBinding::new("ctrl-d", Duplicate, Some("LumienCanvas")),
        KeyBinding::new("ctrl-=", ZoomIn, Some("LumienCanvas")),
        KeyBinding::new("ctrl-+", ZoomIn, Some("LumienCanvas")),
        KeyBinding::new("ctrl--", ZoomOut, Some("LumienCanvas")),
        KeyBinding::new("ctrl-0", ZoomFit, Some("LumienCanvas")),
        KeyBinding::new("escape", ClearSelection, Some("LumienCanvas")),
        KeyBinding::new("delete", DeleteSelected, Some("LumienCanvas")),
        KeyBinding::new("backspace", DeleteSelected, Some("LumienCanvas")),
        KeyBinding::new("left", NudgeLeft, Some("LumienCanvas")),
        KeyBinding::new("right", NudgeRight, Some("LumienCanvas")),
        KeyBinding::new("up", NudgeUp, Some("LumienCanvas")),
        KeyBinding::new("down", NudgeDown, Some("LumienCanvas")),
        KeyBinding::new("shift-left", NudgeFastLeft, Some("LumienCanvas")),
        KeyBinding::new("shift-right", NudgeFastRight, Some("LumienCanvas")),
        KeyBinding::new("shift-up", NudgeFastUp, Some("LumienCanvas")),
        KeyBinding::new("shift-down", NudgeFastDown, Some("LumienCanvas")),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SidebarTab {
    Widgets,
    Background,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectChoice {
    pub value: String,
    pub label: String,
}

impl SelectItem for SelectChoice {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone().into()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

#[derive(Clone)]
pub struct EditorConfig {
    pub config_dir: PathBuf,
    pub enable_hardware: bool,
    pub hwnd: Option<isize>,
    pub on_quit_confirmed: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileOp {
    Idle,
    Opening,
    Saving,
}

#[derive(Clone)]
enum PendingDocAction {
    New,
    Open { scene: Box<Scene>, path: String },
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StatusTone {
    Ok,
    Error,
    Busy,
    Info,
}

fn tone_of(status: &str) -> StatusTone {
    let lower = status.to_ascii_lowercase();
    if status.ends_with('…') || status.ends_with("...") {
        StatusTone::Busy
    } else if [
        "fail",
        "error",
        "could not",
        "cannot",
        "invalid",
        "unsupported",
        "not supported",
        "cancelled",
        "unavailable",
        "limit",
    ]
    .iter()
    .any(|w| lower.contains(w))
    {
        StatusTone::Error
    } else if [
        "applied",
        "saved",
        "activated",
        "imported",
        "removed",
        "opened",
        "ready",
        "cleared",
        "reopened",
        "success",
    ]
    .iter()
    .any(|w| lower.contains(w))
    {
        StatusTone::Ok
    } else {
        StatusTone::Info
    }
}

fn hsla_from_hex(hex: &str) -> Hsla {
    Hsla::parse_hex(&normalize_hex(hex)).unwrap_or_else(|_| rgb(0x000000).into())
}

fn hex_from_hsla(color: Hsla) -> String {
    let hex = color.to_hex();
    let body = hex.strip_prefix('#').unwrap_or(&hex);
    let six = if body.len() >= 6 { &body[..6] } else { "000000" };
    format!("#{}", six.to_ascii_lowercase())
}

fn kind_icon(kind: WidgetKind, binding: &str) -> LucideIcon {
    match kind {
        WidgetKind::Text => LucideIcon::Type,
        WidgetKind::DiskUsage => LucideIcon::HardDrive,
        WidgetKind::MemoryBar => LucideIcon::MemoryStick,
        WidgetKind::CpuHistory => LucideIcon::Cpu,
        WidgetKind::GpuHistory => LucideIcon::Gauge,
        WidgetKind::MetricValue => sensor_icon(binding),
    }
}

fn sensor_icon(binding: &str) -> LucideIcon {
    match binding {
        "CPU load" => LucideIcon::Cpu,
        "CPU temperature" | "GPU temperature" => LucideIcon::Thermometer,
        "GPU load" => LucideIcon::Gauge,
        "Memory usage" => LucideIcon::MemoryStick,
        "Network download" => LucideIcon::Download,
        "Network upload" => LucideIcon::Upload,
        _ => LucideIcon::Gauge,
    }
}

#[derive(Clone, Copy)]
enum NumberKind {
    X,
    Y,
    Width,
    Height,
    FontSize,
    Value,
}

pub struct EditorView {
    config: EditorConfig,
    layout_store: Arc<LayoutStore>,
    history: History,
    saved_scene: Option<Arc<Scene>>,
    file_path: Option<PathBuf>,
    layouts: Vec<LayoutOption>,
    selected: HashSet<String>,

    active_tab: SidebarTab,
    bg_subtab: BgSubtab,
    solid_color: String,
    show_canvas_bg: bool,

    presets: Vec<PresetItem>,
    presets_loading: bool,
    importing_kanali: bool,
    active_preset_file: Option<String>,
    downloaded_videos: Vec<Video>,
    gallery_loading: bool,
    gallery_error: Option<String>,
    playing_video: Option<String>,

    device_connected: bool,
    device_message: String,
    brightness: Option<u8>,
    brightness_draft: Option<u8>,
    brightness_busy: bool,

    busy: bool,
    file_op: FileOp,
    pending_quit_after_save: bool,
    closing: bool,
    youtube_busy: bool,
    starting: bool,
    status: String,

    telemetry: TelemetrySnapshot,
    disk_drives: Vec<char>,
    startup_gate: StartupApplyGate,
    thumbs: ThumbnailCache,

    zoom: f32,
    fit: f32,
    pan: Point<f32>,
    pan_drag: Option<(Point<Pixels>, Point<f32>)>,
    gesture: Option<CanvasGesture>,

    editor_focus: FocusHandle,
    canvas_focus: FocusHandle,

    doc_name_input: Entity<InputState>,
    layout_select: Entity<SelectState<Vec<SelectChoice>>>,
    widget_name_input: Entity<InputState>,
    widget_text_input: Entity<InputState>,
    sensor_select: Entity<SelectState<Vec<SelectChoice>>>,
    drive_select: Entity<SelectState<Vec<SelectChoice>>>,
    font_select: Entity<SelectState<Vec<SelectChoice>>>,
    x_input: Entity<InputState>,
    y_input: Entity<InputState>,
    w_input: Entity<InputState>,
    h_input: Entity<InputState>,
    font_size_input: Entity<InputState>,
    value_input: Entity<InputState>,
    widget_color_picker: Entity<ColorPickerState>,
    bar_color_picker: Entity<ColorPickerState>,
    track_color_picker: Entity<ColorPickerState>,
    solid_color_picker: Entity<ColorPickerState>,
    hex_input: Entity<InputState>,
    youtube_url_input: Entity<InputState>,
    brightness_slider: Entity<SliderState>,

    rename_before: Option<Arc<Scene>>,
    edit_before: Option<(Arc<Scene>, String)>,
    color_commit_before: Option<Arc<Scene>>,
    color_commit_prefs: bool,
    color_commit_task: Option<Task<()>>,
    synced_inspector_key: Option<(String, usize)>,
    syncing_controls: bool,
    _subscriptions: Vec<Subscription>,
}

impl EditorView {
    pub fn new(config: EditorConfig, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prefs = load_prefs(&config.config_dir);
        let initial = sample_scene();

        let doc_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Layout name")
                .default_value(initial.name.clone())
        });
        let layout_select = cx.new(|cx| SelectState::new(Vec::<SelectChoice>::new(), None, window, cx));
        let widget_name_input = cx.new(|cx| InputState::new(window, cx));
        let widget_text_input = cx.new(|cx| InputState::new(window, cx));

        let sensor_items: Vec<SelectChoice> = SENSORS
            .iter()
            .map(|s| SelectChoice {
                value: s.binding.to_string(),
                label: format!("{} ({})", s.name, format_sensor_unit(s.binding)),
            })
            .collect();
        let sensor_select = cx.new(|cx| SelectState::new(sensor_items, None, window, cx));
        let drive_select = cx.new(|cx| {
            SelectState::new(
                vec![SelectChoice {
                    value: "C".into(),
                    label: "C:".into(),
                }],
                None,
                window,
                cx,
            )
        });
        let font_items: Vec<SelectChoice> = FONT_FAMILIES
            .iter()
            .map(|f| SelectChoice {
                value: f.id.to_string(),
                label: f.name.to_string(),
            })
            .collect();
        let font_select = cx.new(|cx| SelectState::new(font_items, None, window, cx));

        let x_input = cx.new(|cx| InputState::new(window, cx));
        let y_input = cx.new(|cx| InputState::new(window, cx));
        let w_input = cx.new(|cx| InputState::new(window, cx));
        let h_input = cx.new(|cx| InputState::new(window, cx));
        let font_size_input = cx.new(|cx| InputState::new(window, cx));
        let value_input = cx.new(|cx| InputState::new(window, cx));

        let widget_color_picker = cx.new(|cx| {
            ColorPickerState::new(window, cx).default_value(hsla_from_hex("#ffffff"))
        });
        let bar_color_picker = cx.new(|cx| {
            ColorPickerState::new(window, cx).default_value(hsla_from_hex(DISK_DEFAULT_BAR_COLOR))
        });
        let track_color_picker = cx.new(|cx| {
            ColorPickerState::new(window, cx).default_value(hsla_from_hex(DISK_DEFAULT_TRACK_COLOR))
        });
        let solid_color_picker = cx.new(|cx| {
            ColorPickerState::new(window, cx).default_value(hsla_from_hex(&prefs.lumien_solid_color))
        });
        let hex_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("#000000")
                .default_value(prefs.lumien_solid_color.to_ascii_uppercase())
        });
        let youtube_url_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://www.youtube.com/watch?v=...")
        });
        let brightness_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(50.0)
        });

        let mut subs = Vec::new();

        subs.push(cx.subscribe_in(&doc_name_input, window, |this, state, event, _, cx| {
            if this.syncing_controls || this.closing {
                return;
            }
            match event {
                InputEvent::Focus => {
                    this.rename_before = Some(this.history.scene.clone());
                }
                InputEvent::Change => {
                    let mut next = (*this.history.scene).clone();
                    next.name = state.read(cx).value().chars().take(120).collect();
                    if !this.check_scene_fits_limit(&next, false, cx) {
                        return;
                    }
                    this.history.preview(next);
                    cx.notify();
                }
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    if let Some(before) = this.rename_before.take() {
                        let scene = this.history.scene.clone();
                        this.history.commit(scene, Some(before));
                        this.cancel_startup_if_edited();
                        cx.notify();
                    }
                }
            }
        }));

        subs.push(cx.subscribe_in(&layout_select, window, |this, _, event: &SelectEvent<Vec<SelectChoice>>, window, cx| {
            if this.syncing_controls {
                return;
            }
            if let SelectEvent::Confirm(Some(path)) = event {
                if !path.is_empty() {
                    this.select_layout(path.clone(), window, cx);
                }
            }
        }));

        subs.push(cx.subscribe_in(&widget_name_input, window, |this, state, event, _, cx| {
            if this.syncing_controls {
                return;
            }
            match event {
                InputEvent::Focus => this.begin_widget_edit(),
                InputEvent::Change => {
                    let v: String = state.read(cx).value().chars().take(120).collect();
                    this.preview_widget_edit(|w| w.name = v.clone(), cx);
                }
                InputEvent::Blur | InputEvent::PressEnter { .. } => this.end_widget_edit(None::<fn(&mut Widget)>, cx),
            }
        }));

        subs.push(cx.subscribe_in(&widget_text_input, window, |this, state, event, window, cx| {
            if this.syncing_controls {
                return;
            }
            match event {
                InputEvent::Focus => this.begin_widget_edit(),
                InputEvent::Change => {
                    let raw = state.read(cx).value().to_string();
                    let is_disk = this.single_selected().is_some_and(|w| w.kind == WidgetKind::DiskUsage);
                    let clean: String = if is_disk {
                        raw.bytes()
                            .filter(|b| (0x20..=0x7e).contains(b))
                            .take(500)
                            .map(char::from)
                            .collect()
                    } else {
                        raw.chars().take(500).collect()
                    };
                    if clean != raw {
                        this.syncing_controls = true;
                        state.update(cx, |s, cx| s.set_value(clean.clone(), window, cx));
                        this.syncing_controls = false;
                    }
                    this.preview_widget_edit(|w| w.text = clean.clone(), cx);
                }
                InputEvent::Blur | InputEvent::PressEnter { .. } => this.end_widget_edit(None::<fn(&mut Widget)>, cx),
            }
        }));

        for (input, kind) in [
            (&x_input, NumberKind::X),
            (&y_input, NumberKind::Y),
            (&w_input, NumberKind::Width),
            (&h_input, NumberKind::Height),
            (&font_size_input, NumberKind::FontSize),
            (&value_input, NumberKind::Value),
        ] {
            subs.push(cx.subscribe_in(input, window, move |this, state, event, window, cx| {
                if this.syncing_controls {
                    return;
                }
                match event {
                    InputEvent::Focus => this.begin_widget_edit(),
                    InputEvent::Change => {
                        let raw = state.read(cx).value();
                        if let Some(val) = this.parse_number_in_range(&raw, kind) {
                            this.preview_widget_edit(|w| Self::apply_number(w, kind, val), cx);
                        }
                    }
                    InputEvent::Blur | InputEvent::PressEnter { .. } => {
                        let raw = state.read(cx).value();
                        let clamped = this.parse_number_clamped(&raw, kind);
                        this.end_widget_edit(
                            clamped.map(|val| move |w: &mut Widget| Self::apply_number(w, kind, val)),
                            cx,
                        );
                        this.sync_inspector_from_selection(window, cx);
                    }
                }
            }));
        }

        subs.push(cx.subscribe_in(&sensor_select, window, |this, _, event: &SelectEvent<Vec<SelectChoice>>, window, cx| {
            if this.syncing_controls {
                return;
            }
            if let SelectEvent::Confirm(Some(binding)) = event {
                let binding = binding.clone();
                this.patch_selected(
                    |w| {
                        w.binding = binding.clone();
                        w.text = binding.to_ascii_uppercase();
                        w.value = w.value.min(metric_max(&binding));
                    },
                    window,
                    cx,
                );
            }
        }));

        subs.push(cx.subscribe_in(&drive_select, window, |this, _, event: &SelectEvent<Vec<SelectChoice>>, window, cx| {
            if this.syncing_controls {
                return;
            }
            if let SelectEvent::Confirm(Some(drive)) = event {
                let drive = drive.clone();
                this.patch_selected(|w| w.drive = Some(drive.clone()), window, cx);
            }
        }));

        subs.push(cx.subscribe_in(&font_select, window, |this, _, event: &SelectEvent<Vec<SelectChoice>>, window, cx| {
            if this.syncing_controls {
                return;
            }
            if let SelectEvent::Confirm(Some(family)) = event {
                let family = family.clone();
                this.patch_selected(|w| w.font_family = family.clone(), window, cx);
            }
        }));

        subs.push(cx.subscribe_in(&widget_color_picker, window, |this, _, event: &ColorPickerEvent, window, cx| {
            if this.syncing_controls {
                return;
            }
            if let ColorPickerEvent::Change(Some(color)) = event {
                let hex = hex_from_hsla(*color);
                this.preview_selected_color_change(|w| w.color = hex.clone(), window, cx);
            }
        }));

        subs.push(cx.subscribe_in(&bar_color_picker, window, |this, _, event: &ColorPickerEvent, window, cx| {
            if this.syncing_controls {
                return;
            }
            if let ColorPickerEvent::Change(Some(color)) = event {
                let hex = hex_from_hsla(*color);
                this.preview_selected_color_change(|w| w.bar_color = Some(hex.clone()), window, cx);
            }
        }));

        subs.push(cx.subscribe_in(&track_color_picker, window, |this, _, event: &ColorPickerEvent, window, cx| {
            if this.syncing_controls {
                return;
            }
            if let ColorPickerEvent::Change(Some(color)) = event {
                let hex = hex_from_hsla(*color);
                this.preview_selected_color_change(|w| w.track_color = Some(hex.clone()), window, cx);
            }
        }));

        subs.push(cx.subscribe_in(&solid_color_picker, window, |this, _, event: &ColorPickerEvent, window, cx| {
            if this.syncing_controls {
                return;
            }
            if let ColorPickerEvent::Change(Some(color)) = event {
                let hex = hex_from_hsla(*color);
                this.preview_solid_color_change(&hex, window, cx);
            }
        }));

        subs.push(cx.subscribe_in(&hex_input, window, |this, state, event, window, cx| {
            if this.syncing_controls {
                return;
            }
            match event {
                InputEvent::Change => {
                    let raw = state.read(cx).value().to_string();
                    let prefixed = if raw.starts_with('#') {
                        raw.clone()
                    } else {
                        format!("#{raw}")
                    };
                    if is_valid_hex_color(&prefixed) {
                        this.select_solid_color(&prefixed.to_ascii_lowercase(), false, window, cx);
                    }
                }
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    this.syncing_controls = true;
                    let upper = this.solid_color.to_ascii_uppercase();
                    state.update(cx, |s, cx| s.set_value(upper, window, cx));
                    this.syncing_controls = false;
                }
                _ => {}
            }
        }));

        subs.push(cx.subscribe(&brightness_slider, |this, _, event: &SliderEvent, cx| {
            if this.syncing_controls {
                return;
            }
            if let SliderEvent::Change(val) = event {
                this.brightness_draft = Some(val.start().round().clamp(0.0, 100.0) as u8);
                cx.notify();
            }
        }));

        let enable_hw = config.enable_hardware;
        let mut view = Self {
            config,
            layout_store: Arc::new(LayoutStore::default()),
            history: History::new(initial),
            saved_scene: None,
            file_path: None,
            layouts: Vec::new(),
            selected: HashSet::new(),
            active_tab: SidebarTab::Widgets,
            bg_subtab: prefs.lumien_bg_subtab,
            solid_color: prefs.lumien_solid_color,
            show_canvas_bg: true,
            presets: Vec::new(),
            presets_loading: enable_hw,
            importing_kanali: false,
            active_preset_file: None,
            downloaded_videos: Vec::new(),
            gallery_loading: false,
            gallery_error: None,
            playing_video: None,
            device_connected: false,
            device_message: if enable_hw {
                "Checking device status...".into()
            } else {
                "Disconnected (Offline mode)".into()
            },
            brightness: None,
            brightness_draft: None,
            brightness_busy: false,
            busy: false,
            file_op: FileOp::Idle,
            pending_quit_after_save: false,
            closing: false,
            youtube_busy: false,
            starting: enable_hw,
            status: "Ready".into(),
            telemetry: TelemetrySnapshot::default(),
            disk_drives: vec!['C'],
            startup_gate: StartupApplyGate::default(),
            thumbs: ThumbnailCache::default(),
            zoom: 1.0,
            fit: 0.4,
            pan: Point::default(),
            pan_drag: None,
            gesture: None,
            editor_focus: cx.focus_handle(),
            canvas_focus: cx.focus_handle(),
            doc_name_input,
            layout_select,
            widget_name_input,
            widget_text_input,
            sensor_select,
            drive_select,
            font_select,
            x_input,
            y_input,
            w_input,
            h_input,
            font_size_input,
            value_input,
            widget_color_picker,
            bar_color_picker,
            track_color_picker,
            solid_color_picker,
            hex_input,
            youtube_url_input,
            brightness_slider,
            rename_before: None,
            edit_before: None,
            color_commit_before: None,
            color_commit_prefs: false,
            color_commit_task: None,
            synced_inspector_key: None,
            syncing_controls: false,
            _subscriptions: subs,
        };

        if enable_hw {
            view.start_background_loops(window, cx);
        } else {
            view.set_presets(lumien_core::presets::get_builtin_presets());
            if let Ok(layouts) = layout_files::list_layouts(&view.config.config_dir, &view.layout_store) {
                view.layouts = layouts;
                view.sync_layout_select(window, cx);
            }
        }
        view
    }

    pub fn scene(&self) -> &Scene {
        &self.history.scene
    }

    pub fn is_closing(&self) -> bool {
        self.closing
    }

    fn file_busy(&self) -> bool {
        self.file_op != FileOp::Idle
    }

    /// Enforces the 15 MB serialized JSON ceiling on growing edits without taxing normal scenes (R2-07).
    fn check_scene_fits_limit(&mut self, candidate: &Scene, exact: bool, cx: &mut Context<Self>) -> bool {
        if exact || estimated_scene_bytes(candidate) >= MAX_SCENE_BYTES / 3 {
            if let Err(err) = check_scene_byte_limit(candidate) {
                self.status = err;
                cx.notify();
                return false;
            }
        }
        true
    }

    pub fn is_dirty(&self) -> bool {
        if self.starting {
            return false;
        }
        match self.saved_scene.as_ref() {
            Some(saved) => !Arc::ptr_eq(saved, &self.history.scene) && **saved != *self.history.scene,
            None => true,
        }
    }

    fn set_presets(&mut self, mut presets: Vec<PresetItem>) {
        for p in &mut presets {
            let _ = self.thumbs.get_or_insert(&p.file_name, &p.thumbnail);
            p.thumbnail = String::new();
        }
        self.presets = presets;
    }

    fn set_downloaded_videos(&mut self, mut videos: Vec<Video>) {
        for v in &mut videos {
            let _ = self.thumbs.get_or_insert(&v.id, &v.thumbnail);
            v.thumbnail = String::new();
        }
        self.downloaded_videos = videos;
    }

    fn refresh_disk_drives(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let drives = cx
                .background_executor()
                .spawn(async { worker::list_disk_drives() })
                .await;
            if drives.is_empty() {
                return;
            }
            let _ = cx.update(|window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        if this.disk_drives == drives {
                            return;
                        }
                        this.disk_drives = drives;
                        if let Some(w) = this.single_selected() {
                            if w.kind == WidgetKind::DiskUsage {
                                let current = w.drive.as_deref().unwrap_or(DISK_DEFAULT_DRIVE).to_string();
                                let items = build_drive_choices(&this.disk_drives, &current);
                                this.syncing_controls = true;
                                this.drive_select.update(cx, |s, cx| {
                                    s.set_items(items, window, cx);
                                    s.set_selected_value(&current, window, cx);
                                });
                                this.syncing_controls = false;
                                cx.notify();
                            }
                        }
                    });
                }
            });
        })
        .detach();
    }

    pub fn status_text(&self) -> &str {
        &self.status
    }

    pub fn solid_color(&self) -> &str {
        &self.solid_color
    }

    pub fn selected_ids(&self) -> &HashSet<String> {
        &self.selected
    }

    pub fn set_telemetry_snapshot(&mut self, snapshot: TelemetrySnapshot, cx: &mut Context<Self>) {
        self.telemetry = snapshot;
        cx.notify();
    }

    pub fn apply_external_brightness(&mut self, value: u8, window: &mut Window, cx: &mut Context<Self>) {
        self.brightness = Some(value);
        self.brightness_draft = Some(value);
        self.syncing_controls = true;
        self.brightness_slider
            .update(cx, |s, cx| s.set_value(value as f32, window, cx));
        self.syncing_controls = false;
        cx.notify();
    }

    fn single_selected(&self) -> Option<&Widget> {
        if self.selected.len() != 1 {
            return None;
        }
        let id = self.selected.iter().next()?;
        self.history.scene.widgets.iter().find(|w| &w.id == id)
    }

    fn cancel_startup_if_edited(&mut self) {
        self.startup_gate.take(&self.history.scene, false);
    }

    fn persist_prefs(&self) {
        let prefs = NativePrefs {
            version: 1,
            lumien_bg_subtab: self.bg_subtab,
            lumien_solid_color: self.solid_color.clone(),
        };
        let _ = save_prefs(&self.config.config_dir, &prefs);
    }

    fn start_background_loops(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let config_dir = self.config.config_dir.clone();
        let store = Arc::clone(&self.layout_store);

        // Startup restore + preset load
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn({
                    let config_dir = config_dir.clone();
                    let store = Arc::clone(&store);
                    async move {
                        let restored = layout_files::restore_layout(&config_dir, &store);
                        let active_preset = worker::get_active_preset(&config_dir);
                        let layouts = layout_files::list_layouts(&config_dir, &store).unwrap_or_default();
                        let presets = worker::list_presets(&config_dir);
                        let drives = worker::list_disk_drives();
                        (restored, active_preset, layouts, presets, drives)
                    }
                })
                .await;

            let _ = cx.update(|window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        let (restored, active_preset, layouts, presets, drives) = result;
                        this.layouts = layouts;
                        this.set_presets(presets);
                        this.presets_loading = false;
                        if !drives.is_empty() {
                            this.disk_drives = drives;
                        }
                        this.sync_layout_select(window, cx);

                        match restored {
                            Ok(file) => {
                                if file.is_some() || active_preset.is_some() {
                                    let parsed = file.as_ref().map(|f| parse_scene(&f.content));
                                    match parsed {
                                        Some(Err(e)) => {
                                            this.status = format!("Could not reopen last layout: {e}");
                                        }
                                        _ => {
                                            let layout = match parsed {
                                                Some(Ok(scene)) => scene,
                                                _ => sample_scene(),
                                            };
                                            let next = if let Some(ref active) = active_preset {
                                                with_background_file(layout, active)
                                            } else {
                                                layout
                                            };
                                            if file.is_some()
                                                && next.widgets.iter().any(|w| {
                                                    w.visible
                                                        && w.kind == WidgetKind::MetricValue
                                                        && w.binding == "CPU temperature"
                                                })
                                            {
                                                cx.background_executor()
                                                    .spawn(async { worker::warm_cpu_temperature() })
                                                    .detach();
                                            }
                                            if let Some(f) = file {
                                                let path_str = f.path.clone();
                                                this.replace_document(next.clone(), Some(PathBuf::from(&path_str)), false, window, cx);
                                                this.status = format!("Reopened {path_str}");
                                                this.startup_gate.arm(next.clone());
                                            } else {
                                                this.history.replace(next.clone());
                                                this.sync_doc_name(window, cx);
                                                this.startup_gate.arm_background_only(next.clone());
                                            }
                                            if is_library_video(next.bg_file.as_deref()) && next.bg_type != "solid" {
                                                this.bg_subtab = BgSubtab::Video;
                                            } else if next.bg_type == "solid" {
                                                this.bg_subtab = BgSubtab::Solid;
                                                this.sync_solid_color_controls(&next.bg_color, false, window, cx);
                                            }
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                this.status = format!("Could not reopen last layout: {e}");
                            }
                        }
                        this.starting = false;
                        cx.notify();
                    });
                }
            });
        })
        .detach();

        // 3s Device status & startup apply + brightness read loop
        let weak_status = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let mut first = true;
            loop {
                if !first {
                    cx.background_executor().timer(Duration::from_secs(3)).await;
                }
                first = false;
                let Some(state) = cx
                    .update(|_, cx| {
                        weak_status.upgrade().map(|e| {
                            let r = e.read(cx);
                            let active = !r.config.hwnd.is_some_and(|h| !is_hwnd_active(h))
                                && monitor_power::state().on();
                            let needs_poll = active || (!r.starting && r.startup_gate.is_armed());
                            (needs_poll, r.brightness.is_none(), r.busy)
                        })
                    })
                    .ok()
                    .flatten()
                else {
                    break;
                };
                if !state.0 {
                    continue;
                }
                let (connected, msg) = cx
                    .background_executor()
                    .spawn(async { worker::device_connection_status() })
                    .await;

                let mut read_brightness_now = false;
                let mut startup_apply: Option<StartupApply> = None;
                let _ = cx.update(|_, cx| {
                    if let Some(view) = weak_status.upgrade() {
                        view.update(cx, |this, cx| {
                            let changed = this.device_connected != connected || this.device_message != msg;
                            this.device_connected = connected;
                            this.device_message = msg.clone();
                            if !connected {
                                this.brightness = None;
                                this.brightness_draft = None;
                            } else if this.brightness.is_none() && !this.busy && !this.brightness_busy {
                                read_brightness_now = true;
                            }
                            startup_apply = this.startup_gate.take(&this.history.scene, connected && !this.starting && !this.busy);
                            if changed {
                                cx.notify();
                            }
                        });
                    }
                });

                if let Some(pending) = startup_apply {
                    let _ = cx.update(|window, cx| {
                        if let Some(view) = weak_status.upgrade() {
                            view.update(cx, |this, cx| {
                                this.dispatch_apply_scene(
                                    pending.scene,
                                    false,
                                    pending.apply_widgets,
                                    window,
                                    cx,
                                );
                            });
                        }
                    });
                } else if read_brightness_now {
                    let level = cx
                        .background_executor()
                        .spawn(async { worker::get_display_brightness() })
                        .await;
                    if let Ok(level) = level {
                        let _ = cx.update(|window, cx| {
                            if let Some(view) = weak_status.upgrade() {
                                view.update(cx, |this, cx| {
                                    this.apply_external_brightness(level, window, cx);
                                });
                            }
                        });
                    }
                }
            }
        })
        .detach();

        // 1.5s Bound-only telemetry loop
        let weak_tel = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            loop {
                let query = cx
                    .update(|_, cx| {
                        weak_tel.upgrade().and_then(|e| {
                            let r = e.read(cx);
                            let active = !r.config.hwnd.is_some_and(|h| !is_hwnd_active(h))
                                && monitor_power::state().on();
                            if !active {
                                return None;
                            }
                            let mut keys = Vec::new();
                            let mut history_keys = Vec::new();
                            let mut drives = Vec::new();
                            for w in r.history.scene.widgets.iter().filter(|w| w.visible) {
                                if w.kind == WidgetKind::DiskUsage {
                                    let d = w.drive.as_deref().unwrap_or(DISK_DEFAULT_DRIVE).to_string();
                                    if !drives.contains(&d) {
                                        drives.push(d);
                                    }
                                    continue;
                                }
                                let key_opt = match w.kind {
                                    WidgetKind::MemoryBar => Some("ram"),
                                    WidgetKind::CpuHistory => {
                                        if let Some(s) = Sensor::from_key("cpu_load") {
                                            if !history_keys.contains(&s) {
                                                history_keys.push(s);
                                            }
                                        }
                                        Some("cpu_load")
                                    }
                                    WidgetKind::GpuHistory => {
                                        if let Some(s) = Sensor::from_key("gpu_load") {
                                            if !history_keys.contains(&s) {
                                                history_keys.push(s);
                                            }
                                        }
                                        Some("gpu_load")
                                    }
                                    WidgetKind::MetricValue => sensor_key_for_binding(&w.binding),
                                    WidgetKind::Text | WidgetKind::DiskUsage => None,
                                };
                                if let Some(k) = key_opt.and_then(Sensor::from_key) {
                                    if !keys.contains(&k) {
                                        keys.push(k);
                                    }
                                }
                            }
                            Some((keys, drives, history_keys))
                        })
                    })
                    .ok()
                    .flatten();

                if let Some((keys, drives, history_keys)) = query {
                    if !keys.is_empty() || !drives.is_empty() {
                        let result = cx
                            .background_executor()
                            .spawn(async move {
                                worker::get_telemetry(keys, Some(drives), Some(history_keys))
                            })
                            .await;
                        if let Ok(tel) = result {
                            let _ = cx.update(|_, cx| {
                                if let Some(view) = weak_tel.upgrade() {
                                    view.update(cx, |this, cx| {
                                        let mut snap = TelemetrySnapshot::default();
                                        for (k, v) in tel.readings {
                                            snap.readings.insert(k.as_key().to_string(), v);
                                        }
                                        snap.cpu_temp_status = tel.cpu_temp_status;
                                        for (d, r) in tel.disks {
                                            snap.disks.insert(d.to_string(), r);
                                        }
                                        for (k, h) in tel.histories {
                                            snap.histories.insert(k.as_key().to_string(), h);
                                        }
                                        if this.telemetry != snap {
                                            this.telemetry = snap;
                                            cx.notify();
                                        }
                                    });
                                }
                            });
                        }
                    }
                }
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
                    .await;
            }
        })
        .detach();
    }

    fn sync_doc_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.syncing_controls = true;
        let name = self.history.scene.name.clone();
        self.doc_name_input
            .update(cx, |s, cx| s.set_value(name, window, cx));
        self.syncing_controls = false;
    }

    fn sync_layout_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.syncing_controls = true;
        let mut items: Vec<SelectChoice> = self
            .layouts
            .iter()
            .map(|l| SelectChoice {
                value: l.path.clone(),
                label: l.name.clone(),
            })
            .collect();
        if items.is_empty() {
            items.push(SelectChoice {
                value: String::new(),
                label: "No saved layouts".into(),
            });
        }
        let current = self
            .file_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        self.layout_select.update(cx, |s, cx| {
            s.set_items(items, window, cx);
            if let Some(ref path) = current {
                s.set_selected_value(path, window, cx);
            } else {
                s.set_selected_index(None, window, cx);
            }
        });
        self.syncing_controls = false;
    }

    fn sync_inspector_from_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.single_selected().cloned() else {
            self.synced_inspector_key = None;
            return;
        };
        self.syncing_controls = true;
        self.widget_name_input
            .update(cx, |s, cx| s.set_value(w.name.clone(), window, cx));
        self.widget_text_input
            .update(cx, |s, cx| s.set_value(w.text.clone(), window, cx));
        self.x_input
            .update(cx, |s, cx| s.set_value(w.x.to_string(), window, cx));
        self.y_input
            .update(cx, |s, cx| s.set_value(w.y.to_string(), window, cx));
        self.w_input
            .update(cx, |s, cx| s.set_value(w.width.to_string(), window, cx));
        self.h_input
            .update(cx, |s, cx| s.set_value(w.height.to_string(), window, cx));
        self.font_size_input
            .update(cx, |s, cx| s.set_value(w.font_size.to_string(), window, cx));
        self.value_input
            .update(cx, |s, cx| s.set_value(w.value.to_string(), window, cx));
        self.sensor_select
            .update(cx, |s, cx| s.set_selected_value(&w.binding, window, cx));
        self.font_select
            .update(cx, |s, cx| s.set_selected_value(&w.font_family, window, cx));

        let current_drive = w.drive.as_deref().unwrap_or(DISK_DEFAULT_DRIVE).to_string();
        let drive_items = build_drive_choices(&self.disk_drives, &current_drive);
        self.drive_select.update(cx, |s, cx| {
            s.set_items(drive_items, window, cx);
            s.set_selected_value(&current_drive, window, cx);
        });
        if w.kind == WidgetKind::DiskUsage && self.config.enable_hardware {
            self.refresh_disk_drives(window, cx);
        }

        self.widget_color_picker
            .update(cx, |s, cx| s.set_value(hsla_from_hex(&w.color), window, cx));
        let bar_hex = w.bar_color.as_deref().unwrap_or(DISK_DEFAULT_BAR_COLOR);
        let track_hex = w.track_color.as_deref().unwrap_or(DISK_DEFAULT_TRACK_COLOR);
        self.bar_color_picker
            .update(cx, |s, cx| s.set_value(hsla_from_hex(bar_hex), window, cx));
        self.track_color_picker
            .update(cx, |s, cx| s.set_value(hsla_from_hex(track_hex), window, cx));

        self.synced_inspector_key = Some((w.id, self.history.past.len()));
        self.syncing_controls = false;
    }

    fn begin_widget_edit(&mut self) {
        if let Some(w) = self.single_selected() {
            if self.edit_before.is_none() {
                self.edit_before = Some((self.history.scene.clone(), w.id.clone()));
            }
        }
    }

    fn preview_widget_edit(&mut self, mutate: impl FnOnce(&mut Widget), cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let Some(w_id) = self.single_selected().map(|w| w.id.clone()) else {
            return;
        };
        if self.edit_before.is_none() {
            self.edit_before = Some((self.history.scene.clone(), w_id.clone()));
        }
        let target_id = self
            .edit_before
            .as_ref()
            .map(|(_, id)| id.clone())
            .unwrap_or(w_id);
        let next = self.map_widget(&self.history.scene, &target_id, mutate);
        if !self.check_scene_fits_limit(&next, false, cx) {
            return;
        }
        self.history.preview(next);
        cx.notify();
    }

    fn end_widget_edit(
        &mut self,
        final_mutate: Option<impl FnOnce(&mut Widget)>,
        cx: &mut Context<Self>,
    ) {
        if self.closing {
            self.edit_before = None;
            return;
        }
        let Some((before, id)) = self.edit_before.take() else {
            return;
        };
        if let Some(f) = final_mutate {
            let next = self.map_widget(&self.history.scene, &id, f);
            if !self.check_scene_fits_limit(&next, false, cx) {
                self.history.preview(before);
                cx.notify();
                return;
            }
            self.history.commit(next, Some(before));
        } else {
            let next = Arc::clone(&self.history.scene);
            self.history.commit(next, Some(before));
        }
        self.cancel_startup_if_edited();
        cx.notify();
    }

    fn map_widget(&self, base: &Scene, id: &str, mutate: impl FnOnce(&mut Widget)) -> Scene {
        let mut next = base.clone();
        let mut mutate = Some(mutate);
        for w in &mut next.widgets {
            if w.id == id {
                if let Some(f) = mutate.take() {
                    f(w);
                    *w = clamp_geometry(w.clone());
                }
            }
        }
        next
    }

    fn patch_selected(
        &mut self,
        mutate: impl FnOnce(&mut Widget),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.single_selected().map(|w| w.id.clone()) else {
            return;
        };
        let next = self.map_widget(&self.history.scene, &id, mutate);
        self.commit_scene(next, window, cx);
    }

    fn commit_scene(&mut self, next: Scene, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        if !self.check_scene_fits_limit(&next, false, cx) {
            return;
        }
        self.flush_pending_color_commit();
        self.history.commit(next, None);
        self.cancel_startup_if_edited();
        self.sync_inspector_from_selection(window, cx);
        cx.notify();
    }

    fn flush_pending_color_commit(&mut self) {
        self.color_commit_task = None;
        if let Some(before) = self.color_commit_before.take() {
            let current = Arc::clone(&self.history.scene);
            self.history.commit(current, Some(before));
            self.cancel_startup_if_edited();
        }
        if self.color_commit_prefs {
            self.color_commit_prefs = false;
            self.persist_prefs();
        }
    }

    fn schedule_color_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        self.color_commit_task = Some(cx.spawn_in(window, async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let _ = cx.update(|_, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.flush_pending_color_commit();
                        cx.notify();
                    });
                }
            });
        }));
    }

    fn preview_selected_color_change(
        &mut self,
        mutate: impl FnOnce(&mut Widget),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.single_selected().map(|w| w.id.clone()) else {
            return;
        };
        if self.color_commit_before.is_none() {
            self.color_commit_before = Some(Arc::clone(&self.history.scene));
        }
        let next = self.map_widget(&self.history.scene, &id, mutate);
        self.history.preview(next);
        self.schedule_color_commit(window, cx);
        cx.notify();
    }

    fn preview_solid_color_change(
        &mut self,
        hex: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.color_commit_before.is_none() {
            self.color_commit_before = Some(Arc::clone(&self.history.scene));
        }
        let normalized = self.sync_solid_color_controls(hex, true, window, cx);
        let mut next = (*self.history.scene).clone();
        next.bg_type = "solid".into();
        next.bg_color = normalized;
        next.bg_file = None;
        self.history.preview(next);
        self.color_commit_prefs = true;
        self.schedule_color_commit(window, cx);
        cx.notify();
    }

    fn parse_number_in_range(&self, raw: &str, kind: NumberKind) -> Option<f64> {
        let n: f64 = raw.trim().parse().ok()?;
        if !n.is_finite() {
            return None;
        }
        let (min, max) = self.number_bounds(kind);
        (n >= min && n <= max).then_some(n)
    }

    fn parse_number_clamped(&self, raw: &str, kind: NumberKind) -> Option<f64> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let n: f64 = trimmed.parse().ok()?;
        if !n.is_finite() {
            return None;
        }
        let (min, max) = self.number_bounds(kind);
        Some(n.clamp(min, max))
    }

    fn number_bounds(&self, kind: NumberKind) -> (f64, f64) {
        let w = self.single_selected();
        match kind {
            NumberKind::X => (0.0, (CANVAS_WIDTH - w.map_or(40, |w| w.width)) as f64),
            NumberKind::Y => (0.0, (CANVAS_HEIGHT - w.map_or(40, |w| w.height)) as f64),
            NumberKind::Width => (40.0, CANVAS_WIDTH as f64),
            NumberKind::Height => (40.0, CANVAS_HEIGHT as f64),
            NumberKind::FontSize => (12.0, 200.0),
            NumberKind::Value => (0.0, w.map_or(100.0, |w| metric_max(&w.binding))),
        }
    }

    fn apply_number(w: &mut Widget, kind: NumberKind, val: f64) {
        match kind {
            NumberKind::X => w.x = val.round() as i64,
            NumberKind::Y => w.y = val.round() as i64,
            NumberKind::Width => w.width = val.round() as i64,
            NumberKind::Height => w.height = val.round() as i64,
            NumberKind::FontSize => w.font_size = (val.round() as i64).clamp(12, 200),
            NumberKind::Value => w.value = val,
        }
    }

    pub fn focus_canvas(&self, window: &mut Window, cx: &mut App) {
        self.canvas_focus.focus(window, cx);
    }

    pub fn update_fit(&mut self, next_fit: f32, cx: &mut Context<Self>) {
        if (next_fit - self.fit).abs() > 0.002 {
            self.fit = next_fit;
            cx.notify();
        }
    }

    pub fn toggle_scene_flag(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.flush_pending_color_commit();
        let mut next = (*self.history.scene).clone();
        match id {
            "toggle-grid" => next.grid = !next.grid,
            "toggle-snap" => next.snap = !next.snap,
            "toggle-split" => next.split = !next.split,
            "toggle-bend" => next.bend = !next.bend,
            _ => return,
        }
        self.history.commit(next, None);
        self.cancel_startup_if_edited();
        cx.notify();
    }

    pub fn toggle_canvas_background(&mut self, cx: &mut Context<Self>) {
        self.show_canvas_bg = !self.show_canvas_bg;
        cx.notify();
    }

    pub fn zoom_step(&mut self, factor: f32, cx: &mut Context<Self>) {
        self.zoom = (self.zoom * factor).clamp(0.25, 5.0);
        cx.notify();
    }

    pub fn reset_zoom_pan(&mut self, cx: &mut Context<Self>) {
        self.zoom = 1.0;
        self.pan = Point::default();
        cx.notify();
    }

    pub fn select_widget(&mut self, id: Option<&str>, toggle: bool, cx: &mut Context<Self>) {
        match (id, toggle) {
            (None, _) => self.selected.clear(),
            (Some(id), false) => {
                self.selected.clear();
                self.selected.insert(id.to_string());
            }
            (Some(id), true) => {
                if !self.selected.remove(id) {
                    self.selected.insert(id.to_string());
                }
            }
        }
        self.synced_inspector_key = None;
        cx.notify();
    }

    pub fn pointer_down_widget(
        &mut self,
        id: &str,
        toggle: bool,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if toggle {
            self.select_widget(Some(id), true, cx);
            return;
        }
        let move_ids = if self.selected.contains(id) {
            self.selected.clone()
        } else {
            let mut set = HashSet::new();
            set.insert(id.to_string());
            self.selected = set.clone();
            self.synced_inspector_key = None;
            set
        };
        if let Some(w) = self.history.scene.widgets.iter().find(|w| w.id == id) {
            if !w.locked {
                self.gesture = Some(CanvasGesture::Move {
                    before: self.history.scene.clone(),
                    anchor_id: id.to_string(),
                    origin_pos: pos,
                    origin_x: w.x,
                    origin_y: w.y,
                    move_ids,
                });
            }
        }
        cx.notify();
    }

    pub fn begin_resize(&mut self, id: &str, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(w) = self.history.scene.widgets.iter().find(|w| w.id == id) {
            if !w.locked {
                self.gesture = Some(CanvasGesture::Resize {
                    before: self.history.scene.clone(),
                    id: id.to_string(),
                    origin_pos: pos,
                    origin_w: w.width,
                    origin_h: w.height,
                });
                cx.notify();
            }
        }
    }

    pub fn begin_pan(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        self.pan_drag = Some((pos, self.pan));
        cx.notify();
    }

    pub fn handle_viewport_mouse_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.closing {
            self.pan_drag = None;
            self.gesture = None;
            return;
        }
        if !e.dragging() {
            if self.pan_drag.is_some() || self.gesture.is_some() {
                self.end_viewport_pointer(cx);
            }
            return;
        }
        if self.pan_drag.is_none() && self.gesture.is_none() {
            return;
        }
        if let Some((start_pos, start_pan)) = self.pan_drag {
            self.pan = Point {
                x: start_pan.x + f32::from(e.position.x - start_pos.x),
                y: start_pan.y + f32::from(e.position.y - start_pos.y),
            };
            cx.notify();
            return;
        }
        let scale = self.fit * self.zoom;
        let snap = self.history.scene.snap;
        let quantize = |v: f32| -> i64 {
            if snap {
                (v / 20.0).round() as i64 * 20
            } else {
                v.round() as i64
            }
        };
        match self.gesture.clone() {
            Some(CanvasGesture::Move {
                before,
                origin_pos,
                origin_x,
                origin_y,
                move_ids,
                ..
            }) => {
                let dx = f32::from(e.position.x - origin_pos.x) / scale;
                let dy = f32::from(e.position.y - origin_pos.y) / scale;
                let step_x = if dx.abs() > 0.001 {
                    quantize(origin_x as f32 + dx) - origin_x
                } else {
                    0
                };
                let step_y = if dy.abs() > 0.001 {
                    quantize(origin_y as f32 + dy) - origin_y
                } else {
                    0
                };
                let next = move_widgets(&before, &move_ids, step_x, step_y);
                self.history.preview(next);
                self.synced_inspector_key = None;
                cx.notify();
            }
            Some(CanvasGesture::Resize {
                before,
                id,
                origin_pos,
                origin_w,
                origin_h,
            }) => {
                let dx = f32::from(e.position.x - origin_pos.x) / scale;
                let dy = f32::from(e.position.y - origin_pos.y) / scale;
                let w = quantize(origin_w as f32 + dx);
                let h = quantize(origin_h as f32 + dy);
                let next = self.map_widget(&before, &id, |item| {
                    item.width = w;
                    item.height = h;
                });
                self.history.preview(next);
                self.synced_inspector_key = None;
                cx.notify();
            }
            None => {}
        }
    }

    pub fn end_viewport_pointer(&mut self, cx: &mut Context<Self>) {
        let mut changed = self.pan_drag.take().is_some();
        if let Some(gesture) = self.gesture.take() {
            let before = match gesture {
                CanvasGesture::Move { before, .. } | CanvasGesture::Resize { before, .. } => before,
            };
            let current = self.history.scene.clone();
            self.history.commit(current, Some(before));
            self.cancel_startup_if_edited();
            self.synced_inspector_key = None;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    pub fn add_widget(&mut self, kind: WidgetKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.history.scene.widgets.len() >= 100 {
            self.status = "Editor limit: 100 widgets".into();
            cx.notify();
            return;
        }
        let offset = (self.history.scene.widgets.len() as i64 % 6) * 30;
        let w = create_widget(kind, 120 + offset, 120 + offset);
        self.insert_widget(w, window, cx);
    }

    fn add_sensor(
        &mut self,
        binding: &str,
        name: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.history.scene.widgets.len() >= 100 {
            self.status = "Editor limit: 100 widgets".into();
            cx.notify();
            return;
        }
        let offset = (self.history.scene.widgets.len() as i64 % 6) * 30;
        let mut w = create_widget(WidgetKind::MetricValue, 120 + offset, 120 + offset);
        w.name = name.to_string();
        w.width = if is_network(binding) { 600 } else { 420 };
        w.height = 220;
        w.text = text.to_string();
        w.value = 0.0;
        w.binding = binding.to_string();
        self.insert_widget(clamp_geometry(w), window, cx);
    }

    fn insert_widget(&mut self, w: Widget, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let id = w.id.clone();
        let mut next = (*self.history.scene).clone();
        next.widgets.push(w);
        // R2-07: Check serialized 15 MB ceiling before mutating selection or history.
        if !self.check_scene_fits_limit(&next, true, cx) {
            return;
        }
        self.selected.clear();
        self.selected.insert(id);
        self.commit_scene(next, window, cx);
    }

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.flush_pending_color_commit();
        if self.history.undo() {
            let valid: HashSet<String> = self
                .history
                .scene
                .widgets
                .iter()
                .map(|w| w.id.clone())
                .collect();
            self.selected.retain(|id| valid.contains(id));
            self.cancel_startup_if_edited();
            self.sync_doc_name(window, cx);
            self.sync_background_controls_from_scene(window, cx);
            self.sync_inspector_from_selection(window, cx);
            cx.notify();
        }
    }

    fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.flush_pending_color_commit();
        if self.history.redo() {
            let valid: HashSet<String> = self
                .history
                .scene
                .widgets
                .iter()
                .map(|w| w.id.clone())
                .collect();
            self.selected.retain(|id| valid.contains(id));
            self.cancel_startup_if_edited();
            self.sync_doc_name(window, cx);
            self.sync_background_controls_from_scene(window, cx);
            self.sync_inspector_from_selection(window, cx);
            cx.notify();
        }
    }

    fn duplicate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let sel: Vec<_> = self
            .history
            .scene
            .widgets
            .iter()
            .filter(|w| self.selected.contains(&w.id))
            .cloned()
            .collect();
        if sel.is_empty() {
            return;
        }
        if self.history.scene.widgets.len() + sel.len() > 100 {
            self.status = "Editor limit: 100 widgets".into();
            cx.notify();
            return;
        }
        let mut copies = Vec::with_capacity(sel.len());
        let mut new_ids = HashSet::with_capacity(sel.len());
        for mut w in sel {
            let id = new_uuid_v4();
            w.id = id.clone();
            let base_name: String = w.name.chars().take(115).collect();
            w.name = format!("{base_name} copy");
            w.locked = false;
            new_ids.insert(id);
            copies.push(w);
        }
        let mut next = (*self.history.scene).clone();
        next.widgets.extend(copies);
        let moved = move_widgets(&next, &new_ids, 20, 20);
        // LUM-011 / R2-07: Reject edits that would push serialized scene JSON past the 15 MB save ceiling.
        if !self.check_scene_fits_limit(&moved, true, cx) {
            return;
        }
        self.selected = new_ids;
        self.commit_scene(moved, window, cx);
    }

    fn remove_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let before_len = self.history.scene.widgets.len();
        let mut next = (*self.history.scene).clone();
        next.widgets
            .retain(|w| !self.selected.contains(&w.id) || w.locked);
        if next.widgets.len() == before_len {
            return;
        }
        let kept_locked: HashSet<String> = next
            .widgets
            .iter()
            .filter(|w| self.selected.contains(&w.id) && w.locked)
            .map(|w| w.id.clone())
            .collect();
        self.selected = kept_locked;
        self.commit_scene(next, window, cx);
    }

    fn nudge_selected(&mut self, dx: i64, dy: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        let moved = move_widgets(&self.history.scene, &self.selected, dx, dy);
        self.commit_scene(moved, window, cx);
    }

    fn reorder_selected(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.single_selected().map(|w| w.id.clone()) else {
            return;
        };
        let mut next = (*self.history.scene).clone();
        if let Some(i) = next.widgets.iter().position(|w| w.id == id) {
            let max_idx = next.widgets.len().saturating_sub(1) as isize;
            let j = (i as isize + delta).clamp(0, max_idx) as usize;
            next.widgets.swap(i, j);
            self.commit_scene(next, window, cx);
        }
    }

    fn toggle_widget_flag(
        &mut self,
        id: &str,
        lock: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = self.map_widget(&self.history.scene, id, |w| {
            if lock {
                w.locked = !w.locked;
            } else {
                w.visible = !w.visible;
            }
        });
        self.commit_scene(next, window, cx);
    }

    fn set_selection_flag(
        &mut self,
        lock: bool,
        value: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = (*self.history.scene).clone();
        for w in &mut next.widgets {
            if self.selected.contains(&w.id) {
                if lock {
                    w.locked = value;
                } else {
                    w.visible = value;
                }
            }
        }
        self.commit_scene(next, window, cx);
    }

    fn replace_document(
        &mut self,
        next: Scene,
        path: Option<PathBuf>,
        remember: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.color_commit_task = None;
        self.color_commit_before = None;
        self.color_commit_prefs = false;
        self.startup_gate.cancel();
        let next = Arc::new(next);
        self.history.replace(Arc::clone(&next));
        self.selected.clear();
        self.file_path = path.clone();
        self.saved_scene = Some(next);
        self.pan = Point::default();
        self.zoom = 1.0;
        self.status = if path.is_some() {
            "Layout opened".into()
        } else {
            "New layout ready".into()
        };
        self.sync_doc_name(window, cx);
        self.sync_layout_select(window, cx);
        self.sync_background_controls_from_scene(window, cx);
        self.synced_inspector_key = None;
        if remember {
            if let Some(ref path) = path {
                if let Err(e) = layout_files::remember_layout(
                    &self.config.config_dir,
                    &self.layout_store,
                    path,
                ) {
                    self.status = format!("Layout opened, but could not remember it for startup: {e}");
                }
            }
        }
        cx.notify();
    }

    fn request_new_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing || self.file_busy() {
            return;
        }
        if self.is_dirty() {
            self.open_unsaved_dialog(PendingDocAction::New, window, cx);
        } else {
            self.replace_document(empty_scene(), None, true, window, cx);
        }
    }

    fn select_layout(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing || self.file_busy() {
            return;
        }
        self.file_op = FileOp::Opening;
        self.status = "Opening layout…".into();
        cx.notify();

        let store = Arc::clone(&self.layout_store);
        let config_dir = self.config.config_dir.clone();
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let opened = layout_files::load_layout(&store, PathBuf::from(&path).as_path())?;
                    let mut parsed = parse_scene(&opened.content)?;
                    if parsed.bg_type == "preset" && parsed.bg_file.is_none() {
                        if let Some(active) = worker::get_active_preset(&config_dir) {
                            parsed = with_background_file(parsed, &active);
                        }
                    }
                    Ok::<_, String>((parsed, opened.path))
                })
                .await;

            let _ = cx.update(|window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.file_op = FileOp::Idle;
                        if this.closing {
                            return;
                        }
                        match outcome {
                            Ok((parsed, opened_path)) => {
                                if this.is_dirty() {
                                    this.open_unsaved_dialog(
                                        PendingDocAction::Open {
                                            scene: Box::new(parsed),
                                            path: opened_path,
                                        },
                                        window,
                                        cx,
                                    );
                                } else {
                                    this.replace_document(
                                        parsed,
                                        Some(PathBuf::from(opened_path)),
                                        true,
                                        window,
                                        cx,
                                    );
                                }
                            }
                            Err(e) => {
                                this.status = e;
                                cx.notify();
                            }
                        }
                    });
                }
            });
        })
        .detach();
    }

    fn open_unsaved_dialog(
        &mut self,
        pending: PendingDocAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = if self.history.scene.name.trim().is_empty() {
            "Untitled layout".to_string()
        } else {
            self.history.scene.name.clone()
        };
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let entity_discard = entity.clone();
            let entity_save = entity.clone();
            let pending_discard = pending.clone();
            let pending_save = pending.clone();
            dialog
                .title(format!("Save changes to “{name}”?"))
                .child("Your changes will be lost if you don't save them.")
                .footer(
                    DialogFooter::new()
                        .child(
                            DialogClose::new()
                                .child(Button::new("unsaved-cancel").ghost().label("Cancel")),
                        )
                        .child(
                            Button::new("unsaved-discard")
                                .danger()
                                .label("Don't save")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let p = pending_discard.clone();
                                    entity_discard.update(cx, |this, cx| {
                                        this.apply_pending_doc_action(p, window, cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new("unsaved-save")
                                .primary()
                                .label("Save")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let p = pending_save.clone();
                                    entity_save.update(cx, |this, cx| {
                                        this.save_layout(false, Some(p), window, cx);
                                    });
                                }),
                        ),
                )
        });
    }

    /// Routes tray quit through dirty-document protection and waits for any in-flight save (LUM-003 / R2-03 / R2-05).
    pub fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.flush_pending_color_commit();
        match self.file_op {
            FileOp::Opening => {
                // R2-05: Never arm pending_quit_after_save while opening a file.
                if let Some(hwnd) = self.config.hwnd {
                    show_hwnd(hwnd);
                }
                self.status = "Finish opening the layout before quitting.".into();
                cx.notify();
                return;
            }
            FileOp::Saving => {
                self.pending_quit_after_save = true;
                self.status = "Waiting for save to finish before quitting…".into();
                cx.notify();
                return;
            }
            FileOp::Idle => {}
        }
        if self.is_dirty() {
            if let Some(hwnd) = self.config.hwnd {
                show_hwnd(hwnd);
            }
            self.open_unsaved_dialog(PendingDocAction::Quit, window, cx);
        } else {
            self.confirm_quit(cx);
        }
    }

    fn confirm_quit(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        // R2-03: Enter closing state synchronously and hide window before posting QuitConfirmed.
        self.closing = true;
        self.pending_quit_after_save = false;
        self.gesture = None;
        self.pan_drag = None;
        if let Some(hwnd) = self.config.hwnd {
            hide_hwnd(hwnd);
        }
        let delivered = self
            .config
            .on_quit_confirmed
            .as_ref()
            .is_none_or(|cb| cb());
        if !delivered {
            self.closing = false;
            if let Some(hwnd) = self.config.hwnd {
                show_hwnd(hwnd);
            }
            self.status = "Could not confirm quit; please try again.".into();
        }
        cx.notify();
    }

    fn apply_pending_doc_action(
        &mut self,
        pending: PendingDocAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing {
            return;
        }
        match pending {
            PendingDocAction::New => self.replace_document(empty_scene(), None, true, window, cx),
            PendingDocAction::Open { scene, path } => {
                self.replace_document(*scene, Some(PathBuf::from(path)), true, window, cx)
            }
            PendingDocAction::Quit => self.confirm_quit(cx),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn complete_after_save(
        &mut self,
        submitted: &Arc<Scene>,
        snapshot: Scene,
        saved_path: String,
        layouts: Option<Vec<LayoutOption>>,
        remember_err: Option<String>,
        after: Option<PendingDocAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush_pending_color_commit();
        let edited_during_save = !Arc::ptr_eq(submitted, &self.history.scene)
            && **submitted != *self.history.scene;
        self.file_path = Some(PathBuf::from(&saved_path));
        self.saved_scene = Some(if !edited_during_save {
            Arc::clone(&self.history.scene)
        } else {
            Arc::new(snapshot)
        });
        if let Some(list) = layouts {
            self.layouts = list;
        }
        self.sync_layout_select(window, cx);
        self.status = match remember_err {
            Some(e) => format!(
                "Layout saved, but could not remember it for startup: {e}"
            ),
            None => format!("Saved to {saved_path}"),
        };
        let deferred_quit = std::mem::take(&mut self.pending_quit_after_save);
        // R2-05: A Quit requested during Save takes priority over an earlier New/Open continuation.
        let next_action = deferred_quit.then_some(PendingDocAction::Quit).or(after);
        if let Some(pending) = next_action {
            // LUM-002: Never discard edits made while the save was in flight.
            if edited_during_save || self.is_dirty() {
                if matches!(pending, PendingDocAction::Quit) {
                    if let Some(hwnd) = self.config.hwnd {
                        show_hwnd(hwnd);
                    }
                }
                self.open_unsaved_dialog(pending, window, cx);
            } else {
                self.apply_pending_doc_action(pending, window, cx);
            }
        }
    }

    fn save_layout(
        &mut self,
        save_as: bool,
        after: Option<PendingDocAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing || self.file_busy() {
            return;
        }
        self.flush_pending_color_commit();
        let submitted = Arc::clone(&self.history.scene);
        let snapshot_str = match serde_json::to_string(&*submitted) {
            Ok(s) => s,
            Err(e) => {
                self.status = e.to_string();
                cx.notify();
                return;
            }
        };
        let snapshot = match parse_scene(&snapshot_str) {
            Ok(s) => s,
            Err(e) => {
                self.status = e;
                cx.notify();
                return;
            }
        };
        let content = match serde_json::to_string_pretty(&snapshot) {
            Ok(c) => c,
            Err(e) => {
                self.status = e.to_string();
                cx.notify();
                return;
            }
        };
        if content.len() > MAX_SCENE_BYTES {
            self.status = "Layout exceeds 15 MB".into();
            cx.notify();
            return;
        }
        let existing_path = (!save_as).then(|| self.file_path.clone()).flatten();
        if let Some(target) = existing_path {
            self.finish_save(target, true, content, submitted, snapshot, after, window, cx);
            return;
        }
        self.file_op = FileOp::Saving;
        cx.notify();
        let suggested: String = snapshot
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let suggested = format!("{suggested}.lumien.json");
        let start_dir = self
            .file_path
            .as_ref()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_else(|| self.config.config_dir.clone());
        let receiver = cx.prompt_for_new_path(&start_dir, Some(&suggested));
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let chosen = receiver.await.ok().and_then(|r| r.ok()).flatten();
            let _ = cx.update(|window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.file_op = FileOp::Idle;
                        if this.closing {
                            return;
                        }
                        let Some(chosen_path) = chosen else {
                            this.pending_quit_after_save = false;
                            this.status = "Save cancelled".into();
                            cx.notify();
                            return;
                        };
                        let (path, needs_confirm) = resolve_save_as_path(chosen_path);
                        if needs_confirm {
                            this.confirm_save_overwrite(
                                path,
                                content.clone(),
                                Arc::clone(&submitted),
                                snapshot.clone(),
                                after.clone(),
                                window,
                                cx,
                            );
                            return;
                        }
                        this.finish_save(
                            path,
                            false,
                            content.clone(),
                            Arc::clone(&submitted),
                            snapshot.clone(),
                            after.clone(),
                            window,
                            cx,
                        );
                    });
                }
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn confirm_save_overwrite(
        &mut self,
        target: PathBuf,
        content: String,
        submitted: Arc<Scene>,
        snapshot: Scene,
        after: Option<PendingDocAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entity = cx.entity();
        let display = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("layout")
            .to_string();
        let full_path = target.display().to_string();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity_ok = entity.clone();
            let entity_cancel = entity.clone();
            let target = target.clone();
            let content = content.clone();
            let submitted = Arc::clone(&submitted);
            let snapshot = snapshot.clone();
            let after = after.clone();
            alert
                .confirm()
                .title(format!("Replace “{display}”?"))
                .description(format!(
                    "{full_path} already exists. Replacing it will overwrite its current contents."
                ))
                .ok_text("Replace")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    entity_ok.update(cx, |this, cx| {
                        this.finish_save(
                            target.clone(),
                            false,
                            content.clone(),
                            Arc::clone(&submitted),
                            snapshot.clone(),
                            after.clone(),
                            window,
                            cx,
                        );
                    });
                    true
                })
                .on_cancel(move |_, _, cx| {
                    entity_cancel.update(cx, |this, cx| {
                        this.pending_quit_after_save = false;
                        this.status = "Save cancelled".into();
                        cx.notify();
                    });
                    true
                })
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_save(
        &mut self,
        target: PathBuf,
        overwrite: bool,
        content: String,
        submitted: Arc<Scene>,
        snapshot: Scene,
        after: Option<PendingDocAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing {
            return;
        }
        self.file_op = FileOp::Saving;
        self.status = "Saving layout…".into();
        cx.notify();

        let config_dir = self.config.config_dir.clone();
        let store = Arc::clone(&self.layout_store);
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let saved_path = layout_files::save_layout_to_path(
                        &config_dir,
                        &store,
                        &content,
                        target,
                        overwrite,
                    )?;
                    let layouts = layout_files::list_layouts(&config_dir, &store).ok();
                    let remember_err = layout_files::remember_layout(
                        &config_dir,
                        &store,
                        PathBuf::from(&saved_path).as_path(),
                    )
                    .err();
                    Ok::<_, String>((saved_path, layouts, remember_err))
                })
                .await;

            let _ = cx.update(|window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.file_op = FileOp::Idle;
                        if this.closing {
                            return;
                        }
                        match outcome {
                            Ok((saved_path, layouts, remember_err)) => {
                                this.complete_after_save(
                                    &submitted,
                                    snapshot,
                                    saved_path,
                                    layouts,
                                    remember_err,
                                    after,
                                    window,
                                    cx,
                                );
                            }
                            Err(e) => {
                                let deferred_quit = std::mem::take(&mut this.pending_quit_after_save);
                                this.status = e;
                                if deferred_quit || matches!(after, Some(PendingDocAction::Quit)) {
                                    if let Some(hwnd) = this.config.hwnd {
                                        show_hwnd(hwnd);
                                    }
                                }
                            }
                        }
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    fn apply_to_display(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.flush_pending_color_commit();
        self.dispatch_apply_scene(Arc::clone(&self.history.scene), true, true, window, cx);
    }

    fn dispatch_apply_scene(
        &mut self,
        scene: Arc<Scene>,
        explicit: bool,
        apply_widgets: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        if !self.config.enable_hardware {
            self.status = format!("Preview: validated {} widget(s)", scene.widgets.len());
            cx.notify();
            return;
        }
        self.startup_gate.cancel();
        self.busy = true;
        self.status = if explicit {
            "Applying layout to display…".into()
        } else if apply_widgets {
            "Applying saved layout to display…".into()
        } else {
            "Restoring saved background…".into()
        };
        cx.notify();

        let scene_json = if apply_widgets {
            let telemetry = self.telemetry.clone();
            let mut readings = HashMap::new();
            for (k, v) in &telemetry.readings {
                readings.insert(k.clone(), *v);
            }
            let preview = with_telemetry(&scene, &readings);
            Some(serde_json::to_string(&preview).unwrap_or_default())
        } else {
            None
        };
        let bg_type = scene.bg_type.clone();
        let bg_color = scene.bg_color.clone();
        let bg_file = scene.bg_file.clone();
        let bg_file_after = bg_file.clone();
        let config_dir = self.config.config_dir.clone();
        let weak = cx.entity().downgrade();

        cx.spawn_in(window, async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let bg_res = if bg_type == "solid" {
                        Some(worker::set_solid_color_background(
                            &config_dir,
                            &bg_color,
                            Some(true),
                        ))
                    } else {
                        bg_file.as_ref().map(|file| {
                            worker::set_display_background(&config_dir, file, Some(true))
                        })
                    };
                    let widgets_res = scene_json
                        .as_deref()
                        .map(|json| worker::apply_scene(Some(config_dir), json));
                    combine_apply_results(apply_widgets, bg_res, widgets_res)
                })
                .await;

            let _ = cx.update(|window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.busy = false;
                        match result {
                            Ok((msg, bg_applied)) => {
                                this.status = msg;
                                if bg_applied && scene.bg_type != "solid" {
                                    if let Some(bg) = bg_file_after {
                                        this.active_preset_file = Some(bg);
                                    }
                                }
                            }
                            Err(e) => {
                                this.status = if explicit {
                                    e
                                } else {
                                    format!("Startup apply skipped: {e}")
                                };
                            }
                        }
                        if this.brightness.is_none() && this.device_connected {
                            this.refresh_brightness(window, cx);
                        }
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    fn clear_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.device_connected || !self.config.enable_hardware {
            return;
        }
        self.startup_gate.cancel();
        self.busy = true;
        self.status = "Clearing display overlay…".into();
        cx.notify();
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async { worker::clear_display() })
                .await;
            let _ = cx.update(|_, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.busy = false;
                        this.status = res.unwrap_or_else(|e| e);
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    fn refresh_brightness(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let level = cx
                .background_executor()
                .spawn(async { worker::get_display_brightness() })
                .await;
            if let Ok(level) = level {
                let _ = cx.update(|window, cx| {
                    if let Some(view) = weak.upgrade() {
                        view.update(cx, |this, cx| {
                            this.apply_external_brightness(level, window, cx);
                        });
                    }
                });
            }
        })
        .detach();
    }

    fn apply_brightness_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.brightness_draft else {
            return;
        };
        if self.brightness_busy || self.busy || !self.device_connected || !self.config.enable_hardware {
            return;
        }
        self.brightness_busy = true;
        self.status = format!("Setting LCD brightness to {target}%…");
        cx.notify();
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { worker::set_display_brightness(target) })
                .await;
            let _ = cx.update(|window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.brightness_busy = false;
                        match res {
                            Ok(actual) => {
                                this.apply_external_brightness(actual, window, cx);
                                this.status = format!("LCD brightness set to {actual}%.");
                            }
                            Err(e) => {
                                this.status = e;
                            }
                        }
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    fn sync_solid_color_controls(
        &mut self,
        hex: &str,
        from_picker: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let normalized = normalize_hex(hex);
        self.solid_color = normalized.clone();

        self.syncing_controls = true;
        if !from_picker {
            self.solid_color_picker
                .update(cx, |s, cx| s.set_value(hsla_from_hex(&normalized), window, cx));
        }
        self.hex_input
            .update(cx, |s, cx| s.set_value(normalized.to_ascii_uppercase(), window, cx));
        self.syncing_controls = false;
        normalized
    }

    fn sync_background_controls_from_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.history.scene.bg_type == "solid" {
            let color = self.history.scene.bg_color.clone();
            self.sync_solid_color_controls(&color, false, window, cx);
        }
    }

    fn select_solid_color(
        &mut self,
        hex: &str,
        from_picker: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush_pending_color_commit();
        let normalized = self.sync_solid_color_controls(hex, from_picker, window, cx);
        self.persist_prefs();

        let mut next = (*self.history.scene).clone();
        next.bg_type = "solid".into();
        next.bg_color = normalized;
        next.bg_file = None;
        self.history.commit(next, None);
        self.cancel_startup_if_edited();
        cx.notify();
    }

    fn apply_solid_color(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let color = self.solid_color.clone();
        if !self.config.enable_hardware {
            self.status = format!("Preview: solid background {color}");
            cx.notify();
            return;
        }
        self.startup_gate.cancel();
        self.busy = true;
        self.status = format!("Applying solid background ({color})…");
        cx.notify();
        let config_dir = self.config.config_dir.clone();
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    worker::set_solid_color_background(&config_dir, &color, Some(false))
                })
                .await;
            let _ = cx.update(|_, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.busy = false;
                        this.status = res.unwrap_or_else(|e| e);
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    fn apply_preset(&mut self, preset: PresetItem, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.config.enable_hardware {
            return;
        }
        self.startup_gate.cancel();
        self.busy = true;
        self.status = format!("Applying background {}…", preset.name);
        cx.notify();
        let config_dir = self.config.config_dir.clone();
        let file_name = preset.file_name.clone();
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    worker::set_display_background(&config_dir, &file_name, Some(false))
                })
                .await;
            let _ = cx.update(|_, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.busy = false;
                        match res {
                            Ok(msg) => {
                                this.status = msg;
                                this.active_preset_file = Some(preset.file_name.clone());
                                let mut next = (*this.history.scene).clone();
                                next.bg_type = "preset".into();
                                next.bg_file = Some(preset.file_name);
                                this.history.commit(next, None);
                            }
                            Err(e) => this.status = e,
                        }
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    fn import_presets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.importing_kanali || !self.config.enable_hardware {
            return;
        }
        self.importing_kanali = true;
        self.status = "Importing presets from KANALI…".into();
        cx.notify();
        let config_dir = self.config.config_dir.clone();
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { worker::import_kanali_presets(&config_dir) })
                .await;
            let _ = cx.update(|_, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.importing_kanali = false;
                        match res {
                            Ok(items) => {
                                let count = items.len();
                                this.set_presets(items);
                                this.status = format!("Imported presets ({count} available).");
                            }
                            Err(e) => this.status = e,
                        }
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    fn load_video_gallery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.config.enable_hardware || self.gallery_loading {
            return;
        }
        self.gallery_loading = true;
        self.gallery_error = None;
        cx.notify();
        let config_dir = self.config.config_dir.clone();
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { worker::list_downloaded_videos(&config_dir) })
                .await;
            let _ = cx.update(|_, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.gallery_loading = false;
                        match res {
                            Ok(videos) => this.set_downloaded_videos(videos),
                            Err(e) => this.gallery_error = Some(e),
                        }
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    fn import_mp4(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.config.enable_hardware {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import MP4 background".into()),
        });
        let config_dir = self.config.config_dir.clone();
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let chosen = receiver
                .await
                .ok()
                .and_then(|r| r.ok())
                .flatten()
                .and_then(|mut v| v.pop());
            let Some(source) = chosen else {
                return;
            };
            let _ = cx.update(|_, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.busy = true;
                        this.status = "Converting MP4 for display…".into();
                        cx.notify();
                    });
                }
            });
            let res = cx
                .background_executor()
                .spawn(async move {
                    worker::import_mp4_path(&config_dir, &source)?;
                    worker::list_downloaded_videos(&config_dir)
                })
                .await;
            let _ = cx.update(|_, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.busy = false;
                        match res {
                            Ok(videos) => {
                                this.set_downloaded_videos(videos);
                                this.status = "Imported MP4 background.".into();
                            }
                            Err(e) => this.status = e,
                        }
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    fn play_youtube(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.youtube_url_input.read(cx).value().trim().to_string();
        if url.is_empty() || self.busy || self.youtube_busy || !self.device_connected {
            return;
        }
        self.startup_gate.cancel();
        self.busy = true;
        self.youtube_busy = true;
        self.status = "Downloading, converting and uploading the video…".into();
        cx.notify();
        let config_dir = self.config.config_dir.clone();
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let filename = worker::play_youtube(&config_dir, &url)?;
                    let videos = worker::list_downloaded_videos(&config_dir).unwrap_or_default();
                    Ok::<_, String>((filename, videos))
                })
                .await;
            let _ = cx.update(|_, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.busy = false;
                        this.youtube_busy = false;
                        match res {
                            Ok((filename, videos)) => {
                                this.set_downloaded_videos(videos);
                                this.playing_video = Some(filename.clone());
                                this.active_preset_file = Some(filename.clone());
                                this.history.set_video_background(filename);
                                this.cancel_startup_if_edited();
                                this.status = "Video playing as background.".into();
                            }
                            Err(e) => this.status = e,
                        }
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    fn play_saved_video(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.device_connected || !self.config.enable_hardware {
            return;
        }
        self.startup_gate.cancel();
        self.busy = true;
        self.status = "Uploading saved video to the display…".into();
        cx.notify();
        let config_dir = self.config.config_dir.clone();
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { worker::play_downloaded_video(&config_dir, &id) })
                .await;
            let _ = cx.update(|_, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.busy = false;
                        match res {
                            Ok(filename) => {
                                this.playing_video = Some(filename.clone());
                                this.active_preset_file = Some(filename.clone());
                                this.history.set_video_background(filename);
                                this.cancel_startup_if_edited();
                                this.status = "Video playing as background.".into();
                            }
                            Err(e) => this.status = e,
                        }
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    fn confirm_remove_video(&mut self, video: Video, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        let id = video.id.clone();
        let title = video.title.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            let id = id.clone();
            alert
                .confirm()
                .title(format!("Remove “{title}”?"))
                .description("Deletes the transcoded video from the local library.")
                .ok_text("Remove")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let id = id.clone();
                    entity.update(cx, |this, cx| {
                        this.remove_saved_video(id, window, cx);
                    });
                    true
                })
        });
    }

    fn remove_saved_video(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = "Removing video…".into();
        cx.notify();
        let config_dir = self.config.config_dir.clone();
        let weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    worker::remove_downloaded_video(&config_dir, &id)?;
                    worker::list_downloaded_videos(&config_dir)
                })
                .await;
            let _ = cx.update(|_, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.busy = false;
                        match res {
                            Ok(videos) => {
                                this.set_downloaded_videos(videos);
                                this.status = "Video removed.".into();
                            }
                            Err(e) => this.status = e,
                        }
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    fn resolve_canvas_bg(&self) -> Option<ImageSource> {
        let scene = &self.history.scene;
        if scene.bg_type == "solid" {
            return None;
        }
        if let Some(ref bg_file) = scene.bg_file {
            if let Some(p) = self.presets.iter().find(|p| &p.file_name == bg_file) {
                return self.thumbs.get(&p.file_name);
            }
            if let Some(v) = self
                .downloaded_videos
                .iter()
                .find(|v| v.id.ends_with(&format!("/{bg_file}")))
            {
                return self.thumbs.get(&v.id);
            }
            return ThumbnailCache::builtin(bg_file);
        }
        let active = self.presets.iter().find(|p| p.is_active)?;
        self.thumbs.get(&active.file_name)
    }

    fn render_topbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let dirty = self.is_dirty();
        let doc_locked = self.closing || self.file_busy();
        let save_label = if dirty {
            "Unsaved"
        } else if self.file_path.is_some() {
            "Saved"
        } else {
            "Not saved"
        };

        div()
            .h(px(56.))
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .bg(theme.sidebar)
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .mr_1()
                    .child(
                        div()
                            .size(px(28.))
                            .rounded(px(8.))
                            .bg(theme.primary)
                            .text_color(theme.primary_foreground)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(LucideIcon::Monitor).small()),
                    )
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Lumien"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Input::new(&self.doc_name_input)
                            .id("doc-name")
                            .w(px(180.))
                            .disabled(doc_locked),
                    )
                    .child(
                        div()
                            .id("save-state")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(if dirty {
                                theme.warning
                            } else {
                                theme.muted_foreground
                            })
                            .aria_label(save_label)
                            .when(dirty, |this| {
                                this.child(
                                    div().size(px(6.)).rounded_full().bg(theme.warning),
                                )
                            })
                            .child(save_label),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl_3()
                    .border_l_1()
                    .border_color(theme.border)
                    .child(
                        Button::new("new-btn")
                            .ghost()
                            .small()
                            .icon(Icon::new(LucideIcon::File).small())
                            .tooltip("New layout (Ctrl+N)")
                            .disabled(doc_locked)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.request_new_layout(window, cx);
                            })),
                    )
                    .child(
                        Select::new(&self.layout_select)
                            .id("layout-picker")
                            .small()
                            .w(px(170.))
                            .placeholder(if self.layouts.is_empty() {
                                "No saved layouts"
                            } else {
                                "Open layout…"
                            })
                            .disabled(doc_locked || self.layouts.is_empty()),
                    )
                    .child(
                        Button::new("save-btn")
                            .ghost()
                            .small()
                            .icon(Icon::new(LucideIcon::Save).small())
                            .label("Save")
                            .tooltip("Save (Ctrl+S) · Save As (Ctrl+Shift+S)")
                            .disabled(doc_locked)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_layout(false, None, window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl_3()
                    .border_l_1()
                    .border_color(theme.border)
                    .child(
                        Button::new("undo-btn")
                            .ghost()
                            .small()
                            .icon(Icon::new(LucideIcon::Undo).small())
                            .tooltip("Undo (Ctrl+Z)")
                            .disabled(self.history.past.is_empty() || doc_locked)
                            .on_click(cx.listener(|this, _, window, cx| this.undo(window, cx))),
                    )
                    .child(
                        Button::new("redo-btn")
                            .ghost()
                            .small()
                            .icon(Icon::new(LucideIcon::Redo).small())
                            .tooltip("Redo (Ctrl+Y)")
                            .disabled(self.history.future.is_empty() || doc_locked)
                            .on_click(cx.listener(|this, _, window, cx| this.redo(window, cx))),
                    ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("device-chip")
                    .h(px(28.))
                    .px_3()
                    .rounded_full()
                    .bg(theme.muted)
                    .border_1()
                    .border_color(theme.border)
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .text_color(if self.device_connected {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .child(
                        div().size(px(7.)).rounded_full().bg(if self.device_connected {
                            theme.primary
                        } else {
                            theme.muted_foreground
                        }),
                    )
                    .child(if self.device_connected {
                        "Display connected"
                    } else {
                        "No display"
                    }),
            )
            .child(
                Button::new("clear-btn")
                    .ghost()
                    .small()
                    .icon(Icon::new(LucideIcon::MonitorOff).small())
                    .label("Clear")
                    .disabled(self.busy || !self.device_connected)
                    .on_click(cx.listener(|this, _, window, cx| this.clear_screen(window, cx))),
            )
            .child(
                Button::new("apply-btn")
                    .primary()
                    .small()
                    .icon(Icon::new(LucideIcon::Send).small())
                    .label(if self.busy { "Applying…" } else { "Apply to display" })
                    .loading(self.busy)
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.apply_to_display(window, cx))),
            )
            .into_any_element()
    }

    fn render_left_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let tab_ix = if self.active_tab == SidebarTab::Widgets {
            0
        } else {
            1
        };

        let scroll_content = if self.active_tab == SidebarTab::Widgets {
            self.render_widgets_tab(cx)
        } else {
            self.render_backgrounds_tab(cx)
        };

        let hw_card = div()
            .mx_3()
            .mb_3()
            .p_3()
            .rounded(px(10.))
            .bg(theme.muted)
            .border_1()
            .border_color(theme.border)
            .flex()
            .flex_col()
            .gap_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child("Panorama SE · 2240 × 1080"),
            )
            .child(self.device_message.clone())
            .child(
                div()
                    .mt_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child("LCD brightness")
                            .child(
                                div()
                                    .text_color(theme.foreground)
                                    .child(match self.brightness_draft.or(self.brightness) {
                                        Some(v) => format!("{v}%"),
                                        None => "—".into(),
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div().flex_1().child(
                                    Slider::new(&self.brightness_slider)
                                        .disabled(
                                            !self.device_connected
                                                || self.busy
                                                || self.brightness_busy,
                                        ),
                                ),
                            )
                            .child(
                                Button::new("set-brightness-btn")
                                    .ghost()
                                    .xsmall()
                                    .label(if self.brightness_busy {
                                        "Setting…"
                                    } else {
                                        "Set"
                                    })
                                    .disabled(
                                        !self.device_connected
                                            || self.busy
                                            || self.brightness_busy
                                            || self.brightness_draft.is_none()
                                            || self.brightness_draft == self.brightness,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.apply_brightness_draft(window, cx);
                                    })),
                            ),
                    ),
            );

        div()
            .w(px(272.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                div().p_3().pb_2().child(
                    TabBar::new("sidebar-tabs")
                        .segmented()
                        .small()
                        .selected_index(tab_ix)
                        .child(
                            Tab::new()
                                .icon(Icon::new(LucideIcon::Layers).xsmall())
                                .label("Widgets"),
                        )
                        .child(
                            Tab::new()
                                .icon(Icon::new(LucideIcon::Image).xsmall())
                                .label("Background"),
                        )
                        .on_click(cx.listener(|this, ix, window, cx| {
                            this.active_tab = if *ix == 0 {
                                SidebarTab::Widgets
                            } else {
                                SidebarTab::Background
                            };
                            if this.active_tab == SidebarTab::Background
                                && this.bg_subtab == BgSubtab::Video
                            {
                                this.load_video_gallery(window, cx);
                            }
                            cx.notify();
                        })),
                ),
            )
            .child(
                div()
                    .id("left-sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .px_3()
                    .pb_4()
                    .child(scroll_content),
            )
            .child(hw_card)
            .into_any_element()
    }

    fn render_widgets_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let mut tiles = div().flex().flex_wrap().gap_2();
        for kind in WidgetKind::ALL {
            let id = match kind {
                WidgetKind::MetricValue => "add-metric",
                WidgetKind::Text => "add-text",
                WidgetKind::DiskUsage => "add-disk",
                WidgetKind::CpuHistory => "add-cpu-history",
                WidgetKind::GpuHistory => "add-gpu-history",
                WidgetKind::MemoryBar => "add-memory-bar",
            };
            tiles = tiles.child(
                div()
                    .id(id)
                    .test_support()
                    .w(px(116.))
                    .p_3()
                    .rounded(px(10.))
                    .bg(theme.muted)
                    .border_1()
                    .border_color(theme.border)
                    .hover(|s| s.border_color(theme.primary))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.add_widget(kind, window, cx);
                    }))
                    .child(
                        div()
                            .size(px(28.))
                            .rounded(px(8.))
                            .bg(theme.primary.opacity(0.14))
                            .text_color(theme.primary)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(kind_icon(kind, "")).small()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(kind.tile_title()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(kind.tile_subtitle()),
                    ),
            );
        }

        let mut sensor_list = div().flex().flex_col().gap_1();
        for s in SENSORS {
            let live_text = if s.key == "cpu_temp" {
                self.telemetry
                    .readings
                    .get("cpu_temp")
                    .copied()
                    .flatten()
                    .map_or_else(|| "—".to_string(), |v| format!("{v} °C"))
            } else if let Some(Some(val)) = self.telemetry.readings.get(s.key).copied() {
                if !is_network(s.binding) {
                    format!("{} {}", val.round(), format_sensor_unit(s.binding))
                } else {
                    format_sensor_unit(s.binding).to_string()
                }
            } else {
                format_sensor_unit(s.binding).to_string()
            };
            sensor_list = sensor_list.child(
                Button::new(SharedString::from(format!("sensor-{}", s.key)))
                    .ghost()
                    .small()
                    .w_full()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.add_sensor(s.binding, s.name, s.text, window, cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(sensor_icon(s.binding)).xsmall())
                            .child(div().flex_1().text_left().child(s.name))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.muted_foreground)
                                    .child(live_text),
                            ),
                    ),
            );
        }

        let mut layers = div().flex().flex_col().gap_1();
        if self.history.scene.widgets.is_empty() {
            layers = layers.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Nothing on the display yet. Add a metric or text above."),
            );
        } else {
            for w in self.history.scene.widgets.iter().rev() {
                let active = self.selected.contains(&w.id);
                let wid_sel = w.id.clone();
                let wid_vis = w.id.clone();
                let wid_lock = w.id.clone();
                layers = layers.child(
                    div()
                        .id(SharedString::from(format!("layer-{}", w.id)))
                        .test_support()
                        .h(px(32.))
                        .px_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if active {
                            theme.primary
                        } else {
                            theme.background.opacity(0.0)
                        })
                        .bg(if active {
                            theme.primary.opacity(0.12)
                        } else {
                            theme.sidebar
                        })
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id(SharedString::from(format!("layer-main-{}", w.id)))
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .cursor_pointer()
                                .when(!w.visible, |this| this.opacity(0.5))
                                .on_click(cx.listener(move |this, e: &gpui_kit::ClickEvent, _, cx| {
                                    let toggle = e.modifiers().control || e.modifiers().platform;
                                    this.select_widget(Some(&wid_sel), toggle, cx);
                                }))
                                .child(Icon::new(kind_icon(w.kind, &w.binding)).xsmall())
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_xs()
                                        .text_color(if active {
                                            theme.foreground
                                        } else {
                                            theme.muted_foreground
                                        })
                                        .child(w.name.clone()),
                                ),
                        )
                        .child(
                            Button::new(SharedString::from(format!("layer-vis-{}", w.id)))
                                .ghost()
                                .xsmall()
                                .icon(
                                    Icon::new(if w.visible {
                                        LucideIcon::Eye
                                    } else {
                                        LucideIcon::EyeOff
                                    })
                                    .xsmall(),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.toggle_widget_flag(&wid_vis, false, window, cx);
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("layer-lock-{}", w.id)))
                                .ghost()
                                .xsmall()
                                .icon(
                                    Icon::new(if w.locked {
                                        LucideIcon::Lock
                                    } else {
                                        LucideIcon::LockOpen
                                    })
                                    .xsmall(),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.toggle_widget_flag(&wid_lock, true, window, cx);
                                })),
                        ),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .gap_4()
            .pt_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Add to display"),
                    )
                    .child(tiles),
            )
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme.border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Sensors")
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .child(SENSORS.len().to_string()),
                            ),
                    )
                    .child(sensor_list),
            )
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme.border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Layers")
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .child(self.history.scene.widgets.len().to_string()),
                            ),
                    )
                    .child(layers),
            )
            .into_any_element()
    }

    fn render_backgrounds_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let bg_ix = match self.bg_subtab {
            BgSubtab::Presets => 0,
            BgSubtab::Solid => 1,
            BgSubtab::Video => 2,
        };

        let body = match self.bg_subtab {
            BgSubtab::Presets => {
                let mut list = div().flex().flex_col().gap_2();
                if self.presets_loading {
                    list = list.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Loading presets…"),
                    );
                } else if self.presets.is_empty() {
                    list = list.child(
                        div()
                            .py_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("No animated backgrounds yet."),
                            )
                            .child(
                                Button::new("import-kanali-empty")
                                    .small()
                                    .icon(Icon::new(LucideIcon::Download).small())
                                    .label("Import from KANALI")
                                    .disabled(self.importing_kanali || !self.config.enable_hardware)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.import_presets(window, cx);
                                    })),
                            ),
                    );
                } else {
                    for preset in &self.presets {
                        let is_active = self.history.scene.bg_type != "solid"
                            && self.active_preset_file.as_deref() == Some(&preset.file_name);
                        let thumb = self.thumbs.get(&preset.file_name);
                        let p_click = preset.clone();
                        list = list.child(
                            div()
                                .id(SharedString::from(format!("preset-{}", preset.id)))
                                .rounded(px(10.))
                                .overflow_hidden()
                                .bg(theme.muted)
                                .border_1()
                                .border_color(if is_active {
                                    theme.primary
                                } else {
                                    theme.border
                                })
                                .when(!self.busy && self.config.enable_hardware, |this| {
                                    this.cursor_pointer().on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.apply_preset(p_click.clone(), window, cx);
                                        },
                                    ))
                                })
                                .child(if let Some(src) = thumb {
                                    img(src)
                                        .w_full()
                                        .h(px(118.))
                                        .object_fit(gpui_kit::ObjectFit::Cover)
                                        .into_any_element()
                                } else {
                                    div()
                                        .w_full()
                                        .h(px(118.))
                                        .bg(theme.background)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("No preview")
                                        .into_any_element()
                                })
                                .child(
                                    div()
                                        .px_3()
                                        .py_2()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.foreground)
                                                .overflow_hidden()
                                                .child(preset.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(if is_active {
                                                    theme.primary
                                                } else {
                                                    theme.muted_foreground
                                                })
                                                .child(if is_active {
                                                    "On display"
                                                } else if preset.is_builtin {
                                                    "Built-in"
                                                } else {
                                                    "Imported"
                                                }),
                                        ),
                                ),
                        );
                    }
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("Click a loop to show on display."),
                            )
                            .child(
                                Button::new("import-kanali")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(LucideIcon::Download).xsmall())
                                    .tooltip("Import presets from KANALI")
                                    .disabled(self.importing_kanali || !self.config.enable_hardware)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.import_presets(window, cx);
                                    })),
                            ),
                    )
                    .child(list)
                    .into_any_element()
            }
            BgSubtab::Solid => {
                let mut swatches = div().flex().flex_wrap().gap_2();
                for (i, sw) in SOLID_SWATCHES.iter().enumerate() {
                    let selected = self.solid_color == sw.hex;
                    let hex_val = sw.hex;
                    swatches = swatches.child(
                        div()
                            .id(SharedString::from(format!("solid-swatch-{i}")))
                            .test_support()
                            .size(px(24.))
                            .rounded_full()
                            .bg(rgb(parse_hex_color(sw.hex)))
                            .border_2()
                            .border_color(if selected {
                                theme.primary
                            } else {
                                theme.border
                            })
                            .cursor_pointer()
                            .tooltip(move |window, cx| {
                                Tooltip::new(format!("{} · {}", sw.name, sw.note)).build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_solid_color(hex_val, false, window, cx);
                            })),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .rounded(px(10.))
                            .overflow_hidden()
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.muted)
                            .child(
                                div()
                                    .w_full()
                                    .h(px(112.))
                                    .bg(rgb(parse_hex_color(&self.solid_color))),
                            )
                            .child(
                                div()
                                    .px_3()
                                    .py_2()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.foreground)
                                            .child(self.solid_color.to_ascii_uppercase()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(if self.history.scene.bg_type == "solid" {
                                                theme.primary
                                            } else {
                                                theme.muted_foreground
                                            })
                                            .child(if self.history.scene.bg_type == "solid" {
                                                "In layout"
                                            } else {
                                                "Preview"
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(ColorPicker::new(&self.solid_color_picker).small())
                            .child(
                                Input::new(&self.hex_input)
                                    .id("solid-hex-input")
                                    .small()
                                    .flex_1(),
                            ),
                    )
                    .child(swatches)
                    .child(
                        Button::new("apply-solid-btn")
                            .primary()
                            .small()
                            .w_full()
                            .icon(Icon::new(LucideIcon::Send).small())
                            .label("Show on display")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.apply_solid_color(window, cx);
                            })),
                    )
                    .into_any_element()
            }
            BgSubtab::Video => {
                let mut list = div().flex().flex_col().gap_2();
                if self.gallery_loading {
                    list = list.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Loading videos…"),
                    );
                } else if let Some(ref err) = self.gallery_error {
                    list = list.child(
                        div()
                            .text_xs()
                            .text_color(theme.danger)
                            .child(err.clone()),
                    );
                } else if self.downloaded_videos.is_empty() {
                    list = list.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Import an MP4 or play a YouTube video to add it here."),
                    );
                } else {
                    for video in &self.downloaded_videos {
                        let is_playing = self
                            .playing_video
                            .as_deref()
                            .is_some_and(|f| video.id.ends_with(&format!("/{f}")));
                        let thumb = self.thumbs.get(&video.id);
                        let vid_play = video.id.clone();
                        let vid_del = video.clone();
                        let meta = match video.duration {
                            Some(d) => format!(
                                "{}:{:02} · {:.1} MB{}",
                                (d / 60.0).floor() as u64,
                                (d % 60.0).floor() as u64,
                                video.bytes as f64 / 1_048_576.0,
                                if is_playing { " · Playing" } else { "" }
                            ),
                            None => format!(
                                "{:.1} MB{}",
                                video.bytes as f64 / 1_048_576.0,
                                if is_playing { " · Playing" } else { "" }
                            ),
                        };
                        list = list.child(
                            div()
                                .relative()
                                .rounded(px(10.))
                                .overflow_hidden()
                                .bg(theme.muted)
                                .border_1()
                                .border_color(if is_playing {
                                    theme.primary
                                } else {
                                    theme.border
                                })
                                .child(
                                    div()
                                        .id(SharedString::from(format!("video-play-{}", video.id)))
                                        .when(!self.busy && self.device_connected, |this| {
                                            this.cursor_pointer().on_click(cx.listener(
                                                move |this, _, window, cx| {
                                                    this.play_saved_video(vid_play.clone(), window, cx);
                                                },
                                            ))
                                        })
                                        .child(if let Some(src) = thumb {
                                            img(src)
                                                .w_full()
                                                .h(px(110.))
                                                .object_fit(gpui_kit::ObjectFit::Cover)
                                                .into_any_element()
                                        } else {
                                            div()
                                                .w_full()
                                                .h(px(110.))
                                                .bg(theme.background)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(Icon::new(LucideIcon::Play).small())
                                                .into_any_element()
                                        })
                                        .child(
                                            div()
                                                .p_2()
                                                .flex()
                                                .flex_col()
                                                .gap_0p5()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                                                        .text_color(theme.foreground)
                                                        .child(video.title.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(theme.muted_foreground)
                                                        .child(meta),
                                                ),
                                        ),
                                )
                                .child(
                                    div().absolute().top_2().right_2().child(
                                        Button::new(SharedString::from(format!(
                                            "video-del-{}",
                                            video.id
                                        )))
                                        .danger()
                                        .xsmall()
                                        .icon(Icon::new(LucideIcon::Trash).xsmall())
                                        .disabled(self.busy)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.confirm_remove_video(vid_del.clone(), window, cx);
                                        })),
                                    ),
                                ),
                        );
                    }
                }

                let url_empty = self.youtube_url_input.read(cx).value().trim().is_empty();
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        Button::new("import-mp4-btn")
                            .small()
                            .w_full()
                            .icon(Icon::new(LucideIcon::File).small())
                            .label("Import MP4")
                            .disabled(!self.config.enable_hardware || self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.import_mp4(window, cx))),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child("Imports the first 5 minutes, without audio."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.muted_foreground)
                                    .child("YouTube link"),
                            )
                            .child(Input::new(&self.youtube_url_input).id("yt-url").small()),
                    )
                    .child(
                        Button::new("play-yt-btn")
                            .primary()
                            .small()
                            .w_full()
                            .icon(Icon::new(LucideIcon::Play).small())
                            .label("Play as background")
                            .disabled(
                                !self.config.enable_hardware
                                    || !self.device_connected
                                    || self.busy
                                    || url_empty,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.play_youtube(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(theme.border)
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Video library")
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .child(self.downloaded_videos.len().to_string()),
                            ),
                    )
                    .child(list)
                    .into_any_element()
            }
        };

        div()
            .flex()
            .flex_col()
            .gap_3()
            .pt_2()
            .child(
                TabBar::new("bg-subtabs")
                    .segmented()
                    .xsmall()
                    .selected_index(bg_ix)
                    .child(
                        Tab::new()
                            .icon(Icon::new(LucideIcon::Film).xsmall())
                            .label("Animated"),
                    )
                    .child(
                        Tab::new()
                            .icon(Icon::new(LucideIcon::Palette).xsmall())
                            .label("Solid"),
                    )
                    .child(
                        Tab::new()
                            .icon(Icon::new(LucideIcon::Video).xsmall())
                            .label("Video"),
                    )
                    .on_click(cx.listener(|this, ix, window, cx| {
                        this.bg_subtab = match *ix {
                            0 => BgSubtab::Presets,
                            1 => BgSubtab::Solid,
                            _ => BgSubtab::Video,
                        };
                        this.persist_prefs();
                        if this.bg_subtab == BgSubtab::Video {
                            this.load_video_gallery(window, cx);
                        }
                        cx.notify();
                    })),
            )
            .child(body)
            .into_any_element()
    }

    fn render_right_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut panel = div()
            .w(px(288.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme.sidebar)
            .border_l_1()
            .border_color(theme.border);

        if let Some(w) = self.single_selected().cloned() {
            let sync_key = (w.id.clone(), self.history.past.len());
            if self.synced_inspector_key.as_ref() != Some(&sync_key)
                && self.edit_before.is_none()
                && self.gesture.is_none()
            {
                self.sync_inspector_from_selection(window, cx);
            }

            let fam = w.font_family.to_ascii_lowercase();
            let single_weight = is_single_weight_font(&fam);
            let is_history = w.kind.history_key().is_some();
            let is_memory_bar = w.kind == WidgetKind::MemoryBar;

            let header = div()
                .p_3()
                .border_b_1()
                .border_color(theme.border)
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .size(px(32.))
                        .rounded(px(9.))
                        .bg(theme.primary.opacity(0.14))
                        .text_color(theme.primary)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(kind_icon(w.kind, &w.binding)).small()),
                )
                .child(Input::new(&self.widget_name_input).id("widget-name").small().flex_1())
                .child(
                    Button::new("widget-lock")
                        .ghost()
                        .small()
                        .icon(
                            Icon::new(if w.locked {
                                LucideIcon::Lock
                            } else {
                                LucideIcon::LockOpen
                            })
                            .small(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.patch_selected(|w| w.locked = !w.locked, window, cx);
                        })),
                );

            let mut sections = div()
                .id("inspector-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .p_3()
                .flex()
                .flex_col()
                .gap_4();

            if w.kind == WidgetKind::MetricValue {
                let cpu_temp_box = if w.binding == "CPU temperature" {
                    let live = self.telemetry.readings.get("cpu_temp").copied().flatten();
                    let note_text = match live {
                        Some(v) => format!("Live reading: {v} °C."),
                        None => self
                            .telemetry
                            .cpu_temp_status
                            .clone()
                            .unwrap_or_else(|| "Waiting for the CPU temperature sensor…".into()),
                    };
                    let warn = live.is_none() && self.telemetry.cpu_temp_status.is_some();
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if warn { theme.warning } else { theme.border })
                        .bg(if warn {
                            theme.warning.opacity(0.1)
                        } else {
                            theme.muted
                        })
                        .text_size(px(11.5))
                        .text_color(theme.foreground)
                        .child(note_text)
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme.muted_foreground)
                                .child(if is_network(&w.binding) {
                                    "Value when no reading (bytes/s)"
                                } else {
                                    "Value when no reading"
                                }),
                        )
                        .child(Input::new(&self.value_input).id("widget-value").small())
                        .into_any_element()
                };

                sections = sections.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child("Sensor"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(theme.muted_foreground)
                                        .child("Shows"),
                                )
                                .child(Select::new(&self.sensor_select).id("sensor-select").small()),
                        )
                        .child(cpu_temp_box),
                );
            }

            if w.kind == WidgetKind::DiskUsage {
                sections = sections.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child("Disk usage"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(theme.muted_foreground)
                                        .child("Drive"),
                                )
                                .child(Select::new(&self.drive_select).id("drive-select").small()),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(theme.muted_foreground)
                                                .child("Used space"),
                                        )
                                        .child(ColorPicker::new(&self.bar_color_picker).small()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(theme.muted_foreground)
                                                .child("Free space"),
                                        )
                                        .child(ColorPicker::new(&self.track_color_picker).small()),
                                ),
                        ),
                );
            }

            // Text section
            let mut text_sec = div()
                .pt_3()
                .border_t_1()
                .border_color(theme.border)
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child("Text"),
                );

            if !is_history && !is_memory_bar {
                text_sec = text_sec
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme.muted_foreground)
                                    .child(if w.kind == WidgetKind::Text {
                                        "Text"
                                    } else {
                                        "Title"
                                    }),
                            )
                            .child(Input::new(&self.widget_text_input).id("widget-text").small()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme.muted_foreground)
                                    .child("Font"),
                            )
                            .child(Select::new(&self.font_select).id("font-select").small()),
                    );
            }

            if !is_memory_bar {
                let bold_active = w.bold || (!is_history && fam == "roboto-black");
                let bold_disabled = !is_history && (single_weight || fam == "roboto-black");
                let italic_active = !single_weight && w.italic;
                let mut bold_btn = Button::new("style-bold")
                    .small()
                    .flex_1()
                    .label("B  Bold")
                    .disabled(bold_disabled)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.patch_selected(|w| w.bold = !w.bold, window, cx);
                    }));
                bold_btn = if bold_active {
                    bold_btn.outline().selected(true)
                } else {
                    bold_btn.outline()
                };

                let mut style_row = div().flex().gap_2().child(bold_btn);
                if !is_history {
                    let mut italic_btn = Button::new("style-italic")
                        .small()
                        .flex_1()
                        .label("I  Italic")
                        .disabled(single_weight)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.patch_selected(|w| w.italic = !w.italic, window, cx);
                        }));
                    italic_btn = if italic_active {
                        italic_btn.outline().selected(true)
                    } else {
                        italic_btn.outline()
                    };
                    style_row = style_row.child(italic_btn);
                }
                text_sec = text_sec.child(style_row);
            }

            if !is_history && !is_memory_bar && single_weight {
                text_sec = text_sec.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .bg(theme.muted)
                        .border_1()
                        .border_color(theme.border)
                        .text_size(px(11.5))
                        .text_color(theme.muted_foreground)
                        .child("The display only has the regular style of this font."),
                );
            }

            text_sec = text_sec.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme.muted_foreground)
                                    .child("Size"),
                            )
                            .child(Input::new(&self.font_size_input).id("widget-font-size").small()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme.muted_foreground)
                                    .child("Color"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(ColorPicker::new(&self.widget_color_picker).small())
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.foreground)
                                            .child(w.color.to_ascii_uppercase()),
                                    ),
                            ),
                    ),
            );

            sections = sections
                .child(text_sec)
                .child(
                    div()
                        .pt_3()
                        .border_t_1()
                        .border_color(theme.border)
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child("Position & size"),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(theme.muted_foreground)
                                                .child("X"),
                                        )
                                        .child(
                                            Input::new(&self.x_input)
                                                .id("widget-x")
                                                .small()
                                                .disabled(w.locked),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(theme.muted_foreground)
                                                .child("Y"),
                                        )
                                        .child(
                                            Input::new(&self.y_input)
                                                .id("widget-y")
                                                .small()
                                                .disabled(w.locked),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(theme.muted_foreground)
                                                .child("Width"),
                                        )
                                        .child(
                                            Input::new(&self.w_input)
                                                .id("widget-w")
                                                .small()
                                                .disabled(w.locked),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(theme.muted_foreground)
                                                .child("Height"),
                                        )
                                        .child(
                                            Input::new(&self.h_input)
                                                .id("widget-h")
                                                .small()
                                                .disabled(w.locked),
                                        ),
                                ),
                        ),
                )
                .child(
                    div()
                        .pt_3()
                        .border_t_1()
                        .border_color(theme.border)
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child("Arrange"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .child(
                                    Button::new("arr-forward")
                                        .small()
                                        .w(px(126.))
                                        .icon(Icon::new(LucideIcon::ArrowUp).xsmall())
                                        .label("Forward")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.reorder_selected(1, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("arr-backward")
                                        .small()
                                        .w(px(126.))
                                        .icon(Icon::new(LucideIcon::ArrowDown).xsmall())
                                        .label("Backward")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.reorder_selected(-1, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("arr-duplicate")
                                        .small()
                                        .w(px(126.))
                                        .icon(Icon::new(LucideIcon::Copy).xsmall())
                                        .label("Duplicate")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.duplicate(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("arr-vis")
                                        .small()
                                        .w(px(126.))
                                        .icon(
                                            Icon::new(if w.visible {
                                                LucideIcon::EyeOff
                                            } else {
                                                LucideIcon::Eye
                                            })
                                            .xsmall(),
                                        )
                                        .label(if w.visible { "Hide" } else { "Show" })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.patch_selected(
                                                |w| w.visible = !w.visible,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("arr-delete")
                                        .danger()
                                        .small()
                                        .w(px(126.))
                                        .icon(Icon::new(LucideIcon::Trash).xsmall())
                                        .label("Delete")
                                        .disabled(w.locked)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.remove_selected(window, cx);
                                        })),
                                ),
                        ),
                );

            panel = panel.child(header).child(sections);
        } else if self.selected.len() > 1 {
            let sel_widgets: Vec<_> = self
                .history
                .scene
                .widgets
                .iter()
                .filter(|w| self.selected.contains(&w.id))
                .cloned()
                .collect();
            let all_visible = sel_widgets.iter().all(|w| w.visible);
            let all_locked = sel_widgets.iter().all(|w| w.locked);

            panel = panel.child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(format!("{} widgets selected", sel_widgets.len())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Drag or use arrow keys to move unlocked widgets together."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Button::new("multi-dup")
                                    .small()
                                    .icon(Icon::new(LucideIcon::Copy).xsmall())
                                    .label("Duplicate")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.duplicate(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("multi-vis")
                                    .small()
                                    .label(if all_visible { "Hide all" } else { "Show all" })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_selection_flag(false, !all_visible, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("multi-lock")
                                    .small()
                                    .label(if all_locked { "Unlock all" } else { "Lock all" })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_selection_flag(true, !all_locked, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("multi-del")
                                    .danger()
                                    .small()
                                    .icon(Icon::new(LucideIcon::Trash).xsmall())
                                    .label("Delete unlocked")
                                    .disabled(all_locked)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.remove_selected(window, cx);
                                    })),
                            ),
                    ),
            );
        } else {
            let mut shortcuts = div().flex().flex_col().gap_2();
            for (keys, desc) in [
                ("Ctrl click", "Add or remove selection"),
                ("Arrows", "Nudge (Shift ×10)"),
                ("Ctrl D", "Duplicate"),
                ("Delete", "Remove"),
                ("Ctrl Z / Y", "Undo / redo"),
                ("Ctrl S", "Save"),
                ("Alt drag", "Pan over widgets"),
            ] {
                shortcuts = shortcuts.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_xs()
                        .child(
                            div()
                                .w(px(76.))
                                .px_1()
                                .py_0p5()
                                .rounded(px(5.))
                                .bg(theme.muted)
                                .border_1()
                                .border_color(theme.border)
                                .text_size(px(10.5))
                                .text_color(theme.foreground)
                                .child(keys),
                        )
                        .child(div().text_color(theme.muted_foreground).child(desc)),
                );
            }
            panel = panel.child(
                div()
                    .p_6()
                    .pt_12()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .size(px(44.))
                            .rounded(px(12.))
                            .bg(theme.primary.opacity(0.14))
                            .text_color(theme.primary)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(LucideIcon::MousePointer)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_center()
                            .text_color(theme.muted_foreground)
                            .child("Select a widget on the display to edit it."),
                    )
                    .child(shortcuts),
            );
        }

        panel.into_any_element()
    }

    fn render_statusbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let tone = tone_of(&self.status);
        let dot_color = match tone {
            StatusTone::Ok => theme.primary,
            StatusTone::Error => theme.danger,
            StatusTone::Busy => theme.warning,
            StatusTone::Info => theme.muted_foreground,
        };
        let text_color = if tone == StatusTone::Error {
            theme.danger
        } else {
            theme.foreground
        };
        let coords = if let Some(w) = self.single_selected() {
            format!("{}, {} · {} × {}", w.x, w.y, w.width, w.height)
        } else if self.selected.len() > 1 {
            format!("{} selected", self.selected.len())
        } else {
            String::new()
        };

        div()
            .h(px(34.))
            .flex_none()
            .px_4()
            .bg(theme.sidebar)
            .border_t_1()
            .border_color(theme.border)
            .flex()
            .items_center()
            .gap_4()
            .text_size(px(11.5))
            .text_color(theme.muted_foreground)
            .child(
                div()
                    .id("status-bar")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .aria_label(self.status.clone())
                    .text_color(text_color)
                    .child(div().size(px(7.)).rounded_full().bg(dot_color))
                    .child(div().overflow_hidden().child(self.status.clone())),
            )
            .child(div().text_color(theme.foreground).child(coords))
            .child("Scroll to zoom · drag empty space to pan")
            .into_any_element()
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let bg_image = self.resolve_canvas_bg();
        let scale = self.fit * self.zoom;
        let show_overlay = self.starting || self.youtube_busy;
        let overlay_text = if self.starting {
            "Opening your last layout…".to_string()
        } else {
            self.status.clone()
        };

        let topbar = self.render_topbar(cx);
        let left_sidebar = self.render_left_sidebar(cx);
        let stage = render_stage(
            StageProps {
                preview_scene: &self.history.scene,
                selected: &self.selected,
                telemetry: &self.telemetry,
                bg_image,
                show_canvas_bg: self.show_canvas_bg,
                scale,
                pan: self.pan,
                is_panning: self.pan_drag.is_some(),
            },
            window,
            cx,
        );
        let statusbar = self.render_statusbar(cx);
        let right_inspector = self.render_right_inspector(window, cx);

        div()
            .id("lumien-editor")
            .key_context("LumienEditor")
            .track_focus(&self.editor_focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(|this, _: &Save, window, cx| {
                this.save_layout(false, None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SaveAs, window, cx| {
                this.save_layout(true, None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewLayout, window, cx| {
                this.request_new_layout(window, cx);
            }))
            .child(topbar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(left_sidebar)
                    .child(
                        div()
                            .id("lumien-canvas-scope")
                            .key_context("LumienCanvas")
                            .track_focus(&self.canvas_focus)
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .on_action(cx.listener(|this, _: &Undo, window, cx| this.undo(window, cx)))
                            .on_action(cx.listener(|this, _: &Redo, window, cx| this.redo(window, cx)))
                            .on_action(cx.listener(|this, _: &Duplicate, window, cx| {
                                this.duplicate(window, cx);
                            }))
                            .on_action(cx.listener(|this, _: &DeleteSelected, window, cx| {
                                this.remove_selected(window, cx);
                            }))
                            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom_step(1.25, cx)))
                            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                                this.zoom_step(1.0 / 1.25, cx);
                            }))
                            .on_action(cx.listener(|this, _: &ZoomFit, _, cx| {
                                this.reset_zoom_pan(cx);
                            }))
                            .on_action(cx.listener(|this, _: &ClearSelection, _, cx| {
                                this.select_widget(None, false, cx);
                            }))
                            .on_action(cx.listener(|this, _: &NudgeLeft, window, cx| {
                                this.nudge_selected(-1, 0, window, cx);
                            }))
                            .on_action(cx.listener(|this, _: &NudgeRight, window, cx| {
                                this.nudge_selected(1, 0, window, cx);
                            }))
                            .on_action(cx.listener(|this, _: &NudgeUp, window, cx| {
                                this.nudge_selected(0, -1, window, cx);
                            }))
                            .on_action(cx.listener(|this, _: &NudgeDown, window, cx| {
                                this.nudge_selected(0, 1, window, cx);
                            }))
                            .on_action(cx.listener(|this, _: &NudgeFastLeft, window, cx| {
                                this.nudge_selected(-10, 0, window, cx);
                            }))
                            .on_action(cx.listener(|this, _: &NudgeFastRight, window, cx| {
                                this.nudge_selected(10, 0, window, cx);
                            }))
                            .on_action(cx.listener(|this, _: &NudgeFastUp, window, cx| {
                                this.nudge_selected(0, -10, window, cx);
                            }))
                            .on_action(cx.listener(|this, _: &NudgeFastDown, window, cx| {
                                this.nudge_selected(0, 10, window, cx);
                            }))
                            .child(stage)
                            .child(statusbar),
                    )
                    .child(right_inspector),
            )
            .when(show_overlay, |this| {
                this.child(
                    div()
                        .id("busy-overlay")
                        .absolute()
                        .inset_0()
                        .bg(theme.overlay)
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(Spinner::new().large().color(theme.primary))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.foreground)
                                .child(overlay_text),
                        ),
                )
            })
    }
}

fn build_drive_choices(disk_drives: &[char], current_drive: &str) -> Vec<SelectChoice> {
    let mut drives: Vec<String> = disk_drives.iter().map(|c| c.to_string()).collect();
    if !drives.iter().any(|d| d == current_drive) {
        drives.push(current_drive.to_string());
    }
    drives.sort();
    drives.dedup();
    drives
        .into_iter()
        .map(|d| SelectChoice {
            label: format!("{d}:"),
            value: d,
        })
        .collect()
}

fn resolve_save_as_path(mut chosen: PathBuf) -> (PathBuf, bool) {
    let appended = chosen.extension().is_none();
    if appended {
        chosen.set_extension("lumien.json");
    }
    let needs_confirm = appended && chosen.exists();
    (chosen, needs_confirm)
}

fn combine_apply_results(
    apply_widgets: bool,
    bg: Option<Result<String, String>>,
    widgets: Option<Result<String, String>>,
) -> Result<(String, bool), String> {
    if !apply_widgets {
        return match bg {
            Some(Ok(msg)) => Ok((msg, true)),
            Some(Err(e)) => Err(e),
            None => Ok(("Nothing to restore".into(), false)),
        };
    }
    let bg_err = match bg {
        Some(Err(e)) => Some(e),
        _ => None,
    };
    match (widgets, bg_err) {
        (Some(Ok(msg)), None) => Ok((msg, true)),
        (Some(Ok(msg)), Some(e)) => Ok((format!("{msg} (background failed: {e})"), false)),
        (Some(Err(w)), Some(b)) => Err(format!("Background failed: {b}; widgets failed: {w}")),
        (Some(Err(w)), None) => Err(w),
        (None, Some(b)) => Err(b),
        (None, None) => Ok(("Applied".into(), true)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_as_requires_confirm_when_appended_extension_collides() {
        let dir = std::env::temp_dir().join(format!("lumien-saveas-{}", new_uuid_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let existing = dir.join("dashboard.lumien.json");
        std::fs::write(&existing, "{}").unwrap();

        let (resolved, confirm) = resolve_save_as_path(dir.join("dashboard"));
        assert_eq!(resolved, existing);
        assert!(confirm);

        // Explicit extension was already checked by the OS Save dialog.
        let (resolved_explicit, confirm_explicit) = resolve_save_as_path(existing.clone());
        assert_eq!(resolved_explicit, existing);
        assert!(!confirm_explicit);

        let (resolved_new, confirm_new) = resolve_save_as_path(dir.join("fresh"));
        assert_eq!(resolved_new, dir.join("fresh.lumien.json"));
        assert!(!confirm_new);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn combine_apply_results_preserves_widgets_when_background_fails() {
        let partial = combine_apply_results(
            true,
            Some(Err("video missing".into())),
            Some(Ok("Widgets applied".into())),
        );
        assert_eq!(
            partial,
            Ok(("Widgets applied (background failed: video missing)".into(), false))
        );

        let bg_only = combine_apply_results(false, Some(Ok("Background restored".into())), None);
        assert_eq!(bg_only, Ok(("Background restored".into(), true)));

        let both_fail = combine_apply_results(
            true,
            Some(Err("bg err".into())),
            Some(Err("usb err".into())),
        );
        assert_eq!(
            both_fail,
            Err("Background failed: bg err; widgets failed: usb err".into())
        );
    }

    #[gpui_kit::test]
    fn lum_002_003_011_mid_save_edit_deferred_quit_and_duplicate_size_guard(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::base::Root;
        use gpui_kit::test::TestWindowExt;
        use gpui_kit::{size, AnyWindowHandle, AppContext as _};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let config_dir = std::env::temp_dir().join(format!("lumien-editor-unit-{}", new_uuid_v4()));
        std::fs::create_dir_all(&config_dir).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::assets::load_bundled_fonts(cx);
            crate::theme::apply_lumien_theme(cx);
            register_key_bindings(cx);
        });

        let quit_count = Arc::new(AtomicUsize::new(0));
        let quit_allow = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let quit_cb = Arc::clone(&quit_count);
        let quit_cb_allow = Arc::clone(&quit_allow);
        let cfg = config_dir.clone();
        let mut content = None;
        let win = cx.open_window(size(px(1280.), px(900.)), |window, cx: &mut Context<Root>| {
            let view = cx.new(|cx| {
                EditorView::new(
                    EditorConfig {
                        config_dir: cfg,
                        enable_hardware: false,
                        hwnd: None,
                        on_quit_confirmed: Some(Arc::new(move || {
                            if !quit_cb_allow.load(Ordering::SeqCst) {
                                return false;
                            }
                            quit_cb.fetch_add(1, Ordering::SeqCst);
                            true
                        })),
                    },
                    window,
                    cx,
                )
            });
            content = Some(view.clone());
            Root::new(view, window, cx)
        });
        let editor = content.unwrap();
        let window_handle: AnyWindowHandle = win.into();

        cx.update_window(window_handle, |_, window, cx| {
            window.render_frame(cx);

            // LUM-002: Mid-save edit must NOT be discarded when Save -> New completes.
            let submitted = Arc::clone(&editor.read(cx).history.scene);
            let mut nudged = (*submitted).clone();
            nudged.widgets[0].x += 15;
            let expected_x = nudged.widgets[0].x;
            editor.update(cx, |view, cx| {
                view.commit_scene(nudged, window, cx);
                view.complete_after_save(
                    &submitted,
                    (*submitted).clone(),
                    config_dir.join("a.lumien.json").to_string_lossy().into_owned(),
                    None,
                    None,
                    Some(PendingDocAction::New),
                    window,
                    cx,
                );
            });
            window.render_frame(cx);
            assert!(editor.read(cx).is_dirty());
            assert_eq!(editor.read(cx).scene().widgets[0].x, expected_x);
            assert!(window.try_find("unsaved-discard").is_some());
            window.click("unsaved-cancel", cx);
            window.render_frame(cx);
            assert_eq!(editor.read(cx).scene().widgets[0].x, expected_x);

            // R2-05: Quit requested during FileOp::Opening must NOT arm pending_quit_after_save.
            let open_submitted = Arc::clone(&editor.read(cx).history.scene);
            editor.update(cx, |view, cx| {
                view.file_op = FileOp::Opening;
                view.request_quit(window, cx);
                assert!(!view.pending_quit_after_save);
                assert_eq!(quit_count.load(Ordering::SeqCst), 0);
                view.file_op = FileOp::Idle;
                // A later ordinary Save must NOT close the app.
                view.complete_after_save(
                    &open_submitted,
                    (*open_submitted).clone(),
                    config_dir.join("a.lumien.json").to_string_lossy().into_owned(),
                    None,
                    None,
                    None,
                    window,
                    cx,
                );
            });
            assert_eq!(quit_count.load(Ordering::SeqCst), 0);
            assert!(!editor.read(cx).is_closing());

            // LUM-011 / R2-07: Duplicate, add_widget, add_sensor, and growing text edit near 15 MB
            // are all rejected without changing selection or history.
            let mut huge = empty_scene();
            let mut w = create_widget(WidgetKind::Text, 100, 100);
            w.extra.insert(
                "blob".into(),
                serde_json::Value::String("z".repeat(9_000_000)),
            );
            let wid = w.id.clone();
            huge.widgets.push(w);
            editor.update(cx, |view, cx| {
                view.replace_document(huge, None, false, window, cx);
                view.selected.insert(wid.clone());
                let past_before = view.history.past.len();
                view.duplicate(window, cx);
                assert_eq!(view.scene().widgets.len(), 1);
                assert_eq!(view.history.past.len(), past_before);
                assert!(view.selected.contains(&wid));
                assert!(view.status.contains("15 MB"));
            });

            // Build a valid scene just under 15 MB so adding a widget or growing text exceeds limit.
            let mut near_limit = empty_scene();
            let mut w = create_widget(WidgetKind::Text, 100, 100);
            w.extra.insert("blob".into(), serde_json::Value::String(String::new()));
            near_limit.widgets.push(w);
            let overhead = serde_json::to_string_pretty(&near_limit).unwrap().len();
            near_limit.widgets[0].extra.insert(
                "blob".into(),
                serde_json::Value::String("a".repeat(MAX_SCENE_BYTES - overhead - 20)),
            );
            assert!(check_scene_byte_limit(&near_limit).is_ok());
            let near_id = near_limit.widgets[0].id.clone();
            editor.update(cx, |view, cx| {
                view.replace_document(near_limit, None, false, window, cx);
                view.selected.insert(near_id.clone());
                let past_before = view.history.past.len();
                view.add_widget(WidgetKind::Text, window, cx);
                assert_eq!(view.scene().widgets.len(), 1);
                assert_eq!(view.history.past.len(), past_before);
                assert!(view.selected.contains(&near_id));

                view.add_sensor("CPU load", "CPU", "0", window, cx);
                assert_eq!(view.scene().widgets.len(), 1);
                assert_eq!(view.history.past.len(), past_before);

                let text_before = view.scene().widgets[0].text.clone();
                view.preview_widget_edit(|item| item.text = "b".repeat(100), cx);
                assert_eq!(view.scene().widgets[0].text, text_before);
            });

            // R2-03: Failed quit signal delivery rolls back closing and keeps editing enabled.
            quit_allow.store(false, Ordering::SeqCst);
            let clean_submitted = Arc::clone(&editor.read(cx).history.scene);
            editor.update(cx, |view, cx| {
                view.complete_after_save(
                    &clean_submitted,
                    (*clean_submitted).clone(),
                    config_dir.join("a.lumien.json").to_string_lossy().into_owned(),
                    None,
                    None,
                    None,
                    window,
                    cx,
                );
                view.request_quit(window, cx);
                assert!(!view.is_closing(), "failed signal delivery must roll back closing");
            });

            // LUM-003 / R2-03 / R2-05: Quit during Save->New takes priority over New, sets closing,
            // and refuses subsequent edits.
            quit_allow.store(true, Ordering::SeqCst);
            let save_submitted = Arc::clone(&editor.read(cx).history.scene);
            editor.update(cx, |view, cx| {
                view.file_op = FileOp::Saving;
                view.request_quit(window, cx);
                assert_eq!(quit_count.load(Ordering::SeqCst), 0);
                assert!(view.pending_quit_after_save);
                view.file_op = FileOp::Idle;
                view.complete_after_save(
                    &save_submitted,
                    (*save_submitted).clone(),
                    config_dir.join("a.lumien.json").to_string_lossy().into_owned(),
                    None,
                    None,
                    Some(PendingDocAction::New),
                    window,
                    cx,
                );
            });
            assert_eq!(quit_count.load(Ordering::SeqCst), 1);
            assert!(editor.read(cx).is_closing());

            // While closing, further edits and duplicate quit calls are ignored.
            let count_before = editor.read(cx).scene().widgets.len();
            editor.update(cx, |view, cx| {
                view.add_widget(WidgetKind::Text, window, cx);
                view.request_quit(window, cx);
            });
            assert_eq!(editor.read(cx).scene().widgets.len(), count_before);
            assert_eq!(quit_count.load(Ordering::SeqCst), 1);
        })
        .unwrap();

        let _ = std::fs::remove_dir_all(&config_dir);
    }
}
