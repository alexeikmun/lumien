//! Pure 6-widget LCD preview rendering matching the Rockchip LVGL hardware overlay.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use lumien_core::disk_widget::DiskReading;
use lumien_core::scene::{
    disk_bar, parse_hex_color, sensor_key_for_binding, Widget, WidgetKind,
    DISK_DEFAULT_BAR_COLOR, DISK_DEFAULT_DRIVE, DISK_DEFAULT_TRACK_COLOR,
};
use lumien_telemetry::{format_metric, is_network};
use std::collections::HashMap;

#[derive(Clone, Default, PartialEq)]
pub struct TelemetrySnapshot {
    pub readings: HashMap<String, Option<f64>>,
    pub cpu_temp_status: Option<String>,
    pub disks: HashMap<String, Option<DiskReading>>,
    pub histories: HashMap<String, String>,
}

fn text_line(s: impl Into<SharedString>, size: f32, scale: f32) -> Div {
    let px_size = px(size * scale);
    div()
        .flex_none()
        .text_size(px_size)
        .line_height(px(size * 1.15 * scale))
        .child(s.into())
}

pub fn render_widget_preview(
    w: &Widget,
    scale: f32,
    telemetry: &TelemetrySnapshot,
    system: &TextSystem,
) -> Div {
    let dim = |n: f32| px(n * scale);
    let width = w.width as f32;
    let height = w.height as f32;
    let fs = w.font_size as f32;
    let family = w.font_family.to_ascii_lowercase();
    let face = match family.as_str() {
        "orbitron" => "Orbitron",
        "bitcount-single" | "bitcount" => "Bitcount Single",
        "rubik-glitch" | "rubik" => "Rubik Glitch",
        _ => "Roboto",
    };
    let fg = rgb(parse_hex_color(&w.color));
    let mut body = div()
        .size_full()
        .overflow_hidden()
        .flex()
        .flex_col()
        .font_family(face)
        .text_color(fg);
    if family == "roboto-black" {
        body = body.font_weight(FontWeight::BLACK);
    } else if w.bold && family == "roboto" {
        body = body.font_weight(FontWeight::BOLD);
    }
    if w.italic && (family == "roboto" || family == "roboto-black") {
        body = body.italic();
    }

    match w.kind {
        WidgetKind::Text => body.justify_center().child(text_line(w.text.clone(), fs, scale)),
        WidgetKind::MemoryBar => {
            let size = fs
                .min((width / 4.).floor())
                .min((height / 8.).floor())
                .clamp(1., 300.);
            let ram = telemetry.readings.get("ram").copied().flatten();
            let fill = ((ram.unwrap_or(0.).clamp(0., 100.) * 32. / 100.).round() as f32) / 32.;
            body.font_family("Roboto")
                .items_center()
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_end()
                        .w(dim(size * 0.8))
                        .h(dim(size * 4.6))
                        .bg(rgb(0x687481))
                        .child(div().w_full().h(dim(size * 4.6 * fill)).bg(fg)),
                )
                .child(text_line(
                    format!(
                        "{}%",
                        ram.map(|n| n.round().to_string())
                            .unwrap_or_else(|| "--".into())
                    ),
                    size,
                    scale,
                ))
        }
        WidgetKind::CpuHistory | WidgetKind::GpuHistory => {
            let (label, key) = if w.kind == WidgetKind::CpuHistory {
                ("CPU", "cpu_load")
            } else {
                ("GPU", "gpu_load")
            };
            let size = fs
                .min((width / 24.).floor())
                .min((height / 2.).floor())
                .clamp(1., 300.);
            let mut bars = div().flex_none().flex().items_end().h(dim(size * 0.85));
            let trend = telemetry
                .histories
                .get(key)
                .map(String::as_str)
                .unwrap_or("");
            let pad = 16usize.saturating_sub(trend.chars().count());
            for _ in 0..pad {
                bars = bars.child(div().flex_none().w(dim(size * 0.8)).h(px(0.)));
            }
            for c in trend.chars().take(16) {
                let fill = (c as u32).saturating_sub(0x2580).min(8) as f32 / 8.;
                bars = bars.child(
                    div()
                        .flex_none()
                        .w(dim(size * 0.8))
                        .h(dim(size * 0.85 * fill))
                        .bg(fg),
                );
            }
            let val = telemetry.readings.get(key).copied().flatten();
            body.font_family("Roboto")
                .when(w.bold, |this| this.font_weight(FontWeight::BOLD))
                .flex_row()
                .items_center()
                .gap(dim(size * 0.25))
                .child(text_line(format!("{label} ["), size, scale))
                .child(bars)
                .child(text_line(
                    format!(
                        "] {}%",
                        val.map(|n| n.round().to_string())
                            .unwrap_or_else(|| "--".into())
                    ),
                    size,
                    scale,
                ))
        }
        WidgetKind::DiskUsage => {
            let drive = w.drive.as_deref().unwrap_or(DISK_DEFAULT_DRIVE);
            let reading = telemetry.disks.get(drive).and_then(|r| r.as_ref());
            let metrics = disk_bar(w, reading.map_or(0.0, |r| r.used_fraction));
            let size = metrics.size as f32;
            let advance = metrics.advance as f32;
            let bar_color = rgb(parse_hex_color(
                w.bar_color.as_deref().unwrap_or(DISK_DEFAULT_BAR_COLOR),
            ));
            let track_color = rgb(parse_hex_color(
                w.track_color
                    .as_deref()
                    .unwrap_or(DISK_DEFAULT_TRACK_COLOR),
            ));
            let title = if w.text.is_empty() {
                format!("DISK {drive}:")
            } else {
                w.text.clone()
            };
            body.gap(dim(metrics.gap as f32))
                .child(text_line(title, size, scale))
                .child(text_line(
                    reading.map_or("--", |r| r.free_text.as_str()).to_string(),
                    size,
                    scale,
                ))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .h(dim(size * 1.15))
                        .child(
                            div()
                                .w(dim(advance * metrics.filled as f32))
                                .bg(bar_color),
                        )
                        .child(
                            div()
                                .w(dim(advance * (metrics.steps - metrics.filled) as f32))
                                .bg(track_color),
                        ),
                )
                .child(text_line(
                    reading.map_or("--", |r| r.caption.as_str()).to_string(),
                    size,
                    scale,
                ))
        }
        WidgetKind::MetricValue => {
            let key = sensor_key_for_binding(&w.binding);
            let live_val = key.and_then(|k| telemetry.readings.get(k).copied().flatten());
            let val = if w.binding == "CPU temperature" || is_network(&w.binding) {
                live_val
            } else {
                live_val.or(Some(w.value))
            };
            let (value, unit) = format_metric(&w.binding, val);
            let big = (fs * 1.65).round().clamp(16., 220.);
            let small = (big * 0.65).round().clamp(12., 140.);
            let mut font = gpui_kit::font(face);
            if family == "roboto-black" {
                font.weight = FontWeight::BLACK;
            } else if w.bold && family == "roboto" {
                font.weight = FontWeight::BOLD;
            }
            if w.italic && (family == "roboto" || family == "roboto-black") {
                font.style = FontStyle::Italic;
            }
            let id = system.resolve_font(&font);
            let below = |s: f32| {
                dim(s * 1.15) - system.baseline_offset(id, dim(s), dim(s * 1.15))
            };
            body.justify_center()
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_end()
                        .gap(dim(4.))
                        .child(text_line(value, big, scale))
                        .child(text_line(unit, small, scale).mb(below(big) - below(small))),
                )
                .child(
                    text_line(w.text.clone(), (fs * 0.45).round().clamp(14., 60.), scale)
                        .mt(dim(-10.))
                        .ml(dim(12.)),
                )
        }
    }
}
