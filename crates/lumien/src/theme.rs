//! Dark theme tokens matching Lumien's desktop palette via GPUI Component semantic roles.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{px, rgb, App, Hsla};

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

pub fn apply_lumien_theme(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        theme.font_family = "Segoe UI Variable Text".into();
        theme.mono_font_family = "Cascadia Mono".into();
        theme.font_size = px(13.);
        theme.mono_font_size = px(12.);
        theme.radius = px(8.);
        theme.radius_lg = px(12.);
        theme.focus_ring = true;

        let c = &mut theme.colors;
        c.background = hex(0x0f1112);
        c.foreground = hex(0xecebe7);
        c.muted = hex(0x1d2022);
        c.muted_foreground = hex(0x8a8882);
        c.sidebar = hex(0x161819);
        c.sidebar_foreground = hex(0xecebe7);
        c.sidebar_border = hex(0x262a2c);
        c.sidebar_accent = hex(0x25292b);
        c.sidebar_accent_foreground = hex(0xecebe7);
        c.sidebar_primary = hex(0x7fd1ae);
        c.sidebar_primary_foreground = hex(0x0b2018);

        c.group_box = hex(0x1d2022);
        c.group_box_foreground = hex(0xb9b7b1);
        c.popover = hex(0x161819);
        c.popover_foreground = hex(0xecebe7);
        c.border = hex(0x262a2c);
        c.input = hex(0x353a3d);
        c.ring = hex(0x7fd1ae);

        c.primary = hex(0x7fd1ae);
        c.primary_hover = hex(0xa3e2c6);
        c.primary_active = hex(0x69bf9b);
        c.primary_foreground = hex(0x0b2018);
        c.button_primary = hex(0x7fd1ae);
        c.button_primary_hover = hex(0xa3e2c6);
        c.button_primary_active = hex(0x69bf9b);
        c.button_primary_foreground = hex(0x0b2018);

        c.secondary = hex(0x1d2022);
        c.secondary_hover = hex(0x25292b);
        c.secondary_active = hex(0x2c3133);
        c.secondary_foreground = hex(0xecebe7);
        c.button = hex(0x1d2022);
        c.button_hover = hex(0x25292b);
        c.button_active = hex(0x2c3133);
        c.button_foreground = hex(0xecebe7);

        c.accent = hex(0x25292b);
        c.accent_foreground = hex(0xecebe7);
        c.list = hex(0x161819);
        c.list_hover = hex(0x25292b);
        c.list_active = hex(0x162b23);
        c.list_active_border = hex(0x7fd1ae);
        c.tab_bar = hex(0x0f1112);
        c.tab_bar_segmented = hex(0x0f1112);
        c.tab = hex(0x0f1112);
        c.tab_active = hex(0x1d2022);
        c.tab_foreground = hex(0x8a8882);
        c.tab_active_foreground = hex(0xecebe7);

        c.status_bar = hex(0x161819);
        c.status_bar_border = hex(0x262a2c);
        c.title_bar = hex(0x161819);
        c.title_bar_border = hex(0x262a2c);

        c.danger = hex(0xef8377);
        c.danger_foreground = hex(0x1a0806);
        c.warning = hex(0xe2b45f);
        c.warning_foreground = hex(0x1c1404);
        c.success = hex(0x7fd1ae);
        c.success_foreground = hex(0x0b2018);
        c.slider_bar = hex(0x7fd1ae);
        c.slider_thumb = hex(0xecebe7);
    });
}
