//! Native Windows notification-area tray icon, show/hide HWND lifecycle, and menu commands.

use lumien_core::worker::BRIGHTNESS_PRESETS;
use std::sync::Arc;
use tray_icon::menu::{ContextMenu, Menu, MenuEvent, MenuItem, Submenu};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMenuItemID, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_HIDE,
    SW_RESTORE, SW_SHOW,
};

pub fn show_hwnd(hwnd: isize) {
    unsafe {
        if IsIconic(hwnd as _) != 0 {
            ShowWindow(hwnd as _, SW_RESTORE);
        }
        ShowWindow(hwnd as _, SW_SHOW);
        SetForegroundWindow(hwnd as _);
    }
}

pub fn hide_hwnd(hwnd: isize) {
    unsafe {
        ShowWindow(hwnd as _, SW_HIDE);
    }
}

pub fn is_hwnd_active(hwnd: isize) -> bool {
    unsafe { IsWindowVisible(hwnd as _) != 0 && IsIconic(hwnd as _) == 0 }
}

pub struct TrayHost {
    _tray: TrayIcon,
    menu_ids: Vec<u32>,
}

pub enum TrayCommand {
    ShowSettings,
    SetBrightness(u8),
    Close,
}

impl TrayHost {
    pub fn menu_ids(&self) -> &[u32] {
        &self.menu_ids
    }

    pub fn install(
        on_command: impl Fn(TrayCommand) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let on_command = Arc::new(on_command);
        let on_tray = Arc::clone(&on_command);
        TrayIconEvent::set_event_handler(Some(move |event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            ) {
                on_tray(TrayCommand::ShowSettings);
            }
        }));
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let cmd = match event.id.as_ref() {
                "settings" => Some(TrayCommand::ShowSettings),
                "close" => Some(TrayCommand::Close),
                id => BRIGHTNESS_PRESETS
                    .iter()
                    .find(|(preset, _)| *preset == id)
                    .map(|(_, value)| TrayCommand::SetBrightness(*value)),
            };
            if let Some(cmd) = cmd {
                on_command(cmd);
            }
        }));

        let menu = Menu::new();
        let settings = MenuItem::with_id("settings", "Settings", true, None);
        let brightness = Submenu::new("LCD brightness", true);
        for (id, value) in BRIGHTNESS_PRESETS {
            brightness
                .append(&MenuItem::with_id(id, format!("{value}%"), true, None))
                .map_err(|e| e.to_string())?;
        }
        let close = MenuItem::with_id("close", "Close", true, None);
        menu.append_items(&[&settings, &brightness, &close])
            .map_err(|e| e.to_string())?;

        let mut menu_ids = vec![unsafe { GetMenuItemID(menu.hpopupmenu() as _, 0) }];
        menu_ids.extend((0..4).map(|i| unsafe { GetMenuItemID(brightness.hpopupmenu() as _, i) }));
        menu_ids.push(unsafe { GetMenuItemID(menu.hpopupmenu() as _, 2) });

        let icon = tray_icon::Icon::from_resource(1, None).map_err(|e| e.to_string())?;
        let tray = TrayIconBuilder::new()
            .with_tooltip("Lumien")
            .with_menu(Box::new(menu))
            .with_icon(icon)
            .with_menu_on_left_click(false)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            _tray: tray,
            menu_ids,
        })
    }
}
