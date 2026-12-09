//! Undo/redo history reducer, multi-widget group clamping, telemetry projection, and startup gate.

use crate::scene::{sensor_key_for_binding, Scene, WidgetKind};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const HISTORY_CAP: usize = 80;

#[derive(Clone, Debug)]
pub struct History {
    pub scene: Arc<Scene>,
    pub past: Vec<Arc<Scene>>,
    pub future: Vec<Arc<Scene>>,
}

impl History {
    pub fn new(scene: Scene) -> Self {
        Self {
            scene: Arc::new(scene),
            past: Vec::new(),
            future: Vec::new(),
        }
    }

    pub fn replace(&mut self, scene: impl Into<Arc<Scene>>) {
        self.scene = scene.into();
        self.past.clear();
        self.future.clear();
    }

    pub fn preview(&mut self, scene: impl Into<Arc<Scene>>) {
        self.scene = scene.into();
    }

    pub fn commit(&mut self, scene: impl Into<Arc<Scene>>, before: Option<Arc<Scene>>) {
        let scene = scene.into();
        let prev = before.unwrap_or_else(|| Arc::clone(&self.scene));
        if Arc::ptr_eq(&prev, &scene) || *prev == *scene {
            self.scene = scene;
            return;
        }
        if self.past.len() >= HISTORY_CAP {
            let drain = self.past.len() + 1 - HISTORY_CAP;
            self.past.drain(0..drain);
        }
        self.past.push(prev);
        self.scene = scene;
        self.future.clear();
    }

    pub fn set_video_background(&mut self, filename: String) {
        let mut next = (*self.scene).clone();
        next.bg_type = "preset".to_string();
        next.bg_file = Some(filename);
        self.commit(next, None);
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.past.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.scene, prev);
        self.future.insert(0, current);
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.future.is_empty() {
            return false;
        }
        let next = self.future.remove(0);
        let current = std::mem::replace(&mut self.scene, next);
        self.past.push(current);
        true
    }
}

/// Live readings are preview/apply data; saved fallback values stay untouched in the document.
pub fn with_telemetry(scene: &Scene, readings: &HashMap<String, Option<f64>>) -> Scene {
    let mut out = scene.clone();
    for w in &mut out.widgets {
        if w.binding == "CPU temperature" || w.kind != WidgetKind::MetricValue {
            continue;
        }
        if let Some(key) = sensor_key_for_binding(&w.binding) {
            if let Some(Some(value)) = readings.get(key) {
                if value.is_finite() {
                    w.value = *value;
                }
            }
        }
    }
    out
}

pub fn move_widgets(scene: &Scene, ids: &HashSet<String>, dx: i64, dy: i64) -> Scene {
    let moving: Vec<_> = scene
        .widgets
        .iter()
        .filter(|w| ids.contains(&w.id) && !w.locked)
        .collect();
    if moving.is_empty() {
        return scene.clone();
    }
    let left = moving.iter().map(|w| w.x).min().unwrap();
    let top = moving.iter().map(|w| w.y).min().unwrap();
    let right = moving.iter().map(|w| w.x + w.width).max().unwrap();
    let bottom = moving.iter().map(|w| w.y + w.height).max().unwrap();
    let x = dx.clamp(-left, scene.width - right);
    let y = dy.clamp(-top, scene.height - bottom);
    if x == 0 && y == 0 {
        return scene.clone();
    }
    let mut next = scene.clone();
    for w in &mut next.widgets {
        if ids.contains(&w.id) && !w.locked {
            w.x += x;
            w.y += y;
        }
    }
    next
}

/// Deferred startup work armed until USB becomes ready.
#[derive(Debug, Clone, PartialEq)]
pub struct StartupApply {
    pub scene: Arc<Scene>,
    pub apply_widgets: bool,
}

/// Consumes a startup-restored scene once when USB becomes ready, cancelling if edited first.
#[derive(Default)]
pub struct StartupApplyGate {
    pending: Option<StartupApply>,
}

impl StartupApplyGate {
    pub fn arm(&mut self, scene: impl Into<Arc<Scene>>) {
        self.pending = Some(StartupApply {
            scene: scene.into(),
            apply_widgets: true,
        });
    }

    pub fn arm_background_only(&mut self, scene: impl Into<Arc<Scene>>) {
        self.pending = Some(StartupApply {
            scene: scene.into(),
            apply_widgets: false,
        });
    }

    pub fn cancel(&mut self) {
        self.pending = None;
    }

    pub fn is_armed(&self) -> bool {
        self.pending.is_some()
    }

    pub fn take(&mut self, current: &Scene, ready: bool) -> Option<StartupApply> {
        if self
            .pending
            .as_ref()
            .is_some_and(|restored| *restored.scene != *current)
        {
            self.pending = None;
        }
        if !ready {
            return None;
        }
        self.pending.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{create_widget, empty_scene, sample_scene};

    #[test]
    fn group_movement_preserves_spacing_respects_edges_and_skips_locked() {
        let mut scene = empty_scene();
        let mut first = create_widget(WidgetKind::Text, 100, 20);
        first.width = 200;
        let mut second = create_widget(WidgetKind::Text, 100, 100);
        second.width = 300;
        second.x = 1900;
        second.y = 100;
        let mut locked = create_widget(WidgetKind::Text, 0, 0);
        locked.locked = true;
        scene.widgets = vec![first, second, locked.clone()];

        let ids: HashSet<String> = scene.widgets.iter().map(|w| w.id.clone()).collect();
        let moved = move_widgets(&scene, &ids, 200, -50);
        let coords: Vec<_> = moved.widgets.iter().map(|w| (w.x, w.y)).collect();
        assert_eq!(coords, vec![(140, 0), (1940, 80), (0, 0)]);
        assert_eq!(moved.widgets[2], locked);

        let mut h = History::new(scene.clone());
        h.commit(moved, None);
        assert_eq!(h.past.len(), 1);
        assert!(h.undo());
        assert_eq!(*h.scene, scene);
    }

    #[test]
    fn live_readings_do_not_dirty_document_or_undo_history() {
        let scene = sample_scene();
        let saved = serde_json::to_string(&scene).unwrap();
        let mut readings = HashMap::new();
        readings.insert("cpu_load".into(), Some(99.0));
        readings.insert("gpu_temp".into(), Some(51.0));
        let preview = with_telemetry(&scene, &readings);
        assert_eq!(serde_json::to_string(&scene).unwrap(), saved);
        assert_eq!(
            preview
                .widgets
                .iter()
                .find(|w| w.binding == "CPU load")
                .unwrap()
                .value,
            99.0
        );
        assert_eq!(History::new(scene).past.len(), 0);
    }

    #[test]
    fn rename_drag_form_one_undo_step_and_branch_clears_redo() {
        let original = sample_scene();
        let mut renamed = original.clone();
        renamed.name = "Renamed layout".into();

        let mut h = History::new(original.clone());
        let mut partial = original.clone();
        partial.name = "Ren".into();
        h.preview(partial);
        h.preview(renamed.clone());
        h.commit(renamed.clone(), Some(Arc::new(original.clone())));
        assert_eq!(h.past.len(), 1);
        assert!(h.undo());
        assert_eq!(*h.scene, original);
        assert!(h.redo());
        assert_eq!(*h.scene, renamed);
        assert!(h.undo());
        let mut different = original;
        different.name = "Different".into();
        h.commit(different, None);
        assert!(h.future.is_empty());
        h.replace(empty_scene());
        assert!(h.past.is_empty());
        assert!(h.future.is_empty());
    }

    #[test]
    fn startup_apply_waits_for_usb_and_cancels_on_edit() {
        let scene = Arc::new(sample_scene());
        let mut gate = StartupApplyGate::default();
        gate.arm(Arc::clone(&scene));
        assert!(gate.take(&scene, false).is_none());
        assert!(gate.is_armed());
        assert_eq!(
            gate.take(&scene, true),
            Some(StartupApply {
                scene: Arc::clone(&scene),
                apply_widgets: true,
            })
        );
        assert!(gate.take(&scene, true).is_none());
        assert!(gate.take(&scene, false).is_none());
        assert!(gate.take(&scene, true).is_none());

        gate.arm_background_only(Arc::clone(&scene));
        assert_eq!(
            gate.take(&scene, true),
            Some(StartupApply {
                scene: Arc::clone(&scene),
                apply_widgets: false,
            })
        );

        gate.arm(Arc::clone(&scene));
        let mut edited = (*scene).clone();
        edited.name = "Edited".into();
        assert!(gate.take(&edited, false).is_none());
        assert!(!gate.is_armed());
        assert!(gate.take(&scene, true).is_none());
    }
}
