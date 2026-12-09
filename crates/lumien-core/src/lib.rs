//! Shared hardware, document, telemetry, and media backend for Lumien desktop shells.

macro_rules! log_usb {
    ($level:expr, $message:expr $(,)?) => {
        if cfg!(debug_assertions) {
            crate::worker::write_usb_debug($level, $message)
        }
    };
}

pub mod cpu_temperature;
pub mod disk_widget;
pub mod history;
pub mod layout_files;
pub mod load_history;
pub mod monitor_power;
pub mod prefs;
pub mod presets;
pub mod scene;
pub mod video_gallery;
pub mod worker;
pub mod youtube;

use std::ffi::c_void;
use std::path::PathBuf;

#[link(name = "kernel32")]
extern "system" {
    fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
}

pub(crate) unsafe fn wait_for_single_object(handle: *mut c_void, milliseconds: u32) -> u32 {
    WaitForSingleObject(handle, milliseconds)
}

/// Resolves the Lumien roaming configuration directory (`%APPDATA%\dev.lumien.editor`).
pub fn default_config_dir() -> Result<PathBuf, String> {
    let appdata = std::env::var_os("APPDATA")
        .ok_or_else(|| "APPDATA environment variable is not set".to_string())?;
    Ok(PathBuf::from(appdata).join("dev.lumien.editor"))
}
