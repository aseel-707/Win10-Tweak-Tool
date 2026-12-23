//! Reusable AccessKit accessibility helpers for Win-Tweak-GUI.
//!
//! Separates visual presentation (such as shaped/reordered Arabic text for `egui`)
//! from semantic screen reader metadata (landmarks, tab roles, grouped tweak cards,
//! logical unshaped Arabic names, and deduplicated polite/assertive live regions).

use std::hash::Hash;

use eframe::egui;
use eframe::egui::accesskit::{Live, Rect as AccessRect, Role};

/// Converts an `egui::Rect` to an `accesskit::Rect`.
#[inline]
fn to_accesskit_rect(rect: egui::Rect) -> AccessRect {
    AccessRect {
        x0: rect.min.x.into(),
        y0: rect.min.y.into(),
        x1: rect.max.x.into(),
        y1: rect.max.y.into(),
    }
}

/// Returns `true` if `text` contains Arabic Presentation Forms (A or B), which are
/// produced by visual reshaping and must never appear in AccessKit semantic names.
pub fn contains_arabic_presentation_forms(text: &str) -> bool {
    text.chars()
        .any(|c| ('\u{FB50}'..='\u{FDFF}').contains(&c) || ('\u{FE70}'..='\u{FEFF}').contains(&c))
}

/// Overrides the AccessKit semantic `name` of an existing widget node with logical text.
#[inline]
pub(crate) fn set_accessible_name(
    ctx: &egui::Context,
    id: egui::Id,
    logical_name: impl Into<String>,
) {
    ctx.accesskit_node_builder(id, |builder| {
        builder.set_name(logical_name.into());
    });
}

/// Wraps a UI region in a semantic AccessKit container/landmark node (e.g. `Role::Banner`,
/// `Role::Navigation`, `Role::TabList`, `Role::Main`, `Role::Toolbar`).
///
/// All widgets rendered inside `add_contents` are automatically parented under this node
/// in logical reading order via `Context::with_accessibility_parent`.
pub(crate) fn landmark_region<R>(
    ui: &mut egui::Ui,
    id_salt: impl Hash,
    role: Role,
    logical_name: impl Into<String>,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let id = ui.make_persistent_id(id_salt);
    let ctx = ui.ctx().clone();
    // Ensure the container node exists before pushing it onto the accessibility parent stack.
    let a11y_enabled = ctx
        .accesskit_node_builder(id, |builder| {
            builder.set_role(role);
            builder.set_name(logical_name.into());
            if role == Role::Dialog {
                builder.set_modal();
            }
        })
        .is_some();

    if !a11y_enabled {
        return add_contents(ui);
    }

    let before_rect = ui.min_rect();
    // Scope child ids to this node: `egui` numbers widgets by position, so without a scope a
    // widget id could migrate to another accessibility parent and crash `accesskit_consumer`.
    let result = ctx.with_accessibility_parent(id, || ui.push_id(id, add_contents).inner);
    let raw_bounds = ui.min_rect().union(before_rect);
    let clipped = raw_bounds.intersect(ui.clip_rect());
    let bounds = if clipped.is_positive() {
        clipped
    } else {
        raw_bounds
    };

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_bounds(to_accesskit_rect(bounds));
    });

    result
}

/// Wraps a modal dialog body in a semantic AccessKit `Role::Dialog` container with
/// `is_modal() == true` and a logical unshaped accessible name.
pub(crate) fn dialog_region<R>(
    ui: &mut egui::Ui,
    id_salt: impl Hash,
    logical_name: impl Into<String>,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    landmark_region(ui, id_salt, Role::Dialog, logical_name, add_contents)
}

/// Renders a tweak card inside an elevated themed card frame wrapped in a semantic
/// AccessKit `Role::Group` node so screen readers expose the checkbox and its metadata
/// badges as one cohesive unit (WCAG 1.3.1 / ARIA17).
pub(crate) fn tweak_card_group<R>(
    ui: &mut egui::Ui,
    id_salt: impl Hash,
    group_name: impl Into<String>,
    palette: &crate::theme::ThemePalette,
    state: crate::theme::CardVisualState,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let id = ui.make_persistent_id(id_salt);
    let ctx = ui.ctx().clone();
    let a11y_enabled = ctx
        .accesskit_node_builder(id, |builder| {
            builder.set_role(Role::Group);
            builder.set_name(group_name.into());
        })
        .is_some();

    let frame = palette.card_frame_for_state(ui.style(), state);
    let show_card = |ui: &mut egui::Ui| {
        frame.show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.push_id(id, add_contents).inner
        })
    };
    if !a11y_enabled {
        return show_card(ui);
    }
    let frame_resp = ctx.with_accessibility_parent(id, || show_card(ui));

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_bounds(to_accesskit_rect(frame_resp.response.rect));
    });

    frame_resp
}

/// Tracks the last announced status message and error severity with a monotonic revision
/// counter so repeated 50 ms busy repaints or 3 s idle repaints do not cause duplicate
/// live-region announcements.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StatusLiveState {
    revision: u64,
    last_message: String,
    last_is_error: bool,
}

impl StatusLiveState {
    /// Creates a new tracker initialized with the initial status message (revision 1).
    pub(crate) fn new(initial_message: impl Into<String>, is_error: bool) -> Self {
        Self {
            revision: 1,
            last_message: initial_message.into(),
            last_is_error: is_error,
        }
    }

    /// Synchronizes the tracker with the current status message and error flag.
    ///
    /// Returns `true` and increments `revision` only when either the message text
    /// or severity actually changed.
    pub(crate) fn sync(&mut self, message: &str, is_error: bool) -> bool {
        if self.revision == 0 || self.last_message != message || self.last_is_error != is_error {
            self.revision = self.revision.saturating_add(1);
            self.last_message.clear();
            self.last_message.push_str(message);
            self.last_is_error = is_error;
            true
        } else {
            false
        }
    }

    /// Monotonic revision counter that increments strictly once per status change.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Returns the last tracked raw logical status message.
    pub(crate) fn last_message(&self) -> &str {
        &self.last_message
    }
}

/// Renders the bottom status message strip with a stable AccessKit live region:
/// - Normal updates expose `Role::Status` with `Live::Polite` (WCAG 4.1.3 / ARIA22).
/// - Errors expose `Role::Alert` with `Live::Assertive` (WCAG 4.1.3 / ARIA19).
///
/// Uses `state` to deduplicate updates across 50 ms busy repaints and keeps the AccessKit
/// node ID and raw logical `name` stable so screen readers announce exactly once per change.
/// Measures and wraps Arabic status messages using `egui::Fonts` with LTR re-wrapping disabled.
#[allow(clippy::too_many_arguments)]
pub(crate) fn accessible_status_region(
    ui: &mut egui::Ui,
    id_salt: impl Hash,
    state: &mut StatusLiveState,
    logical_message: &str,
    is_error: bool,
    is_busy: bool,
    color: egui::Color32,
) -> egui::Response {
    state.sync(logical_message, is_error);

    let id = egui::Id::new(id_salt);
    let role = if is_error { Role::Alert } else { Role::Status };
    let live = if is_error {
        Live::Assertive
    } else {
        Live::Polite
    };

    let ctx = ui.ctx().clone();
    let a11y_enabled = ctx
        .accesskit_node_builder(id, |builder| {
            builder.set_role(role);
            builder.set_live(live);
            builder.set_live_atomic();
            builder.set_name(state.last_message().to_owned());
        })
        .is_some();

    let render_status = |ui: &mut egui::Ui| {
        if is_busy {
            ui.horizontal(|ui| {
                ui.spinner();
                crate::widgets::localized_wrapped_label_styled(ui, logical_message, |rt| {
                    rt.color(color)
                });
            })
            .response
        } else {
            crate::widgets::localized_wrapped_label_styled(ui, logical_message, |rt| {
                rt.color(color)
            })
        }
    };

    if !a11y_enabled {
        return render_status(ui);
    }

    let resp = ctx.with_accessibility_parent(id, || render_status(ui));

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_bounds(to_accesskit_rect(resp.rect));
    });

    resp
}

/// Wraps a data grid in a semantic AccessKit `Role::Table` container with explicit
/// row and column counts so screen readers expose table navigation semantics.
pub(crate) fn table_container<R>(
    ui: &mut egui::Ui,
    id_salt: impl Hash,
    logical_name: impl Into<String>,
    row_count: usize,
    column_count: usize,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let id = ui.make_persistent_id(id_salt);
    let name = logical_name.into();
    let ctx = ui.ctx().clone();

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_role(Role::Table);
        builder.set_name(name);
        builder.set_row_count(row_count);
        builder.set_column_count(column_count);
    });

    let before_rect = ui.min_rect();
    let result = ctx.with_accessibility_parent(id, || add_contents(ui));
    let bounds = ui.min_rect().union(before_rect);

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_bounds(to_accesskit_rect(bounds));
    });

    result
}

/// Wraps a single grid row in a semantic AccessKit `Role::Row` container with its
/// 0-based `row_index`.
pub(crate) fn table_row<R>(
    ui: &mut egui::Ui,
    id_salt: impl Hash,
    row_index: usize,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let id = ui.make_persistent_id(id_salt);
    let ctx = ui.ctx().clone();

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_role(Role::Row);
        builder.set_row_index(row_index);
    });

    let start_y = ui.cursor().top();
    let result = ctx.with_accessibility_parent(id, || add_contents(ui));
    let min_rect = ui.min_rect();
    let bounds = egui::Rect::from_min_max(
        egui::pos2(min_rect.left(), start_y.min(min_rect.bottom())),
        min_rect.max,
    );

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_bounds(to_accesskit_rect(bounds));
    });

    result
}

/// Wraps a column header cell in a semantic AccessKit `Role::ColumnHeader` node
/// with `row_index = 0` and 0-based `column_index`.
pub(crate) fn table_column_header(
    ui: &mut egui::Ui,
    id_salt: impl Hash,
    column_index: usize,
    logical_name: impl Into<String>,
    add_contents: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    let id = ui.make_persistent_id(id_salt);
    let name = logical_name.into();
    let ctx = ui.ctx().clone();

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_role(Role::ColumnHeader);
        builder.set_name(name);
        builder.set_row_index(0);
        builder.set_column_index(column_index);
    });

    let resp = ctx.with_accessibility_parent(id, || add_contents(ui));

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_bounds(to_accesskit_rect(resp.rect));
    });

    resp
}

/// Wraps a data cell in a semantic AccessKit `Role::Cell` node with 0-based
/// `row_index` and `column_index` and logical `name`.
pub(crate) fn table_cell(
    ui: &mut egui::Ui,
    id_salt: impl Hash,
    row_index: usize,
    column_index: usize,
    logical_name: impl Into<String>,
    add_contents: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    let id = ui.make_persistent_id(id_salt);
    let name = logical_name.into();
    let ctx = ui.ctx().clone();

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_role(Role::Cell);
        builder.set_name(name);
        builder.set_row_index(row_index);
        builder.set_column_index(column_index);
    });

    let resp = ctx.with_accessibility_parent(id, || add_contents(ui));

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_bounds(to_accesskit_rect(resp.rect));
    });

    resp
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    struct TrackedName<'a> {
        text: &'a str,
        converted: &'a Cell<usize>,
    }

    impl From<TrackedName<'_>> for String {
        fn from(value: TrackedName<'_>) -> Self {
            value.converted.set(value.converted.get() + 1);
            value.text.to_owned()
        }
    }

    #[test]
    fn test_a11y_helpers_skip_string_conversion_when_accesskit_disabled() {
        let ctx = egui::Context::default();
        let palette = crate::theme::AppTheme::DarkObsidian.palette();
        let conversions = Cell::new(0usize);
        let mut status_state = StatusLiveState::default();
        let status_text = "Ready";

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                set_accessible_name(
                    ctx,
                    egui::Id::new("tracked_widget"),
                    TrackedName {
                        text: "Widget Name",
                        converted: &conversions,
                    },
                );
                landmark_region(
                    ui,
                    "tracked_landmark",
                    Role::Region,
                    TrackedName {
                        text: "Landmark Name",
                        converted: &conversions,
                    },
                    |ui| {
                        tweak_card_group(
                            ui,
                            "tracked_card",
                            TrackedName {
                                text: "Card Group",
                                converted: &conversions,
                            },
                            &palette,
                            crate::theme::CardVisualState::Idle,
                            |ui| {
                                ui.label("inside");
                            },
                        );
                    },
                );
                accessible_status_region(
                    ui,
                    "tracked_status",
                    &mut status_state,
                    status_text,
                    false,
                    false,
                    egui::Color32::WHITE,
                );
            });
        });

        assert_eq!(
            conversions.get(),
            0,
            "AccessKit helpers must not convert names into owned Strings when AccessKit is disabled"
        );
        assert_eq!(status_state.last_message(), "Ready");

        // Enable AccessKit and confirm conversions happen and nodes are populated
        ctx.enable_accesskit();
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                set_accessible_name(
                    ctx,
                    egui::Id::new("tracked_widget"),
                    TrackedName {
                        text: "Widget Name",
                        converted: &conversions,
                    },
                );
                landmark_region(
                    ui,
                    "tracked_landmark",
                    Role::Region,
                    TrackedName {
                        text: "Landmark Name",
                        converted: &conversions,
                    },
                    |ui| {
                        tweak_card_group(
                            ui,
                            "tracked_card",
                            TrackedName {
                                text: "Card Group",
                                converted: &conversions,
                            },
                            &palette,
                            crate::theme::CardVisualState::Idle,
                            |ui| {
                                ui.label("inside");
                            },
                        );
                    },
                );
                accessible_status_region(
                    ui,
                    "tracked_status",
                    &mut status_state,
                    status_text,
                    false,
                    false,
                    egui::Color32::WHITE,
                );
            });
        });

        assert_eq!(
            conversions.get(),
            3,
            "AccessKit helpers must convert names when AccessKit is enabled"
        );
        let update = out
            .platform_output
            .accesskit_update
            .expect("AccessKit update must be emitted when enabled");
        assert!(update
            .nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Region && n.name() == Some("Landmark Name")));
        assert!(update
            .nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Group && n.name() == Some("Card Group")));
        assert!(update
            .nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Status && n.name() == Some("Ready")));
    }

    #[test]
    fn test_accessible_status_region_wraps_arabic_without_ltr_rewrap_and_keeps_logical_a11y() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();

        let msg =
            "تم تطبيق 5 تعديلات بنجاح (Testsigning) مع إنشاء نقطة استعادة لنظام ويندوز قبل التعديل.";
        let mut live_state = StatusLiveState::default();

        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(320.0, 200.0),
            )),
            ..Default::default()
        };

        let out = ctx.run(raw_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                accessible_status_region(
                    ui,
                    "test_status_region",
                    &mut live_state,
                    msg,
                    true,
                    false,
                    egui::Color32::LIGHT_RED,
                );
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

        let ts = text_shapes
            .first()
            .expect("Status region must render a text shape");
        assert_eq!(
            ts.galley.rows.len(),
            ts.galley.text().split('\n').count(),
            "accessible_status_region must disable egui LTR re-wrapping for Arabic"
        );
        assert!(ts.galley.rows.len() >= 2);

        let update = out
            .platform_output
            .accesskit_update
            .expect("AccessKit update must be emitted");
        let alert_node = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Alert && n.name() == Some(msg))
            .expect("Alert live region must expose logical Unicode status message");
        assert!(!contains_arabic_presentation_forms(
            alert_node.1.name().unwrap_or_default()
        ));
    }

    #[test]
    fn test_landmark_region_clamps_overflowing_content_to_clip_rect() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1080.0, 760.0),
            )),
            ..Default::default()
        };

        let out = ctx.run(raw, |ctx| {
            egui::SidePanel::right("test_nav_panel")
                .resizable(true)
                .default_width(235.0)
                .width_range(180.0..=360.0)
                .show(ctx, |ui| {
                    landmark_region(ui, "test_nav", Role::Navigation, "Navigation", |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.label("Tab 1");
                            });
                    });
                });

            egui::CentralPanel::default().show(ctx, |ui| {
                landmark_region(ui, "test_main", Role::Main, "Main", |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.add(egui::Label::new("W".repeat(120)).extend());
                    });
                });
            });
        });

        let update = out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit update must be present");
        let nav_bounds = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Navigation)
            .and_then(|(_, n)| n.bounds())
            .expect("Navigation landmark must expose bounds");
        let main_bounds = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Main)
            .and_then(|(_, n)| n.bounds())
            .expect("Main landmark must expose bounds");

        assert!(
            nav_bounds.x0 >= main_bounds.x1 - 4.0,
            "Navigation ({:?}) must stay to the right of clamped Main ({:?})",
            nav_bounds,
            main_bounds
        );
    }
}
