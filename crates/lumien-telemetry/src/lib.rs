//! Read-only host telemetry and metric formatting shared by CLI and desktop.
use std::{collections::HashMap, sync::{Arc, Mutex}, time::{Duration, Instant}};
use windows_sys::Win32::NetworkManagement::IpHelper::{GetIfTable2, FreeMibTable};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetworkRates { pub download: f64, pub upload: f64 }

#[derive(Default)]
pub struct NetworkSampler {
    previous: Option<(Instant, HashMap<u64, (u64, u64)>)>,
    cached: Option<NetworkRates>,
}

impl NetworkSampler {
    pub fn sample(&mut self) -> Result<Option<NetworkRates>, u32> {
        if self.previous.as_ref().is_some_and(|(at, _)| at.elapsed() < Duration::from_millis(750)) {
            return Ok(self.cached);
        }
        let counters = match interface_counters() {
            Ok(counters) => counters,
            Err(error) => { self.previous = None; self.cached = None; return Err(error); }
        };
        Ok(self.update(Instant::now(), counters))
    }

    fn update(&mut self, now: Instant, counters: HashMap<u64, (u64, u64)>) -> Option<NetworkRates> {
        let mut rates = None;
        if let Some((at, previous)) = &self.previous {
            let seconds = now.duration_since(*at).as_secs_f64();
            if seconds > 0.0 {
                let mut total = NetworkRates { download: 0.0, upload: 0.0 };
                for (id, (received, sent)) in &counters {
                    if let Some((old_received, old_sent)) = previous.get(id) {
                        // Reconnects, counter resets and new adapters must not create traffic spikes.
                        total.download += received.saturating_sub(*old_received) as f64 / seconds;
                        total.upload += sent.saturating_sub(*old_sent) as f64 / seconds;
                    }
                }
                rates = Some(total);
            }
        }
        self.previous = Some((now, counters));
        self.cached = rates;
        rates
    }
}

fn interface_counters() -> Result<HashMap<u64, (u64, u64)>, u32> {
    let mut table = std::ptr::null_mut();
    let error = unsafe { GetIfTable2(&mut table) };
    if error != 0 { return Err(error); }
    if table.is_null() { return Err(13); }
    let mut counters = HashMap::new();
    unsafe {
        let rows = std::slice::from_raw_parts(std::ptr::addr_of!((*table).Table).cast(), (*table).NumEntries as usize);
        for row in rows {
            let row: &windows_sys::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2 = row;
            if row.OperStatus == 1 && matches!(row.Type, 6 | 71) && row.InterfaceAndOperStatusFlags._bitfield & 1 != 0 {
                counters.insert(row.InterfaceLuid.Value, (row.InOctets, row.OutOctets));
            }
        }
        FreeMibTable(table.cast());
    }
    Ok(counters)
}

pub fn is_network(binding: &str) -> bool { matches!(binding, "Network download" | "Network upload") }

pub fn format_rate(value: Option<f64>) -> (String, &'static str) {
    let Some(value) = value.filter(|v| v.is_finite() && *v >= 0.0) else { return ("--".into(), "MB/s") };
    let text = format!("{:.2}", value / 1e6);
    (text.trim_end_matches('0').trim_end_matches('.').into(), "MB/s")
}

pub fn format_metric(binding: &str, value: Option<f64>) -> (String, &'static str) {
    if is_network(binding) {
        let text = value.filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| format!("{:.1}", (v / 100_000.0).round().abs() / 10.0))
            .unwrap_or_else(|| "--".into());
        return (text, "mb/s");
    }
    let text = value.filter(|v| v.is_finite()).map(|v| v.to_string()).unwrap_or_else(|| "--".into());
    (text, if binding.to_lowercase().contains("temp") { "°C" } else { "%" })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskUsage {
    pub free: u64,
    pub total: u64,
}

impl DiskUsage {
    pub fn used_fraction(self) -> f64 {
        self.total.saturating_sub(self.free) as f64 / self.total as f64
    }
}

pub fn drive_letter(value: &str) -> Option<char> {
    match value.as_bytes() {
        [letter] if letter.is_ascii_alphabetic() => Some(letter.to_ascii_uppercase().into()),
        _ => None,
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(path: *const u16, free: *mut u64, total: *mut u64, total_free: *mut u64) -> i32;
    fn GetLogicalDrives() -> u32;
}

pub fn mounted_drives() -> Vec<char> {
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z').enumerate().filter_map(|(i, letter)| (mask & (1 << i) != 0).then_some(letter)).collect()
}

fn read_disk(drive: char) -> Option<DiskUsage> {
    let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
    let mut usage = DiskUsage { free: 0, total: 0 };
    let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut usage.free, &mut usage.total, std::ptr::null_mut()) };
    (ok != 0 && usage.total > 0 && usage.free <= usage.total).then_some(usage)
}

#[derive(Default)]
struct DiskEntry {
    refreshed: Option<Instant>,
    usage: Option<DiskUsage>,
}

#[derive(Default)]
pub struct DiskSampler {
    drives: Arc<Mutex<HashMap<char, DiskEntry>>>,
}

impl DiskSampler {
    pub fn sample(&self, drive: char) -> Option<DiskUsage> {
        if !drive.is_ascii_uppercase() { return None; }
        let mut drives = self.drives.lock().unwrap();
        if drives.get(&drive).is_none_or(|entry| {
            entry.refreshed.is_some_and(|at| at.elapsed() >= Duration::from_secs(60))
        }) {
            drives.entry(drive).or_default().refreshed = None; // A refresh is in flight.
            let cache = Arc::clone(&self.drives);
            std::thread::spawn(move || {
                let usage = read_disk(drive);
                cache.lock().unwrap().insert(drive, DiskEntry { refreshed: Some(Instant::now()), usage });
            });
        }
        drives[&drive].usage
    }
}

pub fn format_disk_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    let decimals = if unit == 0 || size >= 100.0 { 0 } else if size >= 10.0 { 1 } else { 2 };
    let text = format!("{size:.decimals$}");
    let text = if decimals > 0 { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    format!("{text} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_drive_letters_and_formats_binary_units() {
        assert_eq!(drive_letter("c"), Some('C'));
        for invalid in ["", "C:", "C:\\", "CC", "é", "1"] {
            assert_eq!(drive_letter(invalid), None);
        }
        assert_eq!(format_disk_size(412 << 30), "412 GB");
        assert_eq!(format_disk_size(1 << 40), "1 TB");
        assert_eq!(format_disk_size(1536 << 30), "1.5 TB");
        assert_eq!(format_disk_size(0), "0 B");
    }

    #[test]
    fn disk_cache_reuses_samples_and_cached_failures() {
        let sampler = DiskSampler::default();
        let usage = DiskUsage { free: 4, total: 10 };
        {
            let mut drives = sampler.drives.lock().unwrap();
            drives.insert('C', DiskEntry { refreshed: Some(Instant::now()), usage: Some(usage) });
            drives.insert('D', DiskEntry { refreshed: Some(Instant::now()), usage: None });
        }
        assert_eq!(sampler.sample('C'), Some(usage));
        assert_eq!(sampler.sample('D'), None);
        assert_eq!(sampler.sample(':'), None);
        assert!(sampler.drives.lock().unwrap().values().all(|entry| entry.refreshed.is_some()));
    }
    #[test]
    fn deltas_use_elapsed_time_and_survive_reset_and_adapter_changes() {
        let mut sampler = NetworkSampler::default();
        let now = Instant::now();
        assert_eq!(sampler.update(now, HashMap::from([(1, (100, 200)), (2, (500, 900))])), None);
        assert_eq!(sampler.update(now + Duration::from_secs(2), HashMap::from([(1, (2100, 1200)), (2, (1500, 1900))])),
            Some(NetworkRates { download: 1500.0, upload: 1000.0 }));
        assert_eq!(sampler.update(now + Duration::from_secs(3), HashMap::from([(1, (10, 20)), (3, (999_999, 999_999))])),
            Some(NetworkRates { download: 0.0, upload: 0.0 }));
        assert_eq!(sampler.update(now + Duration::from_secs(4), HashMap::new()),
            Some(NetworkRates { download: 0.0, upload: 0.0 }));
    }
    #[test]
    fn byte_rate_units_match_boundaries() {
        for (bytes, text, unit) in [(0.0, "0", "MB/s"), (100_000.0, "0.1", "MB/s"), (1_250_000.0, "1.25", "MB/s"), (2e9, "2000", "MB/s")] {
            assert_eq!(format_rate(Some(bytes)), (text.into(), unit));
        }
        assert_eq!(format_rate(None).0, "--");
        assert_eq!(format_rate(Some(f64::NAN)).0, "--");
        for binding in ["Network download", "Network upload"] {
            for (bytes, text) in [(0.0, "0.0"), (49_999.0, "0.0"), (50_000.0, "0.1"), (225_000.0, "0.2"), (2_250_000.0, "2.3"), (2e9, "2000.0")] {
                assert_eq!(format_metric(binding, Some(bytes)), (text.into(), "mb/s"));
            }
            assert_eq!(format_metric(binding, None), ("--".into(), "mb/s"));
        }
    }
}
