//! Shared accessible modal dialog shell and focus controller for Win-Tweak-GUI.
//!
//! Enforces consistent modal semantics across `PlanReview`, `RestoreConfirm`,
//! `BatchResults`, and `ProfileDiff`:
//! - Click-blocking themed backdrop `egui::Area` at `egui::Order::Middle`
//! - Modal `egui::Window` at `egui::Order::Foreground`
//! - AccessKit `Role::Dialog` with `is_modal() == true` and logical unshaped name
//! - Header close button using `widgets::localized_icon_button` (`MIN_TARGET_SIZE` 24x24px)
//! - Initial focus placement, Tab / Shift+Tab focus trapping, Escape-to-close,
//!   and focus restoration to the triggering widget when the dialog closes.

use eframe::egui;

use crate::a11y;
use crate::bidi::LocalizedText;
use crate::layout;
use crate::theme::AppTheme;
use crate::widgets::localized_icon_button;
use crate::{raw_text, AppLang};

/// Identifies which modal dialog is currently active.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ModalKind {
    PlanReview,
    RestoreConfirm,
    BatchResults,
    ProfileDiff,
}

/// Returns the themed semi-transparent backdrop scrim color for modal overlays.
pub(crate) fn modal_backdrop_color(theme: AppTheme) -> egui::Color32 {
    match theme {
        AppTheme::DarkObsidian => egui::Color32::from_rgba_unmultiplied(8, 11, 16, 195),
        AppTheme::MidnightOled => egui::Color32::from_rgba_unmultiplied(0, 0, 0, 215),
        AppTheme::CyberNeon => egui::Color32::from_rgba_unmultiplied(6, 9, 18, 205),
    }
}

/// Tracks modal open/close transitions to capture background focus, move initial focus
/// into the active modal, keep keyboard focus trapped inside the modal, and restore
/// focus to the triggering control when the modal closes.
#[derive(Clone, Debug, Default)]
pub(crate) struct ModalFocusController {
    active_modal: Option<ModalKind>,
    saved_focus: Option<egui::Id>,
    last_background_focus: Option<egui::Id>,
    needs_initial_focus: bool,
}

impl ModalFocusController {
    /// Synchronizes focus state at the start of a frame before background panels render.
    pub(crate) fn sync_before_frame(&mut self, ctx: &egui::Context, current: Option<ModalKind>) {
        match (self.active_modal, current) {
            (None, None) => {
                if let Some(focused) = ctx.memory(|m| m.focused()) {
                    self.last_background_focus = Some(focused);
                }
            }
            (None, Some(kind)) => {
                self.saved_focus = ctx.memory(|m| m.focused()).or(self.last_background_focus);
                self.active_modal = Some(kind);
                self.needs_initial_focus = true;
            }
            (Some(prev), Some(next)) if prev != next => {
                self.active_modal = Some(next);
                self.needs_initial_focus = true;
            }
            (Some(_), None) => {
                self.restore_focus(ctx);
            }
            (Some(_), Some(_)) => {}
        }
    }

    /// Synchronizes focus state at the end of a frame after modals have rendered and
    /// potentially opened or closed synchronously (via clicks or Escape).
    pub(crate) fn sync_after_frame(&mut self, ctx: &egui::Context, current: Option<ModalKind>) {
        match (self.active_modal, current) {
            (Some(_), None) => {
                self.restore_focus(ctx);
            }
            (None, Some(kind)) => {
                self.saved_focus = ctx.memory(|m| m.focused()).or(self.last_background_focus);
                self.active_modal = Some(kind);
                self.needs_initial_focus = true;
                ctx.request_repaint();
            }
            (Some(prev), Some(next)) if prev != next => {
                self.active_modal = Some(next);
                self.needs_initial_focus = true;
                ctx.request_repaint();
            }
            (None, None) => {
                if let Some(focused) = ctx.memory(|m| m.focused()) {
                    self.last_background_focus = Some(focused);
                }
            }
            (Some(_), Some(_)) => {}
        }
    }

    /// Ensures the controller has recorded a modal that opened synchronously during the
    /// current frame before `ModalShell::show` runs.
    fn ensure_active(&mut self, ctx: &egui::Context, kind: ModalKind) {
        if self.active_modal != Some(kind) {
            if self.active_modal.is_none() {
                self.saved_focus = ctx.memory(|m| m.focused()).or(self.last_background_focus);
            }
            self.active_modal = Some(kind);
            self.needs_initial_focus = true;
            ctx.request_repaint();
        }
    }

    fn restore_focus(&mut self, ctx: &egui::Context) {
        self.active_modal = None;
        self.needs_initial_focus = false;
        if let Some(id) = self.saved_focus.take() {
            ctx.memory_mut(|m| m.request_focus(id));
            self.last_background_focus = Some(id);
            ctx.request_repaint();
        }
    }
}

/// Sizing mode for a modal `egui::Window`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ModalSize {
    Fixed(egui::Vec2),
    Constrained {
        min_width: f32,
        max_width: f32,
        max_height: Option<f32>,
    },
}

/// Configuration for rendering a modal dialog through [`ModalShell::show`].
pub(crate) struct ModalShellConfig {
    pub kind: ModalKind,
    pub window_id: egui::Id,
    pub window_name: &'static str,
    pub backdrop_id: egui::Id,
    pub a11y_id_salt: &'static str,
    pub header_id_salt: &'static str,
    pub dialog_name: String,
    pub close_label: LocalizedText,
    pub backdrop_color: egui::Color32,
    pub window_frame: Option<egui::Frame>,
    pub header_frame: Option<egui::Frame>,
    pub size: ModalSize,
}

impl ModalShellConfig {
    /// Returns the standard localized close icon button label (`MIN_TARGET_SIZE` 24x24px).
    pub(crate) fn default_close_label(lang: AppLang) -> LocalizedText {
        LocalizedText::new("✖", raw_text(lang, "إغلاق النافذة", "Close modal"))
    }
}

/// Result returned by [`ModalShell::show`].
pub(crate) struct ModalShellResponse {
    pub closed: bool,
}

/// Shared modal dialog shell enforcing backdrop blocking, foreground layering,
/// AccessKit `Role::Dialog` + `set_modal()`, 24x24px close button, Escape handling,
/// and keyboard focus trapping.
pub(crate) struct ModalShell;

impl ModalShell {
    pub(crate) fn show(
        ctx: &egui::Context,
        focus_controller: &mut ModalFocusController,
        config: ModalShellConfig,
        render_title: impl FnOnce(&mut egui::Ui),
        render_body: impl FnOnce(&mut egui::Ui),
    ) -> ModalShellResponse {
        focus_controller.ensure_active(ctx, config.kind);

        let screen_rect = ctx.screen_rect();

        // Dimmed click-blocking modal backdrop at Order::Middle
        egui::Area::new(config.backdrop_id)
            .order(egui::Order::Middle)
            .fixed_pos(screen_rect.min)
            .interactable(true)
            .show(ctx, |ui| {
                let (rect, _resp) =
                    ui.allocate_exact_size(screen_rect.size(), egui::Sense::click());
                ui.painter().rect_filled(rect, 0.0, config.backdrop_color);
            });

        // Preserve Escape-to-close across all modal states (including loading states)
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return ModalShellResponse { closed: true };
        }

        let tab_pressed = ctx.input(|i| i.key_pressed(egui::Key::Tab) && !i.modifiers.shift);
        let shift_tab_pressed = ctx.input(|i| i.key_pressed(egui::Key::Tab) && i.modifiers.shift);

        let mut window = egui::Window::new(config.window_name)
            .id(config.window_id)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO);

        window = match config.size {
            ModalSize::Fixed(size) => window.fixed_size(size),
            ModalSize::Constrained {
                min_width,
                max_width,
                max_height,
            } => {
                let w = window.min_width(min_width).max_width(max_width);
                if let Some(mh) = max_height {
                    w.max_height(mh)
                } else {
                    w
                }
            }
        };

        if let Some(frame) = config.window_frame {
            window = window.frame(frame);
        }

        let mut close_clicked = false;
        let mut close_btn_id: Option<egui::Id> = None;

        let ModalShellConfig {
            a11y_id_salt,
            header_id_salt,
            dialog_name,
            close_label,
            header_frame,
            ..
        } = config;

        window.show(ctx, |ui| {
            a11y::dialog_region(ui, a11y_id_salt, dialog_name, |ui| {
                let render_header_contents = |ui: &mut egui::Ui| {
                    layout::split_header_row(
                        ui,
                        header_id_salt,
                        layout::is_rtl(ui.ctx()),
                        |ui| {
                            render_title(ui);
                        },
                        |ui| {
                            let resp = localized_icon_button(ui, &close_label);
                            close_btn_id = Some(resp.id);
                            if resp.clicked() {
                                close_clicked = true;
                            }
                        },
                    );
                };

                if let Some(frame) = header_frame {
                    frame.show(ui, render_header_contents);
                    ui.separator();
                } else {
                    render_header_contents(ui);
                }

                // Place initial focus on the first safe control (header close button)
                // when the modal opens.
                if focus_controller.needs_initial_focus {
                    if let Some(first_id) = close_btn_id {
                        ctx.memory_mut(|m| m.request_focus(first_id));
                        focus_controller.needs_initial_focus = false;
                    }
                }

                render_body(ui);
            });
        });

        // Focus confinement & Tab/Shift+Tab boundary wrapping:
        // Background panels are disabled via `ui.disable()`, so only widgets inside this
        // modal participate in `egui`'s focus ring.
        if !close_clicked {
            let focused_after = ctx.memory(|m| m.focused());
            if shift_tab_pressed {
                // `egui` queues `id_next_frame = last_interested` on Shift+Tab; discard
                // this pass so focus resolves to the previous/last modal widget immediately.
                ctx.request_discard("modal shift-tab wrap");
            } else if focused_after.is_none() {
                if tab_pressed {
                    // `egui` set `give_to_next = true` after Tab left the last modal widget;
                    // discard this pass so `give_to_next` immediately wraps to the first modal widget.
                    ctx.request_discard("modal tab wrap");
                } else if let Some(first_id) = close_btn_id {
                    // Focus dropped (e.g. clicking the dimmed scrim); keep focus inside modal.
                    ctx.memory_mut(|m| m.request_focus(first_id));
                }
            } else if focused_after == focus_controller.saved_focus {
                // Guard against stale background focus while modal is open.
                if let Some(first_id) = close_btn_id {
                    ctx.memory_mut(|m| m.request_focus(first_id));
                }
            }
        }

        ModalShellResponse {
            closed: close_clicked,
        }
    }
}
