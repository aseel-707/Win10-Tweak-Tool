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
pub fn to_accesskit_rect(rect: egui::Rect) -> AccessRect {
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
pub fn set_accessible_name(ctx: &egui::Context, id: egui::Id, logical_name: impl Into<String>) {
    let name = logical_name.into();
    ctx.accesskit_node_builder(id, |builder| {
        builder.set_name(name);
    });
}

/// Sets the AccessKit semantic `description` of an existing widget node.
#[inline]
pub fn set_accessible_description(
    ctx: &egui::Context,
    id: egui::Id,
    description: impl Into<String>,
) {
    let desc = description.into();
    ctx.accesskit_node_builder(id, |builder| {
        builder.set_description(desc);
    });
}

/// Wraps a UI region in a semantic AccessKit container/landmark node (e.g. `Role::Banner`,
/// `Role::Navigation`, `Role::TabList`, `Role::Main`, `Role::Toolbar`).
///
/// All widgets rendered inside `add_contents` are automatically parented under this node
/// in logical reading order via `Context::with_accessibility_parent`.
pub fn landmark_region<R>(
    ui: &mut egui::Ui,
    id_salt: impl Hash,
    role: Role,
    logical_name: impl Into<String>,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let id = ui.make_persistent_id(id_salt);
    let name = logical_name.into();

    let ctx = ui.ctx().clone();
    // Ensure the container node exists before pushing it onto the accessibility parent stack.
    ctx.accesskit_node_builder(id, |builder| {
        builder.set_role(role);
        builder.set_name(name);
    });

    let before_rect = ui.min_rect();
    let result = ctx.with_accessibility_parent(id, || add_contents(ui));
    let bounds = ui.min_rect().union(before_rect);

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_bounds(to_accesskit_rect(bounds));
    });

    result
}

/// Renders a tweak card inside a visual `egui::Frame::group` wrapped in a semantic
/// AccessKit `Role::Group` node so screen readers expose the checkbox and its metadata
/// badges as one cohesive unit (WCAG 1.3.1 / ARIA17).
pub fn tweak_card_group<R>(
    ui: &mut egui::Ui,
    id_salt: impl Hash,
    group_name: impl Into<String>,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let id = ui.make_persistent_id(id_salt);
    let name = group_name.into();

    let ctx = ui.ctx().clone();
    ctx.accesskit_node_builder(id, |builder| {
        builder.set_role(Role::Group);
        builder.set_name(name);
    });

    let frame_resp = ctx.with_accessibility_parent(id, || {
        egui::Frame::group(ui.style())
            .rounding(egui::Rounding::same(6.0))
            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
            .show(ui, add_contents)
    });

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_bounds(to_accesskit_rect(frame_resp.response.rect));
    });

    frame_resp
}

/// Renders a category navigation tab with `Role::Tab`, explicit `selected` state,
/// and raw unshaped logical text as its AccessKit name.
pub fn accessible_tab(
    ui: &mut egui::Ui,
    selected: bool,
    visual_label: impl Into<egui::WidgetText>,
    logical_name: impl Into<String>,
) -> egui::Response {
    let resp = ui.selectable_label(selected, visual_label);
    let name = logical_name.into();
    ui.ctx().accesskit_node_builder(resp.id, |builder| {
        builder.set_role(Role::Tab);
        builder.set_selected(selected);
        builder.set_name(name);
    });
    resp
}

/// Renders a button with `visual_text` while assigning `logical_name` to AccessKit.
pub fn accessible_button(
    ui: &mut egui::Ui,
    visual_text: impl Into<egui::WidgetText>,
    logical_name: impl Into<String>,
) -> egui::Response {
    let resp = ui.button(visual_text);
    set_accessible_name(ui.ctx(), resp.id, logical_name);
    resp
}

/// Renders an enableable button with `visual_text` while assigning `logical_name` to AccessKit.
pub fn accessible_enabled_button(
    ui: &mut egui::Ui,
    enabled: bool,
    visual_text: impl Into<egui::WidgetText>,
    logical_name: impl Into<String>,
) -> egui::Response {
    let resp = ui.add_enabled(enabled, egui::Button::new(visual_text));
    set_accessible_name(ui.ctx(), resp.id, logical_name);
    resp
}

/// Renders a checkbox with `visual_text`, assigning raw `logical_name` and optional
/// `description` (such as reversibility/availability badges) to AccessKit.
pub fn accessible_checkbox(
    ui: &mut egui::Ui,
    checked: &mut bool,
    enabled: bool,
    visual_text: impl Into<egui::WidgetText>,
    logical_name: impl Into<String>,
    description: Option<&str>,
) -> egui::Response {
    let resp = if enabled {
        ui.checkbox(checked, visual_text)
    } else {
        ui.add_enabled(false, egui::Checkbox::new(checked, visual_text))
    };
    let name = logical_name.into();
    ui.ctx().accesskit_node_builder(resp.id, |builder| {
        builder.set_name(name);
        if let Some(desc) = description {
            if !desc.is_empty() {
                builder.set_description(desc.to_string());
            }
        }
    });
    resp
}

/// Renders a selectable label with `visual_text` while assigning `logical_name` to AccessKit.
pub fn accessible_selectable_label(
    ui: &mut egui::Ui,
    selected: bool,
    visual_text: impl Into<egui::WidgetText>,
    logical_name: impl Into<String>,
) -> egui::Response {
    let resp = ui.selectable_label(selected, visual_text);
    set_accessible_name(ui.ctx(), resp.id, logical_name);
    resp
}

/// Renders a standard label with `visual_text` while assigning `logical_name` to AccessKit.
pub fn accessible_label(
    ui: &mut egui::Ui,
    visual_text: impl Into<egui::WidgetText>,
    logical_name: impl Into<String>,
) -> egui::Response {
    let resp = ui.label(visual_text);
    set_accessible_name(ui.ctx(), resp.id, logical_name);
    resp
}

/// Renders a colored label with `visual_text` while assigning `logical_name` to AccessKit.
pub fn accessible_colored_label(
    ui: &mut egui::Ui,
    color: egui::Color32,
    visual_text: impl Into<egui::RichText>,
    logical_name: impl Into<String>,
) -> egui::Response {
    let resp = ui.colored_label(color, visual_text);
    set_accessible_name(ui.ctx(), resp.id, logical_name);
    resp
}

/// Renders a heading with `visual_text` while assigning `logical_name` to AccessKit.
pub fn accessible_heading(
    ui: &mut egui::Ui,
    visual_text: impl Into<egui::RichText>,
    logical_name: impl Into<String>,
) -> egui::Response {
    let resp = ui.heading(visual_text);
    set_accessible_name(ui.ctx(), resp.id, logical_name);
    resp
}

/// Renders bold (`strong`) label text while assigning `logical_name` to AccessKit.
pub fn accessible_strong(
    ui: &mut egui::Ui,
    visual_text: impl Into<egui::RichText>,
    logical_name: impl Into<String>,
) -> egui::Response {
    let resp = ui.strong(visual_text);
    set_accessible_name(ui.ctx(), resp.id, logical_name);
    resp
}

/// Renders a wrapped label with `visual_text` while assigning `logical_name` to AccessKit.
pub fn accessible_wrapped_label(
    ui: &mut egui::Ui,
    visual_text: impl Into<egui::WidgetText>,
    logical_name: impl Into<String>,
) -> egui::Response {
    let resp = ui.add(egui::Label::new(visual_text).wrap());
    set_accessible_name(ui.ctx(), resp.id, logical_name);
    resp
}

/// Tracks the last announced status message and error severity with a monotonic revision
/// counter so repeated 50 ms busy repaints or 3 s idle repaints do not cause duplicate
/// live-region announcements.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusLiveState {
    revision: u64,
    last_message: String,
    last_is_error: bool,
}

impl StatusLiveState {
    /// Creates a new tracker initialized with the initial status message (revision 1).
    pub fn new(initial_message: impl Into<String>, is_error: bool) -> Self {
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
    pub fn sync(&mut self, message: &str, is_error: bool) -> bool {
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
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Returns the last tracked raw logical status message.
    pub fn last_message(&self) -> &str {
        &self.last_message
    }

    /// Returns whether the last tracked status message was an error alert.
    pub fn last_is_error(&self) -> bool {
        self.last_is_error
    }
}

/// Renders the bottom status message strip with a stable AccessKit live region:
/// - Normal updates expose `Role::Status` with `Live::Polite` (WCAG 4.1.3 / ARIA22).
/// - Errors expose `Role::Alert` with `Live::Assertive` (WCAG 4.1.3 / ARIA19).
///
/// Uses `state` to deduplicate updates across 50 ms busy repaints and keeps the AccessKit
/// node ID and raw logical `name` stable so screen readers announce exactly once per change.
#[allow(clippy::too_many_arguments)]
pub fn accessible_status_region(
    ui: &mut egui::Ui,
    id_salt: impl Hash,
    state: &mut StatusLiveState,
    logical_message: &str,
    shaped_message: String,
    is_error: bool,
    is_busy: bool,
    color: egui::Color32,
) -> egui::Response {
    state.sync(logical_message, is_error);

    let id = ui.make_persistent_id(id_salt);
    let role = if is_error { Role::Alert } else { Role::Status };
    let live = if is_error {
        Live::Assertive
    } else {
        Live::Polite
    };
    let name = state.last_message().to_string();

    let ctx = ui.ctx().clone();
    ctx.accesskit_node_builder(id, |builder| {
        builder.set_role(role);
        builder.set_live(live);
        builder.set_live_atomic();
        builder.set_name(name);
    });

    let resp = ctx.with_accessibility_parent(id, || {
        if is_busy {
            ui.horizontal(|ui| {
                ui.spinner();
                accessible_wrapped_label(
                    ui,
                    egui::RichText::new(shaped_message).color(color),
                    logical_message,
                );
            })
            .response
        } else {
            accessible_wrapped_label(
                ui,
                egui::RichText::new(shaped_message).color(color),
                logical_message,
            )
        }
    });

    ctx.accesskit_node_builder(id, |builder| {
        builder.set_bounds(to_accesskit_rect(resp.rect));
    });

    resp
}
