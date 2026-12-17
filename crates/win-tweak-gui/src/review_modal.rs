//! Modal plan review & confirmation dialog, rollback confirmation modal,
//! and persistent pending-restart banner for Win-Tweak-GUI.

use eframe::egui;
use eframe::egui::accesskit::Role;
use win_tweak_core::catalog::{find_tweak, RiskTier, TweakDefinition};
use win_tweak_core::models::{ProfileDiffReport, RegistryDiffItem};
use win_tweak_core::plan::{PlanItem, TweakPlan};

use crate::a11y;
use crate::layout;
use crate::modal_shell::{ModalFocusController, ModalKind, ModalShell, ModalShellConfig};
use crate::theme::{named_text_style, TEXT_STYLE_SUBTITLE, TEXT_STYLE_TITLE};
use crate::widgets::{
    localized_button, localized_button_styled, localized_button_styled_fill, localized_checkbox,
    localized_checkbox_enabled, localized_colored_label, localized_inline_tab,
    localized_label_styled, localized_labeled_text_edit_singleline, localized_strong,
    localized_wrapped_heading_styled, localized_wrapped_label_styled,
};
use crate::{raw_text, tr_text, tr_text_lazy, AppLang, AppTheme, ThemePalette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReviewModalTab {
    Advisories,
    Diffs,
}

impl ReviewModalTab {
    pub(crate) const ALL: [ReviewModalTab; 2] = [ReviewModalTab::Advisories, ReviewModalTab::Diffs];

    pub(crate) fn navigate_index(current: usize, key: egui::Key, lang: AppLang) -> Option<usize> {
        let max_idx = Self::ALL.len().saturating_sub(1) as isize;
        let step = |delta: isize| (current as isize + delta).clamp(0, max_idx) as usize;
        match key {
            egui::Key::ArrowLeft => Some(if lang == AppLang::Arabic {
                step(1)
            } else {
                step(-1)
            }),
            egui::Key::ArrowRight => Some(if lang == AppLang::Arabic {
                step(-1)
            } else {
                step(1)
            }),
            egui::Key::Home => Some(0),
            egui::Key::End => Some(Self::ALL.len().saturating_sub(1)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct PlanReviewModalState {
    pub request_id: u64,
    pub confirm_mode: bool,
    pub selected_keys: Vec<String>,
    pub loading: bool,
    pub plan: Option<TweakPlan>,
    pub diff: Option<std::result::Result<ProfileDiffReport, String>>,
    pub active_tab: ReviewModalTab,
    pub show_changed_only: bool,
    pub diff_search: String,
    pub ops_expanded: bool,
    pub create_restore_point: bool,
}

impl PlanReviewModalState {
    pub fn loading(request_id: u64, confirm_mode: bool, selected_keys: Vec<String>) -> Self {
        Self {
            request_id,
            confirm_mode,
            selected_keys,
            loading: true,
            plan: None,
            diff: None,
            active_tab: ReviewModalTab::Diffs,
            show_changed_only: true,
            diff_search: String::new(),
            ops_expanded: true,
            create_restore_point: false,
        }
    }

    pub fn ready(
        request_id: u64,
        confirm_mode: bool,
        selected_keys: Vec<String>,
        plan: TweakPlan,
        diff: std::result::Result<ProfileDiffReport, String>,
    ) -> Self {
        let mut state = Self::loading(request_id, confirm_mode, selected_keys);
        state.apply_result(plan, diff);
        state
    }

    pub fn apply_result(
        &mut self,
        plan: TweakPlan,
        diff: std::result::Result<ProfileDiffReport, String>,
    ) {
        let should_focus_advisories = !plan.success
            || diff
                .as_ref()
                .map(|d| d.items.is_empty() && d.uncovered_operations.is_empty())
                .unwrap_or(true);
        self.active_tab = if should_focus_advisories {
            ReviewModalTab::Advisories
        } else {
            ReviewModalTab::Diffs
        };
        self.plan = Some(plan);
        self.diff = Some(diff);
        self.loading = false;
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RestoreConfirmModalState {
    pub last_snapshot: Option<String>,
    pub daemon_running: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum ActiveModal {
    PlanReview(Box<PlanReviewModalState>),
    RestoreConfirm(RestoreConfirmModalState),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ModalAction {
    None,
    Close,
    ConfirmApply {
        keys: Vec<String>,
        create_restore_point: bool,
    },
    ConfirmRestore,
}

#[derive(Clone, Copy)]
pub(crate) struct ModalPalette {
    pub(crate) backdrop: egui::Color32,
    pub(crate) header_fill: egui::Color32,
    pub(crate) border: egui::Color32,
    pub(crate) accent_primary: egui::Color32,
    pub(crate) accent_secondary: egui::Color32,
    pub(crate) muted_text: egui::Color32,
    pub(crate) warn_text: egui::Color32,
    pub(crate) warn_fill: egui::Color32,
    pub(crate) warn_border: egui::Color32,
    pub(crate) error_text: egui::Color32,
    pub(crate) error_fill: egui::Color32,
    pub(crate) error_border: egui::Color32,
    pub(crate) proposed_fill: egui::Color32,
    pub(crate) proposed_border: egui::Color32,
    pub(crate) primary_btn_fill: egui::Color32,
    pub(crate) primary_btn_text: egui::Color32,
    pub(crate) warn_btn_fill: egui::Color32,
    pub(crate) warn_btn_text: egui::Color32,
    pub(crate) card_fill: egui::Color32,
    pub(crate) inner_card_fill: egui::Color32,
}

fn panel_card_frame(ui: &egui::Ui, palette: ModalPalette) -> egui::Frame {
    egui::Frame::group(ui.style())
        .rounding(egui::Rounding::same(8.0))
        .fill(palette.card_fill)
        .stroke(egui::Stroke::new(1.0, palette.border))
        .inner_margin(egui::Margin::symmetric(12.0, 10.0))
}

fn sub_card_frame(palette: ModalPalette) -> egui::Frame {
    egui::Frame::none()
        .fill(palette.inner_card_fill)
        .rounding(egui::Rounding::same(6.0))
        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
}

pub(crate) fn modal_palette(theme: AppTheme) -> ModalPalette {
    let p = theme.palette();
    ModalPalette {
        backdrop: p.modal_backdrop,
        header_fill: p.modal_header_fill,
        border: p.modal_border,
        accent_primary: p.success_fg,
        accent_secondary: p.info_fg,
        muted_text: p.text_muted,
        warn_text: p.warning_fg,
        warn_fill: ThemePalette::tint(p.warning_fg, 28),
        warn_border: p.warning_fg,
        error_text: p.danger_fg,
        error_fill: ThemePalette::tint(p.danger_fg, 30),
        error_border: p.danger_fg,
        proposed_fill: ThemePalette::tint(p.success_fg, 32),
        proposed_border: p.success_fg,
        primary_btn_fill: p.primary_btn_fill,
        primary_btn_text: p.primary_btn_fg,
        warn_btn_fill: p.warn_btn_fill,
        warn_btn_text: p.warn_btn_fg,
        card_fill: p.card_fill,
        inner_card_fill: p.inner_card_fill,
    }
}

fn format_diff_value(value: &impl std::fmt::Display) -> String {
    let raw = value.to_string();
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        if inner.is_empty() {
            "\"\"".to_string()
        } else {
            inner.to_string()
        }
    } else {
        raw
    }
}

fn localize_plan_notice_raw<'a>(
    lang: AppLang,
    raw: &'a str,
    def: Option<&'a TweakDefinition>,
) -> &'a str {
    if lang == AppLang::English {
        return raw;
    }
    if let Some(ar) = def.and_then(|d| {
        if d.advisory_en == Some(raw) {
            d.advisory_ar
        } else {
            None
        }
    }) {
        return ar;
    }
    match raw {
        "This action cannot be fully undone by a configuration snapshot." => {
            "لا يمكن التراجع عن هذا الإجراء بالكامل عبر لقطة الإعدادات."
        }
        "Review the effect on security, services and application compatibility." => {
            "راجع التأثير على الأمان والخدمات وتوافق التطبيقات قبل التطبيق."
        }
        "A restart may be required." => "قد يلزم إعادة تشغيل ويندوز لتفعيل التغيير بالكامل.",
        "HAGS depends on GPU and driver support; on some systems it causes black screens, crashes or frozen app windows. Leave it to Windows unless you need it." => {
            "تعتمد ميزة HAGS على البطاقة الرسومية والتعريف؛ وقد تسبب شاشة سوداء أو تجمد النوافذ على بعض الأجهزة."
        }
        "Controlled Folder Access silently blocks unrecognized apps (games, launchers, mods) from saving to Documents, Desktop and Pictures." => {
            "قد تمنع ميزة حماية المجلدات بعض الألعاب والتطبيقات غير المعروفة من الحفظ في المستندات وسطح المكتب."
        }
        "Conflicting DNS provider selection: multiple DNS choices cannot be active simultaneously." => {
            "تعارض في اختيار مزود DNS: لا يمكن تفعيل أكثر من مزود DNS في وقت واحد."
        }
        "Conflicting security option: Core Isolation and Kernel DMA cannot be applied simultaneously." => {
            "تعارض في خيارات الأمان: لا يمكن تطبيق عزل النواة وحماية Kernel DMA معاً."
        }
        "Requires a running GUI session." => "يتطلب تشغيل الواجهة الرسومية للعمل.",
        _ => raw,
    }
}

pub(crate) fn plan_warning_summary(plan: &TweakPlan) -> (usize, usize, usize, usize) {
    let unsupported = plan.items.iter().filter(|i| !i.supported).count();
    let irreversible = plan.items.iter().filter(|i| !i.reversible).count();
    let sensitive = plan.items.iter().filter(|i| i.sensitive).count();
    let restart = plan.items.iter().filter(|i| i.requires_restart).count();
    (unsupported, irreversible, sensitive, restart)
}

pub(crate) fn diff_item_matches_normalized_query(
    item: &RegistryDiffItem,
    normalized_query: &str,
) -> bool {
    if normalized_query.is_empty() {
        return true;
    }
    if crate::bidi::normalize_search_text(&item.tweak_key).contains(normalized_query)
        || crate::bidi::normalize_search_text(&item.path).contains(normalized_query)
        || crate::bidi::normalize_search_text(&item.name).contains(normalized_query)
    {
        return true;
    }
    if let Some(def) = find_tweak(&item.tweak_key) {
        if crate::bidi::normalize_search_text(def.name_ar).contains(normalized_query)
            || crate::bidi::normalize_search_text(def.name_en).contains(normalized_query)
        {
            return true;
        }
    }
    false
}

pub(crate) fn filter_diff_items<'a>(
    report: &'a ProfileDiffReport,
    show_changed_only: bool,
    query: &str,
) -> Vec<&'a RegistryDiffItem> {
    let q = crate::bidi::normalize_search_text(query);
    report
        .items
        .iter()
        .filter(|item| !show_changed_only || item.will_change)
        .filter(|item| diff_item_matches_normalized_query(item, &q))
        .collect()
}

/// Computes viewport-clamped modal dimensions that never exceed the available viewport
/// (no minimum floor larger than the viewport on 150%–200% high-DPI screens).
pub(crate) fn viewport_modal_bounds(
    screen_size: egui::Vec2,
    margin: egui::Vec2,
    max_size: egui::Vec2,
) -> egui::Vec2 {
    let avail_w = (screen_size.x - margin.x).max(1.0);
    let avail_h = (screen_size.y - margin.y).max(1.0);
    egui::vec2(avail_w.min(max_size.x), avail_h.min(max_size.y))
}
pub(crate) fn render_pending_restart_banner(
    ui: &mut egui::Ui,
    lang: AppLang,
    theme: AppTheme,
    pending_restart_keys: &mut Vec<String>,
) {
    if pending_restart_keys.is_empty() {
        return;
    }

    let palette = modal_palette(theme);
    let count = pending_restart_keys.len();
    let banner_name = raw_text(
        lang,
        "إشعار إعادة تشغيل ويندوز المطلوبة",
        "Pending Windows Restart Notice",
    );

    let mut dismiss_clicked = false;
    a11y::landmark_region(
        ui,
        "a11y_pending_restart_banner",
        Role::Alert,
        banner_name,
        |ui| {
            egui::Frame::none()
                .fill(palette.warn_fill)
                .stroke(egui::Stroke::new(1.0, palette.warn_border))
                .rounding(egui::Rounding::same(8.0))
                .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                .show(ui, |ui| {
                    let rtl = lang.is_rtl();
                    let avail_w = ui.available_width();
                    let is_narrow = avail_w < 540.0;
                    let heading = match lang {
                        AppLang::Arabic => format!(
                            "🔄 إعادة التشغيل مطلوبة: {} تعديل(ات) مطبّقة تحتاج إلى إعادة تشغيل ويندوز لتفعيلها بالكامل.",
                            count
                        ),
                        AppLang::English => format!(
                            "🔄 Restart Required: {} applied tweak(s) require a Windows reboot to take full effect.",
                            count
                        ),
                    };
                    let dismiss_label = tr_text(lang, "تجاهل", "Dismiss");

                    if is_narrow {
                        localized_wrapped_label_styled(ui, &heading, |rt| {
                            rt.strong().color(palette.warn_text)
                        });
                        ui.add_space(4.0);
                        layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                            if localized_button(ui, &dismiss_label).clicked() {
                                dismiss_clicked = true;
                            }
                        });
                    } else {
                        let heading_max_w = (avail_w - 96.0).max(120.0);
                        layout::horizontal_dir(ui, rtl, |ui| {
                            ui.scope(|ui| {
                                ui.set_max_width(heading_max_w);
                                localized_wrapped_label_styled(ui, &heading, |rt| {
                                    rt.strong().color(palette.warn_text)
                                });
                            });

                            layout::trailing_controls_row(ui, rtl, |ui| {
                                if localized_button(ui, &dismiss_label).clicked() {
                                    dismiss_clicked = true;
                                }
                            });
                        });
                    }

                    let names: Vec<String> = pending_restart_keys
                        .iter()
                        .map(|key| {
                            if let Some(def) = find_tweak(key) {
                                let name = match lang {
                                    AppLang::Arabic => def.name_ar,
                                    AppLang::English => def.name_en,
                                };
                                format!("{} ({})", name, key)
                            } else {
                                key.clone()
                            }
                        })
                        .collect();
                    let list_str = names.join(" • ");
                    localized_wrapped_label_styled(ui, &list_str, |rt| {
                        rt.small().color(palette.muted_text)
                    });
                });
        },
    );

    if dismiss_clicked {
        pending_restart_keys.clear();
    }
    ui.add_space(6.0);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_active_modal(
    ctx: &egui::Context,
    modal: &mut ActiveModal,
    focus_controller: &mut ModalFocusController,
    lang: AppLang,
    theme: AppTheme,
    is_admin: bool,
    is_busy: bool,
) -> ModalAction {
    let palette = modal_palette(theme);

    match modal {
        ActiveModal::PlanReview(state) => render_plan_review_window(
            ctx,
            state,
            focus_controller,
            lang,
            palette,
            is_admin,
            is_busy,
        ),
        ActiveModal::RestoreConfirm(state) => render_restore_confirm_window(
            ctx,
            state,
            focus_controller,
            lang,
            palette,
            is_admin,
            is_busy,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_plan_review_window(
    ctx: &egui::Context,
    state: &mut PlanReviewModalState,
    focus_controller: &mut ModalFocusController,
    lang: AppLang,
    palette: ModalPalette,
    is_admin: bool,
    is_busy: bool,
) -> ModalAction {
    let mut action = ModalAction::None;
    let screen_size = ctx.screen_rect().size();
    let modal_bounds = viewport_modal_bounds(
        screen_size,
        egui::vec2(24.0, 24.0),
        egui::vec2(920.0, 720.0),
    );
    let modal_width = modal_bounds.x;
    let modal_max_height = modal_bounds.y;
    let is_compact_modal = modal_width < 700.0 || modal_max_height < 520.0;
    let pad_x = if is_compact_modal { 10.0 } else { 16.0 };
    let pad_y = if is_compact_modal { 7.0 } else { 11.0 };

    let dialog_name = raw_text(lang, "مراجعة التعديلات المختارة", "Review Selected Changes");

    let rtl = lang.is_rtl();

    let count = state.selected_keys.len();
    let title_size = if is_compact_modal { 15.0 } else { 17.0 };
    let title = if state.confirm_mode {
        match lang {
            AppLang::Arabic => format!("✅ مراجعة وتأكيد التعديلات ({} تعديل)", count),
            AppLang::English => format!("✅ Review Selected Changes ({} Tweaks)", count),
        }
    } else {
        match lang {
            AppLang::Arabic => format!("📋 معاينة خطة التعديلات ({} تعديل)", count),
            AppLang::English => format!("📋 Preview Execution Plan ({} Tweaks)", count),
        }
    };

    let shell_resp = ModalShell::show(
        ctx,
        focus_controller,
        ModalShellConfig {
            kind: ModalKind::PlanReview,
            window_id: egui::Id::new("plan_review_modal_window"),
            window_name: "plan_review_modal",
            backdrop_id: egui::Id::new("review_modal_backdrop"),
            a11y_id_salt: "a11y_plan_review_dialog",
            header_id_salt: "plan_review_modal_header",
            dialog_name: dialog_name.to_owned(),
            close_label: ModalShellConfig::default_close_label(lang),
            backdrop_color: palette.backdrop,
            window_frame: Some(
                egui::Frame::window(&ctx.style())
                    .rounding(egui::Rounding::same(10.0))
                    .stroke(egui::Stroke::new(1.0, palette.border))
                    .inner_margin(egui::Margin::same(0.0)),
            ),
            header_frame: Some(
                egui::Frame::none()
                    .fill(palette.header_fill)
                    .inner_margin(egui::Margin::symmetric(pad_x, pad_y)),
            ),
            viewport_bounds: modal_bounds,
        },
        |ui| {
            ui.set_max_width((modal_width - pad_x * 2.0 - 44.0).max(1.0));
            localized_wrapped_heading_styled(ui, &title, 2, |rt| {
                rt.strong()
                    .text_style(named_text_style(TEXT_STYLE_TITLE))
                    .size(title_size)
            });
        },
        |ui| {
            ui.separator();

            // Compute dynamic body scroll height from remaining modal height minus footer
            let footer_reserved = if is_compact_modal {
                if is_admin {
                    104.0
                } else {
                    140.0
                }
            } else if is_admin {
                76.0
            } else {
                112.0
            };
            let header_reserved = if is_compact_modal { 48.0 } else { 56.0 };
            let has_banner = state.plan.as_ref().is_some_and(|p| {
                let (unsup, irrev, sens, rest) = plan_warning_summary(p);
                !p.success || unsup > 0 || !p.errors.is_empty() || irrev > 0 || sens > 0 || rest > 0
            });
            let banner_reserved = if has_banner {
                if is_compact_modal {
                    54.0
                } else {
                    62.0
                }
            } else {
                0.0
            };
            let tabs_reserved = if is_compact_modal { 46.0 } else { 54.0 };
            let avail_body_h = (ui.available_height() - footer_reserved - 16.0).max(60.0);
            let capped_body_h =
                (modal_max_height - header_reserved - footer_reserved - 24.0).max(60.0);
            let outer_body_max_h = avail_body_h.min(capped_body_h);
            let body_scroll_budget =
                (outer_body_max_h - banner_reserved - tabs_reserved - pad_y * 2.0 - 20.0)
                    .clamp(72.0, 380.0);

            // ---- Modal Body ----
            let mut render_modal_body = |ui: &mut egui::Ui| {
                egui::Frame::none()
                    .inner_margin(egui::Margin::symmetric(pad_x, pad_y))
                    .show(ui, |ui| {
                        if state.loading {
                            ui.add_space(if is_compact_modal { 12.0 } else { 24.0 });
                            ui.vertical_centered(|ui| {
                                ui.spinner();
                                ui.add_space(8.0);
                                let loading_msg = raw_text(
                                    lang,
                                    "جارٍ تحليل خطة التنفيذ وفحص فروقات السجل (Dry-Run)...",
                                    "Analyzing execution plan and computing dry-run registry diffs...",
                                );
                                localized_wrapped_label_styled(ui, loading_msg, |rt| {
                                    rt.color(palette.accent_secondary)
                                });
                            });
                            ui.add_space(if is_compact_modal { 12.0 } else { 24.0 });
                        } else if let Some(plan) = state.plan.as_ref() {
                            render_plan_warning_banner(ui, plan, lang, palette);
                            ui.add_space(if is_compact_modal { 6.0 } else { 10.0 });

                            // Segmented Tab Switcher
                            let advisory_count = plan
                                .items
                                .iter()
                                .filter(|i| {
                                    !i.supported
                                        || !i.reversible
                                        || i.sensitive
                                        || i.requires_restart
                                        || !i.advisories.is_empty()
                                        || !i.reasons.is_empty()
                                })
                                .count();
                            let diff_changes_count = state
                                .diff
                                .as_ref()
                                .and_then(|r| r.as_ref().ok())
                                .map(|d| d.changes_count)
                                .unwrap_or(0);

                            let tablist_name =
                                raw_text(lang, "تبويبات مراجعة الخطة", "Plan Review Sections");
                            a11y::landmark_region(
                                ui,
                                "a11y_plan_review_tabs",
                                Role::TabList,
                                tablist_name,
                                |ui| {
                                    sub_card_frame(palette).show(ui, |ui| {
                                        layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                                            let mut tab_ids =
                                                [egui::Id::NULL; ReviewModalTab::ALL.len()];
                                            let mut focused_tab_idx: Option<usize> = None;

                                            let adv_tab_label = tr_text_lazy(
                                                lang,
                                                || {
                                                    format!(
                                                        "⚠️ التنبيهات والتأثير ({})",
                                                        advisory_count
                                                    )
                                                },
                                                || {
                                                    format!(
                                                        "⚠️ Advisories & Impact ({})",
                                                        advisory_count
                                                    )
                                                },
                                            );
                                            let diff_tab_label = tr_text_lazy(
                                                lang,
                                                || {
                                                    format!(
                                                        "🧾 فروقات السجل والنظام ({} تغيير)",
                                                        diff_changes_count
                                                    )
                                                },
                                                || {
                                                    format!(
                                                        "🧾 Registry & System Diffs ({} changes)",
                                                        diff_changes_count
                                                    )
                                                },
                                            );

                                            for (idx, (tab, label)) in [
                                                (ReviewModalTab::Advisories, &adv_tab_label),
                                                (ReviewModalTab::Diffs, &diff_tab_label),
                                            ]
                                            .into_iter()
                                            .enumerate()
                                            {
                                                let resp =
                                                    localized_inline_tab(ui, state.active_tab == tab, label);
                                                tab_ids[idx] = resp.id;
                                                if resp.has_focus() {
                                                    focused_tab_idx = Some(idx);
                                                    ui.memory_mut(|mem| {
                                                        mem.set_focus_lock_filter(
                                                            resp.id,
                                                            egui::EventFilter {
                                                                horizontal_arrows: true,
                                                                ..Default::default()
                                                            },
                                                        );
                                                    });
                                                }
                                                if resp.clicked() {
                                                    state.active_tab = tab;
                                                }
                                            }

                                            if let Some(focused_idx) = focused_tab_idx {
                                                let nav_key = ui.input_mut(|input| {
                                                    [
                                                        egui::Key::ArrowLeft,
                                                        egui::Key::ArrowRight,
                                                        egui::Key::Home,
                                                        egui::Key::End,
                                                    ]
                                                    .into_iter()
                                                    .find(|&key| {
                                                        input.consume_key(egui::Modifiers::NONE, key)
                                                    })
                                                });

                                                if let Some(next_idx) = nav_key.and_then(|key| {
                                                    ReviewModalTab::navigate_index(
                                                        focused_idx,
                                                        key,
                                                        lang,
                                                    )
                                                }) {
                                                    state.active_tab = ReviewModalTab::ALL[next_idx];
                                                    ui.memory_mut(|mem| {
                                                        mem.request_focus(tab_ids[next_idx]);
                                                    });
                                                    ui.ctx().request_discard("plan_review_tab_nav");
                                                    ui.ctx().request_repaint();
                                                }
                                            }
                                        });
                                    });
                                },
                            );

                            ui.add_space(10.0);

                            match state.active_tab {
                                ReviewModalTab::Advisories => {
                                    render_advisories_tab(
                                        ui,
                                        plan,
                                        lang,
                                        palette,
                                        body_scroll_budget,
                                    );
                                }
                                ReviewModalTab::Diffs => {
                                    render_diffs_tab(
                                        ui,
                                        state.diff.as_ref(),
                                        &mut state.show_changed_only,
                                        &mut state.diff_search,
                                        &mut state.ops_expanded,
                                        lang,
                                        palette,
                                        body_scroll_budget,
                                    );
                                }
                            }
                        }
                    });
            };

            egui::ScrollArea::vertical()
                .id_salt("plan_review_outer_body_scroll")
                .max_height(outer_body_max_h)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    render_modal_body(ui);
                });

            ui.separator();

            // ---- Sticky Modal Footer ----
            let plan_ready = state.plan.as_ref().is_some_and(|p| p.success);
            let can_confirm = !state.loading && plan_ready && is_admin && !is_busy;

            egui::Frame::none()
                .fill(palette.header_fill)
                .inner_margin(egui::Margin::symmetric(pad_x, pad_y))
                .show(ui, |ui| {
                    let rp_label = tr_text(
                        lang,
                        "إنشاء نقطة استعادة نظام ويندوز قبل التطبيق",
                        "Create a Windows System Restore point before applying",
                    );
                    let count = state.selected_keys.len();
                    let confirm_label = tr_text_lazy(
                        lang,
                        || format!("تأكيد والتطبيق ({})", count),
                        || format!("Confirm & Apply ({})", count),
                    );
                    let cancel_label = tr_text(lang, "إلغاء", "Cancel");

                    let render_confirm_btn = |ui: &mut egui::Ui| -> egui::Response {
                        if can_confirm {
                            localized_button_styled_fill(
                                ui,
                                &confirm_label,
                                true,
                                Some(palette.primary_btn_fill),
                                |rt| rt.strong().color(palette.primary_btn_text),
                            )
                        } else {
                            localized_button_styled(ui, &confirm_label, false, |rt| {
                                rt.strong()
                            })
                        }
                    };

                    if is_compact_modal {
                        localized_checkbox_enabled(
                            ui,
                            is_admin && !is_busy && !state.loading,
                            &mut state.create_restore_point,
                            &rp_label,
                        );
                        ui.add_space(4.0);
                        layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                            if localized_button(ui, &cancel_label).clicked() {
                                action = ModalAction::Close;
                            }
                            if render_confirm_btn(ui).clicked() && can_confirm {
                                action = ModalAction::ConfirmApply {
                                    keys: state.selected_keys.clone(),
                                    create_restore_point: state.create_restore_point,
                                };
                            }
                        });
                    } else {
                        layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                            localized_checkbox_enabled(
                                ui,
                                is_admin && !is_busy && !state.loading,
                                &mut state.create_restore_point,
                                &rp_label,
                            );

                            layout::trailing_controls_row(ui, rtl, |ui| {
                                if render_confirm_btn(ui).clicked() && can_confirm {
                                    action = ModalAction::ConfirmApply {
                                        keys: state.selected_keys.clone(),
                                        create_restore_point: state.create_restore_point,
                                    };
                                }
                                if localized_button(ui, &cancel_label).clicked() {
                                    action = ModalAction::Close;
                                }
                            });
                        });
                    }

                    if !is_admin {
                        ui.add_space(4.0);
                        let admin_note = raw_text(
                            lang,
                            "⚠️ صلاحيات المسؤول مطلوبة للتطبيق. يمكنك معاينة الخطة والفروقات فقط.",
                            "⚠️ Administrator privileges are required to apply changes. Read-only preview mode.",
                        );
                        localized_wrapped_label_styled(ui, admin_note, |rt| {
                            rt.color(palette.warn_text)
                        });
                    }
                });
        },
    );

    if shell_resp.closed {
        ModalAction::Close
    } else {
        action
    }
}

fn render_plan_warning_banner(
    ui: &mut egui::Ui,
    plan: &TweakPlan,
    lang: AppLang,
    palette: ModalPalette,
) {
    let (unsupported, irreversible, sensitive, restart) = plan_warning_summary(plan);
    let has_errors = !plan.success || unsupported > 0 || !plan.errors.is_empty();
    let has_warnings = has_errors || irreversible > 0 || sensitive > 0;

    if !has_warnings {
        if restart > 0 {
            sub_card_frame(palette).show(ui, |ui| {
                let info = match lang {
                    AppLang::Arabic => format!(
                        "ℹ️ الخطة جاهزة للتطبيق. {} تعديل(ات) تتطلب إعادة تشغيل ويندوز.",
                        restart
                    ),
                    AppLang::English => format!(
                        "ℹ️ Plan ready to apply. {} tweak(s) require a Windows restart.",
                        restart
                    ),
                };
                localized_wrapped_label_styled(ui, &info, |rt| rt.color(palette.accent_secondary));
            });
        }
        return;
    }

    let (fill, border, text_color) = if has_errors {
        (palette.error_fill, palette.error_border, palette.error_text)
    } else {
        (palette.warn_fill, palette.warn_border, palette.warn_text)
    };

    let banner_msg = if has_errors {
        match lang {
            AppLang::Arabic => format!(
                "⚠️ تحذير: تم رصد {} خيار غير مدعوم أو متعارض ({} غير قابل للتراجع، {} حساس، {} يتطلب إعادة تشغيل).",
                unsupported.max(plan.errors.len()),
                irreversible,
                sensitive,
                restart
            ),
            AppLang::English => format!(
                "⚠️ Warning: {} unsupported or conflicting option(s) detected ({} irreversible, {} sensitive, {} require restart).",
                unsupported.max(plan.errors.len()),
                irreversible,
                sensitive,
                restart
            ),
        }
    } else {
        match lang {
            AppLang::Arabic => format!(
                "⚠️ تم تحديد {} تعديل(ات) غير قابلة للتراجع و {} تعديل(ات) حساسة. {} تعديل(ات) تتطلب إعادة تشغيل ويندوز.",
                irreversible, sensitive, restart
            ),
            AppLang::English => format!(
                "⚠️ {} irreversible tweak(s) and {} sensitive tweak(s) selected. {} tweak(s) require a Windows restart.",
                irreversible, sensitive, restart
            ),
        }
    };

    egui::Frame::none()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, border))
        .rounding(egui::Rounding::same(8.0))
        .inner_margin(egui::Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            localized_wrapped_label_styled(ui, &banner_msg, |rt| rt.strong().color(text_color));
        });
}

fn render_advisories_tab(
    ui: &mut egui::Ui,
    plan: &TweakPlan,
    lang: AppLang,
    palette: ModalPalette,
    scroll_max_height: f32,
) {
    egui::ScrollArea::vertical()
        .id_salt("plan_advisories_scroll")
        .max_height(scroll_max_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !plan.errors.is_empty() {
                panel_card_frame(ui, palette).show(ui, |ui| {
                    let err_hdr = tr_text(
                        lang,
                        "❌ أخطاء التحقق من الخطة",
                        "❌ Plan Validation Errors",
                    );
                    localized_colored_label(ui, palette.error_text, &err_hdr);
                    ui.add_space(4.0);
                    for err in &plan.errors {
                        let line = localize_plan_notice_raw(lang, err, None);
                        localized_wrapped_label_styled(ui, line, |rt| rt.color(palette.error_text));
                    }
                });
                ui.add_space(8.0);
            }

            if plan.items.is_empty() {
                let empty_lbl = tr_text(
                    lang,
                    "لم يتم تحديد أي تعديلات للمعاينة.",
                    "No tweaks selected for review.",
                );
                localized_colored_label(ui, palette.muted_text, &empty_lbl);
                return;
            }

            for item in &plan.items {
                render_plan_item_card(ui, item, lang, palette);
                ui.add_space(6.0);
            }
        });
}

fn render_plan_item_card(ui: &mut egui::Ui, item: &PlanItem, lang: AppLang, palette: ModalPalette) {
    let def = find_tweak(&item.key);
    sub_card_frame(palette).show(ui, |ui| {
        let title = if let Some(d) = def {
            raw_text(lang, d.name_ar, d.name_en)
        } else {
            item.key.as_str()
        };
        localized_wrapped_label_styled(ui, title, |rt| rt.strong());
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("[{}]", item.key))
                        .monospace()
                        .size(11.5)
                        .color(palette.accent_secondary),
                )
                .extend(),
            );

            if let Some(d) = def {
                let (risk_lbl, risk_color) = match d.risk_tier {
                    RiskTier::Safe => (tr_text(lang, "[آمن]", "[Safe]"), palette.accent_primary),
                    RiskTier::Caution => (tr_text(lang, "[حذر]", "[Caution]"), palette.warn_text),
                    RiskTier::Advanced => {
                        (tr_text(lang, "[متقدم]", "[Advanced]"), palette.error_text)
                    }
                };
                localized_colored_label(ui, risk_color, &risk_lbl);
            }

            if !item.supported {
                let b = tr_text(lang, "⛔ غير مدعوم", "⛔ Unsupported");
                localized_colored_label(ui, palette.error_text, &b);
            }
            if !item.reversible {
                let b = tr_text(lang, "⚠️ غير قابل للتراجع", "⚠️ Irreversible");
                localized_colored_label(ui, palette.warn_text, &b);
            } else {
                let b = tr_text(lang, "↩️ قابل للاسترجاع", "↩️ Reversible");
                localized_colored_label(ui, palette.accent_primary, &b);
            }
            if item.sensitive {
                let b = tr_text(lang, "🔒 حساس", "🔒 Sensitive");
                localized_colored_label(ui, palette.warn_text, &b);
            }
            if item.requires_restart {
                let b = tr_text(lang, "🔄 يتطلب إعادة تشغيل", "🔄 Restart Required");
                localized_colored_label(ui, palette.accent_secondary, &b);
            }
        });

        for reason in &item.reasons {
            let txt = localize_plan_notice_raw(lang, reason, def);
            localized_wrapped_label_styled(ui, txt, |rt| rt.size(12.0).color(palette.error_text));
        }
        for adv in &item.advisories {
            let txt = localize_plan_notice_raw(lang, adv, def);
            localized_wrapped_label_styled(ui, txt, |rt| rt.size(12.0).color(palette.muted_text));
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_diffs_tab(
    ui: &mut egui::Ui,
    diff_result: Option<&std::result::Result<ProfileDiffReport, String>>,
    show_changed_only: &mut bool,
    diff_search: &mut String,
    ops_expanded: &mut bool,
    lang: AppLang,
    palette: ModalPalette,
    body_scroll_budget: f32,
) {
    let report = match diff_result {
        Some(Ok(r)) => r,
        Some(Err(err)) => {
            panel_card_frame(ui, palette).show(ui, |ui| {
                let msg = match lang {
                    AppLang::Arabic => format!("تعذر حساب فروقات السجل: {}", err),
                    AppLang::English => format!("Unable to compute registry diffs: {}", err),
                };
                localized_wrapped_label_styled(ui, &msg, |rt| rt.color(palette.error_text));
            });
            return;
        }
        None => return,
    };

    let avail_w = ui.available_width();
    let is_narrow = avail_w < 540.0;
    let search_w = if is_narrow {
        (avail_w - 64.0).clamp(110.0, 320.0)
    } else {
        (avail_w - 84.0).clamp(110.0, 240.0)
    };

    // Filter row: checkbox + labeled search bar
    let rtl = lang.is_rtl();
    let changed_only_lbl = tr_text(lang, "إظهار القيم المتغيرة فقط", "Show changed values only");
    let filter_label = tr_text(lang, "تصفية:", "Filter:");
    let search_hint = tr_text(
        lang,
        "🔍 تصفية باسم التعديل أو المفتاح أو المسار...",
        "🔍 Filter by tweak name, key, or path...",
    );
    if is_narrow {
        localized_checkbox(ui, show_changed_only, &changed_only_lbl);
        ui.add_space(4.0);
        layout::horizontal_wrapped_dir(ui, rtl, |ui| {
            localized_labeled_text_edit_singleline(
                ui,
                diff_search,
                &filter_label,
                &search_hint,
                search_w,
            );
        });
    } else {
        layout::horizontal_wrapped_dir(ui, rtl, |ui| {
            localized_checkbox(ui, show_changed_only, &changed_only_lbl);
            ui.add_space(12.0);
            localized_labeled_text_edit_singleline(
                ui,
                diff_search,
                &filter_label,
                &search_hint,
                search_w,
            );
        });
    }

    ui.add_space(6.0);

    let filter_row_h = if is_narrow { 56.0 } else { 32.0 };
    let has_ops = !report.uncovered_operations.is_empty();
    let usable_h = (body_scroll_budget - filter_row_h).max(72.0);
    let (table_max_h, ops_max_h) = if has_ops && *ops_expanded {
        let ops_h = (usable_h * 0.32).clamp(48.0, 96.0);
        let tbl_h = (usable_h - ops_h - 44.0).max(56.0);
        (tbl_h, ops_h)
    } else if has_ops {
        ((usable_h - 44.0).max(60.0), 48.0)
    } else {
        (usable_h.min(260.0), 48.0)
    };

    let filtered = filter_diff_items(report, *show_changed_only, diff_search);

    // Scrollable Monospace Diff Table (stacked cards on narrow viewports, 4-column grid on wide viewports)
    sub_card_frame(palette).show(ui, |ui| {
        if avail_w < 580.0 {
            egui::ScrollArea::vertical()
                .id_salt("plan_diffs_table_scroll")
                .max_height(table_max_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if filtered.is_empty() {
                        let empty = tr_text(
                            lang,
                            "لا توجد فروقات سجل مطابقة للتصفية الحالية.",
                            "No registry diffs match the current filter.",
                        );
                        localized_colored_label(ui, palette.muted_text, &empty);
                    } else {
                        for item in filtered {
                            let val_name = if item.name.is_empty() {
                                "(Default)"
                            } else {
                                item.name.as_str()
                            };
                            let full_path = format!("{}\\{}", item.path, val_name);
                            let prop_str = format_diff_value(&item.proposed_value);
                            let prop_color = if item.will_change {
                                palette.accent_primary
                            } else {
                                palette.muted_text
                            };

                            ui.horizontal_wrapped(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&item.tweak_key)
                                            .monospace()
                                            .strong()
                                            .size(12.0)
                                            .color(palette.accent_secondary),
                                    )
                                    .extend(),
                                );
                                match &item.current_value {
                                    Some(v) => {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(format!(
                                                    "{} -> {}",
                                                    format_diff_value(v),
                                                    prop_str
                                                ))
                                                .monospace()
                                                .size(12.0)
                                                .color(prop_color),
                                            )
                                            .extend(),
                                        );
                                    }
                                    None => {
                                        let not_set = tr_text(lang, "<غير محدد>", "<Not Set>");
                                        localized_label_styled(ui, &not_set, false, |rt| {
                                            rt.italics().size(12.0).color(palette.muted_text)
                                        });
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(format!("-> {}", prop_str))
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(prop_color),
                                            )
                                            .extend(),
                                        );
                                    }
                                }
                            });
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(full_path)
                                        .monospace()
                                        .size(11.5)
                                        .color(palette.muted_text),
                                )
                                .wrap(),
                            );
                            ui.separator();
                        }
                    }
                });
        } else {
            egui::ScrollArea::both()
                .id_salt("plan_diffs_table_scroll")
                .max_height(table_max_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if filtered.is_empty() {
                        let empty = tr_text(
                            lang,
                            "لا توجد فروقات سجل مطابقة للتصفية الحالية.",
                            "No registry diffs match the current filter.",
                        );
                        localized_colored_label(ui, palette.muted_text, &empty);
                    } else {
                        let min_col_w = 70.0;
                        let col_gap = 12.0;
                        let path_col_w = (avail_w - 310.0).clamp(150.0, 360.0);
                        let table_name = raw_text(lang, "فروقات السجل", "Registry Diffs");
                        let row_count = filtered.len() + 1;
                        a11y::table_container(
                            ui,
                            "a11y_plan_registry_diffs_table",
                            table_name,
                            row_count,
                            4,
                            |ui| {
                                egui::Grid::new("plan_registry_diffs_grid")
                                    .num_columns(4)
                                    .striped(true)
                                    .spacing([col_gap, 6.0])
                                    .min_col_width(min_col_w)
                                    .show(ui, |ui| {
                                        let h_tweak = tr_text(lang, "التعديل", "TWEAK");
                                        let h_path = tr_text(
                                            lang,
                                            "مسار السجل والقيمة",
                                            "REGISTRY PATH & VALUE",
                                        );
                                        let h_cur = tr_text(lang, "الحالي", "CURRENT");
                                        let h_prop = tr_text(lang, "المقترح", "PROPOSED");

                                        a11y::table_row(ui, ("a11y_diffs_row", 0usize), 0, |ui| {
                                            a11y::table_column_header(
                                                ui,
                                                ("a11y_diffs_hdr", 0usize),
                                                0,
                                                h_tweak.logical(),
                                                |ui| {
                                                    localized_label_styled(
                                                        ui,
                                                        &h_tweak,
                                                        false,
                                                        |rt| {
                                                            rt.strong()
                                                                .size(11.5)
                                                                .color(palette.muted_text)
                                                        },
                                                    )
                                                },
                                            );
                                            a11y::table_column_header(
                                                ui,
                                                ("a11y_diffs_hdr", 1usize),
                                                1,
                                                h_path.logical(),
                                                |ui| {
                                                    localized_label_styled(
                                                        ui,
                                                        &h_path,
                                                        false,
                                                        |rt| {
                                                            rt.strong()
                                                                .size(11.5)
                                                                .color(palette.muted_text)
                                                        },
                                                    )
                                                },
                                            );
                                            a11y::table_column_header(
                                                ui,
                                                ("a11y_diffs_hdr", 2usize),
                                                2,
                                                h_cur.logical(),
                                                |ui| {
                                                    localized_label_styled(
                                                        ui,
                                                        &h_cur,
                                                        false,
                                                        |rt| {
                                                            rt.strong()
                                                                .size(11.5)
                                                                .color(palette.muted_text)
                                                        },
                                                    )
                                                },
                                            );
                                            a11y::table_column_header(
                                                ui,
                                                ("a11y_diffs_hdr", 3usize),
                                                3,
                                                h_prop.logical(),
                                                |ui| {
                                                    localized_label_styled(
                                                        ui,
                                                        &h_prop,
                                                        false,
                                                        |rt| {
                                                            rt.strong()
                                                                .size(11.5)
                                                                .color(palette.muted_text)
                                                        },
                                                    )
                                                },
                                            );
                                            ui.end_row();
                                        });

                                        for (idx, item) in filtered.iter().enumerate() {
                                            let row_index = idx + 1;
                                            a11y::table_row(
                                                ui,
                                                ("a11y_diffs_row", row_index),
                                                row_index,
                                                |ui| {
                                                    a11y::table_cell(
                                                        ui,
                                                        ("a11y_diffs_cell", row_index, 0usize),
                                                        row_index,
                                                        0,
                                                        item.tweak_key.as_str(),
                                                        |ui| {
                                                            ui.label(
                                                                egui::RichText::new(
                                                                    &item.tweak_key,
                                                                )
                                                                .monospace()
                                                                .size(12.0)
                                                                .color(palette.accent_secondary),
                                                            )
                                                        },
                                                    );

                                                    let val_name = if item.name.is_empty() {
                                                        "(Default)"
                                                    } else {
                                                        item.name.as_str()
                                                    };
                                                    let full_path =
                                                        format!("{}\\{}", item.path, val_name);
                                                    a11y::table_cell(
                                                        ui,
                                                        ("a11y_diffs_cell", row_index, 1usize),
                                                        row_index,
                                                        1,
                                                        full_path.as_str(),
                                                        |ui| {
                                                            ui.scope(|ui| {
                                                                ui.set_max_width(path_col_w);
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        egui::RichText::new(
                                                                            &full_path,
                                                                        )
                                                                        .monospace()
                                                                        .size(12.0),
                                                                    )
                                                                    .wrap(),
                                                                );
                                                            })
                                                            .response
                                                        },
                                                    );

                                                    match &item.current_value {
                                                        Some(v) => {
                                                            let cur_str = format_diff_value(v);
                                                            a11y::table_cell(
                                                                ui,
                                                                (
                                                                    "a11y_diffs_cell",
                                                                    row_index,
                                                                    2usize,
                                                                ),
                                                                row_index,
                                                                2,
                                                                cur_str.as_str(),
                                                                |ui| {
                                                                    ui.label(
                                                                        egui::RichText::new(
                                                                            &cur_str,
                                                                        )
                                                                        .monospace()
                                                                        .size(12.0)
                                                                        .color(palette.muted_text),
                                                                    )
                                                                },
                                                            );
                                                        }
                                                        None => {
                                                            let not_set = tr_text(
                                                                lang,
                                                                "<غير محدد>",
                                                                "<Not Set>",
                                                            );
                                                            a11y::table_cell(
                                                                ui,
                                                                (
                                                                    "a11y_diffs_cell",
                                                                    row_index,
                                                                    2usize,
                                                                ),
                                                                row_index,
                                                                2,
                                                                not_set.logical(),
                                                                |ui| {
                                                                    localized_label_styled(
                                                                        ui,
                                                                        &not_set,
                                                                        false,
                                                                        |rt| {
                                                                            rt.italics()
                                                                                .size(12.0)
                                                                                .color(
                                                                                    palette
                                                                                        .muted_text,
                                                                                )
                                                                        },
                                                                    )
                                                                },
                                                            );
                                                        }
                                                    }

                                                    let prop_str =
                                                        format_diff_value(&item.proposed_value);
                                                    a11y::table_cell(
                                                        ui,
                                                        ("a11y_diffs_cell", row_index, 3usize),
                                                        row_index,
                                                        3,
                                                        prop_str.as_str(),
                                                        |ui| {
                                                            if item.will_change {
                                                                egui::Frame::none()
                                                                    .fill(palette.proposed_fill)
                                                                    .stroke(egui::Stroke::new(
                                                                        1.0,
                                                                        palette.proposed_border,
                                                                    ))
                                                                    .rounding(egui::Rounding::same(
                                                                        4.0,
                                                                    ))
                                                                    .inner_margin(
                                                                        egui::Margin::symmetric(
                                                                            6.0, 2.0,
                                                                        ),
                                                                    )
                                                                    .show(ui, |ui| {
                                                                        ui.label(
                                                                            egui::RichText::new(
                                                                                &prop_str,
                                                                            )
                                                                            .monospace()
                                                                            .size(12.0)
                                                                            .color(
                                                                                palette
                                                                                    .accent_primary,
                                                                            ),
                                                                        );
                                                                    })
                                                                    .response
                                                            } else {
                                                                ui.label(
                                                                    egui::RichText::new(&prop_str)
                                                                        .monospace()
                                                                        .size(12.0)
                                                                        .color(palette.muted_text),
                                                                )
                                                            }
                                                        },
                                                    );
                                                    ui.end_row();
                                                },
                                            );
                                        }
                                    });
                            },
                        );
                    }
                });
        }
    });

    // Collapsible Non-Registry System Operations section
    if !report.uncovered_operations.is_empty() {
        ui.add_space(6.0);
        sub_card_frame(palette).show(ui, |ui| {
            let ops_count = report.uncovered_operations.len();
            let chevron = if *ops_expanded { "▾" } else { "▸" };
            let ops_header = tr_text_lazy(
                lang,
                || format!("{} عمليات النظام خارج السجل ({})", chevron, ops_count),
                || format!("{} Non-Registry System Operations ({})", chevron, ops_count),
            );
            let subtitle = tr_text(
                lang,
                "مهام الخدمات و PowerShell",
                "PowerShell & Service Tasks",
            );
            if ui.available_width() < 520.0 {
                layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                    if localized_button(ui, &ops_header).clicked() {
                        *ops_expanded = !*ops_expanded;
                    }
                    localized_label_styled(ui, &subtitle, false, |rt| {
                        rt.size(11.5).color(palette.muted_text)
                    });
                });
            } else {
                layout::horizontal_dir(ui, rtl, |ui| {
                    if localized_button(ui, &ops_header).clicked() {
                        *ops_expanded = !*ops_expanded;
                    }
                    layout::trailing_controls_row(ui, rtl, |ui| {
                        localized_label_styled(ui, &subtitle, false, |rt| {
                            rt.size(11.5).color(palette.muted_text)
                        });
                    });
                });
            }

            if *ops_expanded {
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("plan_uncovered_ops_scroll")
                    .max_height(ops_max_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for op in &report.uncovered_operations {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(op)
                                        .monospace()
                                        .size(12.0)
                                        .color(palette.muted_text),
                                )
                                .wrap(),
                            );
                        }
                    });
            }
        });
    }
}

fn render_restore_confirm_window(
    ctx: &egui::Context,
    state: &RestoreConfirmModalState,
    focus_controller: &mut ModalFocusController,
    lang: AppLang,
    palette: ModalPalette,
    is_admin: bool,
    is_busy: bool,
) -> ModalAction {
    let mut action = ModalAction::None;
    let screen_size = ctx.screen_rect().size();
    let modal_bounds = viewport_modal_bounds(
        screen_size,
        egui::vec2(24.0, 24.0),
        egui::vec2(620.0, 520.0),
    );
    let modal_width = modal_bounds.x;
    let modal_max_height = modal_bounds.y;
    let is_compact_modal = modal_width < 520.0 || modal_max_height < 420.0;
    let pad_x = if is_compact_modal { 10.0 } else { 16.0 };
    let pad_y = if is_compact_modal { 8.0 } else { 12.0 };

    let dialog_name = raw_text(
        lang,
        "تأكيد استرجاع الإعدادات الافتراضية",
        "Confirm Restore Defaults Dialog",
    );

    let rtl = lang.is_rtl();

    let shell_resp = ModalShell::show(
        ctx,
        focus_controller,
        ModalShellConfig {
            kind: ModalKind::RestoreConfirm,
            window_id: egui::Id::new("restore_confirm_modal_window"),
            window_name: "restore_confirm_modal",
            backdrop_id: egui::Id::new("review_modal_backdrop"),
            a11y_id_salt: "a11y_restore_confirm_dialog",
            header_id_salt: "restore_confirm_modal_header",
            dialog_name: dialog_name.to_owned(),
            close_label: ModalShellConfig::default_close_label(lang),
            backdrop_color: palette.backdrop,
            window_frame: Some(
                egui::Frame::window(&ctx.style())
                    .rounding(egui::Rounding::same(10.0))
                    .stroke(egui::Stroke::new(1.0, palette.border))
                    .inner_margin(egui::Margin::same(0.0)),
            ),
            header_frame: Some(
                egui::Frame::none()
                    .fill(palette.header_fill)
                    .inner_margin(egui::Margin::symmetric(pad_x, pad_y)),
            ),
            viewport_bounds: modal_bounds,
        },
        |ui| {
            let title_size = if is_compact_modal { 14.5 } else { 16.5 };
            let title = raw_text(
                lang,
                "⏮️ تأكيد استرجاع الإعدادات الافتراضية (Rollback)",
                "⏮️ Confirm Restore Defaults (Rollback)",
            );

            ui.set_max_width((modal_width - pad_x * 2.0 - 44.0).max(1.0));
            localized_wrapped_heading_styled(ui, title, 2, |rt| {
                rt.strong()
                    .text_style(named_text_style(TEXT_STYLE_SUBTITLE))
                    .size(title_size)
            });
        },
        |ui| {
            ui.separator();

            // Scrollable Body so footer actions always stay inside viewport bounds
            let footer_reserved = if is_admin { 64.0 } else { 96.0 };
            let header_footer_reserved = if is_admin { 132.0 } else { 164.0 };
            let body_max_h = (ui.available_height() - footer_reserved - pad_y * 2.0 - 16.0)
                .min(modal_max_height - header_footer_reserved - pad_y * 2.0)
                .max(60.0);
            egui::Frame::none()
                .inner_margin(egui::Margin::symmetric(pad_x, pad_y))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("restore_confirm_body_scroll")
                        .max_height(body_max_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            egui::Frame::none()
                                .fill(palette.warn_fill)
                                .stroke(egui::Stroke::new(1.0, palette.warn_border))
                                .rounding(egui::Rounding::same(8.0))
                                .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                                .show(ui, |ui| {
                                    let warn = raw_text(
                                        lang,
                                        "⚠️ سيتم استرجاع جميع تعديلات السجل والخدمات المسجلة إلى قيمها الأصلية المحفوظة في اللقطات.",
                                        "⚠️ All recorded registry, service, and system tweaks will be reverted to their saved snapshot values.",
                                    );
                                    localized_wrapped_label_styled(ui, warn, |rt| {
                                        rt.strong().color(palette.warn_text)
                                    });
                                });

                            ui.add_space(10.0);

                            panel_card_frame(ui, palette).show(ui, |ui| {
                                let snap_hdr = tr_text(
                                    lang,
                                    "📁 مسار آخر لقطة استرجاع:",
                                    "📁 Last Saved Snapshot Path:",
                                );
                                localized_strong(ui, &snap_hdr);
                                ui.add_space(4.0);

                                if let Some(path) = state.last_snapshot.as_deref() {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(path)
                                                .monospace()
                                                .size(12.0)
                                                .color(palette.accent_secondary),
                                        )
                                        .wrap(),
                                    );
                                } else {
                                    let fallback = raw_text(
                                        lang,
                                        "لم تُحفظ لقطة جديدة في هذه الجلسة؛ سيستخدم الاسترجاع أحدث لقطة محفوظة في مجلد النسخ الاحتياطي.",
                                        "No new snapshot saved in this session; rollback will use the latest recorded snapshot in your backup folder.",
                                    );
                                    localized_wrapped_label_styled(ui, fallback, |rt| {
                                        rt.color(palette.muted_text)
                                    });
                                }

                                ui.add_space(10.0);

                                let daemon_notice = if state.daemon_running {
                                    raw_text(
                                        lang,
                                        "🛑 المحسّن التلقائي (Auto-Boost) يعمل حالياً في الخلفية وسيتم إيقافه تلقائياً قبل بدء الاسترجاع.",
                                        "🛑 Background Auto-Boost is currently running and will be stopped automatically before rollback begins.",
                                    )
                                } else {
                                    raw_text(
                                        lang,
                                        "ℹ️ سيتم التأكد من إيقاف المحسّن التلقائي (Auto-Boost) في الخلفية قبل بدء عملية الاسترجاع.",
                                        "ℹ️ Background Auto-Boost will be stopped before rollback starts.",
                                    )
                                };
                                localized_wrapped_label_styled(ui, daemon_notice, |rt| rt);
                            });
                        });
                });

            ui.separator();

            // Footer
            let can_restore = is_admin && !is_busy;
            egui::Frame::none()
                .fill(palette.header_fill)
                .inner_margin(egui::Margin::symmetric(pad_x, pad_y))
                .show(ui, |ui| {
                    layout::trailing_controls_row(ui, rtl, |ui| {
                        let confirm_label = tr_text(lang, "تأكيد والاسترجاع", "Confirm & Restore");
                        let confirm_resp = if can_restore {
                            localized_button_styled_fill(
                                ui,
                                &confirm_label,
                                true,
                                Some(palette.warn_btn_fill),
                                |rt| rt.strong().color(palette.warn_btn_text),
                            )
                        } else {
                            localized_button_styled(ui, &confirm_label, false, |rt| rt.strong())
                        };
                        if confirm_resp.clicked() && can_restore {
                            action = ModalAction::ConfirmRestore;
                        }

                        let cancel_label = tr_text(lang, "إلغاء", "Cancel");
                        if localized_button(ui, &cancel_label).clicked() {
                            action = ModalAction::Close;
                        }
                    });

                    if !is_admin {
                        ui.add_space(4.0);
                        let admin_note = raw_text(
                            lang,
                            "⚠️ صلاحيات المسؤول مطلوبة لاسترجاع الإعدادات.",
                            "⚠️ Administrator privileges are required to restore settings.",
                        );
                        localized_wrapped_label_styled(ui, admin_note, |rt| {
                            rt.color(palette.warn_text)
                        });
                    }
                });
        },
    );

    if shell_resp.closed {
        ModalAction::Close
    } else {
        action
    }
}
