use crate::theme::{Theme, ThemePalette};
use egui::{Color32, CornerRadius, Margin, Stroke, Visuals};

/// Default dark pastel theme inspired by a cozy Corgi palette.
#[derive(Debug, Default, Clone, Copy)]
pub struct CorgiDarkTheme;

impl Theme for CorgiDarkTheme {
    fn name(&self) -> &'static str {
        "Corgi Dark"
    }

    fn palette(&self) -> ThemePalette {
        ThemePalette {
            bg_base: Color32::from_rgb(0x1A, 0x18, 0x22),
            bg_panel: Color32::from_rgb(0x23, 0x20, 0x2E),
            bg_elevated: Color32::from_rgb(0x2D, 0x29, 0x3B),
            bg_input: Color32::from_rgb(0x1E, 0x1B, 0x28),
            border_subtle: Color32::from_rgb(0x3A, 0x35, 0x4B),
            border_focus: Color32::from_rgb(0xF4, 0xB1, 0x83),
            text_primary: Color32::from_rgb(0xF5, 0xEF, 0xE6),
            text_secondary: Color32::from_rgb(0xBD, 0xB4, 0xC7),
            text_muted: Color32::from_rgb(0x83, 0x7A, 0x91),
            corgi_accent: Color32::from_rgb(0xF4, 0xB1, 0x83),
            corgi_accent_hover: Color32::from_rgb(0xF7, 0xC4, 0x9F),
            corgi_blush: Color32::from_rgb(0xF6, 0xB8, 0xC6),
            status_connected: Color32::from_rgb(0x98, 0xE2, 0xC6),
            status_warning: Color32::from_rgb(0xF9, 0xD5, 0x8B),
            status_error: Color32::from_rgb(0xF2, 0x8B, 0x82),
            badge_incoming: Color32::from_rgb(0x98, 0xE2, 0xC6),
            badge_manual_out: Color32::from_rgb(0x8A, 0xB4, 0xF8),
            badge_replay_out: Color32::from_rgb(0xC5, 0xB4, 0xE3),
        }
    }

    fn apply(&self, ctx: &egui::Context) {
        let p = self.palette();
        let mut style = (*ctx.style()).clone();
        let mut visuals = Visuals::dark();

        visuals.window_fill = p.bg_elevated;
        visuals.panel_fill = p.bg_base;
        visuals.extreme_bg_color = p.bg_input;
        visuals.faint_bg_color = p.bg_panel;
        visuals.code_bg_color = p.bg_input;
        visuals.override_text_color = Some(p.text_primary);
        visuals.warn_fg_color = p.status_warning;
        visuals.error_fg_color = p.status_error;

        let widget_radius = CornerRadius::same(6);
        visuals.window_corner_radius = CornerRadius::same(8);
        visuals.window_stroke = Stroke::new(1.0, p.border_subtle);
        visuals.menu_corner_radius = widget_radius;

        visuals.selection.bg_fill = p.corgi_accent.gamma_multiply(0.28);
        visuals.selection.stroke = Stroke::new(1.0, p.border_focus);

        apply_widget_visuals(
            &mut visuals.widgets.noninteractive,
            p.bg_panel,
            p.border_subtle,
            p.text_secondary,
            widget_radius,
        );
        apply_widget_visuals(
            &mut visuals.widgets.inactive,
            p.bg_elevated,
            p.border_subtle,
            p.text_primary,
            widget_radius,
        );
        apply_widget_visuals(
            &mut visuals.widgets.hovered,
            p.bg_elevated,
            p.corgi_accent,
            p.text_primary,
            widget_radius,
        );
        apply_widget_visuals(
            &mut visuals.widgets.active,
            p.corgi_accent,
            p.corgi_accent_hover,
            p.bg_base,
            widget_radius,
        );
        apply_widget_visuals(
            &mut visuals.widgets.open,
            p.bg_elevated,
            p.border_focus,
            p.text_primary,
            widget_radius,
        );

        style.visuals = visuals;
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.window_margin = Margin::same(12);
        style.spacing.interact_size = egui::vec2(36.0, 24.0);

        ctx.set_style(style);
    }
}

fn apply_widget_visuals(
    widget: &mut egui::style::WidgetVisuals,
    fill: Color32,
    border: Color32,
    fg: Color32,
    corner_radius: CornerRadius,
) {
    widget.bg_fill = fill;
    widget.weak_bg_fill = fill;
    widget.bg_stroke = Stroke::new(1.0, border);
    widget.fg_stroke = Stroke::new(1.0, fg);
    widget.corner_radius = corner_radius;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corgi_dark_palette_and_apply_work() {
        let theme = CorgiDarkTheme;
        let p = theme.palette();
        assert_eq!(theme.name(), "Corgi Dark");
        assert_eq!(p.bg_base, Color32::from_rgb(0x1A, 0x18, 0x22));
        assert_eq!(p.corgi_accent, Color32::from_rgb(0xF4, 0xB1, 0x83));
        assert_eq!(p.status_connected, Color32::from_rgb(0x98, 0xE2, 0xC6));

        let ctx = egui::Context::default();
        theme.apply(&ctx);
        let style = ctx.style();
        assert_eq!(style.visuals.panel_fill, p.bg_base);
        assert_eq!(style.visuals.widgets.inactive.corner_radius, CornerRadius::same(6));
    }
}
