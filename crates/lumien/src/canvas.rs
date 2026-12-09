//! Interactive 2240x1080 LCD stage, toolbar toggles, pan/zoom viewport, and drag/resize canvas.

use crate::editor::EditorView;
use crate::preview::{render_widget_preview, TelemetrySnapshot};
use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    div, img, point, px, rgb, rgba, AnyElement, Context, ImageSource, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollEvent, SharedString,
    TestSupportExt as _, Window,
};
use lumien_core::scene::{
    parse_hex_color, BEND_RANGE, CANVAS_HEIGHT, CANVAS_WIDTH, DIVISION_X, Scene,
};
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum CanvasGesture {
    Move {
        before: Arc<Scene>,
        anchor_id: String,
        origin_pos: Point<Pixels>,
        origin_x: i64,
        origin_y: i64,
        move_ids: HashSet<String>,
    },
    Resize {
        before: Arc<Scene>,
        id: String,
        origin_pos: Point<Pixels>,
        origin_w: i64,
        origin_h: i64,
    },
}

pub struct StageProps<'a> {
    pub preview_scene: &'a Scene,
    pub selected: &'a HashSet<String>,
    pub telemetry: &'a TelemetrySnapshot,
    pub bg_image: Option<ImageSource>,
    pub show_canvas_bg: bool,
    pub scale: f32,
    pub pan: Point<f32>,
    pub is_panning: bool,
}

pub fn render_stage(
    props: StageProps<'_>,
    window: &mut Window,
    cx: &mut Context<EditorView>,
) -> AnyElement {
    let StageProps {
        preview_scene,
        selected,
        telemetry,
        bg_image,
        show_canvas_bg,
        scale,
        pan,
        is_panning,
    } = props;
    let theme = cx.theme();
    let grid = preview_scene.grid;
    let snap = preview_scene.snap;
    let split = preview_scene.split;
    let bend = preview_scene.bend;
    let has_bg = bg_image.is_some() || preview_scene.bg_type == "solid";

    let mut toolbar = div()
        .h(px(48.))
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .bg(theme.sidebar)
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .mr_auto()
                .flex()
                .items_baseline()
                .gap_2()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Display")
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child("2240 × 1080"),
                )
                .child("Front 1120 · Bend 1060–1180 · Side 1120"),
        );

    let mut toggles = div().flex().items_center().gap_1();
    for (id, label, active, icon, tip) in [
        ("toggle-grid", "Grid", grid, LucideIcon::Grid2x2, "Grid guide"),
        ("toggle-snap", "Snap", snap, LucideIcon::Magnet, "Snap to 20px grid"),
        ("toggle-split", "Split", split, LucideIcon::Split, "Front/Side split guide"),
        ("toggle-bend", "Bend", bend, LucideIcon::Maximize2, "90° bend zone guide"),
    ] {
        let mut btn = Button::new(id)
            .small()
            .icon(Icon::new(icon).small())
            .label(label)
            .tooltip(tip)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_scene_flag(id, cx);
            }));
        btn = if active {
            btn.outline().selected(true)
        } else {
            btn.ghost()
        };
        toggles = toggles.child(btn);
    }
    if has_bg {
        let mut bg_btn = Button::new("toggle-bg")
            .small()
            .icon(Icon::new(LucideIcon::Image).small())
            .label("Background")
            .tooltip("Show background on canvas")
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_canvas_background(cx);
            }));
        bg_btn = if show_canvas_bg {
            bg_btn.outline().selected(true)
        } else {
            bg_btn.ghost()
        };
        toggles = toggles.child(bg_btn);
    }
    toolbar = toolbar.child(toggles).child(
        div()
            .flex()
            .items_center()
            .gap_1()
            .pl_2()
            .border_l_1()
            .border_color(theme.border)
            .child(
                Button::new("zoom-out")
                    .ghost()
                    .small()
                    .icon(Icon::new(LucideIcon::Minus).small())
                    .tooltip("Zoom out (Ctrl+-)")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_step(1.0 / 1.25, cx))),
            )
            .child(
                div()
                    .min_w(px(46.))
                    .text_center()
                    .text_xs()
                    .text_color(theme.foreground)
                    .child(format!("{}%", (scale * 100.0).round() as i32)),
            )
            .child(
                Button::new("zoom-in")
                    .ghost()
                    .small()
                    .icon(Icon::new(LucideIcon::Plus).small())
                    .tooltip("Zoom in (Ctrl+=)")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_step(1.25, cx))),
            )
            .child(
                Button::new("zoom-fit")
                    .ghost()
                    .small()
                    .icon(Icon::new(LucideIcon::Maximize).small())
                    .tooltip("Fit to window (Ctrl+0)")
                    .on_click(cx.listener(|this, _, _, cx| this.reset_zoom_pan(cx))),
            ),
    );

    let canvas_bg = if show_canvas_bg && preview_scene.bg_type == "solid" {
        rgb(parse_hex_color(&preview_scene.bg_color))
    } else {
        rgb(0x000000)
    };

    let mut canvas = div()
        .id("lcd-canvas")
        .relative()
        .flex_none()
        .w(px(CANVAS_WIDTH as f32 * scale))
        .h(px(CANVAS_HEIGHT as f32 * scale))
        .left(px(pan.x))
        .top(px(pan.y))
        .overflow_hidden()
        .rounded(px(6.))
        .border_1()
        .border_color(theme.border)
        .bg(canvas_bg)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.focus_canvas(window, cx);
                if e.modifiers.alt {
                    this.begin_pan(e.position, cx);
                    return;
                }
                this.select_widget(None, false, cx);
            }),
        );

    if show_canvas_bg && preview_scene.bg_type != "solid" {
        if let Some(source) = bg_image {
            canvas = canvas.child(
                img(source)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(gpui_kit::ObjectFit::Fill),
            );
        }
    }

    if grid {
        for x in (0..CANVAS_WIDTH).step_by(40) {
            canvas = canvas.child(
                div()
                    .absolute()
                    .left(px(x as f32 * scale))
                    .top_0()
                    .h_full()
                    .w(px(1.))
                    .bg(rgba(0xffffff0f)),
            );
        }
        for y in (0..CANVAS_HEIGHT).step_by(40) {
            canvas = canvas.child(
                div()
                    .absolute()
                    .top(px(y as f32 * scale))
                    .left_0()
                    .w_full()
                    .h(px(1.))
                    .bg(rgba(0xffffff0f)),
            );
        }
    }

    let single_selected_id = (selected.len() == 1)
        .then(|| selected.iter().next().cloned())
        .flatten();

    for w in preview_scene.widgets.iter().filter(|w| w.visible) {
        let is_selected = selected.contains(&w.id);
        let is_single_unlocked =
            single_selected_id.as_deref() == Some(w.id.as_str()) && !w.locked;
        let wid_select = w.id.clone();
        let wid_resize = w.id.clone();
        let x = px(w.x as f32 * scale);
        let y = px(w.y as f32 * scale);
        let width = px(w.width as f32 * scale);
        let height = px(w.height as f32 * scale);
        let element_id: SharedString = format!("canvas-widget-{}", w.id).into();
        let mut box_el = div()
            .id(element_id)
            .test_support()
            .absolute()
            .left(x)
            .top(y)
            .w(width)
            .h(height)
            .rounded(px(4.))
            .border_1()
            .border_color(if is_selected {
                theme.primary
            } else {
                theme.foreground.opacity(0.16)
            })
            .child(render_widget_preview(w, scale, telemetry, window.text_system()))
            .when(is_selected, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_2()
                        .border_color(theme.primary),
                )
            })
            .when(is_single_unlocked, |this| {
                this.child(
                    div()
                        .id(SharedString::from(format!("resize-{}", w.id)))
                        .absolute()
                        .right(px(-7.))
                        .bottom(px(-7.))
                        .size(px(14.))
                        .rounded_full()
                        .border_2()
                        .border_color(theme.primary_foreground)
                        .bg(theme.primary)
                        .cursor_nwse_resize()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.focus_canvas(window, cx);
                                this.begin_resize(&wid_resize, e.position, cx);
                            }),
                        ),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.focus_canvas(window, cx);
                    if e.modifiers.alt {
                        this.begin_pan(e.position, cx);
                        return;
                    }
                    let toggle = e.modifiers.control || e.modifiers.platform;
                    this.pointer_down_widget(&wid_select, toggle, e.position, cx);
                }),
            );
        if !w.locked {
            box_el = box_el.cursor_move();
        }
        canvas = canvas.child(box_el);
    }

    if bend {
        canvas = canvas.child(
            div()
                .absolute()
                .left(px(BEND_RANGE[0] as f32 * scale))
                .top_0()
                .w(px((BEND_RANGE[1] - BEND_RANGE[0]) as f32 * scale))
                .h_full()
                .bg(theme.warning.opacity(0.08))
                .border_l_2()
                .border_r_2()
                .border_color(theme.warning.opacity(0.35)),
        );
    }
    if split {
        canvas = canvas.child(
            div()
                .absolute()
                .left(px(DIVISION_X as f32 * scale))
                .top_0()
                .w(px(2.))
                .h_full()
                .bg(theme.primary.opacity(0.35)),
        );
    }

    let view_entity = cx.entity();
    let viewport = div()
        .id("stage-viewport")
        .flex_1()
        .min_h(px(120.))
        .relative()
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.background)
        .when(is_panning, |this| this.cursor_grabbing())
        .on_prepaint(move |bounds, _, cx| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            if w > 10. && h > 10. {
                let next_fit = ((w - 48.).max(160.) / CANVAS_WIDTH as f32)
                    .min((h - 48.).max(90.) / CANVAS_HEIGHT as f32)
                    .clamp(0.15, 2.0);
                let entity = view_entity.clone();
                cx.defer(move |cx| {
                    entity.update(cx, |this, cx| {
                        this.update_fit(next_fit, cx);
                    });
                });
            }
        })
        .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
            let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
            if dy > 0. {
                this.zoom_step(1.1, cx);
            } else if dy < 0. {
                this.zoom_step(1.0 / 1.1, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &MouseDownEvent, window, cx| {
                this.focus_canvas(window, cx);
                if !e.modifiers.alt {
                    this.select_widget(None, false, cx);
                }
                this.begin_pan(e.position, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(|this, e: &MouseDownEvent, window, cx| {
                this.focus_canvas(window, cx);
                this.begin_pan(e.position, cx);
            }),
        )
        .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
            this.handle_viewport_mouse_move(e, cx);
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.end_viewport_pointer(cx)),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.end_viewport_pointer(cx)),
        )
        .on_mouse_up(
            MouseButton::Middle,
            cx.listener(|this, _, _, cx| this.end_viewport_pointer(cx)),
        )
        .on_mouse_up_out(
            MouseButton::Middle,
            cx.listener(|this, _, _, cx| this.end_viewport_pointer(cx)),
        )
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(canvas),
        );

    let _ = point(px(0.), px(0.));

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .child(toolbar)
        .child(viewport)
        .into_any_element()
}
