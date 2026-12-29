use gpui_kit::{
    App,
    component::{Theme, ThemeMode},
    hsla, px,
};

/// Apply Matcha's dark settings palette with quiet, elevated surfaces.
pub fn apply(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        let colors = &mut theme.colors;
        colors.background = hsla(0.0, 0.0, 0.075, 1.0);
        colors.foreground = hsla(0.0, 0.0, 0.94, 1.0);
        colors.border = hsla(0.0, 0.0, 0.18, 1.0);
        colors.muted = hsla(0.0, 0.0, 0.12, 1.0);
        colors.muted_foreground = hsla(0.0, 0.0, 0.62, 1.0);
        colors.secondary = hsla(0.0, 0.0, 0.17, 1.0);
        colors.secondary_foreground = hsla(0.0, 0.0, 0.94, 1.0);
        colors.secondary_hover = hsla(0.0, 0.0, 0.21, 1.0);
        colors.accent = hsla(0.0, 0.0, 0.16, 1.0);
        colors.accent_foreground = hsla(0.0, 0.0, 0.96, 1.0);
        colors.primary = hsla(0.0, 0.0, 0.98, 1.0);
        colors.primary_foreground = hsla(0.0, 0.0, 0.07, 1.0);
        colors.primary_hover = hsla(0.0, 0.0, 0.90, 1.0);
        colors.primary_active = hsla(0.0, 0.0, 0.83, 1.0);
        colors.button = hsla(0.0, 0.0, 0.14, 1.0);
        colors.button_foreground = hsla(0.0, 0.0, 0.94, 1.0);
        colors.button_hover = hsla(0.0, 0.0, 0.19, 1.0);
        colors.button_active = hsla(0.0, 0.0, 0.23, 1.0);
        colors.switch = hsla(0.0, 0.0, 0.28, 1.0);
        colors.switch_thumb = hsla(0.0, 0.0, 1.0, 1.0);
        colors.input = hsla(0.0, 0.0, 0.10, 1.0);
        colors.popover = hsla(0.0, 0.0, 0.11, 1.0);
        colors.popover_foreground = hsla(0.0, 0.0, 0.96, 1.0);
        colors.sidebar = hsla(0.0, 0.0, 0.09, 1.0);
        colors.sidebar_foreground = hsla(0.0, 0.0, 0.78, 1.0);
        colors.sidebar_border = hsla(0.0, 0.0, 0.16, 1.0);
        colors.sidebar_accent = hsla(0.0, 0.0, 0.18, 1.0);
        colors.sidebar_accent_foreground = hsla(0.0, 0.0, 0.96, 1.0);
        colors.ring = hsla(0.38, 0.42, 0.53, 0.65);
        colors.selection = hsla(0.38, 0.42, 0.53, 0.3);
        theme.radius = px(9.0);
        theme.radius_lg = px(14.0);
    });
}
