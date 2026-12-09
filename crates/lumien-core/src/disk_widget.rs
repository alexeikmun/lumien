use lumien_protocol::{
    validate_group_geometry, GroupLabelUpdate, Label, LabelBackground, LabelGroup, LabelTextUpdate,
    TextAlign,
};
use lumien_telemetry::{format_disk_size, DiskUsage};
use serde::Serialize;

use crate::scene::{parse_hex_color, resolve_device_font};
use crate::worker::LayoutWidget;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskReading {
    pub free_text: String,
    pub caption: String,
    pub used_fraction: f64,
}

impl From<DiskUsage> for DiskReading {
    fn from(usage: DiskUsage) -> Self {
        let used_fraction = usage.used_fraction();
        Self {
            free_text: format!("{} free", format_disk_size(usage.free)),
            caption: format!(
                "{}% used of {}",
                (used_fraction * 100.0).round(),
                format_disk_size(usage.total)
            ),
            used_fraction,
        }
    }
}

fn filled_steps(steps: usize, fraction: Option<f64>) -> usize {
    let fraction = fraction
        .filter(|f| f.is_finite())
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    (fraction * steps as f64).round() as usize
}

pub(crate) fn update(group_id: u32, steps: usize, usage: Option<DiskUsage>) -> GroupLabelUpdate {
    let reading = usage.map(DiskReading::from);
    let filled = filled_steps(steps, reading.as_ref().map(|r| r.used_fraction));
    let (free, caption) =
        reading.map_or_else(|| ("--".into(), "--".into()), |r| (r.free_text, r.caption));
    let label_texts = [
        free,
        "M".repeat(filled),
        "M".repeat(steps - filled),
        caption,
    ]
    .into_iter()
    .enumerate()
    .map(|(i, text)| LabelTextUpdate {
        label_id: group_id + 2 + i as u32,
        text,
    })
    .collect();
    GroupLabelUpdate {
        group_id,
        label_texts,
    }
}

pub(crate) fn group(
    w: &LayoutWidget,
    group_id: u32,
    drive: char,
    usage: Option<DiskUsage>,
) -> Result<(LabelGroup, usize), String> {
    let font = resolve_device_font(&w.font_family, w.bold, w.italic);
    // shortcut: bundled M glyph advances, replace with LCD measurements when available.
    let ratio = match font.as_str() {
        "Orbitron-Regular" => 0.928,
        "BitcountSingle-Regular" => 0.600,
        "RubikGlitch-Regular" => 0.856,
        "roboto-regular" => 0.873,
        _ => 0.90,
    };
    let line_gap = (w.height / 16).min(8);
    let width_limit = (w.width as f64 / ratio).floor() as u32;
    let size = w
        .font_size
        .min((w.height - line_gap * 3) / 5)
        .min(width_limit)
        .clamp(1, 300);
    let steps = (w.width as f64 / (size as f64 * ratio))
        .floor()
        .clamp(1.0, 500.0) as usize;
    let used_color = parse_color(w.bar_color.as_deref(), 0x67e8d0)?;
    let track_color = parse_color(w.track_color.as_deref(), 0x394650)?;
    let color = parse_hex_color(&w.color);
    let title = if w.text.is_empty() {
        format!("DISK {drive}:")
    } else {
        w.text.clone()
    };
    if !title
        .bytes()
        .all(|byte| byte == b' ' || byte.is_ascii_graphic())
    {
        return Err("Disk widget titles must use printable ASCII text.".into());
    }
    let texts = std::iter::once(title).chain(
        update(group_id, steps, usage)
            .label_texts
            .into_iter()
            .map(|l| l.text),
    );
    let labels = texts
        .zip([
            (0, 0, None),
            (1, 0, None),
            (2, 0, Some(used_color)),
            (2, 1, Some(track_color)),
            (3, 0, None),
        ])
        .enumerate()
        .map(|(i, (text, (line, order, fill)))| Label {
            label_id: group_id + 1 + i as u32,
            line,
            order,
            gap_left: 0,
            background: if fill.is_some() {
                LabelBackground::Solid
            } else {
                LabelBackground::None
            },
            background_color: fill.unwrap_or(0),
            gradient_color: 0,
            text_font: font.clone(),
            text_size: size,
            text_color: fill.unwrap_or(color),
            text,
        })
        .collect();
    if w.x.checked_add(w.width).is_none() || w.y.checked_add(w.height).is_none() {
        return Err("Disk widget geometry exceeds the canvas.".into());
    }
    let group = LabelGroup {
        group_id,
        group_x: w.x,
        group_y: w.y,
        group_width: w.width,
        group_height: w.height,
        text_align: TextAlign::Left,
        line_gap: line_gap as i32,
        labels,
    };
    validate_group_geometry(&group).map_err(|error| format!("Invalid disk widget: {error:?}"))?;
    Ok((group, steps))
}

fn parse_color(value: Option<&str>, default: u32) -> Result<u32, String> {
    match value {
        None => Ok(default),
        Some(value) => value
            .strip_prefix('#')
            .filter(|hex| hex.len() == 6)
            .filter(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .ok_or_else(|| "Disk bar colors must use #RRGGBB.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumien_protocol::{encode_batch_label_update_frame, encode_run_config_frame};

    #[test]
    fn split_rounds_and_handles_empty_readings() {
        for (fraction, expected) in [
            (None, 0),
            (Some(f64::NAN), 0),
            (Some(0.0), 0),
            (Some(0.5), 9),
            (Some(1.0), 17),
        ] {
            let filled = filled_steps(17, fraction);
            assert_eq!(filled, expected);
            assert_eq!(filled + (17 - filled), 17);
        }
        let unavailable = update(100, 17, None);
        assert_eq!(
            unavailable
                .label_texts
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>(),
            ["--", "", "MMMMMMMMMMMMMMMMM", "--"]
        );
    }

    #[test]
    fn card_and_refresh_encode_with_the_same_labels() {
        let widget = serde_json::from_value(serde_json::json!({
            "id":"disk", "kind":"Disk usage", "name":"Disk usage", "x":100, "y":100, "width":600,
            "height":260, "visible":true, "locked":false, "text":"", "color":"#ffffff",
            "background":"#18262e", "fontSize":32, "value":0, "binding":"", "drive":"C"
        }))
        .unwrap();
        let usage = DiskUsage {
            free: 412 << 30,
            total: 1 << 40,
        };
        let (card, steps) = group(&widget, 100, 'C', Some(usage)).unwrap();
        assert_eq!(steps, 21);
        assert_eq!(card.labels[0].text, "DISK C:");
        assert_eq!(card.labels[1].text, "412 GB free");
        assert_eq!(card.labels[4].text, "60% used of 1 TB");
        let updates = update(100, steps, Some(usage));
        for (label, update) in card.labels[1..].iter().zip(&updates.label_texts) {
            assert_eq!(
                (label.label_id, &label.text),
                (update.label_id, &update.text)
            );
        }
        assert!(encode_run_config_frame(&[card]).is_ok());
        assert!(encode_batch_label_update_frame(&[updates]).is_ok());
    }
}
