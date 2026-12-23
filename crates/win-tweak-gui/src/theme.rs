//! Centralized WCAG 2.2 AA semantic color token system for `win-tweak-gui`.
//!
//! All GUI surfaces, text states, interactive widget states, focus strokes, and
//! semantic status indicators derive from [`ThemePalette`] via [`AppTheme::palette`].

use std::collections::BTreeMap;

use eframe::egui;
use serde::{Deserialize, Serialize};

/// Named Fluent type ramp style keys registered in `egui::Style::text_styles`.
pub const TEXT_STYLE_TITLE: &str = "fluent_title";
pub const TEXT_STYLE_SUBTITLE: &str = "fluent_subtitle";
pub const TEXT_STYLE_SECTION: &str = "fluent_section";
pub const TEXT_STYLE_CAPTION: &str = "fluent_caption";
pub const TEXT_STYLE_MONO_SMALL: &str = "fluent_mono_small";

/// Returns an `egui::TextStyle::Name` handle for one of the centralized Fluent styles.
#[inline]
pub fn named_text_style(name: &'static str) -> egui::TextStyle {
    egui::TextStyle::Name(name.into())
}

/// Visual state of a tweak card used to differentiate queued, active, blocked, and idle states.
#[derive(PartialEq, Eq, Clone, Copy, Debug, Default)]
pub enum CardVisualState {
    #[default]
    Idle,
    Queued,
    Active,
    Blocked,
}

/// Opaque sRGB interpolation between `base` and `accent` using an 8-bit blend factor (`0..=255`).
///
/// Producing an opaque `Color32` ensures identical contrast under both gamma-byte and linear
/// `egui-wgpu` framebuffer compositing paths.
#[inline]
pub const fn blend_srgb(base: egui::Color32, accent: egui::Color32, alpha: u8) -> egui::Color32 {
    let a = alpha as u16;
    let inv = 255_u16 - a;
    let r = ((base.r() as u16 * inv + accent.r() as u16 * a + 127) / 255) as u8;
    let g = ((base.g() as u16 * inv + accent.g() as u16 * a + 127) / 255) as u8;
    let b = ((base.b() as u16 * inv + accent.b() as u16 * a + 127) / 255) as u8;
    egui::Color32::from_rgb(r, g, b)
}

#[derive(PartialEq, Eq, Clone, Copy, Debug, Serialize, Deserialize)]
pub enum AppTheme {
    System,
    FluentLight,
    DarkObsidian,
    MidnightOled,
    CyberNeon,
}

impl AppTheme {
    /// All concrete GUI themes for exhaustive WCAG contrast and visuals testing.
    pub const ALL: [AppTheme; 4] = [
        AppTheme::FluentLight,
        AppTheme::DarkObsidian,
        AppTheme::MidnightOled,
        AppTheme::CyberNeon,
    ];

    /// All user-selectable theme options, including OS-following `System`.
    pub const ALL_OPTIONS: [AppTheme; 5] = [
        AppTheme::System,
        AppTheme::FluentLight,
        AppTheme::DarkObsidian,
        AppTheme::MidnightOled,
        AppTheme::CyberNeon,
    ];

    /// Resolves `AppTheme::System` to a concrete theme using the OS theme preference.
    /// Falls back to `AppTheme::DarkObsidian` when `system_theme` is `None`.
    pub const fn resolve(self, system_theme: Option<egui::Theme>) -> AppTheme {
        match self {
            AppTheme::System => match system_theme {
                Some(egui::Theme::Light) => AppTheme::FluentLight,
                Some(egui::Theme::Dark) | None => AppTheme::DarkObsidian,
            },
            concrete => concrete,
        }
    }

    /// Returns the resolved WCAG 2.2 AA semantic token palette for the given OS theme.
    pub fn palette_for(&self, system_theme: Option<egui::Theme>) -> ThemePalette {
        self.resolve(system_theme).palette()
    }

    /// Returns the verified WCAG 2.2 AA semantic token palette for this theme.
    ///
    /// For `AppTheme::System`, this falls back to `AppTheme::DarkObsidian`.
    pub fn palette(&self) -> ThemePalette {
        match self {
            AppTheme::System => AppTheme::DarkObsidian.palette(),
            AppTheme::FluentLight => ThemePalette {
                is_light: true,
                panel_fill: egui::Color32::from_rgb(244, 246, 250),
                window_fill: egui::Color32::from_rgb(255, 255, 255),
                card_fill: egui::Color32::from_rgb(255, 255, 255),
                inner_card_fill: egui::Color32::from_rgb(245, 247, 250),
                text_primary: egui::Color32::from_rgb(24, 27, 32),
                text_muted: egui::Color32::from_rgb(78, 88, 102),
                active_bg: egui::Color32::from_rgb(0, 95, 184),
                active_fg: egui::Color32::from_rgb(255, 255, 255),
                hovered_bg: egui::Color32::from_rgb(234, 238, 243),
                inactive_bg: egui::Color32::from_rgb(252, 252, 252),
                inactive_border: egui::Color32::from_rgb(112, 122, 136),
                hovered_border: egui::Color32::from_rgb(78, 88, 102),
                focus_stroke: egui::Color32::from_rgb(0, 95, 184),
                active_stroke: egui::Color32::from_rgb(0, 95, 184),
                selection_fill: egui::Color32::from_rgb(105, 144, 199),
                modal_backdrop: ThemePalette::tint(egui::Color32::from_rgb(15, 23, 42), 115),
                modal_surface: egui::Color32::from_rgb(249, 249, 249),
                modal_header_fill: egui::Color32::from_rgb(243, 245, 248),
                modal_border: egui::Color32::from_rgb(112, 122, 136),
                primary_btn_fill: egui::Color32::from_rgb(0, 95, 184),
                primary_btn_fg: egui::Color32::WHITE,
                warn_btn_fill: egui::Color32::from_rgb(138, 75, 0),
                warn_btn_fg: egui::Color32::WHITE,
                danger_fg: egui::Color32::from_rgb(170, 25, 25),
                danger_fill: ThemePalette::tint(egui::Color32::from_rgb(170, 25, 25), 24),
                danger_border: egui::Color32::from_rgb(170, 25, 25),
                success_fg: egui::Color32::from_rgb(11, 106, 62),
                success_fill: ThemePalette::tint(egui::Color32::from_rgb(11, 106, 62), 24),
                success_border: egui::Color32::from_rgb(11, 106, 62),
                warning_fg: egui::Color32::from_rgb(138, 75, 0),
                warning_fill: ThemePalette::tint(egui::Color32::from_rgb(180, 100, 0), 26),
                warning_border: egui::Color32::from_rgb(138, 75, 0),
                info_fg: egui::Color32::from_rgb(0, 95, 184),
                info_fill: ThemePalette::tint(egui::Color32::from_rgb(0, 95, 184), 24),
                info_border: egui::Color32::from_rgb(0, 95, 184),
            },
            AppTheme::DarkObsidian => ThemePalette {
                is_light: false,
                panel_fill: egui::Color32::from_rgb(12, 14, 19),
                window_fill: egui::Color32::from_rgb(18, 21, 28),
                card_fill: egui::Color32::from_rgb(22, 26, 35),
                inner_card_fill: egui::Color32::from_rgb(15, 18, 24),
                text_primary: egui::Color32::from_rgb(236, 240, 246),
                text_muted: egui::Color32::from_rgb(156, 166, 182),
                active_bg: egui::Color32::from_rgb(45, 212, 168),
                active_fg: egui::Color32::from_rgb(5, 20, 16),
                hovered_bg: egui::Color32::from_rgb(36, 42, 54),
                inactive_bg: egui::Color32::from_rgb(29, 34, 45),
                inactive_border: egui::Color32::from_rgb(118, 130, 148),
                hovered_border: egui::Color32::from_rgb(156, 166, 182),
                focus_stroke: egui::Color32::from_rgb(56, 189, 248),
                active_stroke: egui::Color32::from_rgb(56, 189, 248),
                selection_fill: egui::Color32::from_rgb(58, 98, 150),
                modal_backdrop: egui::Color32::from_rgba_premultiplied(6, 8, 12, 195),
                modal_surface: egui::Color32::from_rgb(18, 21, 28),
                modal_header_fill: egui::Color32::from_rgb(12, 14, 19),
                modal_border: egui::Color32::from_rgb(118, 130, 148),
                primary_btn_fill: egui::Color32::from_rgb(45, 212, 168),
                primary_btn_fg: egui::Color32::from_rgb(5, 20, 16),
                warn_btn_fill: egui::Color32::from_rgb(245, 158, 11),
                warn_btn_fg: egui::Color32::from_rgb(9, 13, 18),
                danger_fg: egui::Color32::from_rgb(248, 113, 113),
                danger_fill: ThemePalette::tint(egui::Color32::from_rgb(248, 113, 113), 30),
                danger_border: egui::Color32::from_rgb(220, 38, 38),
                success_fg: egui::Color32::from_rgb(52, 211, 153),
                success_fill: ThemePalette::tint(egui::Color32::from_rgb(52, 211, 153), 32),
                success_border: egui::Color32::from_rgb(16, 185, 129),
                warning_fg: egui::Color32::from_rgb(251, 191, 36),
                warning_fill: ThemePalette::tint(egui::Color32::from_rgb(251, 191, 36), 28),
                warning_border: egui::Color32::from_rgb(217, 119, 6),
                info_fg: egui::Color32::from_rgb(56, 189, 248),
                info_fill: ThemePalette::tint(egui::Color32::from_rgb(56, 189, 248), 28),
                info_border: egui::Color32::from_rgb(56, 189, 248),
            },
            AppTheme::MidnightOled => ThemePalette {
                is_light: false,
                panel_fill: egui::Color32::from_rgb(0, 0, 0),
                window_fill: egui::Color32::from_rgb(8, 8, 8),
                card_fill: egui::Color32::from_rgb(10, 10, 10),
                inner_card_fill: egui::Color32::from_rgb(0, 0, 0),
                text_primary: egui::Color32::from_rgb(255, 255, 255),
                text_muted: egui::Color32::from_rgb(163, 163, 163),
                active_bg: egui::Color32::from_rgb(0, 255, 136),
                active_fg: egui::Color32::from_rgb(0, 0, 0),
                hovered_bg: egui::Color32::from_rgb(20, 20, 20),
                inactive_bg: egui::Color32::from_rgb(10, 10, 10),
                inactive_border: egui::Color32::from_rgb(118, 118, 118),
                hovered_border: egui::Color32::from_rgb(163, 163, 163),
                focus_stroke: egui::Color32::from_rgb(0, 255, 136),
                active_stroke: egui::Color32::from_rgb(0, 255, 136),
                selection_fill: egui::Color32::from_rgb(47, 99, 75),
                modal_backdrop: egui::Color32::from_rgba_premultiplied(0, 0, 0, 215),
                modal_surface: egui::Color32::from_rgb(8, 8, 8),
                modal_header_fill: egui::Color32::from_rgb(0, 0, 0),
                modal_border: egui::Color32::from_rgb(118, 118, 118),
                primary_btn_fill: egui::Color32::from_rgb(0, 255, 136),
                primary_btn_fg: egui::Color32::from_rgb(0, 0, 0),
                warn_btn_fill: egui::Color32::from_rgb(245, 158, 11),
                warn_btn_fg: egui::Color32::from_rgb(0, 0, 0),
                danger_fg: egui::Color32::from_rgb(248, 113, 113),
                danger_fill: ThemePalette::tint(egui::Color32::from_rgb(248, 113, 113), 30),
                danger_border: egui::Color32::from_rgb(239, 68, 68),
                success_fg: egui::Color32::from_rgb(52, 211, 153),
                success_fill: ThemePalette::tint(egui::Color32::from_rgb(52, 211, 153), 32),
                success_border: egui::Color32::from_rgb(0, 255, 136),
                warning_fg: egui::Color32::from_rgb(251, 191, 36),
                warning_fill: ThemePalette::tint(egui::Color32::from_rgb(251, 191, 36), 28),
                warning_border: egui::Color32::from_rgb(245, 158, 11),
                info_fg: egui::Color32::from_rgb(56, 189, 248),
                info_fill: ThemePalette::tint(egui::Color32::from_rgb(56, 189, 248), 30),
                info_border: egui::Color32::from_rgb(56, 189, 248),
            },
            AppTheme::CyberNeon => ThemePalette {
                is_light: false,
                panel_fill: egui::Color32::from_rgb(10, 14, 23),
                window_fill: egui::Color32::from_rgb(18, 24, 38),
                card_fill: egui::Color32::from_rgb(15, 23, 42),
                inner_card_fill: egui::Color32::from_rgb(10, 14, 23),
                text_primary: egui::Color32::from_rgb(0, 240, 255),
                text_muted: egui::Color32::from_rgb(148, 163, 184),
                active_bg: egui::Color32::from_rgb(168, 85, 247),
                active_fg: egui::Color32::from_rgb(10, 14, 23),
                hovered_bg: egui::Color32::from_rgb(30, 41, 59),
                inactive_bg: egui::Color32::from_rgb(18, 24, 38),
                inactive_border: egui::Color32::from_rgb(110, 125, 150),
                hovered_border: egui::Color32::from_rgb(0, 240, 255),
                focus_stroke: egui::Color32::from_rgb(0, 240, 255),
                active_stroke: egui::Color32::from_rgb(240, 253, 255),
                selection_fill: egui::Color32::from_rgb(101, 83, 156),
                modal_backdrop: egui::Color32::from_rgba_premultiplied(5, 7, 14, 205),
                modal_surface: egui::Color32::from_rgb(18, 24, 38),
                modal_header_fill: egui::Color32::from_rgb(12, 18, 32),
                modal_border: egui::Color32::from_rgb(168, 85, 247),
                primary_btn_fill: egui::Color32::from_rgb(168, 85, 247),
                primary_btn_fg: egui::Color32::from_rgb(10, 14, 23),
                warn_btn_fill: egui::Color32::from_rgb(245, 158, 11),
                warn_btn_fg: egui::Color32::from_rgb(10, 14, 23),
                danger_fg: egui::Color32::from_rgb(252, 129, 129),
                danger_fill: ThemePalette::tint(egui::Color32::from_rgb(252, 129, 129), 30),
                danger_border: egui::Color32::from_rgb(244, 63, 94),
                success_fg: egui::Color32::from_rgb(52, 211, 153),
                success_fill: ThemePalette::tint(egui::Color32::from_rgb(52, 211, 153), 32),
                success_border: egui::Color32::from_rgb(52, 211, 153),
                warning_fg: egui::Color32::from_rgb(251, 191, 36),
                warning_fill: ThemePalette::tint(egui::Color32::from_rgb(251, 191, 36), 28),
                warning_border: egui::Color32::from_rgb(245, 158, 11),
                info_fg: egui::Color32::from_rgb(56, 189, 248),
                info_fill: ThemePalette::tint(egui::Color32::from_rgb(56, 189, 248), 30),
                info_border: egui::Color32::from_rgb(56, 189, 248),
            },
        }
    }
}

/// Semantic color tokens for a GUI theme.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub struct ThemePalette {
    pub is_light: bool,
    pub panel_fill: egui::Color32,
    pub window_fill: egui::Color32,
    pub card_fill: egui::Color32,
    pub inner_card_fill: egui::Color32,
    pub text_primary: egui::Color32,
    pub text_muted: egui::Color32,
    pub active_bg: egui::Color32,
    pub active_fg: egui::Color32,
    pub hovered_bg: egui::Color32,
    pub inactive_bg: egui::Color32,
    pub inactive_border: egui::Color32,
    pub hovered_border: egui::Color32,
    pub focus_stroke: egui::Color32,
    /// Stroke paired with the active widget fill.
    pub active_stroke: egui::Color32,
    /// Text selection background, separate from active buttons.
    pub selection_fill: egui::Color32,
    pub modal_backdrop: egui::Color32,
    pub modal_surface: egui::Color32,
    pub modal_header_fill: egui::Color32,
    pub modal_border: egui::Color32,
    pub primary_btn_fill: egui::Color32,
    pub primary_btn_fg: egui::Color32,
    pub warn_btn_fill: egui::Color32,
    pub warn_btn_fg: egui::Color32,
    pub danger_fg: egui::Color32,
    pub danger_fill: egui::Color32,
    pub danger_border: egui::Color32,
    pub success_fg: egui::Color32,
    pub success_fill: egui::Color32,
    pub success_border: egui::Color32,
    pub warning_fg: egui::Color32,
    pub warning_fill: egui::Color32,
    pub warning_border: egui::Color32,
    pub info_fg: egui::Color32,
    pub info_fill: egui::Color32,
    pub info_border: egui::Color32,
}

impl ThemePalette {
    /// Builds `egui::Visuals` from this semantic palette.
    ///
    /// Selects `egui::Visuals::light()` for light palettes and `egui::Visuals::dark()`
    /// for dark palettes, clears `override_text_color` so per-state `fg_stroke` colors
    /// are honored by `egui`, and applies 2.0px
    /// high-contrast focus strokes for WCAG 2.2 SC 2.4.11 / 2.4.13.
    pub fn to_visuals(&self) -> egui::Visuals {
        let mut visuals = if self.is_light {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };
        let active_stroke = egui::Stroke::new(2.0_f32, self.active_stroke);

        visuals.panel_fill = self.panel_fill;
        visuals.window_fill = self.window_fill;
        visuals.extreme_bg_color = self.inner_card_fill;
        visuals.override_text_color = None;
        visuals.window_stroke = egui::Stroke::new(1.0_f32, self.divider());

        visuals.widgets.noninteractive.bg_fill = self.panel_fill;
        visuals.widgets.noninteractive.weak_bg_fill = self.panel_fill;
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, self.divider());
        visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, self.text_primary);

        visuals.widgets.inactive.bg_fill = self.inactive_bg;
        visuals.widgets.inactive.weak_bg_fill = self.inactive_bg;
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, self.inactive_border);
        visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, self.text_primary);

        visuals.widgets.hovered.bg_fill = self.hovered_bg;
        visuals.widgets.hovered.weak_bg_fill = self.hovered_bg;
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, self.hovered_border);
        visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, self.text_primary);

        // `RichText::strong()` borrows this state's text color, so it must stay readable on
        // ordinary surfaces: the pressed state is a tinted surface, not the solid accent.
        visuals.widgets.active.bg_fill = self.pressed_fill();
        visuals.widgets.active.weak_bg_fill = self.pressed_fill();
        visuals.widgets.active.bg_stroke = active_stroke;
        visuals.widgets.active.fg_stroke = egui::Stroke::new(1.5_f32, self.text_primary);

        visuals.widgets.open.bg_fill = self.hovered_bg;
        visuals.widgets.open.weak_bg_fill = self.hovered_bg;
        visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, self.focus_stroke);
        visuals.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, self.text_primary);

        visuals.selection.bg_fill = self.selection_fill;
        // egui also uses this stroke to outline focused text fields.
        visuals.selection.stroke = egui::Stroke::new(2.0_f32, self.text_primary);

        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.rounding = egui::Rounding::same(4.0);
        }

        visuals
    }

    /// Quiet hairline for decorative card edges and separators. Controls keep the
    /// 3:1 `inactive_border`.
    pub const fn divider(&self) -> egui::Color32 {
        blend_srgb(self.panel_fill, self.text_muted, 52)
    }

    /// Surface behind the header, sidebar, and action bar.
    pub const fn chrome_fill(&self) -> egui::Color32 {
        self.window_fill
    }

    /// Softer outline for buttons, whose fill and label already identify them.
    pub const fn button_border(&self) -> egui::Color32 {
        blend_srgb(self.inactive_bg, self.inactive_border, 100)
    }

    /// Surface of a pressed control.
    pub const fn pressed_fill(&self) -> egui::Color32 {
        blend_srgb(self.hovered_bg, self.active_bg, 40)
    }

    /// Builds the centralized Fluent type ramp for `egui::Style::text_styles`.
    pub fn text_styles() -> BTreeMap<egui::TextStyle, egui::FontId> {
        BTreeMap::from([
            (egui::TextStyle::Heading, egui::FontId::proportional(17.0)),
            (egui::TextStyle::Body, egui::FontId::proportional(14.0)),
            (egui::TextStyle::Button, egui::FontId::proportional(13.5)),
            (egui::TextStyle::Small, egui::FontId::proportional(12.0)),
            (egui::TextStyle::Monospace, egui::FontId::monospace(12.0)),
            (
                named_text_style(TEXT_STYLE_TITLE),
                egui::FontId::proportional(17.0),
            ),
            (
                named_text_style(TEXT_STYLE_SUBTITLE),
                egui::FontId::proportional(16.0),
            ),
            (
                named_text_style(TEXT_STYLE_SECTION),
                egui::FontId::proportional(14.5),
            ),
            (
                named_text_style(TEXT_STYLE_CAPTION),
                egui::FontId::proportional(11.5),
            ),
            (
                named_text_style(TEXT_STYLE_MONO_SMALL),
                egui::FontId::monospace(11.5),
            ),
        ])
    }

    /// Applies both the palette visuals and the centralized Fluent type ramp to an `egui::Style`.
    pub fn apply_to_style(&self, style: &mut egui::Style) {
        style.visuals = self.to_visuals();
        style.text_styles = Self::text_styles();
        style.spacing.icon_width = 16.0;
        style.spacing.icon_width_inner = 9.0;
        style.spacing.icon_spacing = 8.0;
    }

    /// Applies roomy control spacing on desktop windows and egui's tight defaults on compact ones.
    pub fn apply_spacing(style: &mut egui::Style, compact: bool) {
        let defaults = egui::style::Spacing::default();
        if compact {
            style.spacing.button_padding = defaults.button_padding;
            style.spacing.item_spacing = defaults.item_spacing;
            style.spacing.interact_size = defaults.interact_size;
        } else {
            style.spacing.button_padding = egui::vec2(9.0, 4.0);
            style.spacing.item_spacing = egui::vec2(8.0, 5.0);
            style.spacing.interact_size.y = 24.0;
        }
    }

    /// Standard themed card container frame.
    pub fn card_frame(&self, style: &egui::Style) -> egui::Frame {
        egui::Frame::group(style)
            .rounding(egui::Rounding::same(10.0))
            .fill(self.card_fill)
            .stroke(egui::Stroke::new(1.0_f32, self.divider()))
            .inner_margin(egui::Margin::symmetric(14.0, 12.0))
    }

    /// Returns `(fill, border_color, border_width)` for a tweak card in the given visual state.
    pub const fn card_surface_colors(
        &self,
        state: CardVisualState,
    ) -> (egui::Color32, egui::Color32, f32) {
        match state {
            CardVisualState::Idle => (self.card_fill, self.divider(), 1.0),
            CardVisualState::Queued => (
                blend_srgb(self.card_fill, self.info_fg, 22),
                self.info_fg,
                1.5,
            ),
            CardVisualState::Active => (
                blend_srgb(self.card_fill, self.success_fg, 12),
                blend_srgb(self.card_fill, self.success_fg, 185),
                1.0,
            ),
            CardVisualState::Blocked => (
                blend_srgb(self.card_fill, self.danger_fg, 26),
                self.danger_fg,
                1.5,
            ),
        }
    }

    /// Tint an opaque badge against its actual card surface.
    pub fn card_badge_fill(&self, state: CardVisualState, fg: egui::Color32) -> egui::Color32 {
        let surface = self.card_surface_colors(state).0;
        let tinted = blend_srgb(surface, fg, 24);
        if contrast_ratio(fg, tinted) >= 4.5 {
            tinted
        } else {
            surface
        }
    }

    /// Elevated tweak card container frame varied by queued, active, blocked, or idle state.
    pub fn card_frame_for_state(&self, style: &egui::Style, state: CardVisualState) -> egui::Frame {
        let (fill, border_color, border_width) = self.card_surface_colors(state);
        self.card_frame(style)
            .fill(fill)
            .stroke(egui::Stroke::new(border_width, border_color))
    }

    /// Subtle opaque surface fill for the active sidebar navigation tab.
    pub const fn nav_tab_active_fill(&self) -> egui::Color32 {
        blend_srgb(self.chrome_fill(), self.active_bg, 34)
    }

    /// Distinct warning button surface fill derived from `inactive_bg` and `warning_fg`.
    pub const fn warning_button_fill(&self) -> egui::Color32 {
        blend_srgb(self.inactive_bg, self.warning_fg, 30)
    }

    /// Distinct hovered warning button surface fill derived from `hovered_bg` and `warning_fg`.
    pub const fn warning_button_hovered_fill(&self) -> egui::Color32 {
        blend_srgb(self.hovered_bg, self.warning_fg, 42)
    }

    /// Nested themed inner card frame.
    pub fn inner_card_frame(&self) -> egui::Frame {
        egui::Frame::none()
            .fill(self.inner_card_fill)
            .stroke(egui::Stroke::new(1.0_f32, self.divider()))
            .rounding(egui::Rounding::same(8.0))
            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
    }

    /// Returns a translucent tint derived from a semantic palette color.
    ///
    /// Uses gamma-space premultiplication (`Color32::gamma_multiply`) so tint
    /// opacity scales perceptually under `egui-wgpu`'s preferred non-sRGB
    /// (`Rgba8Unorm`/`Bgra8Unorm`) gamma framebuffer blending instead of
    /// washing out translucent badge and banner backgrounds.
    pub fn tint(color: egui::Color32, alpha: u8) -> egui::Color32 {
        color.gamma_multiply(f32::from(alpha) / 255.0)
    }
}

/// Computes the WCAG 2.2 relative luminance of an sRGB color in `[0.0, 1.0]`.
pub fn relative_luminance(color: egui::Color32) -> f64 {
    fn channel(c: u8) -> f64 {
        let srgb = f64::from(c) / 255.0;
        if srgb <= 0.04045 {
            srgb / 12.92
        } else {
            ((srgb + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

/// Composites a premultiplied `egui::Color32` foreground over an opaque background
/// in gamma space, matching `egui-wgpu`'s preferred `Rgba8Unorm`/`Bgra8Unorm`
/// (`fs_main_gamma_framebuffer`) Porter-Duff `source-over` GPU blending.
pub fn composite_over(fg: egui::Color32, bg: egui::Color32) -> egui::Color32 {
    let inv_alpha = 1.0 - f64::from(fg.a()) / 255.0;
    let r = (f64::from(fg.r()) + f64::from(bg.r()) * inv_alpha)
        .round()
        .clamp(0.0, 255.0) as u8;
    let g = (f64::from(fg.g()) + f64::from(bg.g()) * inv_alpha)
        .round()
        .clamp(0.0, 255.0) as u8;
    let b = (f64::from(fg.b()) + f64::from(bg.b()) * inv_alpha)
        .round()
        .clamp(0.0, 255.0) as u8;
    egui::Color32::from_rgb(r, g, b)
}

/// Composites a premultiplied `egui::Color32` foreground over an opaque background
/// in linear space, matching `egui-wgpu`'s sRGB (`fs_main_linear_framebuffer`) fallback.
pub fn composite_over_linear(fg: egui::Color32, bg: egui::Color32) -> egui::Color32 {
    let src = egui::Rgba::from(fg);
    let dst = egui::Rgba::from(bg);
    let inv_alpha = 1.0 - src.a();
    egui::Color32::from(egui::Rgba::from_rgba_premultiplied(
        (src.r() + dst.r() * inv_alpha).clamp(0.0, 1.0),
        (src.g() + dst.g() * inv_alpha).clamp(0.0, 1.0),
        (src.b() + dst.b() * inv_alpha).clamp(0.0, 1.0),
        1.0,
    ))
}

/// Computes the WCAG 2.2 contrast ratio between two sRGB colors in `[1.0, 21.0]`.
pub fn contrast_ratio(a: egui::Color32, b: egui::Color32) -> f64 {
    let l1 = relative_luminance(a);
    let l2 = relative_luminance(b);
    let (lighter, darker) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (lighter + 0.05) / (darker + 0.05)
}
