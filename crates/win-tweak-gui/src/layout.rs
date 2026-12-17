//! Reusable directional (LTR / RTL) layout helpers for `egui` 0.29.
//!
//! Provides direction-aware wrappers for side panels, split header rows,
//! start-edge margins, RTL checkboxes, trailing control rows, and
//! master-detail panes so Arabic mode mirrors cleanly while English mode
//! preserves its existing left-to-right geometry and focus order.

use eframe::egui;
use eframe::egui::NumExt as _;

const RTL_STATE_KEY: &str = "win_tweak_gui_layout_rtl";

/// Stores the active layout direction in `egui::Context` temporary memory so
/// shared widget helpers (such as `localized_checkbox_with_description`) can
/// adapt automatically on the next frame during live language switching.
pub fn set_rtl(ctx: &egui::Context, rtl: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(RTL_STATE_KEY), rtl));
}

/// Returns `true` when the active UI context is configured for right-to-left layout.
pub fn is_rtl(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::new(RTL_STATE_KEY)))
        .unwrap_or(false)
}

/// Creates an `egui::SidePanel` docked to the right window edge in RTL mode
/// and to the left window edge in LTR mode.
pub fn side_panel(id: impl Into<egui::Id>, rtl: bool) -> egui::SidePanel {
    if rtl {
        egui::SidePanel::right(id)
    } else {
        egui::SidePanel::left(id)
    }
}

/// Returns an inner margin that indents from the reading start edge:
/// right-side margin in RTL mode and left-side margin in LTR mode.
pub fn start_indent_margin(indent: f32, rtl: bool) -> egui::Margin {
    if rtl {
        egui::Margin {
            left: 0.0,
            right: indent,
            top: 0.0,
            bottom: 0.0,
        }
    } else {
        egui::Margin {
            left: indent,
            right: 0.0,
            top: 0.0,
            bottom: 0.0,
        }
    }
}

/// Direction-aware single-row horizontal container (left-to-right in LTR,
/// right-to-left in RTL) using `egui`'s standard single-row sizing.
pub fn horizontal_dir<R>(
    ui: &mut egui::Ui,
    rtl: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    if !rtl {
        return ui.horizontal(add_contents);
    }
    let initial_size = egui::vec2(
        ui.available_size_before_wrap().x,
        ui.spacing().interact_size.y,
    );
    ui.allocate_ui_with_layout(
        initial_size,
        egui::Layout::right_to_left(egui::Align::Center),
        add_contents,
    )
}

/// Direction-aware wrapping horizontal container (left-to-right in LTR,
/// right-to-left with wrapping in RTL).
pub fn horizontal_wrapped_dir<R>(
    ui: &mut egui::Ui,
    rtl: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    if !rtl {
        return ui.horizontal_wrapped(add_contents);
    }
    let initial_size = egui::vec2(
        ui.available_size_before_wrap().x,
        ui.spacing().interact_size.y,
    );
    ui.allocate_ui_with_layout(
        initial_size,
        egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
        add_contents,
    )
}

/// Places trailing controls against the trailing edge of the current row:
/// right edge in LTR mode (`Layout::right_to_left`) and left edge in RTL mode
/// (`Layout::left_to_right`).
pub fn trailing_controls_row<R>(
    ui: &mut egui::Ui,
    rtl: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let layout = if rtl {
        egui::Layout::left_to_right(egui::Align::Center)
    } else {
        egui::Layout::right_to_left(egui::Align::Center)
    };
    ui.with_layout(layout, add_contents)
}

/// Aligns primary content at the start edge and secondary controls at the trailing
/// edge on a single row while submitting widgets strictly in reading/focus order:
/// - LTR (`rtl == false`): primary on the left, secondary on the right (WCAG 2.2 SC 2.4.3).
/// - RTL (`rtl == true`): primary on the right, secondary on the left (Arabic reading order).
pub fn split_header_row(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    rtl: bool,
    add_primary: impl FnOnce(&mut egui::Ui),
    add_secondary: impl FnOnce(&mut egui::Ui),
) {
    let scale_pct = (ui.ctx().pixels_per_point() * 100.0).round() as u32;
    let width_id =
        ui.make_persistent_id(id_salt)
            .with(("split_header_row_secondary_w", rtl, scale_pct));
    let prev_secondary_width: Option<f32> = ui.ctx().data(|d| d.get_temp(width_id));

    horizontal_dir(ui, rtl, |ui| {
        add_primary(ui);

        if let Some(secondary_w) = prev_secondary_width {
            let gap = (ui.available_width() - secondary_w).max(0.0);
            if gap > 0.0 {
                ui.add_space(gap);
            }
        }

        let secondary_resp = horizontal_dir(ui, rtl, |ui| {
            add_secondary(ui);
            ui.min_rect().width()
        });
        let measured_w = secondary_resp.inner.max(0.0);
        if prev_secondary_width.is_none() {
            ui.ctx().data_mut(|d| d.insert_temp(width_id, measured_w));
            ui.ctx()
                .request_discard("split_header_row initial measurement");
        } else if prev_secondary_width.is_some_and(|prev| (prev - measured_w).abs() > 0.5) {
            ui.ctx().data_mut(|d| d.insert_temp(width_id, measured_w));
            ui.ctx().request_discard("split_header_row width changed");
        }
    });
}

/// Renders a two-pane master-detail horizontal layout on wide viewports:
/// - LTR (`rtl == false`): master pane on the left, detail pane on the right.
/// - RTL (`rtl == true`): master pane on the right, detail pane on the left.
pub fn master_detail_panes(
    ui: &mut egui::Ui,
    rtl: bool,
    master_width: f32,
    detail_width: f32,
    gap: f32,
    add_master: impl FnOnce(&mut egui::Ui),
    add_detail: impl FnOnce(&mut egui::Ui),
) {
    if !rtl {
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(master_width, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                add_master,
            );
            ui.add_space(gap);
            ui.allocate_ui_with_layout(
                egui::vec2(detail_width, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                add_detail,
            );
        });
    } else {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(master_width, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                add_master,
            );
            ui.add_space(gap);
            ui.allocate_ui_with_layout(
                egui::vec2(detail_width, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                add_detail,
            );
        });
    }
}

/// Single-widget RTL checkbox that renders the checkbox indicator on the right
/// edge and the label text to its left, preserving a single focus stop and
/// native `WidgetType::Checkbox` semantics.
struct RtlCheckbox<'a> {
    checked: &'a mut bool,
    text: egui::WidgetText,
}

impl<'a> RtlCheckbox<'a> {
    fn new(checked: &'a mut bool, text: impl Into<egui::WidgetText>) -> Self {
        Self {
            checked,
            text: text.into(),
        }
    }
}

impl egui::Widget for RtlCheckbox<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let RtlCheckbox { checked, text } = self;

        let spacing = ui.spacing();
        let icon_width = spacing.icon_width;
        let icon_width_inner = spacing.icon_width_inner;
        let icon_spacing = spacing.icon_spacing;
        let interact_size = spacing.interact_size;

        let (galley, mut desired_size) = if text.is_empty() {
            (None, egui::vec2(icon_width, 0.0))
        } else {
            let total_extra = egui::vec2(icon_width + icon_spacing, 0.0);
            let wrap_width = (ui.available_width() - total_extra.x).max(0.0);
            let galley = text.into_galley(ui, None, wrap_width, egui::TextStyle::Button);
            let mut desired_size = total_extra + galley.size();
            desired_size = desired_size.at_least(interact_size);
            (Some(galley), desired_size)
        };

        desired_size = desired_size.at_least(egui::Vec2::splat(interact_size.y));
        desired_size.y = desired_size.y.max(icon_width);
        let (rect, mut response) = ui.allocate_exact_size(desired_size, egui::Sense::click());

        if response.clicked() {
            *checked = !*checked;
            response.mark_changed();
        }

        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Checkbox,
                ui.is_enabled(),
                *checked,
                galley.as_ref().map_or("", |g| g.text()),
            )
        });

        if ui.is_rect_visible(rect) {
            let visuals = ui.style().interact(&response);

            let big_icon_rect = egui::Rect::from_center_size(
                egui::pos2(rect.max.x - 0.5 * icon_width, rect.center().y),
                egui::Vec2::splat(icon_width),
            );
            let small_icon_rect = egui::Rect::from_center_size(
                big_icon_rect.center(),
                egui::Vec2::splat(icon_width_inner),
            );

            ui.painter().add(egui::epaint::RectShape::new(
                big_icon_rect.expand(visuals.expansion),
                visuals.rounding,
                visuals.bg_fill,
                visuals.bg_stroke,
            ));

            if *checked {
                ui.painter().add(egui::Shape::line(
                    vec![
                        egui::pos2(small_icon_rect.left(), small_icon_rect.center().y),
                        egui::pos2(small_icon_rect.center().x, small_icon_rect.bottom()),
                        egui::pos2(small_icon_rect.right(), small_icon_rect.top()),
                    ],
                    visuals.fg_stroke,
                ));
            }

            if let Some(galley) = galley {
                let text_x =
                    (rect.max.x - icon_width - icon_spacing - galley.size().x).max(rect.min.x);
                let text_pos = egui::pos2(text_x, rect.center().y - 0.5 * galley.size().y);
                ui.painter().galley(text_pos, galley, visuals.text_color());
            }
        }

        response
    }
}

/// Renders an optionally enabled checkbox in the active reading direction:
/// - LTR (`rtl == false`): checkbox square on the left of the label.
/// - RTL (`rtl == true`): checkbox square on the right of the label.
pub fn directional_checkbox(
    ui: &mut egui::Ui,
    enabled: bool,
    checked: &mut bool,
    text: &str,
    rtl: bool,
) -> egui::Response {
    if !rtl {
        if enabled {
            ui.checkbox(checked, text)
        } else {
            ui.add_enabled(false, egui::Checkbox::new(checked, text))
        }
    } else if enabled {
        ui.add(RtlCheckbox::new(checked, text))
    } else {
        ui.add_enabled(false, RtlCheckbox::new(checked, text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_text_and_rect_shapes(
        shape: &egui::Shape,
        texts: &mut Vec<egui::Rect>,
        rects: &mut Vec<egui::Rect>,
    ) {
        match shape {
            egui::Shape::Text(ts) => texts.push(ts.visual_bounding_rect()),
            egui::Shape::Rect(rs) => rects.push(rs.rect),
            egui::Shape::Vec(v) => {
                for s in v {
                    collect_text_and_rect_shapes(s, texts, rects);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn test_start_indent_margin_mirrors_by_direction() {
        let ltr = start_indent_margin(22.0, false);
        assert_eq!(ltr.left, 22.0);
        assert_eq!(ltr.right, 0.0);

        let rtl = start_indent_margin(22.0, true);
        assert_eq!(rtl.left, 0.0);
        assert_eq!(rtl.right, 22.0);
    }

    #[test]
    fn test_side_panel_docks_left_in_ltr_and_right_in_rtl() {
        let ctx = egui::Context::default();
        let size = egui::vec2(1024.0, 768.0);
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        let mut ltr_rect = egui::Rect::NOTHING;
        let _ = ctx.run(raw_input.clone(), |ctx| {
            ltr_rect = side_panel("test_tabs_panel", false)
                .default_width(235.0)
                .show(ctx, |ui| {
                    ui.label("Sidebar");
                })
                .response
                .rect;
            egui::CentralPanel::default().show(ctx, |_| {});
        });
        assert!(
            ltr_rect.min.x <= 1.0 && ltr_rect.max.x <= 260.0,
            "LTR side panel should dock to left edge, got {:?}",
            ltr_rect
        );

        let mut rtl_rect = egui::Rect::NOTHING;
        let _ = ctx.run(raw_input, |ctx| {
            rtl_rect = side_panel("test_tabs_panel", true)
                .default_width(235.0)
                .show(ctx, |ui| {
                    ui.label("Sidebar");
                })
                .response
                .rect;
            egui::CentralPanel::default().show(ctx, |_| {});
        });
        assert!(
            rtl_rect.max.x >= size.x - 1.0 && rtl_rect.min.x >= size.x - 260.0,
            "RTL side panel should dock to right edge, got {:?}",
            rtl_rect
        );
    }

    #[test]
    fn test_split_header_row_mirrors_primary_and_secondary_regions() {
        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1024.0, 400.0),
            )),
            ..Default::default()
        };

        // LTR: primary on left, secondary on right
        let mut ltr_primary = egui::Rect::NOTHING;
        let mut ltr_secondary = egui::Rect::NOTHING;
        let _ = ctx.run(raw_input.clone(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                split_header_row(
                    ui,
                    "split_test_row",
                    false,
                    |ui| {
                        ltr_primary = ui.button("Primary").rect;
                    },
                    |ui| {
                        ltr_secondary = ui.button("Secondary").rect;
                    },
                );
            });
        });
        assert!(
            ltr_primary.max.x < ltr_secondary.min.x,
            "LTR primary ({:?}) must sit to the left of secondary ({:?})",
            ltr_primary,
            ltr_secondary
        );

        // RTL: primary on right, secondary on left
        let mut rtl_primary = egui::Rect::NOTHING;
        let mut rtl_secondary = egui::Rect::NOTHING;
        let _ = ctx.run(raw_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                split_header_row(
                    ui,
                    "split_test_row",
                    true,
                    |ui| {
                        rtl_primary = ui.button("Primary").rect;
                    },
                    |ui| {
                        rtl_secondary = ui.button("Secondary").rect;
                    },
                );
            });
        });
        assert!(
            rtl_primary.min.x > rtl_secondary.max.x,
            "RTL primary ({:?}) must sit to the right of secondary ({:?})",
            rtl_primary,
            rtl_secondary
        );
    }

    #[test]
    fn test_directional_checkbox_places_box_right_of_label_in_rtl() {
        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 200.0),
            )),
            ..Default::default()
        };

        let mut checked = true;
        let out = ctx.run(raw_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                horizontal_dir(ui, true, |ui| {
                    directional_checkbox(ui, true, &mut checked, "RTL Checkbox Label", true);
                });
            });
        });

        let mut text_rects = Vec::new();
        let mut box_rects = Vec::new();
        for clipped in &out.shapes {
            collect_text_and_rect_shapes(&clipped.shape, &mut text_rects, &mut box_rects);
        }

        let text_rect = text_rects
            .first()
            .copied()
            .expect("Checkbox label text must be painted");
        let icon_rect = box_rects
            .iter()
            .copied()
            .find(|r| r.width() <= 24.0 && r.height() <= 24.0)
            .expect("Checkbox indicator square must be painted");

        assert!(
            icon_rect.min.x >= text_rect.max.x - 1.0,
            "RTL checkbox square ({:?}) must sit to the right of its text ({:?})",
            icon_rect,
            text_rect
        );
    }

    #[test]
    fn test_master_detail_panes_swap_horizontally_in_rtl() {
        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1024.0, 500.0),
            )),
            ..Default::default()
        };

        let mut ltr_master = egui::Rect::NOTHING;
        let mut ltr_detail = egui::Rect::NOTHING;
        let _ = ctx.run(raw_input.clone(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                master_detail_panes(
                    ui,
                    false,
                    300.0,
                    600.0,
                    8.0,
                    |ui| {
                        ltr_master = ui.button("Master").rect;
                    },
                    |ui| {
                        ltr_detail = ui.button("Detail").rect;
                    },
                );
            });
        });
        assert!(
            ltr_master.min.x < ltr_detail.min.x,
            "LTR master ({:?}) must sit to the left of detail ({:?})",
            ltr_master,
            ltr_detail
        );

        let mut rtl_master = egui::Rect::NOTHING;
        let mut rtl_detail = egui::Rect::NOTHING;
        let _ = ctx.run(raw_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                master_detail_panes(
                    ui,
                    true,
                    300.0,
                    600.0,
                    8.0,
                    |ui| {
                        rtl_master = ui.button("Master").rect;
                    },
                    |ui| {
                        rtl_detail = ui.button("Detail").rect;
                    },
                );
            });
        });
        assert!(
            rtl_master.min.x > rtl_detail.max.x,
            "RTL master ({:?}) must sit to the right of detail ({:?})",
            rtl_master,
            rtl_detail
        );
    }
}
