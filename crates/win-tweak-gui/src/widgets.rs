//! Shared accessible widget helpers that separate visually shaped Arabic glyphs
//! from logical Unicode strings for AccessKit and clipboard operations.

use eframe::egui;

use crate::bidi::{needs_arabic_shaping, shape_arabic_wrapped_for_fonts, LocalizedText};
use crate::icons::{inline_icon, paint_icon, VectorIcon};

fn root_language_data_id() -> egui::Id {
    egui::Id::new("win_tweak_root_language")
}

fn is_arabic_root_language(ctx: &egui::Context) -> bool {
    ctx.data(|d| {
        d.get_temp::<String>(root_language_data_id())
            .is_some_and(|lang| {
                let lower = lang.to_ascii_lowercase();
                lower == "ar" || lower.starts_with("ar-")
            })
    })
}

/// Sets the BCP-47 language tag (e.g. `"ar"` or `"en"`) on the root AccessKit node,
/// caches it in `egui::Context` temporary data for shared widget helpers,
/// and synchronizes the active layout direction in `egui::Context`.
pub fn set_root_language(ctx: &egui::Context, language: &str) {
    ctx.data_mut(|d| {
        d.insert_temp(root_language_data_id(), language.to_owned());
    });
    crate::layout::set_rtl(ctx, language == "ar");
    ctx.accesskit_node_builder(egui::accesskit_root_id(), |builder| {
        builder.set_language(language.to_owned());
    });
}

pub(crate) fn apply_logical_accessibility_and_copy(
    ui: &egui::Ui,
    response: &egui::Response,
    widget_type: egui::WidgetType,
    enabled: bool,
    selected: Option<bool>,
    logical: &str,
) {
    let effective_enabled = ui.is_enabled() && enabled;
    response.widget_info(|| match selected {
        Some(is_selected) => {
            egui::WidgetInfo::selected(widget_type, effective_enabled, is_selected, logical)
        }
        None => egui::WidgetInfo::labeled(widget_type, effective_enabled, logical),
    });

    ui.ctx().accesskit_node_builder(response.id, |builder| {
        builder.set_name(logical.to_owned());
    });

    let copy_requested = (response.hovered() || response.has_focus())
        && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
    if copy_requested {
        ui.ctx().copy_text(logical.to_owned());
    }

    response.context_menu(|ui| {
        let copy_label = if is_arabic_root_language(ui.ctx()) {
            LocalizedText::shaped("نسخ")
        } else {
            LocalizedText::plain("Copy")
        };
        let copy_btn = ui.button(copy_label.visual());
        copy_btn.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                ui.is_enabled(),
                copy_label.logical(),
            )
        });
        ui.ctx().accesskit_node_builder(copy_btn.id, |builder| {
            builder.set_name(copy_label.logical().to_owned());
        });
        if copy_btn.clicked() {
            ui.ctx().copy_text(logical.to_owned());
            ui.close_menu();
        }
    });
}

/// Renders a button displaying `text.visual` while exposing `text.logical`
/// to AccessKit and clipboard actions.
pub fn localized_button(ui: &mut egui::Ui, text: &LocalizedText) -> egui::Response {
    localized_button_styled(ui, text, true, |rt| rt)
}

/// Corner radius shared by all buttons and navigation tabs.
const BUTTON_ROUNDING: f32 = 7.0;

/// Renders a styled, optionally enabled button displaying `text.visual` while
/// exposing `text.logical` to AccessKit and clipboard actions.
pub fn localized_button_styled(
    ui: &mut egui::Ui,
    text: &LocalizedText,
    enabled: bool,
    style: impl FnOnce(egui::RichText) -> egui::RichText,
) -> egui::Response {
    localized_button_styled_fill(ui, text, enabled, None, style)
}

/// Renders a styled, optionally enabled button with an optional custom fill color,
/// displaying `text.visual` while exposing `text.logical` to AccessKit and clipboard actions.
pub fn localized_button_styled_fill(
    ui: &mut egui::Ui,
    text: &LocalizedText,
    enabled: bool,
    fill: Option<egui::Color32>,
    style: impl FnOnce(egui::RichText) -> egui::RichText,
) -> egui::Response {
    let rich = style(egui::RichText::new(text.visual()));
    let mut button = egui::Button::new(rich).rounding(egui::Rounding::same(BUTTON_ROUNDING));
    if let Some(bg) = fill {
        button = button.fill(bg);
    }
    if needs_arabic_shaping(text.logical()) {
        button = button.wrap_mode(egui::TextWrapMode::Extend);
    }
    let response = if enabled {
        ui.add(button)
    } else {
        ui.add_enabled(false, button)
    };
    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::Button,
        enabled,
        None,
        text.logical(),
    );
    response
}

fn paint_action_focus(
    ui: &egui::Ui,
    response: &egui::Response,
    fill: egui::Color32,
    enabled: bool,
) {
    if enabled && response.has_focus() {
        let black = egui::Color32::BLACK;
        let white = egui::Color32::WHITE;
        let inner = if crate::theme::contrast_ratio(black, fill)
            >= crate::theme::contrast_ratio(white, fill)
        {
            black
        } else {
            white
        };
        let outer = if inner == black { white } else { black };
        ui.painter().rect_stroke(
            response.rect.shrink(1.0),
            egui::Rounding::same(BUTTON_ROUNDING - 1.0),
            egui::Stroke::new(1.0_f32, outer),
        );
        ui.painter().rect_stroke(
            response.rect.shrink(2.0),
            egui::Rounding::same(BUTTON_ROUNDING - 2.0),
            egui::Stroke::new(1.0_f32, inner),
        );
    }
}

/// Renders a high-contrast primary Fluent accent button (e.g. Apply Selected).
pub fn localized_primary_button(
    ui: &mut egui::Ui,
    text: &LocalizedText,
    enabled: bool,
    palette: &crate::theme::ThemePalette,
) -> egui::Response {
    let (fill, stroke, text_color) = if enabled {
        (
            palette.active_bg,
            egui::Stroke::new(1.5_f32, palette.active_bg),
            palette.active_fg,
        )
    } else {
        (
            palette.inactive_bg,
            egui::Stroke::new(1.0_f32, palette.button_border()),
            palette.text_muted,
        )
    };
    let rich = egui::RichText::new(text.visual())
        .strong()
        .color(text_color);
    let btn = egui::Button::new(rich)
        .fill(fill)
        .stroke(stroke)
        .rounding(egui::Rounding::same(BUTTON_ROUNDING));
    let response = if enabled {
        ui.add(btn)
    } else {
        ui.add_enabled(false, btn)
    };
    paint_action_focus(ui, &response, fill, enabled);
    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::Button,
        enabled,
        None,
        text.logical(),
    );
    response
}

/// Renders a distinct warning-accent button (e.g. Restore Defaults / Rollback, Run as Admin).
pub fn localized_warning_button(
    ui: &mut egui::Ui,
    text: &LocalizedText,
    enabled: bool,
    palette: &crate::theme::ThemePalette,
) -> egui::Response {
    let (fill, stroke, text_color) = if enabled {
        (
            palette.warning_button_fill(),
            egui::Stroke::new(1.5_f32, palette.warning_fg),
            palette.warning_fg,
        )
    } else {
        (
            palette.inactive_bg,
            egui::Stroke::new(1.0_f32, palette.button_border()),
            palette.text_muted,
        )
    };
    let rich = egui::RichText::new(text.visual())
        .strong()
        .color(text_color);
    let btn = egui::Button::new(rich)
        .fill(fill)
        .stroke(stroke)
        .rounding(egui::Rounding::same(BUTTON_ROUNDING));
    let response = if enabled {
        ui.add(btn)
    } else {
        ui.add_enabled(false, btn)
    };
    paint_action_focus(ui, &response, fill, enabled);
    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::Button,
        enabled,
        None,
        text.logical(),
    );
    response
}

/// Renders a visually secondary utility button (e.g. Preview Plan, Flush RAM, Disk Health, Reports).
pub fn localized_secondary_button(
    ui: &mut egui::Ui,
    text: &LocalizedText,
    enabled: bool,
    palette: &crate::theme::ThemePalette,
) -> egui::Response {
    let (fill, stroke, text_color) = if enabled {
        (
            palette.inactive_bg,
            egui::Stroke::new(1.0_f32, palette.button_border()),
            palette.text_primary,
        )
    } else {
        (
            palette.inactive_bg,
            egui::Stroke::new(1.0_f32, palette.button_border()),
            palette.text_muted,
        )
    };
    let rich = egui::RichText::new(text.visual()).color(text_color);
    let btn = egui::Button::new(rich)
        .fill(fill)
        .stroke(stroke)
        .rounding(egui::Rounding::same(BUTTON_ROUNDING));
    let response = if enabled {
        ui.add(btn)
    } else {
        ui.add_enabled(false, btn)
    };
    paint_action_focus(ui, &response, fill, enabled);
    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::Button,
        enabled,
        None,
        text.logical(),
    );
    response
}

#[allow(clippy::too_many_arguments)]
fn localized_fluent_button_with_icon(
    ui: &mut egui::Ui,
    icon: VectorIcon,
    is_rtl: bool,
    text: &LocalizedText,
    enabled: bool,
    fill: egui::Color32,
    stroke: egui::Stroke,
    text_color: egui::Color32,
    strong: bool,
) -> egui::Response {
    let mut rich = egui::RichText::new(text.visual()).color(text_color);
    if strong {
        rich = rich.strong();
    }
    let button_padding = ui.spacing().button_padding;
    let icon_size = 13.5_f32;
    let icon_gap = 6.0_f32;
    let wrap_width =
        (ui.available_width() - button_padding.x * 2.0 - icon_size - icon_gap).max(40.0);
    let galley = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        wrap_width,
        egui::TextStyle::Button,
    );

    let desired_size = egui::vec2(
        galley.size().x + icon_size + icon_gap + button_padding.x * 2.0,
        galley.size().y.max(icon_size) + button_padding.y * 2.0,
    )
    .max(MIN_TARGET_SIZE);

    let effective_enabled = ui.is_enabled() && enabled;
    let sense = if effective_enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(desired_size, sense);

    if ui.is_rect_visible(rect) {
        // Shift the surface toward the label color so hover and press are visible
        // on accent, warning, and secondary buttons alike.
        let fill = if response.is_pointer_button_down_on() {
            crate::theme::blend_srgb(fill, text_color, 44)
        } else if effective_enabled && response.hovered() {
            crate::theme::blend_srgb(fill, text_color, 22)
        } else {
            fill
        };
        ui.painter()
            .rect(rect, egui::Rounding::same(BUTTON_ROUNDING), fill, stroke);

        let inner = rect.shrink2(button_padding);
        let (icon_rect, text_pos) = if is_rtl {
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(inner.right() - icon_size * 0.5, inner.center().y),
                egui::vec2(icon_size, icon_size),
            );
            let text_pos = egui::pos2(
                (inner.right() - icon_size - icon_gap - galley.size().x).max(inner.left()),
                inner.center().y - galley.size().y * 0.5,
            );
            (icon_rect, text_pos)
        } else {
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(inner.left() + icon_size * 0.5, inner.center().y),
                egui::vec2(icon_size, icon_size),
            );
            let text_pos = egui::pos2(
                inner.left() + icon_size + icon_gap,
                inner.center().y - galley.size().y * 0.5,
            );
            (icon_rect, text_pos)
        };

        paint_icon(ui.painter(), icon_rect, icon, text_color);
        ui.painter().galley(text_pos, galley, text_color);
    }

    paint_action_focus(ui, &response, fill, effective_enabled);
    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::Button,
        enabled,
        None,
        text.logical(),
    );
    response
}

/// Renders a high-contrast primary Fluent accent button with a leading vector icon.
pub fn localized_primary_button_with_icon(
    ui: &mut egui::Ui,
    icon: VectorIcon,
    is_rtl: bool,
    text: &LocalizedText,
    enabled: bool,
    palette: &crate::theme::ThemePalette,
) -> egui::Response {
    let (fill, stroke, text_color) = if enabled {
        (
            palette.active_bg,
            egui::Stroke::new(1.5_f32, palette.active_bg),
            palette.active_fg,
        )
    } else {
        (
            palette.inactive_bg,
            egui::Stroke::new(1.0_f32, palette.button_border()),
            palette.text_muted,
        )
    };
    localized_fluent_button_with_icon(
        ui, icon, is_rtl, text, enabled, fill, stroke, text_color, true,
    )
}

/// Renders a distinct warning-accent Fluent button with a leading vector icon.
pub fn localized_warning_button_with_icon(
    ui: &mut egui::Ui,
    icon: VectorIcon,
    is_rtl: bool,
    text: &LocalizedText,
    enabled: bool,
    palette: &crate::theme::ThemePalette,
) -> egui::Response {
    let (fill, stroke, text_color) = if enabled {
        (
            palette.warning_button_fill(),
            egui::Stroke::new(1.5_f32, palette.warning_fg),
            palette.warning_fg,
        )
    } else {
        (
            palette.inactive_bg,
            egui::Stroke::new(1.0_f32, palette.button_border()),
            palette.text_muted,
        )
    };
    localized_fluent_button_with_icon(
        ui, icon, is_rtl, text, enabled, fill, stroke, text_color, true,
    )
}

/// Renders a visually secondary Fluent utility button with a leading vector icon.
pub fn localized_secondary_button_with_icon(
    ui: &mut egui::Ui,
    icon: VectorIcon,
    is_rtl: bool,
    text: &LocalizedText,
    enabled: bool,
    palette: &crate::theme::ThemePalette,
) -> egui::Response {
    let (fill, stroke, text_color) = if enabled {
        (
            palette.inactive_bg,
            egui::Stroke::new(1.0_f32, palette.button_border()),
            palette.text_primary,
        )
    } else {
        (
            palette.inactive_bg,
            egui::Stroke::new(1.0_f32, palette.button_border()),
            palette.text_muted,
        )
    };
    localized_fluent_button_with_icon(
        ui, icon, is_rtl, text, enabled, fill, stroke, text_color, false,
    )
}

/// Renders a checkbox displaying `text.visual` while exposing `text.logical`
/// to AccessKit and clipboard actions.
pub fn localized_checkbox(
    ui: &mut egui::Ui,
    checked: &mut bool,
    text: &LocalizedText,
) -> egui::Response {
    localized_checkbox_enabled(ui, true, checked, text)
}

/// Renders an optionally enabled checkbox displaying `text.visual` while
/// exposing `text.logical` to AccessKit and clipboard actions.
pub fn localized_checkbox_enabled(
    ui: &mut egui::Ui,
    enabled: bool,
    checked: &mut bool,
    text: &LocalizedText,
) -> egui::Response {
    localized_checkbox_with_description(ui, enabled, checked, text, None)
}

/// Renders an optionally enabled checkbox displaying `text.visual` while
/// exposing `text.logical` and optional `description` to AccessKit and clipboard actions.
pub fn localized_checkbox_with_description(
    ui: &mut egui::Ui,
    enabled: bool,
    checked: &mut bool,
    text: &LocalizedText,
    description: Option<&str>,
) -> egui::Response {
    let rtl = crate::layout::is_rtl(ui.ctx());
    let response = if needs_arabic_shaping(text.logical()) {
        let prev_wrap_mode = ui.style().wrap_mode;
        let visual = if ui.wrap_mode() == egui::TextWrapMode::Wrap {
            let font_id = egui::TextStyle::Button.resolve(ui.style());
            let wrap_width =
                ui.available_width() - (ui.spacing().icon_width + ui.spacing().icon_spacing);
            ui.fonts(|fonts| {
                shape_arabic_wrapped_for_fonts(text.logical(), fonts, &font_id, wrap_width)
            })
        } else {
            text.visual().to_owned()
        };
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        let resp = crate::layout::directional_checkbox(ui, enabled, checked, &visual, rtl);
        ui.style_mut().wrap_mode = prev_wrap_mode;
        resp
    } else {
        crate::layout::directional_checkbox(ui, enabled, checked, text.visual(), rtl)
    };
    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::Checkbox,
        enabled,
        Some(*checked),
        text.logical(),
    );
    if let Some(desc) = description {
        if !desc.is_empty() {
            ui.ctx().accesskit_node_builder(response.id, |builder| {
                builder.set_description(desc.to_owned());
            });
        }
    }
    response
}

/// Renders an optionally enabled checkbox displaying `text.visual` while
/// exposing `text.logical` and a lazily constructed AccessKit `description`
/// (only built when AccessKit is enabled on the context).
pub fn localized_checkbox_with_lazy_description(
    ui: &mut egui::Ui,
    enabled: bool,
    checked: &mut bool,
    text: &LocalizedText,
    build_description: impl FnOnce() -> String,
) -> egui::Response {
    let rtl = crate::layout::is_rtl(ui.ctx());
    let response = crate::layout::directional_checkbox(ui, enabled, checked, text.visual(), rtl);
    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::Checkbox,
        enabled,
        Some(*checked),
        text.logical(),
    );
    ui.ctx().accesskit_node_builder(response.id, |builder| {
        let desc = build_description();
        if !desc.is_empty() {
            builder.set_description(desc);
        }
    });
    response
}

fn selectable_label_localized(
    ui: &mut egui::Ui,
    selected: bool,
    text: &LocalizedText,
) -> egui::Response {
    if needs_arabic_shaping(text.logical()) {
        let prev_wrap_mode = ui.style().wrap_mode;
        let visual = if ui.wrap_mode() == egui::TextWrapMode::Wrap {
            let font_id = egui::TextStyle::Button.resolve(ui.style());
            let wrap_width = ui.available_width() - 2.0 * ui.spacing().button_padding.x;
            ui.fonts(|fonts| {
                shape_arabic_wrapped_for_fonts(text.logical(), fonts, &font_id, wrap_width)
            })
        } else {
            text.visual().to_owned()
        };
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        let response = ui.selectable_label(selected, visual);
        ui.style_mut().wrap_mode = prev_wrap_mode;
        response
    } else {
        ui.selectable_label(selected, text.visual())
    }
}

/// Renders a full-width Fluent category navigation tab with `Role::Tab`, explicit `selected`
/// state, a leading 3px vertical accent pill on the start edge (left in LTR, right in RTL),
/// subtle active surface fill, `text.visual` for rendering, and `text.logical` for AccessKit
/// and clipboard copy.
///
/// For Arabic text in wrapping containers (such as the resizable sidebar), measures and wraps
/// logical lines with `egui::Fonts` and disables `egui` LTR re-wrapping so shaped Arabic
/// never inverts or splits unexpectedly across font metrics.
pub fn localized_tab(
    ui: &mut egui::Ui,
    selected: bool,
    rtl: bool,
    palette: &crate::theme::ThemePalette,
    text: &LocalizedText,
) -> egui::Response {
    const PILL_WIDTH: f32 = 3.0;
    const PILL_EDGE_INSET: f32 = 2.0;
    const START_PAD: f32 = 12.0;
    const END_PAD: f32 = 8.0;
    const V_PAD: f32 = 6.0;

    let row_width = ui.available_width().max(40.0);
    let text_max_width = (row_width - START_PAD - END_PAD).max(40.0);
    let (visual_text, wrap_mode, wrap_width) = if needs_arabic_shaping(text.logical()) {
        let visual = if ui.wrap_mode() == egui::TextWrapMode::Wrap {
            let font_id = egui::TextStyle::Button.resolve(ui.style());
            ui.fonts(|fonts| {
                shape_arabic_wrapped_for_fonts(text.logical(), fonts, &font_id, text_max_width)
            })
        } else {
            text.visual().to_owned()
        };
        (visual, egui::TextWrapMode::Extend, f32::INFINITY)
    } else if rtl {
        (
            text.visual().to_owned(),
            egui::TextWrapMode::Extend,
            f32::INFINITY,
        )
    } else {
        (
            text.visual().to_owned(),
            egui::TextWrapMode::Wrap,
            text_max_width,
        )
    };
    let rich = if selected {
        egui::RichText::new(visual_text)
            .strong()
            .color(palette.text_primary)
    } else {
        egui::RichText::new(visual_text).color(palette.text_primary)
    };
    let galley = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(wrap_mode),
        wrap_width,
        egui::TextStyle::Button,
    );
    let row_height = (galley.size().y + V_PAD * 2.0).max(MIN_TARGET_SIZE.y + 4.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(row_width, row_height), egui::Sense::click());

    if ui.is_rect_visible(rect) {
        let fill = if selected {
            palette.nav_tab_active_fill()
        } else if response.hovered() {
            palette.hovered_bg
        } else {
            egui::Color32::TRANSPARENT
        };
        let stroke = if response.has_focus() {
            egui::Stroke::new(2.0_f32, palette.focus_stroke)
        } else if response.hovered() && !selected {
            egui::Stroke::new(1.0_f32, palette.hovered_border)
        } else {
            egui::Stroke::NONE
        };

        ui.painter()
            .rect(rect, egui::Rounding::same(BUTTON_ROUNDING), fill, stroke);

        if selected {
            let pill_v_inset = 5.0_f32.min((rect.height() - 10.0).max(2.0) * 0.5);
            let pill_x0 = if rtl {
                rect.max.x - PILL_EDGE_INSET - PILL_WIDTH
            } else {
                rect.min.x + PILL_EDGE_INSET
            };
            let pill_rect = egui::Rect::from_min_max(
                egui::pos2(pill_x0, rect.min.y + pill_v_inset),
                egui::pos2(pill_x0 + PILL_WIDTH, rect.max.y - pill_v_inset),
            );
            ui.painter()
                .rect_filled(pill_rect, egui::Rounding::same(1.5), palette.active_bg);
        }

        let text_x = if rtl {
            (rect.max.x - START_PAD - galley.size().x).max(rect.min.x + END_PAD)
        } else {
            rect.min.x + START_PAD
        };
        let text_y = rect.center().y - galley.size().y * 0.5;
        ui.painter()
            .galley(egui::pos2(text_x, text_y), galley, palette.text_primary);
    }

    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::SelectableLabel,
        true,
        Some(selected),
        text.logical(),
    );
    ui.ctx().accesskit_node_builder(response.id, |builder| {
        builder.set_role(egui::accesskit::Role::Tab);
        builder.set_selected(selected);
    });
    response
}

/// Renders an inline horizontal tab (e.g. inside modal tab strips) with `Role::Tab`,
/// explicit `selected` state, `text.visual` for rendering, and `text.logical` for AccessKit.
pub fn localized_inline_tab(
    ui: &mut egui::Ui,
    selected: bool,
    text: &LocalizedText,
) -> egui::Response {
    let response = selectable_label_localized(ui, selected, text);
    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::SelectableLabel,
        true,
        Some(selected),
        text.logical(),
    );
    ui.ctx().accesskit_node_builder(response.id, |builder| {
        builder.set_role(egui::accesskit::Role::Tab);
        builder.set_selected(selected);
    });
    response
}

/// Renders a full-width Fluent category navigation tab with a leading vector icon, `Role::Tab`,
/// explicit `selected` state, a leading 3px vertical accent pill on the start edge (left in LTR,
/// right in RTL), subtle active surface fill, `text.visual` for rendering, and `text.logical` for
/// AccessKit and clipboard copy.
pub fn localized_tab_with_icon(
    ui: &mut egui::Ui,
    selected: bool,
    icon: VectorIcon,
    is_rtl: bool,
    palette: &crate::theme::ThemePalette,
    text: &LocalizedText,
) -> egui::Response {
    const PILL_WIDTH: f32 = 3.0;
    const PILL_EDGE_INSET: f32 = 2.0;
    const START_PAD: f32 = 12.0;
    const END_PAD: f32 = 8.0;
    const V_PAD: f32 = 6.0;
    let icon_size = 14.0_f32;
    let icon_gap = 6.0_f32;

    let row_width = ui.available_width().max(40.0);
    let text_max_width = (row_width - START_PAD - END_PAD - icon_size - icon_gap).max(40.0);
    let (visual_text, wrap_mode, wrap_width) = if needs_arabic_shaping(text.logical()) {
        let visual = if ui.wrap_mode() == egui::TextWrapMode::Wrap {
            let font_id = egui::TextStyle::Button.resolve(ui.style());
            ui.fonts(|fonts| {
                shape_arabic_wrapped_for_fonts(text.logical(), fonts, &font_id, text_max_width)
            })
        } else {
            text.visual().to_owned()
        };
        (visual, egui::TextWrapMode::Extend, f32::INFINITY)
    } else if is_rtl {
        (
            text.visual().to_owned(),
            egui::TextWrapMode::Extend,
            f32::INFINITY,
        )
    } else {
        (
            text.visual().to_owned(),
            egui::TextWrapMode::Wrap,
            text_max_width,
        )
    };
    let rich = if selected {
        egui::RichText::new(visual_text)
            .strong()
            .color(palette.text_primary)
    } else {
        egui::RichText::new(visual_text).color(palette.text_primary)
    };
    let galley = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(wrap_mode),
        wrap_width,
        egui::TextStyle::Button,
    );

    let row_height = (galley.size().y.max(icon_size) + V_PAD * 2.0).max(MIN_TARGET_SIZE.y + 4.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(row_width, row_height), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            palette.nav_tab_active_fill()
        } else if response.hovered() {
            palette.hovered_bg
        } else {
            egui::Color32::TRANSPARENT
        };
        let stroke = if response.has_focus() {
            egui::Stroke::new(2.0_f32, palette.focus_stroke)
        } else if response.hovered() && !selected {
            egui::Stroke::new(1.0_f32, palette.hovered_border)
        } else {
            egui::Stroke::NONE
        };
        ui.painter()
            .rect(rect, egui::Rounding::same(BUTTON_ROUNDING), fill, stroke);

        if selected {
            let pill_v_inset = 5.0_f32.min((rect.height() - 10.0).max(2.0) * 0.5);
            let pill_x0 = if is_rtl {
                rect.max.x - PILL_EDGE_INSET - PILL_WIDTH
            } else {
                rect.min.x + PILL_EDGE_INSET
            };
            let pill_rect = egui::Rect::from_min_max(
                egui::pos2(pill_x0, rect.min.y + pill_v_inset),
                egui::pos2(pill_x0 + PILL_WIDTH, rect.max.y - pill_v_inset),
            );
            ui.painter()
                .rect_filled(pill_rect, egui::Rounding::same(1.5), palette.active_bg);
        }

        let fg_color = palette.text_primary;
        let (icon_rect, text_pos) = if is_rtl {
            let icon_right = rect.max.x - START_PAD;
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(icon_right - icon_size * 0.5, rect.center().y),
                egui::vec2(icon_size, icon_size),
            );
            let text_pos = egui::pos2(
                (icon_right - icon_size - icon_gap - galley.size().x).max(rect.min.x + END_PAD),
                rect.center().y - galley.size().y * 0.5,
            );
            (icon_rect, text_pos)
        } else {
            let icon_left = rect.min.x + START_PAD;
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(icon_left + icon_size * 0.5, rect.center().y),
                egui::vec2(icon_size, icon_size),
            );
            let text_pos = egui::pos2(
                icon_left + icon_size + icon_gap,
                rect.center().y - galley.size().y * 0.5,
            );
            (icon_rect, text_pos)
        };

        paint_icon(ui.painter(), icon_rect, icon, fg_color);
        ui.painter().galley(text_pos, galley, fg_color);
    }

    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::SelectableLabel,
        true,
        Some(selected),
        text.logical(),
    );
    ui.ctx().accesskit_node_builder(response.id, |builder| {
        builder.set_role(egui::accesskit::Role::Tab);
        builder.set_selected(selected);
    });
    response
}

/// Renders a styled, optionally enabled button with a leading vector icon while
/// displaying `text.visual` and exposing `text.logical` to AccessKit and clipboard actions.
pub fn localized_button_with_icon_styled(
    ui: &mut egui::Ui,
    icon: VectorIcon,
    is_rtl: bool,
    text: &LocalizedText,
    enabled: bool,
    style: impl FnOnce(egui::RichText) -> egui::RichText,
) -> egui::Response {
    let rich = style(egui::RichText::new(text.visual()));
    let button_padding = ui.spacing().button_padding;
    let icon_size = 13.5_f32;
    let icon_gap = 6.0_f32;
    let wrap_width =
        (ui.available_width() - button_padding.x * 2.0 - icon_size - icon_gap).max(40.0);
    let galley = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        wrap_width,
        egui::TextStyle::Button,
    );

    let desired_size = egui::vec2(
        galley.size().x + icon_size + icon_gap + button_padding.x * 2.0,
        galley.size().y.max(icon_size) + button_padding.y * 2.0,
    )
    .max(MIN_TARGET_SIZE);

    let effective_enabled = ui.is_enabled() && enabled;
    let sense = if effective_enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(desired_size, sense);

    if ui.is_rect_visible(rect) {
        let visuals = if effective_enabled {
            *ui.style().interact(&response)
        } else {
            ui.style().visuals.widgets.noninteractive
        };
        let stroke = if effective_enabled && response.has_focus() {
            ui.visuals().selection.stroke
        } else {
            visuals.bg_stroke
        };
        ui.painter().rect(
            rect,
            egui::Rounding::same(BUTTON_ROUNDING),
            visuals.weak_bg_fill,
            stroke,
        );

        let fallback_color = if effective_enabled {
            visuals.text_color()
        } else {
            visuals.text_color().gamma_multiply(0.55)
        };
        let icon_color = galley
            .job
            .sections
            .first()
            .map(|s| s.format.color)
            .filter(|c| *c != egui::Color32::PLACEHOLDER)
            .map(|c| {
                if effective_enabled {
                    c
                } else {
                    c.gamma_multiply(0.55)
                }
            })
            .unwrap_or(fallback_color);

        let inner = rect.shrink2(button_padding);
        let (icon_rect, text_pos) = if is_rtl {
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(inner.right() - icon_size * 0.5, inner.center().y),
                egui::vec2(icon_size, icon_size),
            );
            let text_pos = egui::pos2(
                (inner.right() - icon_size - icon_gap - galley.size().x).max(inner.left()),
                inner.center().y - galley.size().y * 0.5,
            );
            (icon_rect, text_pos)
        } else {
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(inner.left() + icon_size * 0.5, inner.center().y),
                egui::vec2(icon_size, icon_size),
            );
            let text_pos = egui::pos2(
                inner.left() + icon_size + icon_gap,
                inner.center().y - galley.size().y * 0.5,
            );
            (icon_rect, text_pos)
        };

        paint_icon(ui.painter(), icon_rect, icon, icon_color);
        if effective_enabled {
            ui.painter().galley(text_pos, galley, fallback_color);
        } else {
            ui.painter()
                .galley_with_override_text_color(text_pos, galley, fallback_color);
        }
    }

    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::Button,
        enabled,
        None,
        text.logical(),
    );
    response
}

/// Renders an inline row containing a vector icon and a localized styled label.
#[allow(clippy::too_many_arguments)]
pub fn localized_label_with_icon_styled(
    ui: &mut egui::Ui,
    icon: VectorIcon,
    is_rtl: bool,
    icon_size: f32,
    icon_color: egui::Color32,
    text: &LocalizedText,
    wrap: bool,
    style: impl Fn(egui::RichText) -> egui::RichText,
) -> egui::Response {
    let render_label = |ui: &mut egui::Ui| {
        if wrap && needs_arabic_shaping(text.logical()) {
            localized_wrapped_label_styled(ui, text.logical(), &style)
        } else {
            localized_label_styled(ui, text, wrap, &style)
        }
    };
    ui.horizontal(|ui| {
        if is_rtl {
            let r = render_label(ui);
            inline_icon(ui, icon, icon_size, icon_color);
            r
        } else {
            inline_icon(ui, icon, icon_size, icon_color);
            render_label(ui)
        }
    })
    .inner
}

/// Renders a selectable label displaying `text.visual` while exposing `text.logical`
/// to AccessKit and clipboard actions.
pub fn localized_selectable_label(
    ui: &mut egui::Ui,
    selected: bool,
    text: &LocalizedText,
) -> egui::Response {
    let response = selectable_label_localized(ui, selected, text);
    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::SelectableLabel,
        true,
        Some(selected),
        text.logical(),
    );
    response
}

/// Renders a label displaying `text.visual` while exposing `text.logical`
/// to AccessKit and clipboard actions.
pub fn localized_label(ui: &mut egui::Ui, text: &LocalizedText) -> egui::Response {
    localized_label_styled(ui, text, false, |rt| rt)
}

/// Renders a styled, optionally wrapped label displaying `text.visual` while
/// exposing `text.logical` to AccessKit and clipboard actions.
pub fn localized_label_styled(
    ui: &mut egui::Ui,
    text: &LocalizedText,
    wrap: bool,
    style: impl FnOnce(egui::RichText) -> egui::RichText,
) -> egui::Response {
    let rich = style(egui::RichText::new(text.visual()));
    let mut label = egui::Label::new(rich).selectable(false);
    if wrap {
        label = label.wrap();
    } else {
        label = label.extend();
    }
    let response = ui.add(label);
    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::Label,
        true,
        None,
        text.logical(),
    );
    response
}

/// Renders a semantic heading (`Role::Heading` with level 1) displaying `text.visual`
/// with logical AccessKit/clipboard text.
pub fn localized_heading(ui: &mut egui::Ui, text: &LocalizedText) -> egui::Response {
    localized_heading_level(ui, text, 1)
}

/// Renders a semantic heading (`Role::Heading` with `level` clamped to `1..=6`)
/// displaying `text.visual` with logical AccessKit/clipboard text.
pub fn localized_heading_level(
    ui: &mut egui::Ui,
    text: &LocalizedText,
    level: usize,
) -> egui::Response {
    localized_heading_styled(ui, text, level, |rt| rt.heading())
}

/// Renders a custom-styled semantic heading (`Role::Heading` with `level` clamped to `1..=6`)
/// displaying `text.visual` with logical AccessKit/clipboard text.
pub fn localized_heading_styled(
    ui: &mut egui::Ui,
    text: &LocalizedText,
    level: usize,
    style: impl FnOnce(egui::RichText) -> egui::RichText,
) -> egui::Response {
    let response = localized_label_styled(ui, text, false, style);
    let clamped_level = level.clamp(1, 6);
    ui.ctx().accesskit_node_builder(response.id, |builder| {
        builder.set_role(egui::accesskit::Role::Heading);
        builder.set_level(clamped_level);
    });
    response
}

/// Renders a wrapped, custom-styled semantic heading (`Role::Heading` with `level` clamped
/// to `1..=6`) from raw logical Unicode text, preserving RTL line wrapping and logical
/// AccessKit/clipboard text.
pub fn localized_wrapped_heading_styled(
    ui: &mut egui::Ui,
    logical_text: &str,
    level: usize,
    style: impl Fn(egui::RichText) -> egui::RichText,
) -> egui::Response {
    let response = localized_wrapped_label_styled(ui, logical_text, style);
    let clamped_level = level.clamp(1, 6);
    ui.ctx().accesskit_node_builder(response.id, |builder| {
        builder.set_role(egui::accesskit::Role::Heading);
        builder.set_level(clamped_level);
    });
    response
}

/// Renders a bold/strong label displaying `text.visual` with logical AccessKit/clipboard text.
pub fn localized_strong(ui: &mut egui::Ui, text: &LocalizedText) -> egui::Response {
    localized_label_styled(ui, text, false, |rt| rt.strong())
}

/// Renders a colored label displaying `text.visual` with logical AccessKit/clipboard text.
pub fn localized_colored_label(
    ui: &mut egui::Ui,
    color: egui::Color32,
    text: &LocalizedText,
) -> egui::Response {
    localized_label_styled(ui, text, false, |rt| rt.color(color))
}

fn resolve_rich_text_font_id(
    ui: &egui::Ui,
    style: &impl Fn(egui::RichText) -> egui::RichText,
) -> egui::FontId {
    let galley = egui::WidgetText::from(style(egui::RichText::new(" "))).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    galley
        .job
        .sections
        .first()
        .map(|s| s.format.font_id.clone())
        .unwrap_or_else(|| egui::TextStyle::Body.resolve(ui.style()))
}

/// Renders a styled multi-line label from raw logical Unicode text.
///
/// For Arabic text, measures and wraps logical lines against `ui.available_width()` using
/// `egui::Fonts` for the resolved `FontId`, runs single-pass shaping, and disables `egui`
/// LTR re-wrapping (`wrap = false` / `label.extend()`) so lines never invert.
/// For English and other non-Arabic text, preserves native `egui` word wrapping (`wrap = true`).
/// Always exposes unshaped logical Unicode to AccessKit and clipboard copy actions.
pub fn localized_wrapped_label_styled(
    ui: &mut egui::Ui,
    logical_text: &str,
    style: impl Fn(egui::RichText) -> egui::RichText,
) -> egui::Response {
    if needs_arabic_shaping(logical_text) {
        let font_id = resolve_rich_text_font_id(ui, &style);
        let available_width = ui.available_width();
        let visual = ui.fonts(|fonts| {
            shape_arabic_wrapped_for_fonts(logical_text, fonts, &font_id, available_width)
        });
        let localized = LocalizedText::new(visual, logical_text);
        localized_label_styled(ui, &localized, false, style)
    } else {
        let localized = LocalizedText::plain(logical_text);
        localized_label_styled(ui, &localized, true, style)
    }
}

/// Renders a wrapped label displaying `text.visual` with logical AccessKit/clipboard text.
///
/// When `text.logical()` contains Arabic text requiring shaping, re-wraps from logical Unicode
/// using `egui::Fonts` metrics and disables `egui` LTR re-wrapping to prevent line-order inversion
/// and double shaping. Non-Arabic text keeps native `egui` wrapping.
pub fn localized_wrapped_label(ui: &mut egui::Ui, text: &LocalizedText) -> egui::Response {
    if needs_arabic_shaping(text.logical()) {
        localized_wrapped_label_styled(ui, text.logical(), |rt| rt)
    } else {
        localized_label_styled(ui, text, true, |rt| rt)
    }
}

/// Minimum hit-target size required by WCAG 2.2 SC 2.5.8 Target Size (Minimum).
pub const MIN_TARGET_SIZE: egui::Vec2 = egui::vec2(24.0, 24.0);

/// Renders an icon button enforcing at least a 24x24 logical pixel hit target
/// (`MIN_TARGET_SIZE`) while exposing `text.logical` to AccessKit and clipboard actions.
pub fn localized_icon_button(ui: &mut egui::Ui, text: &LocalizedText) -> egui::Response {
    let mut button = egui::Button::new(text.visual()).min_size(MIN_TARGET_SIZE);
    if needs_arabic_shaping(text.logical()) {
        button = button.wrap_mode(egui::TextWrapMode::Extend);
    }
    let response = ui.add(button);
    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::Button,
        true,
        None,
        text.logical(),
    );
    response
}

/// Renders a `ComboBox` paired with a persistent visible bilingual label linked via
/// `labelled_by`, exposing logical unshaped text and the selected value to AccessKit.
pub fn localized_labeled_combo_box<R>(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    label: &LocalizedText,
    selected_text: &LocalizedText,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    ui.horizontal(|ui| {
        let label_response = localized_label(ui, label);
        let combo = egui::ComboBox::from_id_salt(id_salt)
            .selected_text(selected_text.visual())
            .show_ui(ui, add_contents);

        let response = combo.response.labelled_by(label_response.id);
        let logical = label.logical();
        let selected_logical = selected_text.logical();
        response.widget_info(|| {
            let mut info =
                egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, ui.is_enabled(), logical);
            info.current_text_value = Some(selected_logical.to_owned());
            info
        });
        crate::a11y::set_accessible_name(ui.ctx(), response.id, logical);

        egui::InnerResponse {
            inner: combo.inner,
            response,
        }
    })
    .inner
}

/// Renders a labeled ComboBox whose selected text uses `selected_text.visual()` for painting
/// while exposing `selected_text.logical()` to AccessKit so Arabic Presentation Forms-B never leak.
pub fn localized_labeled_combo_box_text<R>(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    label: &LocalizedText,
    selected_text: &LocalizedText,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    ui.horizontal(|ui| {
        let label_response = localized_label(ui, label);
        let combo = egui::ComboBox::from_id_salt(id_salt)
            .selected_text(selected_text.visual())
            .show_ui(ui, add_contents);

        let response = combo.response.labelled_by(label_response.id);
        let logical_label = label.logical();
        let logical_value = selected_text.logical();
        response.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(
                egui::WidgetType::ComboBox,
                ui.is_enabled(),
                logical_label,
            );
            info.current_text_value = Some(logical_value.to_owned());
            info
        });
        ui.ctx().accesskit_node_builder(response.id, |builder| {
            builder.set_name(logical_label.to_owned());
            builder.set_value(logical_value.to_owned());
        });

        egui::InnerResponse {
            inner: combo.inner,
            response,
        }
    })
    .inner
}

/// Renders a selectable value inside a ComboBox or list displaying `text.visual()` while
/// exposing `text.logical()` to AccessKit and clipboard actions.
pub fn localized_selectable_value<Value: PartialEq>(
    ui: &mut egui::Ui,
    current_value: &mut Value,
    selected_value: Value,
    text: &LocalizedText,
) -> egui::Response {
    let selected = *current_value == selected_value;
    let mut response = localized_selectable_label(ui, selected, text);
    if response.clicked() && *current_value != selected_value {
        *current_value = selected_value;
        response.mark_changed();
    }
    response
}

fn fit_hint_text_for_width(ui: &egui::Ui, hint: &LocalizedText, desired_width: f32) -> String {
    let max_width = (desired_width - 8.0).max(24.0);
    let font_id = egui::TextStyle::Body.resolve(ui.style());
    let measure = |text: &str| -> f32 {
        ui.fonts(|fonts| {
            fonts
                .layout_no_wrap(text.to_owned(), font_id.clone(), egui::Color32::TRANSPARENT)
                .size()
                .x
        })
    };

    if measure(hint.visual()) <= max_width {
        return hint.visual().to_owned();
    }

    let logical = hint
        .logical()
        .trim_end_matches("...")
        .trim_end_matches('…')
        .trim_end();
    let is_arabic = needs_arabic_shaping(logical);
    let char_indices: Vec<usize> = logical.char_indices().map(|(idx, _)| idx).collect();

    let mut lo = 0usize;
    let mut hi = char_indices.len();
    let mut best = String::new();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let end_byte = if mid == char_indices.len() {
            logical.len()
        } else {
            char_indices[mid]
        };
        let prefix = logical[..end_byte].trim_end();
        let candidate_logical = if prefix.is_empty() {
            "...".to_owned()
        } else {
            format!("{prefix}...")
        };
        let candidate_visual = if is_arabic {
            crate::shape_arabic(&candidate_logical)
        } else {
            candidate_logical
        };
        if measure(&candidate_visual) <= max_width {
            best = candidate_visual;
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }

    if best.is_empty() {
        "...".to_owned()
    } else {
        best
    }
}

fn render_localized_text_edit_singleline(
    ui: &mut egui::Ui,
    value: &mut String,
    hint: &LocalizedText,
    desired_width: f32,
) -> egui::text_edit::TextEditOutput {
    let is_rtl =
        crate::bidi::starts_with_rtl(value) || crate::bidi::starts_with_rtl(hint.logical());
    let align = if is_rtl {
        egui::Align::Max
    } else {
        egui::Align::Min
    };
    let fitted_hint = if value.is_empty() {
        fit_hint_text_for_width(ui, hint, desired_width)
    } else {
        hint.visual().to_owned()
    };

    // Keep the native galley in logical order: TextEdit applies its cursor
    // offsets directly to the underlying buffer.
    egui::TextEdit::singleline(value)
        .hint_text(fitted_hint)
        .desired_width(desired_width)
        .horizontal_align(align)
        .show(ui)
}

/// Renders a single-line text input with a localized hint and accessible name.
/// The editable value stays in logical Unicode order so selection and editing
/// address the same text as the native layout.
pub fn localized_text_edit_singleline(
    ui: &mut egui::Ui,
    value: &mut String,
    hint: &LocalizedText,
    desired_width: f32,
) -> egui::Response {
    let output = render_localized_text_edit_singleline(ui, value, hint, desired_width);
    crate::a11y::set_accessible_name(ui.ctx(), output.response.id, hint.logical());
    output.response
}

/// Renders a single-line text input paired with a persistent visible bilingual label
/// linked via `labelled_by`, keeping `hint` as supplemental guidance and the
/// editable value in logical Unicode order.
pub fn localized_labeled_text_edit_singleline(
    ui: &mut egui::Ui,
    value: &mut String,
    label: &LocalizedText,
    hint: &LocalizedText,
    desired_width: f32,
) -> egui::Response {
    let label_response = localized_label(ui, label);
    let output = render_localized_text_edit_singleline(ui, value, hint, desired_width);
    let response = output.response.labelled_by(label_response.id);
    crate::a11y::set_accessible_name(ui.ctx(), response.id, label.logical());
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains_presentation_forms(s: &str) -> bool {
        s.chars().any(|c| ('\u{FE70}'..='\u{FEFF}').contains(&c))
    }

    #[test]
    fn test_localized_icon_button_meets_min_target_size_and_logical_name() {
        use egui::accesskit::Role;

        for (text, expected_name) in [
            (LocalizedText::new("✖", "Clear search"), "Clear search"),
            (LocalizedText::new("✖", "مسح البحث"), "مسح البحث"),
        ] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let mut btn_rect = egui::Rect::NOTHING;
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let resp = localized_icon_button(ui, &text);
                    btn_rect = resp.rect;
                });
            });

            assert!(
                btn_rect.width() >= MIN_TARGET_SIZE.x && btn_rect.height() >= MIN_TARGET_SIZE.y,
                "Expected >= 24x24 hit target, got {:?}",
                btn_rect.size()
            );

            let update = out
                .platform_output
                .accesskit_update
                .expect("AccessKit update must be emitted");
            let (_, node) = update
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Role::Button && n.name() == Some(expected_name))
                .expect("Icon button node must expose localized accessible name");
            assert!(!contains_presentation_forms(
                node.name().unwrap_or_default()
            ));
        }
    }

    #[test]
    fn test_localized_labeled_combo_box_exposes_label_and_value() {
        use egui::accesskit::Role;

        for (label, selected, expected_name, expected_value, expect_shaped_visual) in [
            (
                LocalizedText::plain("Theme:"),
                LocalizedText::plain("Dark Obsidian"),
                "Theme:",
                "Dark Obsidian",
                false,
            ),
            (
                LocalizedText::shaped("المظهر:"),
                LocalizedText::shaped("داكن أوبسيديان"),
                "المظهر:",
                "داكن أوبسيديان",
                true,
            ),
        ] {
            if expect_shaped_visual {
                assert!(
                    contains_presentation_forms(selected.visual()),
                    "Arabic selected_text visual must be shaped"
                );
                assert!(!contains_presentation_forms(selected.logical()));
            }

            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    localized_labeled_combo_box(
                        ui,
                        "test_theme_selector",
                        &label,
                        &selected,
                        |_| {},
                    );
                });
            });

            let mut rendered_texts = Vec::new();
            fn collect_texts(shape: &egui::Shape, out: &mut Vec<String>) {
                match shape {
                    egui::Shape::Text(ts) => out.push(ts.galley.text().to_string()),
                    egui::Shape::Vec(v) => {
                        for s in v {
                            collect_texts(s, out);
                        }
                    }
                    _ => {}
                }
            }
            for clipped in &out.shapes {
                collect_texts(&clipped.shape, &mut rendered_texts);
            }
            assert!(
                rendered_texts.iter().any(|t| t == selected.visual()),
                "ComboBox must render visual text {:?}, got {:?}",
                selected.visual(),
                rendered_texts
            );

            let update = out
                .platform_output
                .accesskit_update
                .expect("AccessKit update must be emitted");
            let (_, combo_node) = update
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Role::ComboBox)
                .expect("ComboBox node must exist in AccessKit tree");
            assert_eq!(combo_node.name(), Some(expected_name));
            assert_eq!(combo_node.value(), Some(expected_value));
            assert!(
                !combo_node.labelled_by().is_empty(),
                "ComboBox must reference its persistent visible label via labelled_by"
            );
            assert!(!contains_presentation_forms(
                combo_node.name().unwrap_or_default()
            ));
            assert!(!contains_presentation_forms(
                combo_node.value().unwrap_or_default()
            ));
        }
    }

    #[test]
    fn test_context_menu_copy_button_localized_and_defaults_to_english() {
        use egui::accesskit::Role;

        for (root_lang, expected_logical, expect_shaped_visual) in [
            (None, "Copy", false),
            (Some("en"), "Copy", false),
            (Some("ar"), "نسخ", true),
        ] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let label_text = LocalizedText::shaped("تطبيق التعديلات");
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0));
            let mut target_center = egui::Pos2::ZERO;

            // Frame 1: render label and locate its center
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    if let Some(lang) = root_lang {
                        set_root_language(ctx, lang);
                    }
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let resp = localized_label(ui, &label_text);
                        target_center = resp.rect.center();
                    });
                },
            );

            // Frame 2 & 3: right-click press + release to open context menu
            for pressed in [true, false] {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events: vec![
                            egui::Event::PointerMoved(target_center),
                            egui::Event::PointerButton {
                                pos: target_center,
                                button: egui::PointerButton::Secondary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ctx| {
                        if let Some(lang) = root_lang {
                            set_root_language(ctx, lang);
                        }
                        egui::CentralPanel::default().show(ctx, |ui| {
                            localized_label(ui, &label_text);
                        });
                    },
                );
            }

            // Frame 4: inspect open context menu
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    if let Some(lang) = root_lang {
                        set_root_language(ctx, lang);
                    }
                    egui::CentralPanel::default().show(ctx, |ui| {
                        localized_label(ui, &label_text);
                    });
                },
            );

            let expected_visual = if expect_shaped_visual {
                LocalizedText::shaped(expected_logical).visual().to_owned()
            } else {
                expected_logical.to_owned()
            };

            let mut menu_btn_center = None;
            fn find_shape(shape: &egui::Shape, needle: &str, out: &mut Option<egui::Pos2>) {
                match shape {
                    egui::Shape::Text(ts) if ts.galley.text() == needle => {
                        *out = Some(ts.visual_bounding_rect().center());
                    }
                    egui::Shape::Vec(v) => {
                        for s in v {
                            find_shape(s, needle, out);
                        }
                    }
                    _ => {}
                }
            }
            for clipped in &out.shapes {
                find_shape(&clipped.shape, &expected_visual, &mut menu_btn_center);
            }
            let btn_pos = menu_btn_center.unwrap_or_else(|| {
                panic!(
                    "Context menu Copy button {:?} not rendered for root_lang={:?}",
                    expected_visual, root_lang
                )
            });

            let update = out
                .platform_output
                .accesskit_update
                .expect("AccessKit update must be emitted");
            let (_, copy_node) = update
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Role::Button && n.name() == Some(expected_logical))
                .unwrap_or_else(|| {
                    panic!(
                        "AccessKit Copy button with logical name {:?} not found for root_lang={:?}",
                        expected_logical, root_lang
                    )
                });
            assert!(!contains_presentation_forms(
                copy_node.name().unwrap_or_default()
            ));

            // Click the Copy button and verify logical text is copied
            let mut copied = String::new();
            for pressed in [true, false] {
                let click_out = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events: vec![
                            egui::Event::PointerMoved(btn_pos),
                            egui::Event::PointerButton {
                                pos: btn_pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ctx| {
                        if let Some(lang) = root_lang {
                            set_root_language(ctx, lang);
                        }
                        egui::CentralPanel::default().show(ctx, |ui| {
                            localized_label(ui, &label_text);
                        });
                    },
                );
                if !click_out.platform_output.copied_text.is_empty() {
                    copied = click_out.platform_output.copied_text;
                }
            }
            assert_eq!(copied, label_text.logical());
            assert!(!contains_presentation_forms(&copied));
        }
    }

    #[test]
    fn test_localized_labeled_text_edit_links_persistent_label_via_labelled_by() {
        use egui::accesskit::Role;

        for (label, hint, expected_label) in [
            (
                LocalizedText::plain("Search:"),
                LocalizedText::plain("🔍 Search tweaks..."),
                "Search:",
            ),
            (
                LocalizedText::shaped("البحث:"),
                LocalizedText::shaped("🔍 ابحث في التعديلات..."),
                "البحث:",
            ),
        ] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut query = "telemetry".to_string();

            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    localized_labeled_text_edit_singleline(ui, &mut query, &label, &hint, 220.0);
                });
            });

            let update = out
                .platform_output
                .accesskit_update
                .expect("AccessKit update must be emitted");
            let (_, edit_node) = update
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Role::TextInput)
                .expect("TextInput node must exist in AccessKit tree");
            let label_id = *edit_node
                .labelled_by()
                .first()
                .expect("TextInput must be linked to its persistent label via labelled_by");
            let (_, label_node) = update
                .nodes
                .iter()
                .find(|(id, _)| *id == label_id)
                .expect("Referenced label node must exist");
            assert_eq!(label_node.role(), Role::Label);
            assert_eq!(label_node.name(), Some(expected_label));
            assert!(!contains_presentation_forms(
                label_node.name().unwrap_or_default()
            ));
        }
    }

    #[test]
    fn test_localized_widgets_expose_logical_accesskit_names_and_copy() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();

        let btn_text = LocalizedText::shaped("تطبيق التعديلات المختارة");
        let chk_text = LocalizedText::shaped("تعطيل القياس عن بُعد");
        let tab_text = LocalizedText::shaped("الأمان والخصوصية");
        let lbl_text = LocalizedText::shaped_wrapped("تم إنشاء نقطة استعادة ويندوز بنجاح.", 40);

        assert!(contains_presentation_forms(btn_text.visual()));
        assert!(!contains_presentation_forms(btn_text.logical()));

        let mut checked = true;
        let mut label_center = egui::Pos2::ZERO;

        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };

        let out = ctx.run(raw_input, |ctx| {
            set_root_language(ctx, "ar");
            egui::CentralPanel::default().show(ctx, |ui| {
                localized_button(ui, &btn_text);
                localized_checkbox(ui, &mut checked, &chk_text);
                localized_selectable_label(ui, true, &tab_text);
                let resp = localized_wrapped_label(ui, &lbl_text);
                label_center = resp.rect.center();
            });
        });

        let update = out
            .platform_output
            .accesskit_update
            .expect("AccessKit TreeUpdate must be generated when enabled");

        let root_id = update
            .tree
            .as_ref()
            .expect("Initial AccessKit TreeUpdate must include tree root")
            .root;
        let root_node = update
            .nodes
            .iter()
            .find(|(id, _)| *id == root_id)
            .map(|(_, node)| node)
            .expect("Root AccessKit node must exist");
        assert_eq!(root_node.language(), Some("ar"));

        let names: Vec<&str> = update
            .nodes
            .iter()
            .filter_map(|(_, node)| node.name())
            .collect();

        for name in &names {
            assert!(
                !contains_presentation_forms(name),
                "AccessKit node name must not contain Presentation Forms-B: {:?}",
                name
            );
        }
        assert!(names.contains(&btn_text.logical()));
        assert!(names.contains(&chk_text.logical()));
        assert!(names.contains(&tab_text.logical()));
        assert!(names.contains(&lbl_text.logical()));

        // Hover over the localized label and send Event::Copy -> must copy logical Unicode
        let copy_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events: vec![egui::Event::PointerMoved(label_center), egui::Event::Copy],
            ..Default::default()
        };
        let copy_out = ctx.run(copy_input, |ctx| {
            set_root_language(ctx, "ar");
            egui::CentralPanel::default().show(ctx, |ui| {
                localized_button(ui, &btn_text);
                localized_checkbox(ui, &mut checked, &chk_text);
                localized_selectable_label(ui, true, &tab_text);
                localized_wrapped_label(ui, &lbl_text);
            });
        });
        assert_eq!(copy_out.platform_output.copied_text, lbl_text.logical());
        assert!(!contains_presentation_forms(
            &copy_out.platform_output.copied_text
        ));
    }

    #[test]
    fn test_non_wrapping_localized_label_wraps_atomically_in_horizontal_wrapped() {
        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(260.0, 120.0),
            )),
            ..Default::default()
        };

        let first = LocalizedText::plain("Search:");
        let badge = LocalizedText::plain("(13 of 13 tweaks)");
        let mut query = String::new();
        let hint = LocalizedText::plain("Search tweaks...");

        let out = ctx.run(raw_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    localized_labeled_text_edit_singleline(ui, &mut query, &first, &hint, 160.0);
                    localized_colored_label(ui, egui::Color32::LIGHT_GRAY, &badge);
                });
            });
        });

        let mut text_shapes = Vec::new();
        fn collect<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::epaint::TextShape>) {
            match shape {
                egui::Shape::Text(ts) => out.push(ts),
                egui::Shape::Vec(v) => {
                    for s in v {
                        collect(s, out);
                    }
                }
                _ => {}
            }
        }
        for clipped in &out.shapes {
            collect(&clipped.shape, &mut text_shapes);
        }

        let first_shape = text_shapes
            .iter()
            .find(|ts| ts.galley.text() == "Search:")
            .expect("Search: label must be rendered");
        let badge_shape = text_shapes
            .iter()
            .find(|ts| ts.galley.text() == "(13 of 13 tweaks)")
            .expect("Badge label must be rendered");

        assert_eq!(
            badge_shape.galley.rows.len(),
            1,
            "Non-wrapping localized label must stay single-row inside horizontal_wrapped"
        );
        assert!(
            !first_shape
                .visual_bounding_rect()
                .shrink(1.0)
                .intersects(badge_shape.visual_bounding_rect().shrink(1.0)),
            "Wrapped badge must not overlap controls on the preceding row"
        );
    }

    #[test]
    fn test_lazy_checkbox_description_skips_builder_when_accesskit_disabled() {
        use std::cell::Cell;

        let ctx = egui::Context::default();
        let text = LocalizedText::shaped("تعطيل القياس عن بُعد");
        let mut checked = false;
        let called = Cell::new(false);

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                localized_checkbox_with_lazy_description(ui, true, &mut checked, &text, || {
                    called.set(true);
                    "Should not be called".to_owned()
                });
            });
        });
        assert!(
            !called.get(),
            "build_description must not run when AccessKit is disabled"
        );

        ctx.enable_accesskit();
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                localized_checkbox_with_lazy_description(ui, true, &mut checked, &text, || {
                    called.set(true);
                    "[آمن] — وصف منطقي".to_owned()
                });
            });
        });
        assert!(
            called.get(),
            "build_description must run when AccessKit is enabled"
        );
        let update = out
            .platform_output
            .accesskit_update
            .expect("AccessKit update must be emitted");
        let cb_node = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == egui::accesskit::Role::CheckBox)
            .map(|(_, n)| n)
            .expect("Checkbox node must exist");
        assert_eq!(cb_node.description(), Some("[آمن] — وصف منطقي"));
        assert!(!contains_presentation_forms(
            cb_node.description().unwrap_or_default()
        ));
    }

    #[test]
    fn test_localized_heading_levels_and_filled_button_accesskit_semantics() {
        use egui::accesskit::Role;

        for (h1, h2, h3, btn) in [
            (
                LocalizedText::plain("Main Title"),
                LocalizedText::plain("Section Title"),
                LocalizedText::plain("Subsection Title"),
                LocalizedText::plain("Confirm & Apply"),
            ),
            (
                LocalizedText::shaped("العنوان الرئيسي"),
                LocalizedText::shaped("عنوان القسم"),
                LocalizedText::shaped("عنوان فرعي"),
                LocalizedText::shaped("تأكيد والتطبيق"),
            ),
        ] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    localized_heading(ui, &h1);
                    localized_heading_level(ui, &h2, 2);
                    localized_heading_styled(ui, &h3, 3, |rt| rt.strong());
                    localized_button_styled_fill(
                        ui,
                        &btn,
                        true,
                        Some(egui::Color32::from_rgb(16, 185, 129)),
                        |rt| rt.strong(),
                    );
                });
            });

            let update = out
                .platform_output
                .accesskit_update
                .expect("AccessKit update must be emitted");

            for (expected_name, expected_level) in [
                (h1.logical(), 1usize),
                (h2.logical(), 2usize),
                (h3.logical(), 3usize),
            ] {
                let (_, node) = update
                    .nodes
                    .iter()
                    .find(|(_, n)| n.role() == Role::Heading && n.name() == Some(expected_name))
                    .unwrap_or_else(|| {
                        panic!(
                            "Expected Role::Heading node with logical name {:?}",
                            expected_name
                        )
                    });
                assert_eq!(node.level(), Some(expected_level));
                assert!(!contains_presentation_forms(node.name().unwrap_or("")));
            }

            let (_, btn_node) = update
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Role::Button && n.name() == Some(btn.logical()))
                .expect("Filled button must expose Role::Button and logical name");
            assert!(!contains_presentation_forms(btn_node.name().unwrap_or("")));
        }
    }

    #[test]
    fn test_localized_wrapped_label_styled_disables_arabic_ltr_rewrap_and_preserves_a11y_copy() {
        let ar_banner = "⚠️ تحذير: تم رصد 2 خيار غير مدعوم أو متعارض (Testsigning) و 3 تعديلات حساسة (EAC, Vanguard) تتطلب إعادة تشغيل ويندوز.";
        let en_banner = "⚠️ Warning: 2 unsupported or conflicting options detected (Testsigning) and 3 sensitive tweaks (EAC, Vanguard) require a Windows restart.";

        let resolutions = [
            (1024.0_f32, 768.0_f32),
            (1280.0, 720.0),
            (1366.0, 768.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
        ];
        let scales = [1.0_f32, 1.25, 1.5, 2.0];

        fn collect_text_shapes<'a>(
            shape: &'a egui::Shape,
            out: &mut Vec<&'a egui::epaint::TextShape>,
        ) {
            match shape {
                egui::Shape::Text(ts) => out.push(ts),
                egui::Shape::Vec(v) => {
                    for s in v {
                        collect_text_shapes(s, out);
                    }
                }
                _ => {}
            }
        }

        for &(phys_w, phys_h) in &resolutions {
            for &scale in &scales {
                let logical_w = phys_w / scale;
                let logical_h = phys_h / scale;
                let card_w = (logical_w * 0.45).clamp(240.0, 520.0);

                for (lang, text, is_arabic) in [("ar", ar_banner, true), ("en", en_banner, false)] {
                    let ctx = egui::Context::default();
                    ctx.enable_accesskit();

                    let mut raw_input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(logical_w, logical_h),
                        )),
                        ..Default::default()
                    };
                    raw_input
                        .viewports
                        .entry(egui::ViewportId::ROOT)
                        .or_default()
                        .native_pixels_per_point = Some(scale);

                    let mut label_rect = egui::Rect::NOTHING;
                    let out = ctx.run(raw_input.clone(), |ctx| {
                        set_root_language(ctx, lang);
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.allocate_ui(egui::vec2(card_w, logical_h - 32.0), |ui| {
                                let resp = localized_wrapped_label_styled(ui, text, |rt| {
                                    rt.strong().color(egui::Color32::YELLOW)
                                });
                                label_rect = resp.rect;
                            });
                        });
                    });

                    let mut text_shapes = Vec::new();
                    for clipped in &out.shapes {
                        collect_text_shapes(&clipped.shape, &mut text_shapes);
                    }
                    let ts = text_shapes
                        .first()
                        .expect("Wrapped label must emit a TextShape");

                    // Must not overflow container width
                    assert!(
                        ts.galley.size().x <= card_w + 2.0,
                        "lang={} {}x{}@{}x card_w={:.1}: galley width {:.1} exceeded container",
                        lang,
                        phys_w,
                        phys_h,
                        scale,
                        card_w,
                        ts.galley.size().x
                    );

                    if is_arabic {
                        // Crucial invariant: egui must NOT re-wrap shaped Arabic lines!
                        let explicit_lines = ts.galley.text().split('\n').count();
                        assert_eq!(
                            ts.galley.rows.len(),
                            explicit_lines,
                            "lang=ar {}x{}@{}x: egui re-wrapped shaped Arabic ({} rows vs {} explicit lines)",
                            phys_w,
                            phys_h,
                            scale,
                            ts.galley.rows.len(),
                            explicit_lines
                        );

                        // Top-to-bottom logical reading order: Testsigning must appear before or on same line as EAC, Vanguard
                        let rendered_lines: Vec<&str> = ts.galley.text().lines().collect();
                        let ts_idx = rendered_lines
                            .iter()
                            .position(|l| l.contains("Testsigning"))
                            .expect("Testsigning must appear in rendered Arabic lines");
                        let eac_idx = rendered_lines
                            .iter()
                            .position(|l| l.contains("EAC, Vanguard"))
                            .expect("EAC, Vanguard must appear in rendered Arabic lines");
                        assert!(
                            ts_idx <= eac_idx,
                            "Arabic lines inverted at {}x{}@{}x: Testsigning on line {}, EAC on line {}",
                            phys_w,
                            phys_h,
                            scale,
                            ts_idx,
                            eac_idx
                        );
                    }

                    // AccessKit node must expose clean logical Unicode without Presentation Forms
                    let update = out
                        .platform_output
                        .accesskit_update
                        .expect("AccessKit update must be emitted");
                    let has_logical = update.nodes.iter().any(|(_, n)| n.name() == Some(text));
                    assert!(
                        has_logical,
                        "AccessKit must expose logical Unicode for lang={}",
                        lang
                    );
                    for (_, node) in &update.nodes {
                        if let Some(name) = node.name() {
                            assert!(
                                !crate::a11y::contains_arabic_presentation_forms(name),
                                "AccessKit node leaked presentation forms: {:?}",
                                name
                            );
                        }
                    }

                    // Clipboard copy on hover must return logical Unicode without Presentation Forms
                    let mut copy_input = raw_input;
                    copy_input.events = vec![
                        egui::Event::PointerMoved(label_rect.center()),
                        egui::Event::Copy,
                    ];
                    let copy_out = ctx.run(copy_input, |ctx| {
                        set_root_language(ctx, lang);
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.allocate_ui(egui::vec2(card_w, logical_h - 32.0), |ui| {
                                localized_wrapped_label_styled(ui, text, |rt| {
                                    rt.strong().color(egui::Color32::YELLOW)
                                });
                            });
                        });
                    });
                    assert_eq!(copy_out.platform_output.copied_text, text);
                    assert!(!crate::a11y::contains_arabic_presentation_forms(
                        &copy_out.platform_output.copied_text
                    ));
                }
            }
        }
    }

    #[test]
    fn test_localized_tab_wraps_arabic_with_fonts_and_disables_ltr_rewrap() {
        let palette = crate::theme::AppTheme::DarkObsidian.palette();
        let logical_tab = "🛡️ الأمان والخصوصية (2)";
        let tab_text = LocalizedText::shaped(logical_tab);

        fn collect_text_shapes<'a>(
            shape: &'a egui::Shape,
            out: &mut Vec<&'a egui::epaint::TextShape>,
        ) {
            match shape {
                egui::Shape::Text(ts) => out.push(ts),
                egui::Shape::Vec(v) => {
                    for s in v {
                        collect_text_shapes(s, out);
                    }
                }
                _ => {}
            }
        }

        for sidebar_w in [96.0_f32, 130.0, 180.0, 235.0] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1024.0, 768.0),
                )),
                ..Default::default()
            };

            let out = ctx.run(raw_input, |ctx| {
                set_root_language(ctx, "ar");
                egui::SidePanel::left("test_tabs_panel")
                    .exact_width(sidebar_w)
                    .show(ctx, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        localized_tab(ui, true, true, &palette, &tab_text);
                    });
            });

            let mut text_shapes = Vec::new();
            for clipped in &out.shapes {
                collect_text_shapes(&clipped.shape, &mut text_shapes);
            }
            let ts = text_shapes
                .first()
                .expect("localized_tab must emit a TextShape");
            let explicit_lines = ts.galley.text().split('\n').count();
            assert_eq!(
                ts.galley.rows.len(),
                explicit_lines,
                "sidebar_w={:.1}: egui LTR re-wrapped shaped Arabic tab ({} rows vs {} explicit lines): {:?}",
                sidebar_w,
                ts.galley.rows.len(),
                explicit_lines,
                ts.galley.text()
            );

            let update = out
                .platform_output
                .accesskit_update
                .expect("AccessKit update must be emitted");
            assert!(
                update.nodes.iter().any(|(_, n)| {
                    n.role() == egui::accesskit::Role::Tab && n.name() == Some(logical_tab)
                }),
                "sidebar_w={:.1}: AccessKit tab node must expose logical Arabic",
                sidebar_w
            );
        }
    }

    #[test]
    fn test_localized_tab_full_width_and_leading_pill_ltr_rtl() {
        use egui::accesskit::Role;

        let palette = crate::theme::AppTheme::DarkObsidian.palette();

        for (rtl, text) in [
            (false, LocalizedText::plain("Security & Privacy")),
            (true, LocalizedText::shaped("الأمان والخصوصية")),
        ] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut tab_rect = egui::Rect::NOTHING;
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(240.0, 200.0),
                )),
                ..Default::default()
            };

            let out = ctx.run(raw_input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let resp = localized_tab(ui, true, rtl, &palette, &text);
                    tab_rect = resp.rect;
                });
            });

            assert!(
                tab_rect.width() >= 200.0,
                "Fluent sidebar tab must span full available width, got {}",
                tab_rect.width()
            );

            // Locate the 3px vertical accent pill rect painted in palette.active_bg
            let mut pill_rects = Vec::new();
            fn collect_rects(
                shape: &egui::Shape,
                accent: egui::Color32,
                out: &mut Vec<egui::Rect>,
            ) {
                match shape {
                    egui::Shape::Rect(rs) if rs.fill == accent => out.push(rs.rect),
                    egui::Shape::Vec(v) => {
                        for s in v {
                            collect_rects(s, accent, out);
                        }
                    }
                    _ => {}
                }
            }
            for clipped in &out.shapes {
                collect_rects(&clipped.shape, palette.active_bg, &mut pill_rects);
            }
            let pill = pill_rects
                .iter()
                .find(|r| (r.width() - 3.0).abs() < 0.25)
                .expect("Active localized_tab must paint a 3px vertical accent pill");

            if rtl {
                assert!(
                    pill.center().x > tab_rect.center().x,
                    "RTL leading pill must be on the right edge"
                );
            } else {
                assert!(
                    pill.center().x < tab_rect.center().x,
                    "LTR leading pill must be on the left edge"
                );
            }

            let update = out
                .platform_output
                .accesskit_update
                .expect("AccessKit update expected");
            let (_, tab_node) = update
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Role::Tab)
                .expect("localized_tab must expose Role::Tab");
            assert_eq!(tab_node.is_selected(), Some(true));
            assert_eq!(tab_node.name(), Some(text.logical()));
            assert!(!contains_presentation_forms(
                tab_node.name().unwrap_or_default()
            ));
        }
    }

    #[test]
    fn test_tiered_button_helpers_expose_logical_names() {
        use egui::accesskit::Role;

        let palette = crate::theme::AppTheme::DarkObsidian.palette();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();

        let apply_text = LocalizedText::shaped("تطبيق التعديلات");
        let rollback_text = LocalizedText::shaped("استرجاع الإعدادات");
        let report_text = LocalizedText::shaped("تقرير HTML");

        let out = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                localized_primary_button(ui, &apply_text, true, &palette);
                localized_warning_button(ui, &rollback_text, true, &palette);
                localized_secondary_button(ui, &report_text, true, &palette);
            });
        });

        let update = out
            .platform_output
            .accesskit_update
            .expect("AccessKit update expected");
        let btn_names: Vec<&str> = update
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Button)
            .filter_map(|(_, n)| n.name())
            .collect();

        for expected in [
            apply_text.logical(),
            rollback_text.logical(),
            report_text.logical(),
        ] {
            assert!(
                btn_names.contains(&expected),
                "Missing button logical name {:?} in {:?}",
                expected,
                btn_names
            );
            assert!(!contains_presentation_forms(expected));
        }
    }

    #[test]
    fn test_localized_text_edit_aligns_arabic_and_preserves_logical_accesskit() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();

        let label = LocalizedText::shaped("البحث:");
        let hint = LocalizedText::shaped("🔍 ابحث في التعديلات...");
        let mut query = "وضع الألعاب".to_string();
        let original = query.clone();
        let mut edit_rect = egui::Rect::NOTHING;

        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(500.0, 200.0),
            )),
            ..Default::default()
        };

        let out = ctx.run(raw_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let resp = localized_labeled_text_edit_singleline(
                        ui, &mut query, &label, &hint, 240.0,
                    );
                    edit_rect = resp.rect;
                });
            });
        });

        // Underlying mutable buffer must remain pure logical Unicode
        assert_eq!(query, original);
        assert!(!contains_presentation_forms(&query));

        // Editable text and cursor offsets use the same logical order.
        let mut text_shapes = Vec::new();
        fn collect<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::epaint::TextShape>) {
            match shape {
                egui::Shape::Text(ts) => out.push(ts),
                egui::Shape::Vec(v) => {
                    for s in v {
                        collect(s, out);
                    }
                }
                _ => {}
            }
        }
        for clipped in &out.shapes {
            collect(&clipped.shape, &mut text_shapes);
        }

        let input_shape = text_shapes
            .iter()
            .find(|ts| ts.galley.text() == original)
            .expect("TextEdit must paint the logical value");

        let right_margin = (edit_rect.right() - input_shape.visual_bounding_rect().right()).abs();
        let left_margin = (input_shape.visual_bounding_rect().left() - edit_rect.left()).abs();
        assert!(
            right_margin < left_margin,
            "Arabic TextEdit content must be right-aligned (right_margin={right_margin}, left_margin={left_margin})"
        );

        // AccessKit tree (including InlineTextBox) must contain zero Presentation Forms
        let update = out
            .platform_output
            .accesskit_update
            .expect("AccessKit update must be emitted");
        for (_, node) in &update.nodes {
            if let Some(name) = node.name() {
                assert!(
                    !contains_presentation_forms(name),
                    "AccessKit node name leaked Presentation Forms: {:?}",
                    name
                );
            }
            if let Some(val) = node.value() {
                assert!(
                    !contains_presentation_forms(val),
                    "AccessKit node value leaked Presentation Forms: {:?}",
                    val
                );
            }
        }
        assert!(
            update
                .nodes
                .iter()
                .any(|(_, n)| n.role() == egui::accesskit::Role::InlineTextBox
                    && n.value() == Some(original.as_str())),
            "InlineTextBox must expose logical Unicode value"
        );
    }

    #[test]
    fn test_localized_text_edit_caret_backspace_and_copy_paste_for_arabic_english_and_mixed() {
        for (hint, typed, pasted, expected_after_backspace) in [
            (
                LocalizedText::shaped("🔍 ابحث في التعديلات..."),
                "يسرع",
                " لا",
                "يسرع ل",
            ),
            (
                LocalizedText::plain("🔍 Search tweaks..."),
                "Game",
                " Mode",
                "Game Mod",
            ),
            (
                LocalizedText::shaped("🔍 ابحث في التعديلات..."),
                "وضع Game",
                " الألعاب",
                "وضع Game الألعا",
            ),
        ] {
            let ctx = egui::Context::default();
            let mut value = String::new();
            let mut edit_id = egui::Id::NULL;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 200.0));

            // Frame 1: render and focus the TextEdit
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    focused: true,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let resp = localized_text_edit_singleline(ui, &mut value, &hint, 240.0);
                        edit_id = resp.id;
                        resp.request_focus();
                    });
                },
            );

            // Frame 2: type logical text + paste text
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    focused: true,
                    events: vec![
                        egui::Event::Text(typed.to_string()),
                        egui::Event::Paste(pasted.to_string()),
                    ],
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        localized_text_edit_singleline(ui, &mut value, &hint, 240.0);
                    });
                },
            );
            let combined = format!("{typed}{pasted}");
            assert_eq!(value, combined);
            assert!(!contains_presentation_forms(&value));

            // Frame 3: move caret left then right, then Backspace -> deletes last logical char
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    focused: true,
                    events: vec![
                        egui::Event::Key {
                            key: egui::Key::ArrowLeft,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                        egui::Event::Key {
                            key: egui::Key::ArrowRight,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                        egui::Event::Key {
                            key: egui::Key::Backspace,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        localized_text_edit_singleline(ui, &mut value, &hint, 240.0);
                    });
                },
            );
            assert_eq!(value, expected_after_backspace);
            assert!(!contains_presentation_forms(&value));

            // Frame 4: Select All (Ctrl+A) + Copy -> must copy logical Unicode
            let copy_out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    focused: true,
                    events: vec![
                        egui::Event::Key {
                            key: egui::Key::A,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::COMMAND,
                        },
                        egui::Event::Copy,
                    ],
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let resp = localized_text_edit_singleline(ui, &mut value, &hint, 240.0);
                        assert_eq!(resp.id, edit_id);
                    });
                },
            );
            assert_eq!(
                copy_out.platform_output.copied_text,
                expected_after_backspace
            );
            assert!(!contains_presentation_forms(
                &copy_out.platform_output.copied_text
            ));
        }
    }

    #[test]
    fn test_arabic_text_edit_copies_and_cuts_the_selected_logical_range() {
        let ctx = egui::Context::default();
        let hint = LocalizedText::shaped("ابحث");
        let original = "بَتُ ABC ثِ";
        let mut value = original.to_owned();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 200.0));
        let raw_input = |events| egui::RawInput {
            screen_rect: Some(screen),
            focused: true,
            events,
            ..Default::default()
        };

        let _ = ctx.run(raw_input(vec![]), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut edit = render_localized_text_edit_singleline(ui, &mut value, &hint, 240.0);
                assert_eq!(edit.galley.text(), original);
                edit.response.request_focus();
                edit.state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(2),
                    )));
                edit.state.store(ctx, edit.response.id);
            });
        });

        for event in [egui::Event::Copy, egui::Event::Cut] {
            let frame = ctx.run(raw_input(vec![event]), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    localized_text_edit_singleline(ui, &mut value, &hint, 240.0);
                });
            });
            assert_eq!(frame.platform_output.copied_text, "بَ");
        }
        assert_eq!(value, "تُ ABC ثِ");
    }

    #[test]
    fn test_localized_checkbox_rtl_places_box_on_right_with_logical_a11y() {
        use egui::accesskit::Role;

        let ctx = egui::Context::default();
        ctx.enable_accesskit();

        let chk_text = LocalizedText::shaped("تعطيل القياس عن بُعد");
        let desc = "[آمن] [قابل للتراجع] — يقلل جمع البيانات";
        let mut checked = true;

        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 200.0),
            )),
            ..Default::default()
        };

        let out = ctx.run(raw_input, |ctx| {
            set_root_language(ctx, "ar");
            egui::CentralPanel::default().show(ctx, |ui| {
                crate::layout::horizontal_dir(ui, true, |ui| {
                    localized_checkbox_with_description(
                        ui,
                        true,
                        &mut checked,
                        &chk_text,
                        Some(desc),
                    );
                });
            });
        });

        let mut text_rects = Vec::new();
        let mut box_rects = Vec::new();
        fn collect(shape: &egui::Shape, texts: &mut Vec<egui::Rect>, rects: &mut Vec<egui::Rect>) {
            match shape {
                egui::Shape::Text(ts) => texts.push(ts.visual_bounding_rect()),
                egui::Shape::Rect(rs) => rects.push(rs.rect),
                egui::Shape::Vec(v) => {
                    for s in v {
                        collect(s, texts, rects);
                    }
                }
                _ => {}
            }
        }
        for clipped in &out.shapes {
            collect(&clipped.shape, &mut text_rects, &mut box_rects);
        }

        let text_rect = text_rects
            .first()
            .copied()
            .expect("Arabic checkbox label must be rendered");
        let icon_rect = box_rects
            .iter()
            .copied()
            .find(|r| r.width() <= 24.0 && r.height() <= 24.0)
            .expect("RTL checkbox box must be rendered");
        assert!(
            icon_rect.min.x >= text_rect.max.x - 1.0,
            "Arabic checkbox square ({:?}) must sit to the right of its label ({:?})",
            icon_rect,
            text_rect
        );

        let update = out
            .platform_output
            .accesskit_update
            .expect("AccessKit update must be emitted");
        let (_, cb_node) = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::CheckBox)
            .expect("CheckBox node must exist in AccessKit tree");
        assert_eq!(cb_node.name(), Some(chk_text.logical()));
        assert_eq!(cb_node.description(), Some(desc));
        assert!(!contains_presentation_forms(
            cb_node.name().unwrap_or_default()
        ));
        assert!(!contains_presentation_forms(
            cb_node.description().unwrap_or_default()
        ));
    }
}
