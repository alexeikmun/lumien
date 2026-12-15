use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, App, AppContext as _, Context, Entity, SharedString,
    TestAppContext, Window, WindowHandle,
};
use lumien_core::prefs::load_prefs;
use lumien::assets::load_bundled_fonts;
use lumien::editor::{register_key_bindings, EditorConfig, EditorView};
use lumien::preview::TelemetrySnapshot;
use lumien::theme::apply_lumien_theme;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

fn open_root_window<V: gpui_kit::Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (WindowHandle<Root>, Entity<V>) {
    let mut content = None;
    let window = cx.open_window(size(px(1280.), px(900.)), |window, cx: &mut Context<Root>| {
        let view = build(window, cx);
        content = Some(view.clone());
        Root::new(view, window, cx)
    });
    (window, content.expect("window built"))
}

fn temp_config_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lumien-ui-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[gpui_kit::test]
fn editor_workflow_add_nudge_undo_background_and_dirty_prompt(cx: &mut TestAppContext) {
    let config_dir = temp_config_dir("workflow");
    cx.update(|cx| {
        gpui_kit::init(cx);
        load_bundled_fonts(cx);
        apply_lumien_theme(cx);
        register_key_bindings(cx);
    });

    let cfg = config_dir.clone();
    let (handle, editor) = open_root_window(cx, move |window, cx| {
        cx.new(|cx| {
            EditorView::new(
                EditorConfig {
                    config_dir: cfg,
                    enable_hardware: false,
                    hwnd: None,
                    on_quit_confirmed: None,
                },
                window,
                cx,
            )
        })
    });

    let window_handle: AnyWindowHandle = handle.into();
    cx.update_window(window_handle, |_, window, cx| {
        window.render_frame(cx);

        assert_eq!(window.find("save-state").label(), Some("Unsaved"));
        assert_eq!(window.find("status-bar").label(), Some("Ready"));
        assert_eq!(editor.read(cx).scene().widgets.len(), 4);

        // Add all 6 widget kinds, focus the newly added MemoryBar on canvas, nudge, undo, redo.
        for tile in [
            "add-metric",
            "add-text",
            "add-disk",
            "add-cpu-history",
            "add-gpu-history",
            "add-memory-bar",
        ] {
            window.click(tile, cx);
        }
        assert_eq!(editor.read(cx).scene().widgets.len(), 10);
        assert_eq!(window.find("save-state").label(), Some("Unsaved"));

        let last_id = editor.read(cx).scene().widgets.last().unwrap().id.clone();
        let initial_x = editor.read(cx).scene().widgets.last().unwrap().x;
        let canvas_id: SharedString = format!("canvas-widget-{last_id}").into();
        window.click(canvas_id, cx);
        window.press("right", cx);
        assert_eq!(editor.read(cx).scene().widgets.last().unwrap().x, initial_x + 1);

        window.press("ctrl-z", cx);
        assert_eq!(editor.read(cx).scene().widgets.last().unwrap().x, initial_x);

        window.press("ctrl-y", cx);
        assert_eq!(editor.read(cx).scene().widgets.last().unwrap().x, initial_x + 1);

        // Switch to Background -> Solid -> select swatch #2 (#18262e), then swatch #3, then undo.
        window.within("sidebar-tabs").click(1usize, cx);
        window.within("bg-subtabs").click(1usize, cx);
        window.click("solid-swatch-2", cx);
        assert_eq!(editor.read(cx).scene().bg_type, "solid");
        assert_eq!(editor.read(cx).scene().bg_color, "#18262e");
        assert_eq!(editor.read(cx).solid_color(), "#18262e");
        assert_eq!(load_prefs(&config_dir).lumien_solid_color, "#18262e");

        window.click("solid-swatch-3", cx);
        assert_eq!(editor.read(cx).scene().bg_color, "#0a192f");
        assert_eq!(editor.read(cx).solid_color(), "#0a192f");

        window.click("undo-btn", cx);
        assert_eq!(editor.read(cx).scene().bg_color, "#18262e");
        assert_eq!(editor.read(cx).solid_color(), "#18262e");

        window.click("redo-btn", cx);
        assert_eq!(editor.read(cx).scene().bg_color, "#0a192f");
        assert_eq!(editor.read(cx).solid_color(), "#0a192f");

        window.click("undo-btn", cx);
        assert_eq!(editor.read(cx).scene().bg_color, "#18262e");
        assert_eq!(editor.read(cx).solid_color(), "#18262e");

        // Trigger New layout while dirty -> confirm Don't save -> clean empty scene.
        window.click("new-btn", cx);
        window.render_frame(cx);
        assert!(window.try_find("unsaved-discard").is_some());
        window.click("unsaved-discard", cx);
        window.render_frame(cx);
        assert!(editor.read(cx).scene().widgets.is_empty());
        assert_eq!(window.find("save-state").label(), Some("Not saved"));
        assert!(!editor.read(cx).is_dirty());

        // Live telemetry snapshot must not dirty a clean document.
        let mut readings = HashMap::new();
        readings.insert("cpu_load".into(), Some(77.0));
        editor.update(cx, |view, cx| {
            view.set_telemetry_snapshot(
                TelemetrySnapshot {
                    readings,
                    ..Default::default()
                },
                cx,
            );
        });
        window.render_frame(cx);
        assert!(!editor.read(cx).is_dirty());
    })
    .unwrap();

    let _ = fs::remove_dir_all(&config_dir);
}

#[gpui_kit::test]
fn lum_003_tray_quit_prompts_when_dirty_and_exits_immediately_when_clean(cx: &mut TestAppContext) {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let config_dir = temp_config_dir("quit-guard");
    cx.update(|cx| {
        gpui_kit::init(cx);
        load_bundled_fonts(cx);
        apply_lumien_theme(cx);
        register_key_bindings(cx);
    });

    let quit_count = Arc::new(AtomicUsize::new(0));
    let quit_cb_count = Arc::clone(&quit_count);
    let cfg = config_dir.clone();
    let (handle, editor) = open_root_window(cx, move |window, cx| {
        cx.new(|cx| {
            EditorView::new(
                EditorConfig {
                    config_dir: cfg,
                    enable_hardware: false,
                    hwnd: None,
                    on_quit_confirmed: Some(Arc::new(move || {
                        quit_cb_count.fetch_add(1, Ordering::SeqCst);
                        true
                    })),
                },
                window,
                cx,
            )
        })
    });

    let window_handle: AnyWindowHandle = handle.into();
    cx.update_window(window_handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(editor.read(cx).is_dirty());

        // Dirty quit must open prompt instead of confirming exit.
        editor.update(cx, |view, cx| view.request_quit(window, cx));
        window.render_frame(cx);
        assert_eq!(quit_count.load(Ordering::SeqCst), 0);
        assert!(window.try_find("unsaved-discard").is_some());

        // Cancel keeps the editor alive.
        window.click("unsaved-cancel", cx);
        window.render_frame(cx);
        assert_eq!(quit_count.load(Ordering::SeqCst), 0);

        // Request quit again and choose "Don't save" -> confirms quit and locks further edits (R2-03).
        editor.update(cx, |view, cx| view.request_quit(window, cx));
        window.render_frame(cx);
        window.click("unsaved-discard", cx);
        window.render_frame(cx);
        assert_eq!(quit_count.load(Ordering::SeqCst), 1);
        assert!(editor.read(cx).is_closing());

        // Edits and document commands after confirmed quit are refused.
        let count_before = editor.read(cx).scene().widgets.len();
        window.click("add-text", cx);
        window.click("new-btn", cx);
        window.render_frame(cx);
        assert_eq!(editor.read(cx).scene().widgets.len(), count_before);
    })
    .unwrap();

    // Open a clean window and confirm quit exits immediately without prompting.
    let clean_quit = Arc::new(AtomicUsize::new(0));
    let clean_cb = Arc::clone(&clean_quit);
    let cfg2 = config_dir.clone();
    let (handle2, editor2) = open_root_window(cx, move |window, cx| {
        cx.new(|cx| {
            EditorView::new(
                EditorConfig {
                    config_dir: cfg2,
                    enable_hardware: false,
                    hwnd: None,
                    on_quit_confirmed: Some(Arc::new(move || {
                        clean_cb.fetch_add(1, Ordering::SeqCst);
                        true
                    })),
                },
                window,
                cx,
            )
        })
    });
    let window_handle2: AnyWindowHandle = handle2.into();
    cx.update_window(window_handle2, |_, window, cx| {
        window.render_frame(cx);
        window.click("new-btn", cx);
        window.render_frame(cx);
        window.click("unsaved-discard", cx);
        window.render_frame(cx);
        assert!(!editor2.read(cx).is_dirty());

        editor2.update(cx, |view, cx| view.request_quit(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("unsaved-discard").is_none());
        assert_eq!(clean_quit.load(Ordering::SeqCst), 1);
        assert!(editor2.read(cx).is_closing());
    })
    .unwrap();

    let _ = fs::remove_dir_all(&config_dir);
}
