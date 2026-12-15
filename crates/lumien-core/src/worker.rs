//! Hardware USB worker, telemetry polling, brightness control, media actions, and autostart registration.

use crate::disk_widget;
use crate::layout_files;
use crate::load_history;
use crate::monitor_power;
use crate::presets::{self, PresetItem};
use crate::scene::{parse_hex_color, resolve_device_font};
use crate::video_gallery::{self, Video};
use crate::youtube;
use crate::cpu_temperature;

use lumien_device::{enumerate_devices, DisplaySession};
use lumien_protocol::{
    encode_batch_label_update_frame, encode_clear_run_config_frame, encode_run_config_frame,
    parse_ack_payload, parse_device_response_with_source, AckSource, DeviceResponse,
    GroupLabelUpdate, Label, LabelBackground, LabelGroup, LabelTextUpdate, TextAlign,
    CANVAS_HEIGHT, CANVAS_WIDTH,
};
use lumien_telemetry::{drive_letter, format_metric, is_network, mounted_drives, DiskSampler, NetworkRates, NetworkSampler};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

#[allow(clippy::upper_case_acronyms)]
#[repr(C)]
struct FILETIME {
    dw_low_date_time: u32,
    dw_high_date_time: u32,
}

#[allow(clippy::upper_case_acronyms)]
#[repr(C)]
struct MEMORYSTATUSEX {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[allow(dead_code, clippy::upper_case_acronyms)]
#[repr(C)]
struct SYSTEMTIME {
    w_year: u16,
    w_month: u16,
    w_day_of_week: u16,
    w_day: u16,
    w_hour: u16,
    w_minute: u16,
    w_second: u16,
    w_milliseconds: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemTimes(idle: *mut FILETIME, kernel: *mut FILETIME, user: *mut FILETIME) -> i32;
    fn GlobalMemoryStatusEx(stat: *mut MEMORYSTATUSEX) -> i32;
    fn LoadLibraryA(name: *const u8) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    #[allow(dead_code)]
    fn GetLocalTime(lp_system_time: *mut SYSTEMTIME);
}

#[allow(dead_code)]
pub fn hex_preview(data: &[u8]) -> String {
    data.iter()
        .map(|b| format!("{:02X}", b))
        .collect::<Vec<_>>()
        .join(" ")
}

#[inline]
#[allow(unused_variables)]
pub fn write_usb_debug(_level: &str, _msg: &str) {
    #[cfg(debug_assertions)]
    {
        let mut st = std::mem::MaybeUninit::<SYSTEMTIME>::uninit();
        unsafe {
            GetLocalTime(st.as_mut_ptr());
        }
        let st = unsafe { st.assume_init() };
        let line = format!(
            "[{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}] [{:5}] {}\n",
            st.w_year,
            st.w_month,
            st.w_day,
            st.w_hour,
            st.w_minute,
            st.w_second,
            st.w_milliseconds,
            _level,
            _msg
        );
        print!("{}", line);
    }
}

#[repr(C)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

struct GpuMonitor {
    _handle: *mut c_void,
    get_temp: Option<unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> i32>,
    get_util: Option<unsafe extern "system" fn(*mut c_void, *mut NvmlUtilization) -> i32>,
    dev: *mut c_void,
}

unsafe impl Send for GpuMonitor {}
unsafe impl Sync for GpuMonitor {}

static GPU_MONITOR: Mutex<(Option<GpuMonitor>, Option<Instant>)> = Mutex::new((None, None));

fn read_gpu_telemetry(temperature: bool, load: bool) -> (u32, Option<u32>) {
    let mut lock = GPU_MONITOR.lock().unwrap();
    if lock.0.is_none() && lock.1.is_none_or(|at| at.elapsed() >= Duration::from_secs(60)) {
        lock.1 = Some(Instant::now());
        unsafe {
            let lib = LoadLibraryA(c"nvml.dll".as_ptr().cast());
            if !lib.is_null() {
                let init_fn: Option<unsafe extern "system" fn() -> i32> =
                    std::mem::transmute(GetProcAddress(lib, c"nvmlInit_v2".as_ptr().cast()));
                let get_handle_fn: Option<unsafe extern "system" fn(u32, *mut *mut c_void) -> i32> =
                    std::mem::transmute(GetProcAddress(
                        lib,
                        c"nvmlDeviceGetHandleByIndex_v2".as_ptr().cast(),
                    ));
                let get_temp: Option<unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> i32> =
                    std::mem::transmute(GetProcAddress(
                        lib,
                        c"nvmlDeviceGetTemperature".as_ptr().cast(),
                    ));
                let get_util: Option<
                    unsafe extern "system" fn(*mut c_void, *mut NvmlUtilization) -> i32,
                > = std::mem::transmute(GetProcAddress(
                    lib,
                    c"nvmlDeviceGetUtilizationRates".as_ptr().cast(),
                ));

                if let (Some(init), Some(get_handle)) = (init_fn, get_handle_fn) {
                    if init() == 0 {
                        let mut dev: *mut c_void = std::ptr::null_mut();
                        if get_handle(0, &mut dev) == 0 && !dev.is_null() {
                            lock.0 = Some(GpuMonitor {
                                _handle: lib,
                                get_temp,
                                get_util,
                                dev,
                            });
                        } else {
                            let shutdown: Option<unsafe extern "system" fn() -> i32> =
                                std::mem::transmute(GetProcAddress(
                                    lib,
                                    c"nvmlShutdown".as_ptr().cast(),
                                ));
                            if let Some(shutdown) = shutdown {
                                shutdown();
                            }
                        }
                    }
                }
                if lock.0.is_none() {
                    FreeLibrary(lib);
                }
            }
        }
    }

    if let Some(ref gpu) = lock.0 {
        let mut temp = 0u32;
        let mut util = NvmlUtilization { gpu: 0, memory: 0 };
        if let Some(f_temp) = gpu.get_temp.filter(|_| temperature) {
            unsafe {
                f_temp(gpu.dev, 0, &mut temp);
            }
        }
        let load = gpu.get_util.filter(|_| load).and_then(|read| {
            (unsafe { read(gpu.dev, &mut util) } == 0).then_some(util.gpu)
        });
        return (temp, load);
    }
    (0, None)
}

fn read_ram_load() -> u32 {
    let mut stat = std::mem::MaybeUninit::<MEMORYSTATUSEX>::uninit();
    unsafe {
        let ptr = stat.as_mut_ptr();
        (*ptr).dw_length = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(ptr) != 0 {
            (*ptr).dw_memory_load
        } else {
            0
        }
    }
}

fn filetime_to_u64(ft: &FILETIME) -> u64 {
    ((ft.dw_high_date_time as u64) << 32) | (ft.dw_low_date_time as u64)
}

struct CpuSample {
    at: Instant,
    idle: u64,
    total: u64,
    load: u32,
}

static LAST_CPU_TIMES: Mutex<Option<CpuSample>> = Mutex::new(None);
static NETWORK: LazyLock<Mutex<NetworkSampler>> =
    LazyLock::new(|| Mutex::new(NetworkSampler::default()));

fn read_network_rates() -> Option<NetworkRates> {
    NETWORK.lock().ok()?.sample().ok().flatten()
}

fn read_cpu_load() -> u32 {
    let mut last = LAST_CPU_TIMES.lock().unwrap();
    let now = Instant::now();
    if let Some(sample) = &*last {
        if now.duration_since(sample.at) < Duration::from_millis(900) {
            return sample.load;
        }
    }
    let mut idle = FILETIME {
        dw_low_date_time: 0,
        dw_high_date_time: 0,
    };
    let mut kernel = FILETIME {
        dw_low_date_time: 0,
        dw_high_date_time: 0,
    };
    let mut user = FILETIME {
        dw_low_date_time: 0,
        dw_high_date_time: 0,
    };

    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return 0;
    }

    let idle = filetime_to_u64(&idle);
    let total = filetime_to_u64(&kernel) + filetime_to_u64(&user);
    let load = last.as_ref().map_or(0, |sample| {
        let elapsed = total.saturating_sub(sample.total);
        let busy = elapsed.saturating_sub(idle.saturating_sub(sample.idle));
        (busy * 100).checked_div(elapsed).unwrap_or(0) as u32
    });
    *last = Some(CpuSample {
        at: now,
        idle,
        total,
        load,
    });
    load
}

#[derive(Clone)]
struct ActiveBinding {
    group_id: u32,
    label_id: u32,
    sensor: String,
    disk: Option<(char, usize)>,
    history_title: Option<&'static str>,
    memory_bar: bool,
}

fn binding_update(binding: &ActiveBinding, value: Option<f64>, history: &str) -> GroupLabelUpdate {
    if binding.memory_bar {
        return lumien_protocol::memory_bar::update(binding.group_id, value);
    }
    if let Some((drive, steps)) = binding.disk {
        return disk_widget::update(binding.group_id, steps, DISKS.sample(drive));
    }
    let (mut text, unit) = format_metric(&binding.sensor, value);
    if let Some(title) = binding.history_title {
        text = load_history::row(title, history, value);
    }
    let mut label_texts = vec![LabelTextUpdate {
        label_id: binding.label_id,
        text,
    }];
    if is_network(&binding.sensor) {
        label_texts.push(LabelTextUpdate {
            label_id: binding.label_id + 1,
            text: unit.into(),
        });
    }
    GroupLabelUpdate {
        group_id: binding.group_id,
        label_texts,
    }
}

// Hold this lock through stop/join and the complete command/ACK transaction.
static SYNC_WORKER: Mutex<Option<SyncWorker>> = Mutex::new(None);
type BrightnessListener = Arc<dyn Fn(u8) + Send + Sync>;
static BRIGHTNESS_LISTENER: Mutex<Option<BrightnessListener>> = Mutex::new(None);

pub fn set_brightness_listener(listener: BrightnessListener) {
    if let Ok(mut slot) = BRIGHTNESS_LISTENER.lock() {
        *slot = Some(listener);
    }
}

struct LiveDisplay {
    usb: DisplaySession,
    resumes: u64,
    background: Option<String>,
}

impl LiveDisplay {
    fn is_current(&self) -> bool {
        self.resumes == monitor_power::state().resumes && self.usb.is_reading()
    }
}

fn reuse_background(
    active: Option<&str>,
    requested: &str,
    reuse: bool,
    current_session: bool,
) -> bool {
    reuse && current_session && active == Some(requested)
}

struct SyncWorker {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Option<LiveDisplay>>>,
    restore: Arc<Restore>,
}

impl SyncWorker {
    fn start(dev: Option<LiveDisplay>, restore: Arc<Restore>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let worker_restore = Arc::clone(&restore);
        let thread =
            std::thread::spawn(move || run_sync_worker(&worker_stop, dev, &worker_restore));
        Self {
            stop,
            thread: Some(thread),
            restore,
        }
    }

    fn stop(&mut self) -> Option<LiveDisplay> {
        monitor_power::stop(&self.stop);
        self.thread.take()?.join().ok().flatten()
    }
}

impl Drop for SyncWorker {
    fn drop(&mut self) {
        drop(self.stop());
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct LayoutWidget {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub visible: bool,
    pub locked: bool,
    pub text: String,
    pub color: String,
    pub background: String,
    #[serde(rename = "fontSize")]
    pub font_size: u32,
    pub value: f64,
    pub binding: String,
    #[serde(default)]
    pub drive: Option<String>,
    #[serde(default, rename = "barColor")]
    pub bar_color: Option<String>,
    #[serde(default, rename = "trackColor")]
    pub track_color: Option<String>,
    #[serde(default = "default_font_family", rename = "fontFamily", alias = "font_family")]
    pub font_family: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
}

fn default_font_family() -> String {
    "roboto".to_string()
}

#[derive(Debug, Serialize, Deserialize)]
struct LayoutScene {
    version: u32,
    name: String,
    width: u32,
    height: u32,
    widgets: Vec<LayoutWidget>,
    #[serde(default = "default_bg_type", rename = "bgType", alias = "bg_type")]
    #[allow(dead_code)]
    bg_type: String,
    #[serde(default = "default_bg_color", rename = "bgColor", alias = "bg_color")]
    #[allow(dead_code)]
    bg_color: String,
}

fn default_bg_type() -> String {
    "preset".to_string()
}

fn default_bg_color() -> String {
    "#000000".to_string()
}

fn blocks_usb(image: &[u16], pid: u32, own_pid: u32) -> bool {
    pid != own_pid
        && [
            "KANALI.exe",
            "Screen.exe",
            "UDB.exe",
            "lumien-app.exe",
            "lumien.exe",
            "lumien-cli.exe",
        ]
        .iter()
        .any(|name| {
            name.len() == image.len()
                && name
                    .bytes()
                    .zip(image)
                    .all(|(a, &b)| u8::try_from(b).is_ok_and(|b| a.eq_ignore_ascii_case(&b)))
        })
}

#[repr(C)]
struct ProcessEntry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    priority: i32,
    flags: u32,
    image: [u16; 260],
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
    fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry) -> i32;
    fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry) -> i32;
    fn GetLastError() -> u32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

// ponytail: cache clean process-table snapshots for 3s to avoid redundant Toolhelp32 scans
// across back-to-back brightness/apply calls; cleared immediately on USB errors or reconnect.
const USB_PREFLIGHT_CACHE_TTL: Duration = Duration::from_secs(3);
static LAST_USB_CHANNEL_OK: Mutex<Option<Instant>> = Mutex::new(None);

fn invalidate_usb_channel_cache() {
    if let Ok(mut guard) = LAST_USB_CHANNEL_OK.lock() {
        *guard = None;
    }
}

pub fn list_blocking_usb_processes() -> Result<Vec<(String, u32)>, String> {
    const TH32CS_SNAPPROCESS: u32 = 2;
    const ERROR_NO_MORE_FILES: u32 = 18;
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == lumien_device::INVALID_HANDLE_VALUE {
        invalidate_usb_channel_cache();
        return Err(format!(
            "Cannot check USB prerequisites: {}",
            std::io::Error::last_os_error()
        ));
    }
    let own_pid = std::process::id();
    let mut entry: ProcessEntry = unsafe { std::mem::zeroed() };
    entry.size = std::mem::size_of::<ProcessEntry>() as u32;
    let result = (|| {
        if unsafe { Process32FirstW(snapshot, &mut entry) } == 0 {
            return Err(format!(
                "Cannot check USB prerequisites: {}",
                std::io::Error::last_os_error()
            ));
        }
        let mut blockers = Vec::new();
        loop {
            let len = entry
                .image
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.image.len());
            let image = &entry.image[..len];
            if blocks_usb(image, entry.pid, own_pid) {
                blockers.push((String::from_utf16_lossy(image), entry.pid));
            }
            if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                return if unsafe { GetLastError() } == ERROR_NO_MORE_FILES {
                    Ok(blockers)
                } else {
                    Err(format!(
                        "Cannot check USB prerequisites: {}",
                        std::io::Error::last_os_error()
                    ))
                };
            }
        }
    })();
    unsafe {
        CloseHandle(snapshot);
    }
    result
}

fn evaluate_usb_blockers(blockers: Result<Vec<(String, u32)>, String>) -> Result<(), String> {
    match blockers? {
        list if list.is_empty() => Ok(()),
        list => {
            let (image, pid) = &list[0];
            Err(format!(
                "Close {image} (PID {pid}) to avoid concurrent USB traffic"
            ))
        }
    }
}

pub fn ensure_usb_channel_available() -> Result<(), String> {
    if let Ok(guard) = LAST_USB_CHANNEL_OK.lock() {
        if guard.is_some_and(|at| at.elapsed() < USB_PREFLIGHT_CACHE_TTL) {
            return Ok(());
        }
    }
    ensure_usb_channel_available_fresh()
}

pub fn ensure_usb_channel_available_fresh() -> Result<(), String> {
    let result = evaluate_usb_blockers(list_blocking_usb_processes());
    if let Ok(mut guard) = LAST_USB_CHANNEL_OK.lock() {
        *guard = result.is_ok().then(Instant::now);
    }
    result
}

pub fn is_device_connected() -> bool {
    !enumerate_devices().is_empty()
}

pub fn device_connection_status() -> (bool, String) {
    if is_device_connected() {
        (true, "Connected (TRYX Panorama SE)".to_string())
    } else {
        (false, "Disconnected (No device found)".to_string())
    }
}

pub fn get_device_status() -> Result<String, String> {
    Ok(device_connection_status().1)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensor {
    CpuLoad,
    CpuTemp,
    Ram,
    GpuLoad,
    GpuTemp,
    NetworkDownload,
    NetworkUpload,
}

impl Sensor {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::CpuLoad => "cpu_load",
            Self::CpuTemp => "cpu_temp",
            Self::Ram => "ram",
            Self::GpuLoad => "gpu_load",
            Self::GpuTemp => "gpu_temp",
            Self::NetworkDownload => "network_download",
            Self::NetworkUpload => "network_upload",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "cpu_load" => Some(Self::CpuLoad),
            "cpu_temp" => Some(Self::CpuTemp),
            "ram" => Some(Self::Ram),
            "gpu_load" => Some(Self::GpuLoad),
            "gpu_temp" => Some(Self::GpuTemp),
            "network_download" => Some(Self::NetworkDownload),
            "network_upload" => Some(Self::NetworkUpload),
            _ => None,
        }
    }

    pub fn for_binding(binding: &str) -> Self {
        match binding {
            "CPU temperature" => Self::CpuTemp,
            "GPU load" => Self::GpuLoad,
            "GPU temperature" => Self::GpuTemp,
            "Memory usage" => Self::Ram,
            "Network download" => Self::NetworkDownload,
            "Network upload" => Self::NetworkUpload,
            _ => Self::CpuLoad,
        }
    }
}

fn read_sensors(keys: &[Sensor]) -> HashMap<Sensor, Option<f64>> {
    use Sensor::*;
    let gpu_temp = keys.contains(&GpuTemp);
    let gpu_load = keys.contains(&GpuLoad);
    let gpu = (gpu_temp || gpu_load).then(|| read_gpu_telemetry(gpu_temp, gpu_load));
    let network = (keys.contains(&NetworkDownload) || keys.contains(&NetworkUpload))
        .then(read_network_rates)
        .flatten();
    let mut readings = HashMap::with_capacity(keys.len());
    for &key in keys {
        readings.entry(key).or_insert_with(|| match key {
            CpuLoad => Some(read_cpu_load() as f64),
            CpuTemp => cpu_temperature::read(),
            Ram => Some(read_ram_load() as f64),
            GpuTemp => gpu.map(|(temp, _)| temp as f64),
            GpuLoad => gpu.and_then(|(_, load)| load).map(f64::from),
            NetworkDownload => network.map(|r| r.download),
            NetworkUpload => network.map(|r| r.upload),
        });
    }
    readings
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Telemetry {
    pub readings: HashMap<Sensor, Option<f64>>,
    pub cpu_temp_status: Option<String>,
    pub disks: HashMap<char, Option<disk_widget::DiskReading>>,
    pub histories: HashMap<Sensor, String>,
}

fn record_histories(
    keys: &[Sensor],
    readings: &HashMap<Sensor, Option<f64>>,
) -> HashMap<Sensor, String> {
    keys.iter()
        .filter(|key| matches!(key, Sensor::CpuLoad | Sensor::GpuLoad))
        .map(|&key| {
            (
                key,
                load_history::record(key, readings.get(&key).copied().flatten()),
            )
        })
        .collect()
}

static DISKS: LazyLock<DiskSampler> = LazyLock::new(DiskSampler::default);

pub fn get_telemetry(
    keys: Vec<Sensor>,
    drives: Option<Vec<String>>,
    history_keys: Option<Vec<Sensor>>,
) -> Result<Telemetry, String> {
    let drives = drives
        .unwrap_or_default()
        .into_iter()
        .map(|value| drive_letter(&value).ok_or("Disk usage requires a drive letter from A to Z."))
        .collect::<Result<Vec<_>, _>>()?;
    let readings = read_sensors(&keys);
    let cpu_temp_status = keys
        .contains(&Sensor::CpuTemp)
        .then(cpu_temperature::status)
        .flatten();
    let disks = drives
        .into_iter()
        .map(|drive| (drive, DISKS.sample(drive).map(disk_widget::DiskReading::from)))
        .collect();
    let histories = record_histories(&history_keys.unwrap_or_default(), &readings);
    Ok(Telemetry {
        readings,
        cpu_temp_status,
        disks,
        histories,
    })
}

pub fn list_disk_drives() -> Vec<char> {
    mounted_drives()
}

pub fn warm_cpu_temperature() {
    let _ = cpu_temperature::read();
}

fn pause_worker(
    worker: &mut Option<SyncWorker>,
) -> Result<(Option<LiveDisplay>, Arc<Restore>), String> {
    let mut active = worker.take().ok_or("Display worker is shutting down")?;
    let dev = active.stop().filter(LiveDisplay::is_current);
    Ok((dev, Arc::clone(&active.restore)))
}

pub const BRIGHTNESS_PRESETS: [(&str, u8); 4] = [
    ("brightness-25", 25),
    ("brightness-50", 50),
    ("brightness-75", 75),
    ("brightness-100", 100),
];

fn access_brightness_io<C>(
    ctx: &mut C,
    requested: Option<u8>,
    mut check_channel: impl FnMut() -> Result<(), String>,
    mut read_power: impl FnMut(&mut C) -> Result<lumien_protocol::DisplayPower, String>,
    mut write_power: impl FnMut(&mut C, lumien_protocol::DisplayPower) -> Result<(), String>,
    failed_io: &mut bool,
) -> Result<u8, String> {
    // R2-08: Fresh preflight before reading current power; release paused session on blocker/error.
    check_channel().inspect_err(|_| *failed_io = true)?;
    let mut power = read_power(ctx).inspect_err(|_| *failed_io = true)?;
    if let Some(value) = requested.filter(|value| *value != power.brightness) {
        // R2-08: Re-check freshly before mutating brightness.
        check_channel().inspect_err(|_| *failed_io = true)?;
        power.brightness = value;
        write_power(ctx, power).inspect_err(|_| *failed_io = true)?;
    }
    Ok(power.brightness)
}

pub fn access_brightness(requested: Option<u8>) -> Result<u8, String> {
    if requested.is_some_and(|value| value > 100) {
        return Err("Brightness must be between 0 and 100%.".into());
    }
    ensure_usb_channel_available_fresh()?;
    let mut worker = SYNC_WORKER
        .lock()
        .map_err(|_| "USB worker lock poisoned")?;
    let (mut dev, restore) = pause_worker(&mut worker)?;
    let reuse = dev.is_some();
    let mut failed_io = false;
    let result = access_brightness_io(
        &mut dev,
        requested,
        ensure_usb_channel_available_fresh,
        |dev| {
            let session = match dev {
                Some(session) => session,
                None => dev.insert(open_session("brightness")?),
            };
            session.usb.display_power()
        },
        |dev, power| {
            dev.as_mut()
                .expect("session opened during read")
                .usb
                .set_display_power(power)
        },
        &mut failed_io,
    );
    if failed_io || !reuse {
        dev = None;
    }
    *worker = Some(SyncWorker::start(dev, restore));
    if let (Some(_), Ok(value)) = (requested, &result) {
        if let Ok(slot) = BRIGHTNESS_LISTENER.lock() {
            if let Some(listener) = slot.as_ref() {
                listener(*value);
            }
        }
    }
    result
}

pub fn get_display_brightness() -> Result<u8, String> {
    access_brightness(None)
}

pub fn set_display_brightness(value: u8) -> Result<u8, String> {
    access_brightness(Some(value))
}

pub fn clear_display() -> Result<String, String> {
    ensure_usb_channel_available()?;
    let mut worker = SYNC_WORKER
        .lock()
        .map_err(|_| "USB worker lock poisoned")?;
    let frame = encode_clear_run_config_frame();
    let (mut dev, previous) = pause_worker(&mut worker)?;
    match send_layout(&mut dev, &frame) {
        Ok(()) => {
            let restore = Arc::new(Restore {
                frame,
                config_dir: previous.config_dir.clone(),
                bindings: Vec::new(),
                recover_content: true,
                rejected: Arc::new(AtomicBool::new(false)),
            });
            *worker = Some(SyncWorker::start(dev, restore));
            Ok("Display overlay cleared successfully.".into())
        }
        Err(error) => {
            let e = match error {
                Transfer::Failed(e) => {
                    dev = None;
                    e
                }
                Transfer::Rejected(e) => e,
            };
            *worker = Some(SyncWorker::start(dev, previous));
            Err(e)
        }
    }
}

pub fn list_presets(config_dir: &Path) -> Vec<PresetItem> {
    presets::get_all_presets(config_dir)
}

pub fn import_kanali_presets(config_dir: &Path) -> Result<Vec<PresetItem>, String> {
    presets::scan_and_import_kanali(config_dir)
}

pub fn get_active_preset(config_dir: &Path) -> Option<String> {
    presets::read_active_preset(config_dir).filter(|filename| {
        layout_files::is_valid_media_name(filename)
            && (!video_gallery::is_video_filename(filename)
                || video_gallery::resolve_filename(&config_dir.join("youtube"), filename).is_ok())
    })
}

pub fn list_downloaded_videos(config_dir: &Path) -> Result<Vec<Video>, String> {
    video_gallery::list(
        &config_dir.join("youtube"),
        presets::find_ffmpeg(config_dir).as_deref(),
    )
}

pub fn import_mp4_path(config_dir: &Path, source: &Path) -> Result<(), String> {
    let ffmpeg =
        presets::find_ffmpeg(config_dir).ok_or("FFmpeg is required to import MP4 backgrounds")?;
    video_gallery::import_mp4(&config_dir.join("youtube"), source, &ffmpeg)
}

pub fn play_downloaded_video(config_dir: &Path, id: &str) -> Result<String, String> {
    let path = video_gallery::resolve(&config_dir.join("youtube"), id)?;
    play_video_background(config_dir, &path)
}

pub fn remove_downloaded_video(config_dir: &Path, id: &str) -> Result<(), String> {
    video_gallery::remove(&config_dir.join("youtube"), id)
}

pub fn play_youtube(config_dir: &Path, url: &str) -> Result<String, String> {
    static IMPORT: Mutex<()> = Mutex::new(());
    let _import = IMPORT
        .try_lock()
        .map_err(|_| "A YouTube import is already running")?;
    youtube::video_id(url)?;
    let downloader = presets::find_tool("yt-dlp.exe", config_dir)?;
    let ffmpeg =
        presets::find_ffmpeg(config_dir).ok_or("FFmpeg is required to convert YouTube videos")?;
    let path = youtube::prepare(url, &config_dir.join("youtube"), &downloader, &ffmpeg)?;
    play_video_background(config_dir, &path)
}

fn play_video_background(config: &Path, path: &Path) -> Result<String, String> {
    let (filename, size, data) = youtube::open_prepared(path)?;
    change_background(config, filename, false, |dev| {
        youtube::play_prepared(dev, filename, size, data, false)
    })?;
    Ok(filename.into())
}

fn restore_video_background(
    config: &Path,
    dev: &mut DisplaySession,
    filename: &str,
) -> Result<(), BackgroundError> {
    let path = video_gallery::resolve_filename(&config.join("youtube"), filename)
        .map_err(BackgroundError::Local)?;
    let (filename, size, data) = youtube::open_prepared(&path).map_err(BackgroundError::Local)?;
    youtube::play_prepared_typed(dev, filename, size, data, false).map_err(|e| match e {
        youtube::PlayError::Rejected(msg) => BackgroundError::Rejected(msg),
        youtube::PlayError::Uncertain(msg) => BackgroundError::Uncertain(msg),
    })
}

fn change_background(
    config: &Path,
    filename: &str,
    reuse: bool,
    change: impl FnOnce(&mut DisplaySession) -> Result<(), String>,
) -> Result<(), String> {
    let mut worker = SYNC_WORKER
        .lock()
        .map_err(|_| "USB worker lock poisoned")?;
    let (mut dev, previous) = pause_worker(&mut worker)?;
    let mut activated = false;
    let result = (|| {
        if let Err(error) = ensure_usb_channel_available_fresh() {
            dev = None;
            return Err(error);
        }
        if reuse_background(
            dev.as_ref().and_then(|display| display.background.as_deref()),
            filename,
            reuse,
            dev.as_ref().is_some_and(LiveDisplay::is_current),
        ) {
            log_usb!(
                "INFO",
                &format!("Keeping active background {filename} on this USB session.")
            );
            return Ok(());
        }
        if dev.is_none() {
            dev = Some(open_session("change_background")?);
        }
        let session = dev.as_mut().unwrap();
        if let Err(e) = change(&mut session.usb) {
            dev = None;
            return Err(e);
        }
        session.background = Some(filename.into());
        activated = true;
        if let Err(e) = presets::save_active_preset(config, filename) {
            log_usb!(
                "WARN",
                &format!("Could not remember active background: {e}")
            );
        }
        if !previous.frame.is_empty() && !previous.is_rejected() {
            send_layout(&mut dev, &previous.frame).map_err(|error| {
                if matches!(error, Transfer::Failed(_)) {
                    dev = None;
                }
                let (Transfer::Failed(e) | Transfer::Rejected(e)) = error;
                format!("Background switched, but restoring widgets failed: {e}")
            })?;
        }
        Ok(())
    })();
    let restore = if activated && !previous.recover_content {
        Arc::new(Restore {
            recover_content: true,
            rejected: Arc::new(AtomicBool::new(false)),
            ..(*previous).clone()
        })
    } else {
        previous
    };
    *worker = Some(SyncWorker::start(dev, restore));
    result
}

#[derive(Debug, PartialEq, Eq)]
enum BackgroundError {
    Local(String),
    Rejected(String),
    Uncertain(String),
}

impl BackgroundError {
    fn into_string(self) -> String {
        match self {
            Self::Local(s) | Self::Rejected(s) | Self::Uncertain(s) => s,
        }
    }
}

fn activate_media_typed(dev: &mut DisplaySession, file_name: &str) -> Result<(), BackgroundError> {
    let frame = lumien_protocol::encode_work_config_frame(file_name);
    let t0 = std::time::Instant::now();
    dev.write_frame(&frame, Duration::from_millis(2000))
        .map_err(|e| {
            log_usb!(
                "ERROR",
                &format!("Bulk OUT work_config frame failed: {:?}", e)
            );
            BackgroundError::Uncertain(format!("Write failed: {:?}", e))
        })?;
    let payload = dev.read_frame(Duration::from_millis(2000)).map_err(|e| {
        log_usb!(
            "ERROR",
            &format!("Bulk IN WorkConfig ACK failed: {:?}", e)
        );
        BackgroundError::Uncertain(format!("Read failed: {:?}", e))
    })?;
    log_usb!(
        "READ",
        &format!(
            "WorkConfig ACK ({} bytes) in {:?} | Hex: {}",
            payload.len(),
            t0.elapsed(),
            hex_preview(&payload[..std::cmp::min(16, payload.len())])
        )
    );
    match parse_device_response_with_source(&payload) {
        Ok((DeviceResponse::Ack(ack), Some(AckSource::Generic))) if ack.ok => Ok(()),
        Ok((DeviceResponse::Error { code, why }, _)) => {
            log_usb!("WARN", &format!("Device rejected work config command: {code} {why}"));
            Err(BackgroundError::Rejected(
                format!("Device rejected work config command ({code} {why})").trim().to_string(),
            ))
        }
        Ok((DeviceResponse::Ack(ack), _)) if !ack.ok => {
            log_usb!("WARN", "Device rejected work config command.");
            Err(BackgroundError::Rejected("Device rejected work config command.".to_string()))
        }
        Ok((other, src)) => Err(BackgroundError::Uncertain(format!(
            "Unexpected work config reply: {other:?} ({src:?})"
        ))),
        Err(e) => Err(BackgroundError::Uncertain(format!("Invalid ACK: {:?}", e))),
    }
}

fn activate_media(dev: &mut DisplaySession, file_name: &str) -> Result<(), String> {
    activate_media_typed(dev, file_name).map_err(BackgroundError::into_string)
}

fn open_session(command: &str) -> Result<LiveDisplay, String> {
    let resumes = monitor_power::state().resumes;
    DisplaySession::open_first()
        .map(|usb| LiveDisplay {
            usb,
            resumes,
            background: None,
        })
        .map_err(|e| {
            log_usb!("ERROR", &format!("open_first failed during {command}: {:?}", e));
            format!("Failed to open device: {:?}", e)
        })
}

pub fn set_display_background(
    config_dir: &Path,
    file_name: &str,
    reuse: Option<bool>,
) -> Result<String, String> {
    if !layout_files::is_valid_media_name(file_name) {
        return Err("Invalid background media file".into());
    }
    let reuse = reuse.unwrap_or(false);
    if video_gallery::is_video_filename(file_name) {
        change_background(config_dir, file_name, reuse, |dev| {
            restore_video_background(config_dir, dev, file_name)
                .map_err(BackgroundError::into_string)
        })?;
        return Ok("Video playing as background.".into());
    }
    change_background(config_dir, file_name, reuse, |dev| {
        activate_media(dev, file_name)
    })?;
    log_usb!("INFO", "Background media switched successfully.");
    Ok(format!("Background set to {}", file_name))
}

pub fn set_solid_color_background(
    config_dir: &Path,
    color: &str,
    reuse: Option<bool>,
) -> Result<String, String> {
    let (file_name, data) = presets::get_or_create_solid_color_video(config_dir, color)?;

    log_usb!(
        "INFO",
        &format!(
            "Executing set_solid_color_background: {} ({} bytes)",
            file_name,
            data.len()
        )
    );

    change_background(config_dir, &file_name, reuse.unwrap_or(false), |dev| {
        dev.transmit_file(&file_name, &data, Duration::from_millis(2000))
            .map_err(|e| format!("Transmit solid background failed: {e:?}"))?;
        activate_media(dev, &file_name)
    })?;
    log_usb!(
        "INFO",
        &format!("Solid color background ({}) activated successfully.", color)
    );
    Ok(format!("Solid background ({}) activated on display.", color))
}

pub fn apply_scene(config_dir: Option<PathBuf>, scene_json: &str) -> Result<String, String> {
    ensure_usb_channel_available()?;

    let scene: LayoutScene =
        serde_json::from_str(scene_json).map_err(|e| format!("Invalid scene JSON: {}", e))?;

    if scene.width != CANVAS_WIDTH || scene.height != CANVAS_HEIGHT {
        return Err(format!(
            "Invalid canvas size: {}x{}. Expected 2240x1080.",
            scene.width, scene.height
        ));
    }

    let mut groups = Vec::new();
    let mut bindings = Vec::new();

    for (idx, w) in scene.widgets.iter().enumerate() {
        if !w.visible {
            continue;
        }
        if !matches!(
            w.kind.as_str(),
            "Metric value" | "Text" | "Disk usage" | "CPU history" | "GPU history" | "Memory bar"
        ) {
            return Err(format!(
                "Widget '{}' of kind '{}' is not supported on hardware. Keep preview-only.",
                w.name, w.kind
            ));
        }

        let gid = 100 + (idx as u32 * 10);
        if w.kind == "Disk usage" {
            let drive = drive_letter(w.drive.as_deref().unwrap_or("C"))
                .ok_or("Disk usage requires a drive letter from A to Z.")?;
            let (group, steps) = disk_widget::group(w, gid, drive, DISKS.sample(drive))?;
            groups.push(group);
            bindings.push(ActiveBinding {
                group_id: gid,
                label_id: gid + 2,
                sensor: String::new(),
                disk: Some((drive, steps)),
                history_title: None,
                memory_bar: false,
            });
            continue;
        }
        if w.kind == "Memory bar" {
            let mut group = LabelGroup {
                group_id: gid,
                group_x: w.x,
                group_y: w.y,
                group_width: w.width,
                group_height: w.height,
                text_align: TextAlign::Center,
                line_gap: 0,
                labels: Vec::new(),
            };
            lumien_protocol::memory_bar::labels(
                &mut group,
                w.font_size,
                parse_hex_color(&w.color),
                Some(f64::from(read_ram_load())),
            );
            groups.push(lumien_protocol::memory_bar::track_group(&group));
            groups.push(group);
            bindings.push(ActiveBinding {
                group_id: gid,
                label_id: gid + 1,
                sensor: "Memory usage".into(),
                disk: None,
                history_title: None,
                memory_bar: true,
            });
            continue;
        }
        let history = match w.kind.as_str() {
            "CPU history" => Some(("CPU", "CPU load")),
            "GPU history" => Some(("GPU", "GPU load")),
            _ => None,
        };
        let color = parse_hex_color(&w.color);
        let device_font = resolve_device_font(&w.font_family, w.bold, w.italic);
        if !w.value.is_finite()
            || w.value < 0.0
            || w.value > if is_network(&w.binding) { 9_007_199_254_740_991.0 } else { 100.0 }
        {
            return Err("Invalid metric fallback value".into());
        }
        if w.kind == "Metric value" {
            let value = if w.binding == "CPU temperature" {
                cpu_temperature::read()
            } else {
                Some(w.value)
            };
            let (value_text, unit) = format_metric(&w.binding, value);
            let val_size = ((w.font_size as f32 * 1.65).round() as u32).clamp(16, 220);
            let unit_size = ((val_size as f32 * 0.65).round() as u32).clamp(12, 140);
            let title_size = ((w.font_size as f32 * 0.45).round() as u32).clamp(14, 60);

            let label_title = Label {
                label_id: gid + 1,
                line: 1,
                order: 0,
                gap_left: 12,
                background: LabelBackground::None,
                background_color: 0,
                gradient_color: 0,
                text_font: device_font.clone(),
                text_size: title_size,
                text_color: color,
                text: w.text.clone(),
            };
            let label_val = Label {
                label_id: gid + 2,
                line: 0,
                order: 1,
                gap_left: 0,
                background: LabelBackground::None,
                background_color: 0,
                gradient_color: 0,
                text_font: device_font.clone(),
                text_size: val_size,
                text_color: color,
                text: value_text,
            };
            let label_unit = Label {
                label_id: gid + 3,
                line: 0,
                order: 2,
                gap_left: 4,
                background: LabelBackground::None,
                background_color: 0,
                gradient_color: 0,
                text_font: device_font,
                text_size: unit_size,
                text_color: color,
                text: unit.to_string(),
            };
            groups.push(LabelGroup {
                group_id: gid,
                group_x: w.x,
                group_y: w.y,
                group_width: w.width,
                group_height: w.height,
                text_align: TextAlign::Left,
                line_gap: -10,
                labels: vec![label_title, label_val, label_unit],
            });

            bindings.push(ActiveBinding {
                group_id: gid,
                label_id: gid + 2,
                sensor: w.binding.clone(),
                disk: None,
                history_title: None,
                memory_bar: false,
            });
        } else {
            let label = Label {
                label_id: gid + 1,
                line: 0,
                order: 0,
                gap_left: 0,
                background: LabelBackground::None,
                background_color: 0,
                gradient_color: 0,
                text_font: if history.is_some() {
                    resolve_device_font("roboto", w.bold, false)
                } else {
                    device_font
                },
                text_size: if history.is_some() {
                    w.font_size.min(w.width / 24).min(w.height / 2).clamp(1, 300)
                } else {
                    w.font_size
                },
                text_color: color,
                text: history.map_or_else(
                    || w.text.clone(),
                    |(title, _)| load_history::row(title, "", None),
                ),
            };
            groups.push(LabelGroup {
                group_id: gid,
                group_x: w.x,
                group_y: w.y,
                group_width: w.width,
                group_height: w.height,
                text_align: TextAlign::Left,
                line_gap: 0,
                labels: vec![label],
            });
            if let Some((title, sensor)) = history {
                bindings.push(ActiveBinding {
                    group_id: gid,
                    label_id: gid + 1,
                    sensor: sensor.into(),
                    disk: None,
                    history_title: Some(title),
                    memory_bar: false,
                });
            }
        }
    }

    log_usb!(
        "INFO",
        &format!("Encoding scene '{}' ({} widgets)...", scene.name, scene.widgets.len())
    );
    let frame = encode_run_config_frame(&groups).map_err(|e| {
        log_usb!("ERROR", &format!("Geometry/Encoding error: {:?}", e));
        format!("Geometry/Encoding error: {:?}", e)
    })?;

    let mut worker = SYNC_WORKER
        .lock()
        .map_err(|_| "USB worker lock poisoned")?;
    let (mut dev, previous) = pause_worker(&mut worker)?;

    let restore = Arc::new(Restore {
        frame,
        config_dir,
        bindings,
        recover_content: true,
        rejected: Arc::new(AtomicBool::new(false)),
    });
    let message = match send_layout(&mut dev, &restore.frame) {
        Ok(()) => format!(
            "Layout active on display with live 1 Hz updates ({} widgets).",
            groups.len()
        ),
        Err(Transfer::Rejected(e)) => {
            *worker = Some(SyncWorker::start(dev, previous));
            return Err(e);
        }
        Err(Transfer::Failed(e)) => {
            log_usb!(
                "WARN",
                &format!("Display not ready ({e}); layout queued for automatic apply.")
            );
            dev = None;
            "Display is not responding yet. Lumien will apply this layout automatically as soon as it is ready.".to_string()
        }
    };

    *worker = Some(SyncWorker::start(dev, restore));
    Ok(message)
}

#[derive(Debug, PartialEq, Eq)]
enum Transfer {
    Failed(String),
    Rejected(String),
}

#[derive(Debug, PartialEq, Eq)]
enum RestoreError {
    Failed(String),
    Rejected(String),
}

fn send_layout(dev: &mut Option<LiveDisplay>, frame: &[u8]) -> Result<(), Transfer> {
    ensure_usb_channel_available_fresh().map_err(Transfer::Rejected)?;
    if dev.is_none() {
        *dev = Some(open_session("layout").map_err(Transfer::Failed)?);
    }
    send_run_config(&mut dev.as_mut().unwrap().usb, frame)
}

fn classify_layout_response(payload: &[u8]) -> Result<(), Transfer> {
    match parse_device_response_with_source(payload) {
        // R2-02: Only a generic tag-600 OK confirms RunConfig; delayed file-status ACKs indicate desync.
        Ok((DeviceResponse::Ack(ack), Some(AckSource::Generic))) if ack.ok => Ok(()),
        Ok((DeviceResponse::Error { code, why }, _)) => {
            let detail = match (code.is_empty(), why.is_empty()) {
                (false, false) => format!("{code}: {why}"),
                (false, true) => code,
                (true, false) => why,
                (true, true) => "unspecified error".into(),
            };
            log_usb!("WARN", &format!("Device rejected layout frame: {detail}"));
            Err(Transfer::Rejected(format!(
                "Device rejected layout frame ({detail})."
            )))
        }
        Ok((DeviceResponse::Ack(ack), _)) if !ack.ok => {
            log_usb!("WARN", "Device rejected layout frame.");
            Err(Transfer::Rejected("Device rejected layout frame.".to_string()))
        }
        Ok((other, src)) => Err(Transfer::Failed(format!(
            "Unexpected layout response: {other:?} ({src:?})"
        ))),
        Err(e) => Err(Transfer::Failed(format!("Invalid response frame: {:?}", e))),
    }
}

fn send_run_config(dev: &mut DisplaySession, frame: &[u8]) -> Result<(), Transfer> {
    let t0 = std::time::Instant::now();
    dev.write_frame(frame, Duration::from_millis(2000))
        .map_err(|e| {
            log_usb!("ERROR", &format!("Bulk OUT RunConfig failed: {:?}", e));
            Transfer::Failed(format!("Write failed: {:?}", e))
        })?;
    let payload = dev
        .read_frame(Duration::from_millis(2000))
        .map_err(|e| {
            log_usb!("ERROR", &format!("Bulk IN RunConfig ACK failed: {:?}", e));
            Transfer::Failed(format!("Read failed: {:?}", e))
        })?;
    log_usb!(
        "READ",
        &format!(
            "RunConfig ({} bytes) ACK ({} bytes) in {:?} | Hex: {}",
            frame.len(),
            payload.len(),
            t0.elapsed(),
            hex_preview(&payload[..std::cmp::min(16, payload.len())])
        )
    );
    classify_layout_response(&payload)
}

#[derive(Clone)]
struct Restore {
    frame: Vec<u8>,
    config_dir: Option<PathBuf>,
    bindings: Vec<ActiveBinding>,
    recover_content: bool,
    /// Shared across worker restarts (e.g. brightness handoff) so a rejected layout never revives (R2-01).
    rejected: Arc<AtomicBool>,
}

impl Restore {
    fn is_rejected(&self) -> bool {
        self.rejected.load(Ordering::Acquire)
    }

    fn mark_rejected(&self) {
        self.rejected.store(true, Ordering::Release);
    }

    fn can_recover(&self) -> bool {
        self.recover_content && !self.is_rejected()
    }

    fn telemetry_enabled(&self, on: bool) -> bool {
        on && !self.is_rejected() && !self.bindings.is_empty()
    }
}

fn restore_display_with<C>(
    ctx: &mut C,
    media: Option<&str>,
    has_layout: bool,
    mut restore_bg: impl FnMut(&mut C, &str) -> Result<(), BackgroundError>,
    mut restore_layout: impl FnMut(&mut C) -> Result<(), Transfer>,
) -> Result<Option<String>, RestoreError> {
    let mut restored_bg = None;
    let mut bg_rejected = None;
    if let Some(media) = media {
        match restore_bg(ctx, media) {
            Ok(()) => restored_bg = Some(media.to_string()),
            Err(BackgroundError::Local(e)) => log_usb!(
                "WARN",
                &format!("Restore: local background {media} unavailable: {e}")
            ),
            Err(BackgroundError::Rejected(e)) => {
                log_usb!(
                    "WARN",
                    &format!("Restore: background {media} rejected by display: {e}")
                );
                bg_rejected = Some(e);
            }
            // LUM-008: Never reuse a session for RunConfig after uncertain media I/O.
            Err(BackgroundError::Uncertain(e)) => return Err(RestoreError::Failed(e)),
        }
    }
    if !has_layout {
        if let Some(e) = bg_rejected {
            return Err(RestoreError::Rejected(e));
        }
        return Ok(restored_bg);
    }
    match restore_layout(ctx) {
        Ok(()) => Ok(restored_bg),
        Err(Transfer::Failed(e)) => Err(RestoreError::Failed(e)),
        Err(Transfer::Rejected(e)) => Err(RestoreError::Rejected(e)),
    }
}

fn restore_display(dev: &mut LiveDisplay, restore: &Restore) -> Result<(), RestoreError> {
    ensure_usb_channel_available_fresh().map_err(RestoreError::Failed)?;
    dev.background = None;
    let media = restore
        .config_dir
        .as_deref()
        .map(presets::load_active_preset)
        .filter(|m| layout_files::is_valid_media_name(m));
    let config_dir = restore.config_dir.as_deref();
    let restored_bg = restore_display_with(
        &mut dev.usb,
        media.as_deref(),
        !restore.frame.is_empty(),
        |usb, media_name| {
            if video_gallery::is_video_filename(media_name) {
                let config = config_dir.expect("media comes from config_dir");
                restore_video_background(config, usb, media_name)
            } else {
                activate_media_typed(usb, media_name)
            }
        },
        |usb| {
            ensure_usb_channel_available_fresh().map_err(Transfer::Failed)?;
            send_run_config(usb, &restore.frame)
        },
    )?;
    dev.background = restored_bg;
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum SyncAction {
    Complete,
    Reconcile,
    Reconnect,
}

#[allow(clippy::too_many_arguments)]
fn apply_sync_outcome(
    result: Result<bool, RestoreError>,
    on: bool,
    restore: &Restore,
    transitions: u64,
    synced: &mut Option<bool>,
    restore_on_wake: &mut bool,
    attempted_off: &mut Option<u64>,
    backoff: &mut Duration,
) -> SyncAction {
    match result {
        Ok(true) => {
            *synced = Some(on);
            *backoff = Duration::from_secs(1);
            SyncAction::Complete
        }
        Ok(false) => {
            // LUM-005: Power transition superseded this operation; force reconciliation next loop.
            *synced = None;
            SyncAction::Reconcile
        }
        Err(RestoreError::Rejected(e)) => {
            // LUM-007 / R2-01: Retire rejected layout across ticks, resumes, and worker restarts.
            log_usb!(
                "WARN",
                &format!("Display rejected restored content ({e}); retiring queued layout.")
            );
            restore.mark_rejected();
            *restore_on_wake = false;
            *synced = Some(on);
            *backoff = Duration::from_secs(1);
            SyncAction::Complete
        }
        Err(RestoreError::Failed(e)) => {
            log_usb!("WARN", &format!("Monitor power sync failed: {e}"));
            *synced = None;
            if !on {
                *attempted_off = Some(transitions);
            }
            *restore_on_wake = restore.can_recover();
            *backoff = reconnect_backoff(*backoff);
            SyncAction::Reconnect
        }
    }
}

fn reconnect_backoff(previous: Duration) -> Duration {
    (previous * 2).clamp(Duration::from_secs(1), Duration::from_secs(10))
}

fn run_sync_worker(
    stop: &AtomicBool,
    mut dev: Option<LiveDisplay>,
    restore: &Restore,
) -> Option<LiveDisplay> {
    log_usb!(
        "INFO",
        "Layout worker started (1 Hz telemetry, automatic display recovery)."
    );
    let mut seen_resumes = dev
        .as_ref()
        .map_or_else(|| monitor_power::state().resumes, |display| display.resumes);
    let mut synced = None;
    let mut restore_on_wake = dev.is_none() && restore.can_recover();
    let mut attempted_off = None;
    let mut backoff = Duration::from_secs(1);
    let mut failures = 0u32;
    let binding_keys: Vec<_> = restore
        .bindings
        .iter()
        .map(|binding| {
            binding
                .disk
                .is_none()
                .then(|| Sensor::for_binding(&binding.sensor))
        })
        .collect();
    let mut keys: Vec<_> = binding_keys.iter().flatten().copied().collect();
    keys.sort_unstable();
    keys.dedup();
    let mut history_keys: Vec<_> = restore
        .bindings
        .iter()
        .zip(&binding_keys)
        .filter_map(|(binding, key)| key.filter(|_| binding.history_title.is_some()))
        .collect();
    history_keys.sort_unstable();
    history_keys.dedup();
    while !stop.load(Ordering::SeqCst) {
        let state = monitor_power::state();
        if state.resumes != seen_resumes {
            seen_resumes = state.resumes;
            dev = None;
            synced = None;
            restore_on_wake = restore.can_recover();
            backoff = Duration::ZERO;
        }
        let on = state.on();
        if dev.is_none() {
            let needs_wake = restore
                .config_dir
                .as_deref()
                .is_some_and(monitor_power::needs_wake);
            if (!on && attempted_off == Some(state.transitions))
                || (on && !restore_on_wake && !needs_wake)
            {
                monitor_power::wait(state, None, stop);
                continue;
            }
            if on && !monitor_power::wait(state, Some(backoff), stop) {
                continue;
            }
            if !on {
                attempted_off = Some(state.transitions);
            }
            match ensure_usb_channel_available_fresh().and_then(|_| open_session("monitor power")) {
                Ok(d) => {
                    log_usb!(
                        "INFO",
                        &format!("Display connection opened after {failures} failed attempt(s).")
                    );
                    dev = Some(d);
                    synced = None;
                }
                Err(e) => {
                    failures += 1;
                    if failures == 1 || failures.is_multiple_of(30) {
                        log_usb!(
                            "WARN",
                            &format!("Display restore attempt {failures} failed: {e}")
                        );
                    }
                    backoff = reconnect_backoff(backoff);
                }
            }
            continue;
        }

        if synced != Some(on) || (on && restore_on_wake) {
            let session = dev.as_mut().expect("display connected");
            let result: Result<bool, RestoreError> = restore
                .config_dir
                .as_deref()
                .map_or(Ok(true), |config| {
                    monitor_power::sync(&mut session.usb, config, on).map_err(RestoreError::Failed)
                })
                .and_then(|power_synced| {
                    if !power_synced
                        || stop.load(Ordering::SeqCst)
                        || monitor_power::state() != state
                    {
                        return Ok(false);
                    }
                    if on && restore_on_wake {
                        let start = Instant::now();
                        restore_display(session, restore)?;
                        restore_on_wake = false;
                        log_usb!(
                            "INFO",
                            &format!("Display content restored in {:?}.", start.elapsed())
                        );
                    }
                    Ok(true)
                });
            match apply_sync_outcome(
                result,
                on,
                restore,
                state.transitions,
                &mut synced,
                &mut restore_on_wake,
                &mut attempted_off,
                &mut backoff,
            ) {
                SyncAction::Reconcile => continue,
                SyncAction::Reconnect => {
                    invalidate_usb_channel_cache();
                    dev = None;
                    continue;
                }
                SyncAction::Complete => {
                    failures = 0;
                    if !restore.can_recover() {
                        dev = None;
                        if !on {
                            attempted_off = Some(state.transitions);
                        }
                    }
                    continue;
                }
            }
        }

        let telemetry = restore.telemetry_enabled(on);
        if !monitor_power::wait(state, telemetry.then_some(Duration::from_secs(1)), stop) {
            continue;
        }

        let readings = read_sensors(&keys);
        let histories = record_histories(&history_keys, &readings);
        let updates: Vec<_> = restore
            .bindings
            .iter()
            .zip(&binding_keys)
            .map(|(binding, key)| {
                let value = key.and_then(|key| readings[&key]);
                let history = key
                    .and_then(|key| histories.get(&key))
                    .map_or("", String::as_str);
                binding_update(binding, value, history)
            })
            .collect();
        let Ok(update_frame) = encode_batch_label_update_frame(&updates) else {
            continue;
        };

        if stop.load(Ordering::SeqCst) || monitor_power::state() != state {
            continue;
        }
        // LUM-006: Re-verify USB channel ownership before every live telemetry OUT write.
        if let Err(e) = ensure_usb_channel_available_fresh() {
            log_usb!(
                "WARN",
                &format!("Telemetry paused ({e}); releasing USB session.")
            );
            dev = None;
            restore_on_wake = restore.can_recover();
            backoff = Duration::from_secs(1);
            continue;
        }
        if stop.load(Ordering::SeqCst) || monitor_power::state() != state {
            continue;
        }
        let session = &mut dev.as_mut().expect("checked above").usb;
        let result = session
            .write_frame(&update_frame, Duration::from_millis(500))
            .map_err(|e| format!("write: {:?}", e))
            .and_then(|_| {
                session
                    .read_frame(Duration::from_millis(500))
                    .map_err(|e| format!("ACK read: {:?}", e))
            })
            .and_then(|p| match parse_ack_payload(&p) {
                Ok(ack) if ack.ok => Ok(p.len()),
                other => Err(format!("ACK rejected/invalid: {:?}", other)),
            });
        match result {
            Ok(n) => log_usb!(
                "SYNC",
                &format!(
                    "Tick OK: Out {}B, In {}B {readings:?}",
                    update_frame.len(),
                    n
                )
            ),
            Err(e) => {
                log_usb!(
                    "WARN",
                    &format!("Telemetry tick failed ({e}); reconnecting and restoring the display.")
                );
                invalidate_usb_channel_cache();
                dev = None;
                restore_on_wake = restore.can_recover();
                backoff = Duration::from_secs(1);
            }
        }
    }
    log_usb!("INFO", "Layout worker stopped.");
    dev
}

pub fn start_idle_worker(config_dir: Option<PathBuf>) {
    if let Ok(mut worker) = SYNC_WORKER.lock() {
        let restore = Restore {
            frame: Vec::new(),
            config_dir,
            bindings: Vec::new(),
            recover_content: false,
            rejected: Arc::new(AtomicBool::new(false)),
        };
        *worker = Some(SyncWorker::start(None, Arc::new(restore)));
    }
}

pub fn stop_worker() {
    if let Ok(mut worker) = SYNC_WORKER.lock() {
        drop(worker.take());
    }
}

pub fn is_autostart_launch(args: impl IntoIterator<Item = String>) -> bool {
    args.into_iter().any(|arg| {
        arg == "--autostart"
            || arg == "--minimized"
            || arg == "--hidden"
            || arg == "-b"
            || arg == "--background"
    })
}

#[cfg_attr(debug_assertions, allow(dead_code))]
const AUTOSTART_TASK: &str = "Lumien";

#[cfg_attr(debug_assertions, allow(dead_code))]
#[link(name = "shell32")]
extern "system" {
    fn IsUserAnAdmin() -> i32;
}

#[cfg_attr(debug_assertions, allow(dead_code))]
fn hidden(program: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new(program);
    command.creation_flags(0x08000000);
    command
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg_attr(debug_assertions, allow(dead_code))]
fn xml_unescape(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

#[cfg_attr(debug_assertions, allow(dead_code))]
fn decode_schtasks_xml(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if bytes.len() >= 4 && bytes[1] == 0 && bytes[3] == 0 {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg_attr(debug_assertions, allow(dead_code))]
fn autostart_task_matches_exe(xml: &str, exe: &Path) -> bool {
    let Some(start) = xml.find("<Command>") else {
        return false;
    };
    let rest = &xml[start + "<Command>".len()..];
    let Some(end) = rest.find("</Command>") else {
        return false;
    };
    let cmd = xml_unescape(rest[..end].trim()).trim_matches('"').to_string();
    cmd.eq_ignore_ascii_case(&exe.to_string_lossy())
}

fn autostart_task_xml(exe: &Path, user: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts Lumien at sign-in with access to CPU temperature sensors.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId><Delay>PT10S</Delay></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>--autostart</Arguments></Exec></Actions>
</Task>"#,
        user = xml_escape(user),
        exe = xml_escape(&exe.display().to_string())
    )
}

fn register_autostart_task(exe: &Path) -> Result<(), String> {
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(domain), Ok(name)) => format!("{domain}\\{name}"),
        _ => return Err("Cannot determine the signed-in user".into()),
    };
    let bytes: Vec<u8> = std::iter::once(0xFEFFu16)
        .chain(autostart_task_xml(exe, &user).encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let path = std::env::temp_dir().join(format!("lumien-autostart-{}.xml", std::process::id()));
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    let status = hidden("schtasks")
        .args(["/Create", "/F", "/TN", AUTOSTART_TASK, "/XML"])
        .arg(&path)
        .status();
    let _ = std::fs::remove_file(&path);
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("schtasks exited with {s}")),
        Err(e) => Err(e.to_string()),
    }
}

/// Registers the elevated logon Scheduled Task for the current executable and removes
/// the duplicate HKCU Run entry when successful. Intended for elevated upgrade/CLI calls.
pub fn register_elevated_autostart_for_current_exe() -> Result<(), String> {
    const RUN_KEY: &str = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    let exe = std::env::current_exe().map_err(|e| format!("Resolve current exe failed: {e}"))?;
    register_autostart_task(&exe)?;
    let _ = hidden("reg")
        .args(["delete", RUN_KEY, "/v", "Lumien", "/f"])
        .status();
    Ok(())
}

pub fn ensure_autostart_registered() {
    #[cfg(not(debug_assertions))]
    {
        const RUN_KEY: &str = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        if unsafe { IsUserAnAdmin() } != 0 {
            match register_autostart_task(&exe) {
                Ok(()) => {
                    let _ = hidden("reg")
                        .args(["delete", RUN_KEY, "/v", "Lumien", "/f"])
                        .status();
                    return;
                }
                Err(e) => log_usb!(
                    "WARN",
                    &format!("Elevated autostart task not registered: {e}")
                ),
            }
        }
        if let Ok(out) = hidden("schtasks")
            .args(["/Query", "/TN", AUTOSTART_TASK, "/XML"])
            .output()
        {
            if out.status.success()
                && autostart_task_matches_exe(&decode_schtasks_xml(&out.stdout), &exe)
            {
                return;
            }
        }
        let val = format!("\"{}\" --autostart", exe.display());
        let _ = hidden("reg")
            .args(["add", RUN_KEY, "/v", "Lumien", "/t", "REG_SZ", "/d", &val, "/f"])
            .status();
    }
    #[cfg(debug_assertions)]
    {
        use std::os::windows::process::CommandExt;
        if let Ok(output) = std::process::Command::new("reg")
            .args([
                "query",
                "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                "/v",
                "Lumien",
            ])
            .creation_flags(0x08000000)
            .output()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            if text.contains("target\\debug") {
                let _ = std::process::Command::new("reg")
                    .args([
                        "delete",
                        "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                        "/v",
                        "Lumien",
                        "/f",
                    ])
                    .creation_flags(0x08000000)
                    .status();
            }
        }
    }
}

#[cfg(test)]
mod sync_tests {
    use super::*;

    #[test]
    fn failed_immediate_reconnect_backs_off() {
        let mut delay = Duration::ZERO;
        for seconds in [1, 2, 4, 8, 10, 10] {
            delay = reconnect_backoff(delay);
            assert_eq!(delay, Duration::from_secs(seconds));
        }
    }

    #[test]
    fn background_reuse_requires_a_matching_acknowledged_session() {
        let active = Some("video-a");
        assert!(reuse_background(active, "video-a", true, true));
        assert!(!reuse_background(active, "video-b", true, true));
        assert!(!reuse_background(None, "video-a", true, true));
        assert!(!reuse_background(active, "video-a", true, false));
        assert!(!reuse_background(active, "video-a", false, true));
    }

    #[test]
    fn tray_brightness_presets_match_their_menu_ids() {
        assert_eq!(
            BRIGHTNESS_PRESETS.map(|(_, level)| level),
            [25, 50, 75, 100]
        );
        for (id, level) in BRIGHTNESS_PRESETS {
            assert_eq!(id, format!("brightness-{level}"));
        }
    }

    #[test]
    fn preflight_blocks_competing_writers_but_allows_current_process() {
        let blocks = |name: &str, pid| blocks_usb(&name.encode_utf16().collect::<Vec<_>>(), pid, 42);
        assert!(blocks("udb.exe", 12));
        assert!(blocks("Screen.exe", 12));
        assert!(blocks("lumien-app.exe", 12));
        assert!(blocks("lumien.exe", 12));
        assert!(!blocks("lumien-app.exe", 42));
        assert!(!blocks("explorer.exe", 12));
        assert!(!blocks("ＵDB.exe", 12));
    }

    #[test]
    fn stopping_worker_waits_for_handle_owner_to_exit() {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let finished = Arc::clone(&stopped);
        let thread = std::thread::spawn(move || {
            while !worker_stop.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            finished.store(true, Ordering::SeqCst);
            None
        });
        let restore = Arc::new(Restore {
            frame: vec![],
            config_dir: None,
            bindings: vec![],
            recover_content: false,
            rejected: Arc::new(AtomicBool::new(false)),
        });
        drop(SyncWorker {
            stop,
            thread: Some(thread),
            restore,
        });
        assert!(
            stopped.load(Ordering::SeqCst),
            "next USB command must wait for old worker"
        );
    }

    #[test]
    fn network_updates_change_value_and_unit_together() {
        let binding = ActiveBinding {
            group_id: 110,
            label_id: 112,
            sensor: "Network download".into(),
            disk: None,
            history_title: None,
            memory_bar: false,
        };
        let update = binding_update(&binding, Some(49_999.0), "");
        assert_eq!(update.group_id, 110);
        assert_eq!(update.label_texts[0].label_id, 112);
        assert_eq!(update.label_texts[0].text, "0.0");
        assert_eq!(update.label_texts[1].label_id, 113);
        assert_eq!(update.label_texts[1].text, "mb/s");
        assert_eq!(binding_update(&binding, None, "").label_texts[0].text, "--");
        let cpu = ActiveBinding {
            sensor: "CPU load".into(),
            ..binding
        };
        assert_eq!(binding_update(&cpu, Some(42.0), "").label_texts.len(), 1);
    }

    #[test]
    fn resolve_device_font_maps_styles_and_families_accurately() {
        assert_eq!(resolve_device_font("roboto", false, false), "roboto-regular");
        assert_eq!(resolve_device_font("roboto", true, false), "roboto-bold");
        assert_eq!(resolve_device_font("roboto", false, true), "roboto-italic");
        assert_eq!(resolve_device_font("roboto", true, true), "roboto-bolditalic");

        assert_eq!(resolve_device_font("roboto-black", false, false), "roboto-black");
        assert_eq!(resolve_device_font("roboto-black", true, false), "roboto-black");
        assert_eq!(resolve_device_font("roboto-black", true, true), "roboto-blackitalic");

        assert_eq!(resolve_device_font("orbitron", false, false), "Orbitron-Regular");
        assert_eq!(resolve_device_font("orbitron", true, false), "Orbitron-Regular");
        assert_eq!(resolve_device_font("orbitron", false, true), "Orbitron-Regular");
        assert_eq!(resolve_device_font("orbitron", true, true), "Orbitron-Regular");

        assert_eq!(resolve_device_font("bitcount-single", false, false), "BitcountSingle-Regular");
        assert_eq!(resolve_device_font("bitcount-single", true, false), "BitcountSingle-Regular");

        assert_eq!(resolve_device_font("rubik-glitch", false, false), "RubikGlitch-Regular");
        assert_eq!(resolve_device_font("rubik-glitch", true, true), "RubikGlitch-Regular");

        assert_eq!(resolve_device_font("", false, false), "roboto-regular");
        assert_eq!(resolve_device_font("unknown", true, false), "roboto-bold");
    }

    #[test]
    fn layout_widget_deserializes_font_options_with_defaults() {
        let json = r##"{
            "id": "w1", "kind": "Text", "name": "Title",
            "x": 100, "y": 100, "width": 400, "height": 100,
            "visible": true, "locked": false, "text": "HELLO",
            "color": "#ffffff", "background": "#000000",
            "fontSize": 42, "value": 0.0, "binding": "CPU load"
        }"##;
        let widget: LayoutWidget = serde_json::from_str(json).expect("deserialize widget");
        assert_eq!(widget.font_family, "roboto");
        assert!(!widget.bold);
        assert!(!widget.italic);

        let json_with_font = r##"{
            "id": "w2", "kind": "Text", "name": "Title",
            "x": 100, "y": 100, "width": 400, "height": 100,
            "visible": true, "locked": false, "text": "HELLO",
            "color": "#ffffff", "background": "#000000",
            "fontSize": 42, "value": 0.0, "binding": "CPU load",
            "fontFamily": "orbitron", "bold": true, "italic": false
        }"##;
        let widget2: LayoutWidget =
            serde_json::from_str(json_with_font).expect("deserialize widget2");
        assert_eq!(widget2.font_family, "orbitron");
        assert!(widget2.bold);
        assert!(!widget2.italic);
    }

    #[test]
    fn log_usb_no_op_callable_safely() {
        log_usb!("TEST", "verifying call safety");
    }

    #[test]
    fn autostart_flags_correctly_detected() {
        assert!(is_autostart_launch(vec!["app.exe".into(), "--autostart".into()]));
        assert!(is_autostart_launch(vec!["app.exe".into(), "--minimized".into()]));
        assert!(is_autostart_launch(vec!["app.exe".into(), "--hidden".into()]));
        assert!(is_autostart_launch(vec!["app.exe".into(), "-b".into()]));
        assert!(!is_autostart_launch(vec!["app.exe".into()]));
        assert!(!is_autostart_launch(vec!["app.exe".into(), "other".into()]));
    }

    #[test]
    fn autostart_task_matches_current_exe_and_rejects_stale_targets() {
        let current = Path::new(r"C:\Users\Alexis\AppData\Local\Programs\Lumien\lumien.exe");
        let stale = Path::new(r"C:\Users\Alexis\AppData\Local\Programs\Lumien\lumien-app.exe");
        let xml_current = autostart_task_xml(current, "PC\\User");
        let xml_stale = autostart_task_xml(stale, "PC\\User");

        assert!(autostart_task_matches_exe(&xml_current, current));
        assert!(!autostart_task_matches_exe(&xml_stale, current));

        // Verify UTF-16LE BOM decoding matches schtasks /XML output.
        let utf16: Vec<u8> = std::iter::once(0xFEFFu16)
            .chain(xml_current.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(autostart_task_matches_exe(&decode_schtasks_xml(&utf16), current));
    }

    #[test]
    fn lum_005_superseded_monitor_power_transition_invalidates_synced_state() {
        let restore = Restore {
            frame: vec![1],
            config_dir: None,
            bindings: vec![],
            recover_content: true,
            rejected: Arc::new(AtomicBool::new(false)),
        };
        // ON -> OFF superseded by rapid wake back ON must clear `synced` so next loop reconciles.
        let mut synced = Some(true);
        let mut restore_on_wake = false;
        let mut attempted_off = None;
        let mut backoff = Duration::from_secs(1);
        let action = apply_sync_outcome(
            Ok(false),
            false,
            &restore,
            7,
            &mut synced,
            &mut restore_on_wake,
            &mut attempted_off,
            &mut backoff,
        );
        assert_eq!(action, SyncAction::Reconcile);
        assert_eq!(synced, None);

        // Reverse direction: OFF -> ON superseded by rapid sleep back OFF.
        synced = Some(false);
        let action = apply_sync_outcome(
            Ok(false),
            true,
            &restore,
            8,
            &mut synced,
            &mut restore_on_wake,
            &mut attempted_off,
            &mut backoff,
        );
        assert_eq!(action, SyncAction::Reconcile);
        assert_eq!(synced, None);
    }

    #[test]
    fn lum_007_r2_01_r2_02_rejection_retires_telemetry_and_delayed_file_ack_does_not_confirm_layout() {
        // Explicit DeviceResponse::Error { code: "5", why: "busy" }
        let err_payload = b"\x0a\x02\x08\x01\x12\x08\x08\x05\x12\x04busy";
        assert!(matches!(
            classify_layout_response(err_payload),
            Err(Transfer::Rejected(msg)) if msg.contains("5") && msg.contains("busy")
        ));
        // Negative ACK (header only, no ok)
        assert!(matches!(
            classify_layout_response(b"\x0a\x02\x08\x01"),
            Err(Transfer::Rejected(_))
        ));
        // Valid generic tag-600 OK ACK
        assert_eq!(
            classify_layout_response(b"\x0a\x02\x08\x01\x12\x00\xc2\x25\x04\x0a\x02ok"),
            Ok(())
        );
        // R2-02: Delayed file-transmit status (tag 800/801/802) must NOT satisfy RunConfig!
        assert!(matches!(
            classify_layout_response(b"\x0a\x02\x08\x01\x82\x32\x00"),
            Err(Transfer::Failed(_))
        ));
        // Unrelated response type (DisplayPower) -> Failed (retryable)
        let power_payload = b"\x0a\x02\x08\x01\x12\x00\xc2\x1f\x04\x2a\x02\x10\x19";
        assert!(matches!(
            classify_layout_response(power_payload),
            Err(Transfer::Failed(_))
        ));

        // R2-01: Deferred Apply timeout -> reconnect -> rejection retires both recovery and telemetry
        // across subsequent ticks, power resumes, and worker restarts (e.g. brightness handoff).
        let restore = Arc::new(Restore {
            frame: vec![1, 2, 3],
            config_dir: None,
            bindings: vec![ActiveBinding {
                group_id: 100,
                label_id: 102,
                sensor: "CPU load".into(),
                disk: None,
                history_title: None,
                memory_bar: false,
            }],
            recover_content: true,
            rejected: Arc::new(AtomicBool::new(false)),
        });
        assert!(restore.can_recover());
        assert!(restore.telemetry_enabled(true));

        let mut synced = None;
        let mut restore_on_wake = true;
        let mut attempted_off = None;
        let mut backoff = Duration::from_secs(4);
        let action = apply_sync_outcome(
            Err(RestoreError::Rejected("bad layout".into())),
            true,
            &restore,
            1,
            &mut synced,
            &mut restore_on_wake,
            &mut attempted_off,
            &mut backoff,
        );
        assert_eq!(action, SyncAction::Complete);
        assert!(!restore_on_wake);
        assert!(!restore.can_recover(), "resume/handoff must not revive rejected layout");
        assert!(!restore.telemetry_enabled(true), "next tick must not send tag-300 updates for rejected layout");

        // Cloning Restore for worker handoff preserves rejection state.
        let handed_off = Arc::clone(&restore);
        assert!(!handed_off.can_recover());
        assert!(!handed_off.telemetry_enabled(true));

        // A fresh Apply builds a new Restore with rejected=false and re-enables telemetry.
        let fresh = Restore {
            frame: vec![4, 5, 6],
            config_dir: None,
            bindings: restore.bindings.clone(),
            recover_content: true,
            rejected: Arc::new(AtomicBool::new(false)),
        };
        assert!(fresh.can_recover());
        assert!(fresh.telemetry_enabled(true));
    }

    #[test]
    fn r2_08_brightness_uses_fresh_preflight_before_read_and_write() {
        let mut reads = 0usize;
        let mut writes = 0usize;
        let mut failed_io = false;
        // Blocked before read -> zero USB traffic and session flagged for drop.
        let res = access_brightness_io(
            &mut (),
            Some(50),
            || Err("Close KANALI.exe".into()),
            |_| {
                reads += 1;
                Ok(lumien_protocol::DisplayPower { enabled: true, brightness: 25 })
            },
            |_, _| {
                writes += 1;
                Ok(())
            },
            &mut failed_io,
        );
        assert!(res.is_err());
        assert_eq!((reads, writes), (0, 0));
        assert!(failed_io);

        // Clean before read, blocked before write -> write suppressed and session flagged for drop.
        let mut checks = [Ok(()), Err("Close UDB.exe".into())].into_iter();
        let mut failed_io = false;
        let res = access_brightness_io(
            &mut (),
            Some(75),
            || checks.next().unwrap(),
            |_| {
                reads += 1;
                Ok(lumien_protocol::DisplayPower { enabled: true, brightness: 25 })
            },
            |_, _| {
                writes += 1;
                Ok(())
            },
            &mut failed_io,
        );
        assert!(res.is_err());
        assert_eq!((reads, writes), (1, 0));
        assert!(failed_io);
    }

    #[test]
    fn lum_008_uncertain_media_io_aborts_before_layout_and_local_missing_allows_overlay() {
        // Uncertain media timeout must abort before sending RunConfig on the same session.
        let mut layout_sent = false;
        let res = restore_display_with(
            &mut layout_sent,
            Some("clip.mp4.h264_2240x1080"),
            true,
            |_, _| Err(BackgroundError::Uncertain("Read failed: Timeout".into())),
            |sent| {
                *sent = true;
                Ok(())
            },
        );
        assert!(!layout_sent, "must not send RunConfig on contaminated session");
        assert!(matches!(res, Err(RestoreError::Failed(_))));

        // Missing local file still permits best-effort overlay restore.
        let mut layout_sent = false;
        let res = restore_display_with(
            &mut layout_sent,
            Some("missing.mp4.h264_2240x1080"),
            true,
            |_, _| Err(BackgroundError::Local("file not found".into())),
            |sent| {
                *sent = true;
                Ok(())
            },
        );
        assert!(layout_sent);
        assert_eq!(res, Ok(None));

        // Media-only layout with uncertain I/O fails so worker reconnects and retries.
        let mut dummy = ();
        let res = restore_display_with(
            &mut dummy,
            Some("clip.mp4.h264_2240x1080"),
            false,
            |_, _| Err(BackgroundError::Uncertain("timeout".into())),
            |_| Ok(()),
        );
        assert!(matches!(res, Err(RestoreError::Failed(_))));

        // Media-only layout with definitive rejection returns Rejected (no infinite retry).
        let res = restore_display_with(
            &mut dummy,
            Some("clip.mp4.h264_2240x1080"),
            false,
            |_, _| Err(BackgroundError::Rejected("unsupported".into())),
            |_| Ok(()),
        );
        assert!(matches!(res, Err(RestoreError::Rejected(_))));
    }

    #[test]
    fn lum_009_preflight_evaluator_fails_closed_on_inventory_error_or_competing_process() {
        assert!(evaluate_usb_blockers(Ok(vec![])).is_ok());
        assert!(evaluate_usb_blockers(Ok(vec![("Screen.exe".into(), 999)])).is_err());
        assert!(evaluate_usb_blockers(Ok(vec![("lumien-cli.exe".into(), 1000)])).is_err());
        assert!(evaluate_usb_blockers(Err("snapshot failed".into())).is_err());
    }
}
