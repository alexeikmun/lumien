use std::{
    collections::{HashMap, VecDeque},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use crate::worker::Sensor;

const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const SAMPLES: usize = 16;
static HISTORIES: LazyLock<Mutex<HashMap<Sensor, History>>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct History {
    last: Option<Instant>,
    blocks: VecDeque<char>,
}

impl History {
    fn push(&mut self, now: Instant, value: Option<f64>) -> String {
        let Some(value) = value.filter(|value| value.is_finite()) else {
            self.blocks.clear();
            self.last = None;
            return String::new();
        };
        let elapsed = self.last.map(|last| now.duration_since(last));
        if elapsed.is_some_and(|elapsed| elapsed > Duration::from_secs(3)) {
            self.blocks.clear();
        }
        if elapsed.is_none_or(|elapsed| elapsed >= Duration::from_secs(1)) {
            let level = ((value.clamp(0.0, 100.0) / 100.0) * 7.0).round() as usize;
            if self.blocks.len() == SAMPLES {
                self.blocks.pop_front();
            }
            self.blocks.push_back(BLOCKS[level]);
            self.last = Some(now);
        }
        self.blocks.iter().collect()
    }
}

pub(crate) fn record(sensor: Sensor, value: Option<f64>) -> String {
    HISTORIES
        .lock()
        .unwrap()
        .entry(sensor)
        .or_default()
        .push(Instant::now(), value)
}

pub(crate) fn row(title: &str, blocks: &str, value: Option<f64>) -> String {
    let current = value.filter(|value| value.is_finite()).map_or_else(
        || "--%".into(),
        |value| format!("{:.0}%", value.clamp(0.0, 100.0)),
    );
    let mut history = " ".repeat(SAMPLES.saturating_sub(blocks.chars().count()));
    history.push_str(blocks);
    format!("{title} [ {history} ] {current}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_eight_levels_and_bounds_the_history() {
        let mut history = History::default();
        let now = Instant::now();
        for i in 0..8 {
            history.push(now + Duration::from_secs(i), Some(i as f64 * 100.0 / 7.0));
        }
        assert_eq!(
            history.push(now + Duration::from_millis(7500), Some(0.0)),
            "▁▂▃▄▅▆▇█"
        );
        for i in 8..24 {
            history.push(now + Duration::from_secs(i), Some(100.0));
        }
        assert_eq!(
            history.blocks.iter().collect::<String>(),
            "█".repeat(SAMPLES)
        );
        assert_eq!(history.push(now + Duration::from_secs(30), Some(0.0)), "▁");
        assert_eq!(
            history.push(now + Duration::from_secs(31), Some(f64::NAN)),
            ""
        );
        assert!(row("CPU", "▂", Some(42.0)).ends_with("▂ ] 42%"));
        assert!(row("GPU", "", None).ends_with(" ] --%"));
    }
}
