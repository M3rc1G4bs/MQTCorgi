pub mod corgi_dark;

use egui::Color32;

/// Semantic color palette allowing future theme expansion (light, high-contrast, etc.).
#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub bg_base: Color32,
    pub bg_panel: Color32,
    pub bg_elevated: Color32,
    pub bg_input: Color32,
    pub border_subtle: Color32,
    pub border_focus: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub corgi_accent: Color32,
    pub corgi_accent_hover: Color32,
    pub corgi_blush: Color32,
    pub status_connected: Color32,
    pub status_warning: Color32,
    pub status_error: Color32,
    pub badge_incoming: Color32,
    pub badge_manual_out: Color32,
    pub badge_replay_out: Color32,
}

/// Theme abstraction applied to `egui::Context`.
pub trait Theme {
    fn name(&self) -> &'static str;
    fn palette(&self) -> ThemePalette;
    fn apply(&self, ctx: &egui::Context);
}
