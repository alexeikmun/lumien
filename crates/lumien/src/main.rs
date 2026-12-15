#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gpui_kit::component::WindowExt as _;
use gpui_kit::{px, size, AppContext as _, Bounds, TitlebarOptions, WindowBounds, WindowOptions};
use lumien_core::{default_config_dir, monitor_power, worker};
use lumien::assets::{load_bundled_fonts, LumienAssets};
use lumien::editor::{register_key_bindings, EditorConfig, EditorView};
use lumien::theme::apply_lumien_theme;
use lumien::tray::{hide_hwnd, show_hwnd, TrayCommand, TrayHost};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::PathBuf;
use std::sync::Arc;

enum AppSignal {
    Tray(TrayCommand),
    Brightness(u8),
    Error(String, String),
    QuitConfirmed,
}

fn parse_config_dir_arg() -> PathBuf {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--config-dir" {
            if let Some(dir) = args.next() {
                return PathBuf::from(dir);
            }
        } else if let Some(s) = arg.to_str() {
            if let Some(dir) = s.strip_prefix("--config-dir=") {
                return PathBuf::from(dir);
            }
        }
    }
    default_config_dir().expect("resolve %APPDATA%\\dev.lumien.editor")
}

fn main() {
    if std::env::args().any(|a| a == "--register-autostart") {
        if let Err(e) = worker::register_elevated_autostart_for_current_exe() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }

    let autostart = worker::is_autostart_launch(std::env::args());
    let skip_autostart_reg = std::env::args().any(|a| a == "--no-autostart-reg");
    let config_dir = parse_config_dir_arg();

    gpui_kit::application()
        .with_assets(LumienAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            load_bundled_fonts(cx);
            apply_lumien_theme(cx);
            register_key_bindings(cx);

            if !skip_autostart_reg {
                worker::ensure_autostart_registered();
            }
            monitor_power::watch();
            worker::start_idle_worker(Some(config_dir.clone()));

            let (signal_tx, signal_rx) = async_channel::unbounded::<AppSignal>();
            let tray_tx = signal_tx.clone();
            let tray = TrayHost::install(move |cmd| {
                let _ = tray_tx.try_send(AppSignal::Tray(cmd));
            })
            .expect("install Windows tray icon");
            let brightness_tx = signal_tx.clone();
            worker::set_brightness_listener(Arc::new(move |value| {
                let _ = brightness_tx.try_send(AppSignal::Brightness(value));
            }));

            cx.spawn(async move |cx| {
                let _keep_tray = tray;
                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(cx.update(|cx| {
                        Bounds::centered(None, size(px(1280.), px(900.)), cx)
                    }))),
                    window_min_size: Some(size(px(1100.), px(700.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Lumien".into()),
                        ..Default::default()
                    }),
                    show: !autostart,
                    focus: !autostart,
                    ..Default::default()
                };

                let open_task = cx.update(|cx| {
                    let config_dir = config_dir.clone();
                    let quit_tx = signal_tx.clone();
                    gpui_kit::open_window(options, cx, move |window, cx| {
                        let hwnd = match HasWindowHandle::window_handle(window)
                            .expect("Win32 window handle")
                            .as_raw()
                        {
                            RawWindowHandle::Win32(raw) => raw.hwnd.get(),
                            _ => unreachable!("Windows target required"),
                        };
                        window.on_window_should_close(cx, move |_, _| {
                            hide_hwnd(hwnd);
                            #[cfg(debug_assertions)]
                            println!("HIDDEN");
                            false
                        });
                        cx.new(|cx| {
                            EditorView::new(
                                EditorConfig {
                                    config_dir,
                                    enable_hardware: true,
                                    hwnd: Some(hwnd),
                                    on_quit_confirmed: Some(Arc::new(move || {
                                        quit_tx.try_send(AppSignal::QuitConfirmed).is_ok()
                                    })),
                                },
                                window,
                                cx,
                            )
                        })
                    })
                });

                let (win_handle, view) = open_task.await.expect("open Lumien main window");
                let hwnd = win_handle
                    .update(cx, |_, window, _| {
                        match HasWindowHandle::window_handle(window)
                            .expect("Win32 window handle")
                            .as_raw()
                        {
                            RawWindowHandle::Win32(raw) => raw.hwnd.get(),
                            _ => unreachable!(),
                        }
                    })
                    .unwrap_or(0);

                #[cfg(debug_assertions)]
                println!("TRAY_READY hwnd={hwnd} ids={:?}", _keep_tray.menu_ids());

                while let Ok(signal) = signal_rx.recv().await {
                    match signal {
                        AppSignal::Brightness(level) => {
                            let _ = win_handle.update(cx, |_, window, cx| {
                                view.update(cx, |editor, cx| {
                                    editor.apply_external_brightness(level, window, cx);
                                });
                            });
                            #[cfg(debug_assertions)]
                            println!("EDITOR_LEVEL {level}");
                        }
                        AppSignal::Error(title, msg) => {
                            let _ = win_handle.update(cx, |_, window, cx| {
                                if view.read(cx).is_closing() {
                                    return;
                                }
                                show_hwnd(hwnd);
                                window.open_alert_dialog(cx, move |alert, _, _| {
                                    alert
                                        .title(title.clone())
                                        .description(msg.clone())
                                        .ok_text("OK")
                                });
                            });
                        }
                        AppSignal::Tray(TrayCommand::ShowSettings) => {
                            let closing = win_handle
                                .update(cx, |_, _, cx| view.read(cx).is_closing())
                                .unwrap_or(true);
                            if !closing {
                                show_hwnd(hwnd);
                                #[cfg(debug_assertions)]
                                println!("SHOWN");
                            }
                        }
                        AppSignal::Tray(TrayCommand::SetBrightness(level)) => {
                            let err_tx = signal_tx.clone();
                            cx.background_executor()
                                .spawn(async move {
                                    if let Err(err) = worker::set_display_brightness(level) {
                                        let _ = err_tx.try_send(AppSignal::Error(
                                            "Could not set LCD brightness".into(),
                                            err,
                                        ));
                                    }
                                })
                                .detach();
                        }
                        AppSignal::Tray(TrayCommand::Close) => {
                            if win_handle
                                .update(cx, |_, window, cx| {
                                    view.update(cx, |editor, cx| {
                                        editor.request_quit(window, cx);
                                    });
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                        AppSignal::QuitConfirmed => break,
                    }
                }

                drop(_keep_tray);
                cx.background_executor()
                    .spawn(async {
                        worker::stop_worker();
                    })
                    .await;
                #[cfg(debug_assertions)]
                println!("CLEAN_EXIT");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
}
