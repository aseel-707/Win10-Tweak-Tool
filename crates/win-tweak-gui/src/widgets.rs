//! Shared accessible widget helpers that separate visually shaped Arabic glyphs
//! from logical Unicode strings for AccessKit and clipboard operations.

use eframe::egui;

use crate::bidi::LocalizedText;
use crate::icons::{inline_icon, paint_icon, VectorIcon};

/// Sets the BCP-47 language tag (e.g. `"ar"` or `"en"`) on the root AccessKit node
/// and synchronizes the active layout direction in `egui::Context`.
pub fn set_root_language(ctx: &egui::Context, language: &str) {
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

    let logical_for_menu = logical.to_owned();
    response.context_menu(|ui| {
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(logical_for_menu.clone());
            ui.close_menu();
        }
    });
}

/// Renders a button displaying `text.visual` while exposing `text.logical`
/// to AccessKit and clipboard actions.
pub fn localized_button(ui: &mut egui::Ui, text: &LocalizedText) -> egui::Response {
    localized_button_styled(ui, text, true, |rt| rt)
}

/// Renders a styled, optionally enabled button displaying `text.visual` while
/// exposing `text.logical` to AccessKit and clipboard actions.
pub fn localized_button_styled(
    ui: &mut egui::Ui,
    text: &LocalizedText,
    enabled: bool,
    style: impl FnOnce(egui::RichText) -> egui::RichText,
) -> egui::Response {
    let rich = style(egui::RichText::new(text.visual()));
    let response = if enabled {
        ui.add(egui::Button::new(rich))
    } else {
        ui.add_enabled(false, egui::Button::new(rich))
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
    let response = crate::layout::directional_checkbox(ui, enabled, checked, text.visual(), rtl);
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

/// Renders a category navigation tab with `Role::Tab`, explicit `selected` state,
/// `text.visual` for rendering, and `text.logical` for AccessKit and clipboard copy.
pub fn localized_tab(ui: &mut egui::Ui, selected: bool, text: &LocalizedText) -> egui::Response {
    let response = ui.selectable_label(selected, text.visual());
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

/// Renders a category navigation tab with a theme-colored vector icon, `Role::Tab`,
/// explicit `selected` state, `text.visual` for rendering, and `text.logical` for AccessKit.
pub fn localized_tab_with_icon(
    ui: &mut egui::Ui,
    selected: bool,
    icon: VectorIcon,
    is_rtl: bool,
    text: &LocalizedText,
) -> egui::Response {
    let button_padding = ui.spacing().button_padding;
    let icon_size = 14.0_f32;
    let icon_gap = 6.0_f32;
    let wrap_width =
        (ui.available_width() - button_padding.x * 2.0 - icon_size - icon_gap).max(40.0);
    let widget_text = egui::WidgetText::from(text.visual());
    let galley = widget_text.into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        wrap_width,
        egui::TextStyle::Button,
    );

    let desired_size = egui::vec2(
        galley.size().x + icon_size + icon_gap + button_padding.x * 2.0,
        galley.size().y.max(icon_size) + button_padding.y * 2.0,
    )
    .max(MIN_TARGET_SIZE);

    let (rect, response) = ui.allocate_exact_size(desired_size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        let fill = if selected || response.hovered() || response.has_focus() {
            visuals.bg_fill
        } else {
            egui::Color32::TRANSPARENT
        };
        let stroke = if response.has_focus() {
            ui.visuals().selection.stroke
        } else if selected || response.hovered() {
            visuals.bg_stroke
        } else {
            egui::Stroke::NONE
        };
        ui.painter().rect(rect, visuals.rounding, fill, stroke);

        let fg_color = visuals.text_color();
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
        ui.painter()
            .rect(rect, visuals.rounding, visuals.weak_bg_fill, stroke);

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
    style: impl FnOnce(egui::RichText) -> egui::RichText,
) -> egui::Response {
    ui.horizontal(|ui| {
        if is_rtl {
            let r = localized_label_styled(ui, text, wrap, style);
            inline_icon(ui, icon, icon_size, icon_color);
            r
        } else {
            inline_icon(ui, icon, icon_size, icon_color);
            localized_label_styled(ui, text, wrap, style)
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
    let response = ui.selectable_label(selected, text.visual());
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

/// Renders a heading label displaying `text.visual` with logical AccessKit/clipboard text.
pub fn localized_heading(ui: &mut egui::Ui, text: &LocalizedText) -> egui::Response {
    localized_label_styled(ui, text, false, |rt| rt.heading())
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

/// Renders a wrapped label displaying `text.visual` with logical AccessKit/clipboard text.
pub fn localized_wrapped_label(ui: &mut egui::Ui, text: &LocalizedText) -> egui::Response {
    localized_label_styled(ui, text, true, |rt| rt)
}

/// Minimum hit-target size required by WCAG 2.2 SC 2.5.8 Target Size (Minimum).
pub const MIN_TARGET_SIZE: egui::Vec2 = egui::vec2(24.0, 24.0);

/// Renders an icon button enforcing at least a 24x24 logical pixel hit target
/// (`MIN_TARGET_SIZE`) while exposing `text.logical` to AccessKit and clipboard actions.
pub fn localized_icon_button(ui: &mut egui::Ui, text: &LocalizedText) -> egui::Response {
    let response = ui.add(egui::Button::new(text.visual()).min_size(MIN_TARGET_SIZE));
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
    selected_text: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    ui.horizontal(|ui| {
        let label_response = localized_label(ui, label);
        let combo = egui::ComboBox::from_id_salt(id_salt)
            .selected_text(selected_text)
            .show_ui(ui, add_contents);

        let response = combo.response.labelled_by(label_response.id);
        let logical = label.logical();
        response.widget_info(|| {
            let mut info =
                egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, ui.is_enabled(), logical);
            info.current_text_value = Some(selected_text.to_owned());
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

/// Renders a single-line text input whose visual hint uses `hint.visual` and whose
/// AccessKit accessible name uses `hint.logical`.
pub fn localized_text_edit_singleline(
    ui: &mut egui::Ui,
    value: &mut String,
    hint: &LocalizedText,
    desired_width: f32,
) -> egui::Response {
    let response = ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint.visual())
            .desired_width(desired_width),
    );
    crate::a11y::set_accessible_name(ui.ctx(), response.id, hint.logical());
    response
}

/// Renders a single-line text input paired with a persistent visible bilingual label
/// linked via `labelled_by`, keeping `hint` as supplemental guidance.
pub fn localized_labeled_text_edit_singleline(
    ui: &mut egui::Ui,
    value: &mut String,
    label: &LocalizedText,
    hint: &LocalizedText,
    desired_width: f32,
) -> egui::Response {
    let label_response = localized_label(ui, label);
    let response = ui
        .add(
            egui::TextEdit::singleline(value)
                .hint_text(hint.visual())
                .desired_width(desired_width),
        )
        .labelled_by(label_response.id);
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

        for (label, expected_name) in [
            (LocalizedText::plain("Theme:"), "Theme:"),
            (LocalizedText::shaped("المظهر:"), "المظهر:"),
        ] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    localized_labeled_combo_box(
                        ui,
                        "test_theme_selector",
                        &label,
                        "Dark Obsidian",
                        |_| {},
                    );
                });
            });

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
            assert_eq!(combo_node.value(), Some("Dark Obsidian"));
            assert!(
                !combo_node.labelled_by().is_empty(),
                "ComboBox must reference its persistent visible label via labelled_by"
            );
            assert!(!contains_presentation_forms(
                combo_node.name().unwrap_or_default()
            ));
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
