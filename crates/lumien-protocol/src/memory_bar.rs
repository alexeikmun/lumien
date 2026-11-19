use crate::{GroupLabelUpdate, Label, LabelBackground, LabelGroup, LabelTextUpdate, TextAlign};

pub const TRACK_COLOR: u32 = 0x687481;

pub fn update(group_id: u32, percent: Option<f64>) -> GroupLabelUpdate {
    let percent = percent
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.0, 100.0));
    let levels = (percent.unwrap_or(0.0) * 32.0 / 100.0).round() as usize;
    let blocks = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let reading = percent.map_or_else(|| "--%".into(), |value| format!("{}%", value.round()));
    let label_texts = (0..4)
        .rev()
        .map(|row| blocks[levels.saturating_sub(row * 8).min(8)].to_string())
        .chain(std::iter::once(reading))
        .enumerate()
        .map(|(i, text)| LabelTextUpdate {
            label_id: group_id + 1 + i as u32,
            text,
        })
        .collect();
    GroupLabelUpdate {
        group_id,
        label_texts,
    }
}

pub fn labels(group: &mut LabelGroup, size: u32, color: u32, percent: Option<f64>) {
    group.text_align = TextAlign::Center;
    group.line_gap = 0;
    let size = size
        .min(group.group_width / 4)
        .min(group.group_height / 8)
        .clamp(1, 300);
    group.labels = update(group.group_id, percent)
        .label_texts
        .into_iter()
        .enumerate()
        .map(|(line, label)| Label {
            label_id: label.label_id,
            line: line as u32,
            order: 0,
            gap_left: 0,
            background: LabelBackground::None,
            background_color: 0,
            gradient_color: 0,
            text_font: "roboto-regular".into(),
            text_size: size,
            text_color: color,
            text: label.text,
        })
        .collect();
}

/// Keep the track and foreground on identical row baselines.
pub fn track_group(fill: &LabelGroup) -> LabelGroup {
    let mut track = fill.clone();
    track.group_id -= 1;
    for label in &mut track.labels {
        label.label_id = if label.line < 4 {
            fill.group_id + 6 + label.line
        } else {
            fill.group_id
        };
        label.text_color = TRACK_COLOR;
        label.text = if label.line < 4 { "█" } else { " " }.into();
    }
    track
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{encode_batch_label_update_frame, encode_run_config_frame};

    #[test]
    fn fills_upward_and_keeps_label_ids_for_updates() {
        let mut group = LabelGroup {
            group_id: 100,
            group_x: 100,
            group_y: 100,
            group_width: 200,
            group_height: 300,
            text_align: TextAlign::Left,
            line_gap: 0,
            labels: Vec::new(),
        };
        labels(&mut group, 42, 0x67e8d0, Some(50.0));
        assert_eq!(
            group
                .labels
                .iter()
                .map(|label| label.text.as_str())
                .collect::<Vec<_>>(),
            [" ", " ", "█", "█", "50%"]
        );
        assert_eq!(group.text_align, TextAlign::Center);
        let track = track_group(&group);
        assert_eq!(track.group_id, 99);
        assert_eq!(
            (track.group_x, track.group_y),
            (group.group_x, group.group_y)
        );
        for (line, (back, front)) in track.labels.iter().zip(&group.labels).enumerate() {
            assert_ne!(back.label_id, front.label_id);
            assert_eq!((back.line, back.text_size), (front.line, front.text_size));
            assert_eq!(back.text, if line < 4 { "█" } else { " " });
        }
        assert!(encode_run_config_frame(&[track, group.clone()]).is_ok());
        for (percent, expected) in [
            (Some(0.0), [" ", " ", " ", " ", "0%"]),
            (Some(25.0), [" ", " ", " ", "█", "25%"]),
            (Some(65.0), [" ", "▅", "█", "█", "65%"]),
            (Some(75.0), [" ", "█", "█", "█", "75%"]),
            (Some(100.0), ["█", "█", "█", "█", "100%"]),
            (None, [" ", " ", " ", " ", "--%"]),
        ] {
            let refresh = update(group.group_id, percent);
            for ((label, updated), text) in
                group.labels.iter().zip(&refresh.label_texts).zip(expected)
            {
                assert_eq!(
                    (updated.label_id, updated.text.as_str()),
                    (label.label_id, text)
                );
            }
            assert!(encode_batch_label_update_frame(&[refresh]).is_ok());
        }
    }
}
