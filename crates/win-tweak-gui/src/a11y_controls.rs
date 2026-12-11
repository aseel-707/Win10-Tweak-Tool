//! Shared accessible GUI control helpers for `win-tweak-gui`.
//!
//! Centralizes persistent bilingual labeling, programmatic AccessKit naming
//! (using unshaped logical Arabic so screen readers pronounce natural words
//! instead of reversed presentation glyphs), and WCAG 2.2 minimum target sizes.

use crate::{tr_text, AppLang};
use eframe::egui;

/// Minimum hit-target size required by WCAG 2.2 SC 2.5.8 Target Size (Minimum).
pub const MIN_TARGET_SIZE: egui::Vec2 = egui::vec2(24.0, 24.0);

/// Selects and shapes visible text for the active UI language.
///
/// Raw Arabic strings are passed through `tr_text` once so `shape_arabic`
/// connects cursive letters and reorders BiDi runs for `egui`.
pub fn visible_label(lang: AppLang, ar: &str, en: &str) -> String {
    tr_text(lang, ar, en)
}

/// Selects unshaped logical text for assistive technologies (`widget_info`).
///
/// Screen readers such as Windows Narrator and NVDA expect logical Unicode
/// character order rather than visually reversed Arabic Presentation Forms.
pub fn accessible_label<'a>(lang: AppLang, ar: &'a str, en: &'a str) -> &'a str {
    match lang {
        AppLang::Arabic => ar,
        AppLang::English => en,
    }
}

/// Renders a `ComboBox` with a persistent bilingual visible label and
/// programmatic AccessKit name + selected value (using unshaped logical Arabic
/// for both the label and combo box nodes).
pub fn labeled_combo_box<R>(
    ui: &mut egui::Ui,
    lang: AppLang,
    label_ar: &str,
    label_en: &str,
    selected_text: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let visible = visible_label(lang, label_ar, label_en);
    let a11y_name = accessible_label(lang, label_ar, label_en);

    ui.horizontal(|ui| {
        let combo = egui::ComboBox::from_id_salt(a11y_name)
            .selected_text(selected_text)
            .show_ui(ui, add_contents);

        let label_response = ui.label(visible);
        label_response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Label, ui.is_enabled(), a11y_name)
        });

        let response = combo.response.labelled_by(label_response.id);
        response.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(
                egui::WidgetType::ComboBox,
                ui.is_enabled(),
                a11y_name,
            );
            info.current_text_value = Some(selected_text.to_string());
            info
        });

        egui::InnerResponse {
            inner: combo.inner,
            response,
        }
    })
    .inner
}

/// Renders a single-line search `TextEdit` paired with a persistent adjacent
/// `ui.label` linked via `labelled_by`, preserving `hint_text` as supplemental
/// guidance.
#[allow(clippy::too_many_arguments)]
pub fn labeled_search_input(
    ui: &mut egui::Ui,
    lang: AppLang,
    query: &mut String,
    label_ar: &str,
    label_en: &str,
    hint_ar: &str,
    hint_en: &str,
    desired_width: f32,
) -> egui::Response {
    let visible = visible_label(lang, label_ar, label_en);
    let a11y_label = accessible_label(lang, label_ar, label_en);
    let hint = visible_label(lang, hint_ar, hint_en);

    let label_response = ui.label(visible);
    label_response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, ui.is_enabled(), a11y_label)
    });

    let response = ui
        .add(
            egui::TextEdit::singleline(query)
                .hint_text(hint)
                .desired_width(desired_width),
        )
        .labelled_by(label_response.id);
    crate::a11y::set_accessible_name(ui.ctx(), response.id, a11y_label);
    response
}

/// Renders an action button with explicit bilingual visible context and a
/// localized programmatic accessible name via `widget_info`.
pub fn labeled_action_button(
    ui: &mut egui::Ui,
    lang: AppLang,
    visible_ar: &str,
    visible_en: &str,
    accessible_ar: &str,
    accessible_en: &str,
) -> egui::Response {
    let visible = visible_label(lang, visible_ar, visible_en);
    let a11y_name = accessible_label(lang, accessible_ar, accessible_en);

    let response = ui.button(visible);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), a11y_name)
    });

    response
}

/// Renders an icon-only button that enforces at least a 24x24 logical pixel
/// hit target (`MIN_TARGET_SIZE`), exposes a localized accessible name via
/// `widget_info`, and provides a localized hover tooltip.
pub fn min_target_icon_button(
    ui: &mut egui::Ui,
    lang: AppLang,
    icon: &str,
    accessible_ar: &str,
    accessible_en: &str,
) -> egui::Response {
    let a11y_name = accessible_label(lang, accessible_ar, accessible_en);
    let tooltip = visible_label(lang, accessible_ar, accessible_en);

    let response = ui.add(egui::Button::new(icon).min_size(MIN_TARGET_SIZE));
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), a11y_name)
    });

    response.on_hover_text(tooltip)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_presentation_forms(s: &str) -> bool {
        s.chars().any(|c| ('\u{FE70}'..='\u{FEFF}').contains(&c))
    }

    #[test]
    fn test_bilingual_visible_and_accessible_labels() {
        // English returns raw English for both visible and accessible text
        assert_eq!(visible_label(AppLang::English, "المظهر", "Theme"), "Theme");
        assert_eq!(
            accessible_label(AppLang::English, "المظهر", "Theme"),
            "Theme"
        );

        // Arabic shapes visible text once, but keeps accessible text in logical unshaped order
        let vis_ar = visible_label(AppLang::Arabic, "المظهر", "Theme");
        let a11y_ar = accessible_label(AppLang::Arabic, "المظهر", "Theme");
        assert!(
            has_presentation_forms(&vis_ar),
            "Visible Arabic label must be shaped for egui"
        );
        assert_eq!(a11y_ar, "المظهر");
        assert!(
            !has_presentation_forms(a11y_ar),
            "Accessible Arabic label must remain unshaped logical text"
        );
    }

    #[test]
    fn test_min_target_icon_button_meets_24x24_and_sets_accessible_name() {
        use egui::accesskit::Role;

        for (lang, expected_name) in [
            (AppLang::English, "Clear search"),
            (AppLang::Arabic, "مسح البحث"),
        ] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let mut btn_rect = egui::Rect::NOTHING;

            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let resp =
                        min_target_icon_button(ui, lang, "✖", "مسح البحث", "Clear search");
                    btn_rect = resp.rect;
                });
            });

            assert!(
                btn_rect.width() >= MIN_TARGET_SIZE.x,
                "Expected width >= 24.0 for {:?}, got {}",
                lang,
                btn_rect.width()
            );
            assert!(
                btn_rect.height() >= MIN_TARGET_SIZE.y,
                "Expected height >= 24.0 for {:?}, got {}",
                lang,
                btn_rect.height()
            );

            let update = out
                .platform_output
                .accesskit_update
                .expect("AccessKit update must be emitted");
            let (_, node) = update
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Role::Button && n.name() == Some(expected_name))
                .expect("Clear button node with localized accessible name must exist in AccessKit tree");
            assert_eq!(node.name(), Some(expected_name));
            assert!(!has_presentation_forms(node.name().unwrap_or_default()));
        }
    }

    #[test]
    fn test_labeled_combo_box_exposes_label_and_selected_value() {
        use egui::accesskit::Role;

        for (lang, expected_name) in [(AppLang::English, "Theme"), (AppLang::Arabic, "المظهر")] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    labeled_combo_box(ui, lang, "المظهر", "Theme", "Dark Obsidian", |_| {});
                });
            });

            let update = out
                .platform_output
                .accesskit_update
                .expect("AccessKit update must be emitted");
            let (_, node) = update
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Role::ComboBox)
                .expect("ComboBox node must exist in AccessKit tree");
            assert_eq!(node.name(), Some(expected_name));
            assert_eq!(node.value(), Some("Dark Obsidian"));
            assert!(!has_presentation_forms(node.name().unwrap_or_default()));
        }
    }

    #[test]
    fn test_labeled_search_input_binds_persistent_label_via_labelled_by() {
        use egui::accesskit::Role;

        for (lang, expected_label) in [(AppLang::English, "Search:"), (AppLang::Arabic, "البحث:")] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let mut query = "telemetry".to_string();

            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    labeled_search_input(
                        ui,
                        lang,
                        &mut query,
                        "البحث:",
                        "Search:",
                        "🔍 ابحث في التعديلات...",
                        "🔍 Search tweaks...",
                        220.0,
                    );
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
                .expect("Search TextInput node must exist in AccessKit tree");
            let labelled_by = edit_node.labelled_by();
            assert!(
                !labelled_by.is_empty(),
                "Search TextEdit must be linked to its persistent label via labelled_by"
            );

            let label_id = labelled_by[0];
            let (_, label_node) = update
                .nodes
                .iter()
                .find(|(id, _)| *id == label_id)
                .expect("Referenced label node must exist in AccessKit tree");
            assert_eq!(label_node.role(), Role::Label);
            assert_eq!(label_node.name(), Some(expected_label));
            assert!(!has_presentation_forms(label_node.name().unwrap_or_default()));
        }
    }

    #[test]
    fn test_labeled_action_button_exposes_explicit_language_context() {
        use egui::accesskit::Role;

        for (lang, expected_name) in [
            (AppLang::English, "Switch language to Arabic"),
            (AppLang::Arabic, "تبديل اللغة إلى الإنجليزية (English)"),
        ] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    labeled_action_button(
                        ui,
                        lang,
                        "اللغة: English",
                        "Language: Arabic",
                        "تبديل اللغة إلى الإنجليزية (English)",
                        "Switch language to Arabic",
                    );
                });
            });

            let update = out
                .platform_output
                .accesskit_update
                .expect("AccessKit update must be emitted");
            let (_, node) = update
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Role::Button)
                .expect("Action button node must exist in AccessKit tree");
            assert_eq!(node.name(), Some(expected_name));
            assert!(!has_presentation_forms(node.name().unwrap_or_default()));
        }
    }
}
