//! Modal plan review & confirmation dialog, rollback confirmation modal,
//! and persistent pending-restart banner for Win-Tweak-GUI.

use eframe::egui;
use eframe::egui::accesskit::Role;
use win_tweak_core::catalog::{find_tweak, RiskTier, TweakDefinition};
use win_tweak_core::models::{ProfileDiffReport, RegistryDiffItem};
use win_tweak_core::plan::{PlanItem, TweakPlan};

use crate::a11y;
use crate::bidi::LocalizedText;
use crate::icons::{inline_icon, vector_close_button, VectorIcon};
use crate::widgets::{
    localized_button, localized_button_styled, localized_checkbox, localized_checkbox_enabled,
    localized_colored_label, localized_label_styled, localized_label_with_icon_styled,
    localized_strong, localized_tab_with_icon, localized_text_edit_singleline,
    localized_wrapped_label,
};
use crate::{raw_text, tr_text, tr_text_lazy, tr_text_wrapped, AppLang, AppTheme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReviewModalTab {
    Advisories,
    Diffs,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RepairTaskKind {
    MicrosoftStore,
    WindowsUpdate,
    AudioAndNetwork,
    PrintSpooler,
    SystemFiles,
}

impl RepairTaskKind {
    pub(crate) fn icon(&self) -> VectorIcon {
        match self {
            RepairTaskKind::MicrosoftStore => VectorIcon::Store,
            RepairTaskKind::WindowsUpdate => VectorIcon::Refresh,
            RepairTaskKind::AudioAndNetwork => VectorIcon::Globe,
            RepairTaskKind::PrintSpooler => VectorIcon::Printer,
            RepairTaskKind::SystemFiles => VectorIcon::Shield,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingConfirmAction {
    RestoreAllDefaults,
    RestoreSnapshotSelected {
        path: std::path::PathBuf,
        filename: String,
        keys: Vec<String>,
    },
    RestoreSnapshotFull {
        path: std::path::PathBuf,
        filename: String,
    },
    UpgradeAllApps,
    Repair(RepairTaskKind),
}

#[derive(Clone, Debug)]
pub(crate) struct ActionConfirmModalState {
    pub action: PendingConfirmAction,
    pub last_snapshot: Option<String>,
    pub daemon_running: bool,
    pub winget_available: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum ActiveModal {
    PlanReview(Box<PlanReviewModalState>),
    ActionConfirm(ActionConfirmModalState),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ModalAction {
    None,
    Close,
    ConfirmApply {
        keys: Vec<String>,
        create_restore_point: bool,
    },
    ConfirmAction(PendingConfirmAction),
}

#[derive(Clone, Copy)]
struct ModalPalette {
    backdrop: egui::Color32,
    header_fill: egui::Color32,
    border: egui::Color32,
    accent_primary: egui::Color32,
    accent_secondary: egui::Color32,
    muted_text: egui::Color32,
    warn_text: egui::Color32,
    warn_fill: egui::Color32,
    warn_border: egui::Color32,
    error_text: egui::Color32,
    error_fill: egui::Color32,
    error_border: egui::Color32,
    proposed_fill: egui::Color32,
    proposed_border: egui::Color32,
    primary_btn_fill: egui::Color32,
    primary_btn_text: egui::Color32,
    card_fill: egui::Color32,
    inner_card_fill: egui::Color32,
}

fn panel_card_frame(ui: &egui::Ui, palette: ModalPalette) -> egui::Frame {
    egui::Frame::group(ui.style())
        .rounding(egui::Rounding::same(8.0))
        .fill(palette.card_fill)
        .inner_margin(egui::Margin::symmetric(12.0, 10.0))
}

fn sub_card_frame(palette: ModalPalette) -> egui::Frame {
    egui::Frame::none()
        .fill(palette.inner_card_fill)
        .rounding(egui::Rounding::same(6.0))
        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
}
fn modal_palette(theme: AppTheme) -> ModalPalette {
    match theme {
        AppTheme::DarkObsidian => ModalPalette {
            backdrop: egui::Color32::from_rgba_unmultiplied(8, 11, 16, 195),
            header_fill: egui::Color32::from_rgb(13, 17, 23),
            border: egui::Color32::from_rgb(56, 68, 77),
            accent_primary: egui::Color32::from_rgb(78, 222, 163),
            accent_secondary: egui::Color32::from_rgb(123, 208, 255),
            muted_text: egui::Color32::from_rgb(148, 163, 184),
            warn_text: egui::Color32::from_rgb(255, 185, 95),
            warn_fill: egui::Color32::from_rgba_unmultiplied(245, 158, 11, 26),
            warn_border: egui::Color32::from_rgb(217, 119, 6),
            error_text: egui::Color32::from_rgb(252, 165, 165),
            error_fill: egui::Color32::from_rgba_unmultiplied(239, 68, 68, 30),
            error_border: egui::Color32::from_rgb(220, 38, 38),
            proposed_fill: egui::Color32::from_rgba_unmultiplied(16, 185, 129, 36),
            proposed_border: egui::Color32::from_rgb(16, 185, 129),
            primary_btn_fill: egui::Color32::from_rgb(16, 185, 129),
            primary_btn_text: egui::Color32::from_rgb(0, 33, 19),
            card_fill: AppTheme::DarkObsidian.palette().card_fill,
            inner_card_fill: AppTheme::DarkObsidian.palette().inner_card_fill,
        },
        AppTheme::MidnightOled => ModalPalette {
            backdrop: egui::Color32::from_rgba_unmultiplied(0, 0, 0, 215),
            header_fill: egui::Color32::from_rgb(4, 4, 4),
            border: egui::Color32::from_rgb(48, 48, 48),
            accent_primary: egui::Color32::from_rgb(0, 255, 136),
            accent_secondary: egui::Color32::from_rgb(96, 210, 255),
            muted_text: egui::Color32::from_rgb(165, 165, 165),
            warn_text: egui::Color32::from_rgb(255, 196, 86),
            warn_fill: egui::Color32::from_rgba_unmultiplied(245, 158, 11, 28),
            warn_border: egui::Color32::from_rgb(245, 158, 11),
            error_text: egui::Color32::from_rgb(255, 130, 130),
            error_fill: egui::Color32::from_rgba_unmultiplied(239, 68, 68, 34),
            error_border: egui::Color32::from_rgb(239, 68, 68),
            proposed_fill: egui::Color32::from_rgba_unmultiplied(0, 255, 136, 30),
            proposed_border: egui::Color32::from_rgb(0, 255, 136),
            primary_btn_fill: egui::Color32::from_rgb(0, 255, 136),
            primary_btn_text: egui::Color32::from_rgb(0, 0, 0),
            card_fill: AppTheme::MidnightOled.palette().card_fill,
            inner_card_fill: AppTheme::MidnightOled.palette().inner_card_fill,
        },
        AppTheme::CyberNeon => ModalPalette {
            backdrop: egui::Color32::from_rgba_unmultiplied(6, 9, 18, 205),
            header_fill: egui::Color32::from_rgb(12, 18, 32),
            border: egui::Color32::from_rgb(76, 29, 149),
            accent_primary: egui::Color32::from_rgb(52, 211, 153),
            accent_secondary: egui::Color32::from_rgb(0, 240, 255),
            muted_text: egui::Color32::from_rgb(148, 197, 224),
            warn_text: egui::Color32::from_rgb(253, 186, 116),
            warn_fill: egui::Color32::from_rgba_unmultiplied(245, 158, 11, 30),
            warn_border: egui::Color32::from_rgb(245, 158, 11),
            error_text: egui::Color32::from_rgb(253, 164, 175),
            error_fill: egui::Color32::from_rgba_unmultiplied(244, 63, 94, 34),
            error_border: egui::Color32::from_rgb(244, 63, 94),
            proposed_fill: egui::Color32::from_rgba_unmultiplied(52, 211, 153, 34),
            proposed_border: egui::Color32::from_rgb(52, 211, 153),
            primary_btn_fill: egui::Color32::from_rgb(168, 85, 247),
            primary_btn_text: egui::Color32::from_rgb(255, 255, 255),
            card_fill: AppTheme::CyberNeon.palette().card_fill,
            inner_card_fill: AppTheme::CyberNeon.palette().inner_card_fill,
        },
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

fn localize_plan_notice(
    lang: AppLang,
    raw: &str,
    def: Option<&TweakDefinition>,
    max_chars: usize,
) -> LocalizedText {
    if lang == AppLang::English {
        return LocalizedText::plain(raw);
    }
    if let Some(ar) = def.and_then(|d| {
        if d.advisory_en == Some(raw) {
            d.advisory_ar
        } else {
            None
        }
    }) {
        return tr_text_wrapped(lang, ar, raw, max_chars);
    }
    let translated = match raw {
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
    };
    tr_text_wrapped(lang, translated, raw, max_chars)
}

pub(crate) fn plan_warning_summary(plan: &TweakPlan) -> (usize, usize, usize, usize) {
    let unsupported = plan.items.iter().filter(|i| !i.supported).count();
    let irreversible = plan.items.iter().filter(|i| !i.reversible).count();
    let sensitive = plan.items.iter().filter(|i| i.sensitive).count();
    let restart = plan.items.iter().filter(|i| i.requires_restart).count();
    (unsupported, irreversible, sensitive, restart)
}

pub(crate) fn filter_diff_items<'a>(
    report: &'a ProfileDiffReport,
    show_changed_only: bool,
    query: &str,
) -> Vec<&'a RegistryDiffItem> {
    let q = query.trim().to_ascii_lowercase();
    report
        .items
        .iter()
        .filter(|item| !show_changed_only || item.will_change)
        .filter(|item| {
            if q.is_empty() {
                return true;
            }
            item.tweak_key.to_ascii_lowercase().contains(&q)
                || item.path.to_ascii_lowercase().contains(&q)
                || item.name.to_ascii_lowercase().contains(&q)
        })
        .collect()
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
                    ui.horizontal(|ui| {
                        let is_rtl = lang == AppLang::Arabic;
                        let heading = tr_text_lazy(
                            lang,
                            || {
                                format!(
                                    "إعادة التشغيل مطلوبة: {} تعديل(ات) مطبّقة تحتاج إلى إعادة تشغيل ويندوز لتفعيلها بالكامل.",
                                    count
                                )
                            },
                            || {
                                format!(
                                    "Restart Required: {} applied tweak(s) require a Windows reboot to take full effect.",
                                    count
                                )
                            },
                        );
                        localized_label_with_icon_styled(
                            ui,
                            VectorIcon::Refresh,
                            is_rtl,
                            14.0,
                            palette.warn_text,
                            &heading,
                            true,
                            |rt| rt.strong().color(palette.warn_text),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let dismiss_label = tr_text(lang, "تجاهل", "Dismiss");
                            if localized_button(ui, &dismiss_label).clicked() {
                                dismiss_clicked = true;
                            }
                        });
                    });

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
                    let max_chars = ((ui.available_width() - 24.0) / 7.5).max(36.0) as usize;
                    let list_text = tr_text_wrapped(lang, &list_str, &list_str, max_chars);
                    localized_label_styled(ui, &list_text, true, |rt| {
                        rt.size(12.0).color(palette.muted_text)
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
    lang: AppLang,
    theme: AppTheme,
    is_admin: bool,
    is_busy: bool,
) -> ModalAction {
    let palette = modal_palette(theme);
    let screen_rect = ctx.screen_rect();

    // Dimmed modal backdrop blocking interaction with background shell
    egui::Area::new(egui::Id::new("review_modal_backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(screen_rect.min)
        .interactable(true)
        .show(ctx, |ui| {
            let (rect, _resp) = ui.allocate_exact_size(screen_rect.size(), egui::Sense::click());
            ui.painter().rect_filled(rect, 0.0, palette.backdrop);
        });

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        return ModalAction::Close;
    }

    match modal {
        ActiveModal::PlanReview(state) => {
            render_plan_review_window(ctx, state, lang, theme, palette, is_admin, is_busy)
        }
        ActiveModal::ActionConfirm(state) => {
            render_action_confirm_window(ctx, state, lang, palette, is_admin, is_busy)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_plan_review_window(
    ctx: &egui::Context,
    state: &mut PlanReviewModalState,
    lang: AppLang,
    _theme: AppTheme,
    palette: ModalPalette,
    is_admin: bool,
    is_busy: bool,
) -> ModalAction {
    let mut action = ModalAction::None;
    let screen_size = ctx.screen_rect().size();
    let modal_width = (screen_size.x - 48.0).clamp(520.0, 920.0);
    let modal_max_height = (screen_size.y - 48.0).clamp(420.0, 720.0);

    let dialog_name = raw_text(lang, "مراجعة التعديلات المختارة", "Review Selected Changes");

    egui::Window::new("plan_review_modal")
        .id(egui::Id::new("plan_review_modal_window"))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .min_width(modal_width)
        .max_width(modal_width)
        .max_height(modal_max_height)
        .frame(
            egui::Frame::window(&ctx.style())
                .rounding(egui::Rounding::same(10.0))
                .stroke(egui::Stroke::new(1.0, palette.border))
                .inner_margin(egui::Margin::same(0.0)),
        )
        .show(ctx, |ui| {
            a11y::landmark_region(
                ui,
                "a11y_plan_review_dialog",
                Role::Dialog,
                dialog_name,
                |ui| {
                    // ---- Modal Header ----
                    egui::Frame::none()
                        .fill(palette.header_fill)
                        .inner_margin(egui::Margin::symmetric(16.0, 12.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let is_rtl = lang == AppLang::Arabic;
                                let count = state.selected_keys.len();
                                let (header_icon, icon_color, title) = if state.confirm_mode {
                                    (
                                        VectorIcon::Check,
                                        palette.accent_primary,
                                        tr_text_lazy(
                                            lang,
                                            || format!("مراجعة وتأكيد التعديلات ({} تعديل)", count),
                                            || format!("Review Selected Changes ({} Tweaks)", count),
                                        ),
                                    )
                                } else {
                                    (
                                        VectorIcon::Clipboard,
                                        palette.accent_secondary,
                                        tr_text_lazy(
                                            lang,
                                            || format!("معاينة خطة التعديلات ({} تعديل)", count),
                                            || format!("Preview Execution Plan ({} Tweaks)", count),
                                        ),
                                    )
                                };
                                localized_label_with_icon_styled(
                                    ui,
                                    header_icon,
                                    is_rtl,
                                    16.0,
                                    icon_color,
                                    &title,
                                    false,
                                    |rt| rt.strong().size(17.0),
                                );

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if vector_close_button(
                                            ui,
                                            raw_text(lang, "إغلاق النافذة", "Close modal"),
                                            palette.muted_text,
                                        )
                                        .clicked()
                                        {
                                            action = ModalAction::Close;
                                        }
                                    },
                                );
                            });
                        });

                    ui.separator();

                    // ---- Modal Body ----
                    egui::Frame::none()
                        .inner_margin(egui::Margin::symmetric(16.0, 12.0))
                        .show(ui, |ui| {
                            if state.loading {
                                ui.add_space(24.0);
                                ui.vertical_centered(|ui| {
                                    ui.spinner();
                                    ui.add_space(10.0);
                                    let loading_msg = tr_text(
                                        lang,
                                        "جارٍ تحليل خطة التنفيذ وفحص فروقات السجل (Dry-Run)...",
                                        "Analyzing execution plan and computing dry-run registry diffs...",
                                    );
                                    localized_label_styled(ui, &loading_msg, true, |rt| {
                                        rt.color(palette.accent_secondary)
                                    });
                                });
                                ui.add_space(24.0);
                            } else if let Some(plan) = state.plan.as_ref() {
                                render_plan_warning_banner(ui, plan, lang, palette);
                                ui.add_space(10.0);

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

                                let tablist_name = raw_text(
                                    lang,
                                    "تبويبات مراجعة الخطة",
                                    "Plan Review Sections",
                                );
                                a11y::landmark_region(
                                    ui,
                                    "a11y_plan_review_tabs",
                                    Role::TabList,
                                    tablist_name,
                                    |ui| {
                                        sub_card_frame(palette).show(ui, |ui| {
                                            let is_rtl = lang == AppLang::Arabic;
                                            ui.horizontal_wrapped(|ui| {
                                                let adv_tab_label = tr_text_lazy(
                                                    lang,
                                                    || {
                                                        format!(
                                                            "التنبيهات والتأثير ({})",
                                                            advisory_count
                                                        )
                                                    },
                                                    || {
                                                        format!(
                                                            "Advisories & Impact ({})",
                                                            advisory_count
                                                        )
                                                    },
                                                );
                                                if localized_tab_with_icon(
                                                    ui,
                                                    state.active_tab == ReviewModalTab::Advisories,
                                                    VectorIcon::Warning,
                                                    is_rtl,
                                                    &adv_tab_label,
                                                )
                                                .clicked()
                                                {
                                                    state.active_tab = ReviewModalTab::Advisories;
                                                }

                                                let diff_tab_label = tr_text_lazy(
                                                    lang,
                                                    || {
                                                        format!(
                                                            "فروقات السجل والنظام ({} تغيير)",
                                                            diff_changes_count
                                                        )
                                                    },
                                                    || {
                                                        format!(
                                                            "Registry & System Diffs ({} changes)",
                                                            diff_changes_count
                                                        )
                                                    },
                                                );
                                                if localized_tab_with_icon(
                                                    ui,
                                                    state.active_tab == ReviewModalTab::Diffs,
                                                    VectorIcon::Diff,
                                                    is_rtl,
                                                    &diff_tab_label,
                                                )
                                                .clicked()
                                                {
                                                    state.active_tab = ReviewModalTab::Diffs;
                                                }
                                            });
                                        });
                                    },
                                );

                                ui.add_space(10.0);

                                match state.active_tab {
                                    ReviewModalTab::Advisories => {
                                        render_advisories_tab(ui, plan, lang, palette);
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
                                        );
                                    }
                                }
                            }
                        });

                    ui.separator();

                    // ---- Sticky Modal Footer ----
                    let plan_ready = state.plan.as_ref().is_some_and(|p| p.success);
                    let can_confirm = !state.loading && plan_ready && is_admin && !is_busy;

                    egui::Frame::none()
                        .fill(palette.header_fill)
                        .inner_margin(egui::Margin::symmetric(16.0, 10.0))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                let rp_label = tr_text(
                                    lang,
                                    "إنشاء نقطة استعادة نظام ويندوز قبل التطبيق",
                                    "Create a Windows System Restore point before applying",
                                );
                                localized_checkbox_enabled(
                                    ui,
                                    is_admin && !is_busy && !state.loading,
                                    &mut state.create_restore_point,
                                    &rp_label,
                                );

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let count = state.selected_keys.len();
                                        let confirm_label = tr_text_lazy(
                                            lang,
                                            || format!("تأكيد والتطبيق ({})", count),
                                            || format!("Confirm & Apply ({})", count),
                                        );
                                        let confirm_resp = if can_confirm {
                                            let btn = egui::Button::new(
                                                egui::RichText::new(confirm_label.visual())
                                                    .strong()
                                                    .color(palette.primary_btn_text),
                                            )
                                            .fill(palette.primary_btn_fill);
                                            let r = ui.add(btn);
                                            a11y::set_accessible_name(
                                                ui.ctx(),
                                                r.id,
                                                confirm_label.logical(),
                                            );
                                            r
                                        } else {
                                            localized_button_styled(
                                                ui,
                                                &confirm_label,
                                                false,
                                                |rt| rt.strong(),
                                            )
                                        };
                                        if confirm_resp.clicked() && can_confirm {
                                            action = ModalAction::ConfirmApply {
                                                keys: state.selected_keys.clone(),
                                                create_restore_point: state.create_restore_point,
                                            };
                                        }

                                        let cancel_label = tr_text(lang, "إلغاء", "Cancel");
                                        if localized_button(ui, &cancel_label).clicked() {
                                            action = ModalAction::Close;
                                        }
                                    },
                                );
                            });

                            if !is_admin {
                                ui.add_space(4.0);
                                let admin_note = tr_text(
                                    lang,
                                    "صلاحيات المسؤول مطلوبة للتطبيق. يمكنك معاينة الخطة والفروقات فقط.",
                                    "Administrator privileges are required to apply changes. Read-only preview mode.",
                                );
                                localized_label_with_icon_styled(
                                    ui,
                                    VectorIcon::Warning,
                                    lang == AppLang::Arabic,
                                    13.0,
                                    palette.warn_text,
                                    &admin_note,
                                    true,
                                    |rt| rt.color(palette.warn_text),
                                );
                            }
                        });
                },
            );
        });

    action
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

    let is_rtl = lang == AppLang::Arabic;
    if !has_warnings {
        if restart > 0 {
            sub_card_frame(palette).show(ui, |ui| {
                let info = tr_text_lazy(
                    lang,
                    || {
                        format!(
                            "الخطة جاهزة للتطبيق. {} تعديل(ات) تتطلب إعادة تشغيل ويندوز.",
                            restart
                        )
                    },
                    || {
                        format!(
                            "Plan ready to apply. {} tweak(s) require a Windows restart.",
                            restart
                        )
                    },
                );
                localized_label_with_icon_styled(
                    ui,
                    VectorIcon::Info,
                    is_rtl,
                    14.0,
                    palette.accent_secondary,
                    &info,
                    true,
                    |rt| rt.color(palette.accent_secondary),
                );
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
        tr_text_lazy(
            lang,
            || {
                format!(
                    "تحذير: تم رصد {} خيار غير مدعوم أو متعارض ({} غير قابل للتراجع، {} حساس، {} يتطلب إعادة تشغيل).",
                    unsupported.max(plan.errors.len()),
                    irreversible,
                    sensitive,
                    restart
                )
            },
            || {
                format!(
                    "Warning: {} unsupported or conflicting option(s) detected ({} irreversible, {} sensitive, {} require restart).",
                    unsupported.max(plan.errors.len()),
                    irreversible,
                    sensitive,
                    restart
                )
            },
        )
    } else {
        tr_text_lazy(
            lang,
            || {
                format!(
                    "تم تحديد {} تعديل(ات) غير قابلة للتراجع و {} تعديل(ات) حساسة. {} تعديل(ات) تتطلب إعادة تشغيل ويندوز.",
                    irreversible, sensitive, restart
                )
            },
            || {
                format!(
                    "{} irreversible tweak(s) and {} sensitive tweak(s) selected. {} tweak(s) require a Windows restart.",
                    irreversible, sensitive, restart
                )
            },
        )
    };

    egui::Frame::none()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, border))
        .rounding(egui::Rounding::same(8.0))
        .inner_margin(egui::Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            localized_label_with_icon_styled(
                ui,
                VectorIcon::Warning,
                is_rtl,
                14.0,
                text_color,
                &banner_msg,
                true,
                |rt| rt.strong().color(text_color),
            );
        });
}

fn render_advisories_tab(
    ui: &mut egui::Ui,
    plan: &TweakPlan,
    lang: AppLang,
    palette: ModalPalette,
) {
    let max_chars = ((ui.available_width() - 48.0) / 7.5).max(36.0) as usize;

    egui::ScrollArea::vertical()
        .id_salt("plan_advisories_scroll")
        .max_height(330.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !plan.errors.is_empty() {
                panel_card_frame(ui, palette).show(ui, |ui| {
                    let err_hdr = tr_text(lang, "أخطاء التحقق من الخطة", "Plan Validation Errors");
                    localized_label_with_icon_styled(
                        ui,
                        VectorIcon::Error,
                        lang == AppLang::Arabic,
                        14.0,
                        palette.error_text,
                        &err_hdr,
                        false,
                        |rt| rt.strong().color(palette.error_text),
                    );
                    ui.add_space(4.0);
                    for err in &plan.errors {
                        let line = localize_plan_notice(lang, err, None, max_chars);
                        localized_label_styled(ui, &line, true, |rt| rt.color(palette.error_text));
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
                render_plan_item_card(ui, item, lang, palette, max_chars);
                ui.add_space(6.0);
            }
        });
}

fn render_plan_item_card(
    ui: &mut egui::Ui,
    item: &PlanItem,
    lang: AppLang,
    palette: ModalPalette,
    max_chars: usize,
) {
    let def = find_tweak(&item.key);
    sub_card_frame(palette).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let title = if let Some(d) = def {
                tr_text(lang, d.name_ar, d.name_en)
            } else {
                LocalizedText::plain(&item.key)
            };
            localized_strong(ui, &title);
            ui.label(
                egui::RichText::new(format!("[{}]", item.key))
                    .monospace()
                    .size(11.5)
                    .color(palette.accent_secondary),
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
                inline_icon(ui, VectorIcon::Error, 12.0, palette.error_text);
                let b = tr_text(lang, "غير مدعوم", "Unsupported");
                localized_colored_label(ui, palette.error_text, &b);
            }
            if !item.reversible {
                inline_icon(ui, VectorIcon::Warning, 12.0, palette.warn_text);
                let b = tr_text(lang, "غير قابل للتراجع", "Irreversible");
                localized_colored_label(ui, palette.warn_text, &b);
            } else {
                inline_icon(ui, VectorIcon::Rollback, 12.0, palette.accent_primary);
                let b = tr_text(lang, "قابل للاسترجاع", "Reversible");
                localized_colored_label(ui, palette.accent_primary, &b);
            }
            if item.sensitive {
                inline_icon(ui, VectorIcon::Lock, 12.0, palette.warn_text);
                let b = tr_text(lang, "حساس", "Sensitive");
                localized_colored_label(ui, palette.warn_text, &b);
            }
            if item.requires_restart {
                inline_icon(ui, VectorIcon::Refresh, 12.0, palette.accent_secondary);
                let b = tr_text(lang, "يتطلب إعادة تشغيل", "Restart Required");
                localized_colored_label(ui, palette.accent_secondary, &b);
            }
        });

        for reason in &item.reasons {
            let txt = localize_plan_notice(lang, reason, def, max_chars);
            localized_label_styled(ui, &txt, true, |rt| rt.size(12.0).color(palette.error_text));
        }
        for adv in &item.advisories {
            let txt = localize_plan_notice(lang, adv, def, max_chars);
            localized_label_styled(ui, &txt, true, |rt| rt.size(12.0).color(palette.muted_text));
        }
    });
}

fn render_diffs_tab(
    ui: &mut egui::Ui,
    diff_result: Option<&std::result::Result<ProfileDiffReport, String>>,
    show_changed_only: &mut bool,
    diff_search: &mut String,
    ops_expanded: &mut bool,
    lang: AppLang,
    palette: ModalPalette,
) {
    let report = match diff_result {
        Some(Ok(r)) => r,
        Some(Err(err)) => {
            panel_card_frame(ui, palette).show(ui, |ui| {
                let msg = tr_text_lazy(
                    lang,
                    || format!("تعذر حساب فروقات السجل: {}", err),
                    || format!("Unable to compute registry diffs: {}", err),
                );
                localized_label_styled(ui, &msg, true, |rt| rt.color(palette.error_text));
            });
            return;
        }
        None => return,
    };

    // Filter row: checkbox + search bar
    ui.horizontal_wrapped(|ui| {
        let changed_only_lbl =
            tr_text(lang, "إظهار القيم المتغيرة فقط", "Show changed values only");
        localized_checkbox(ui, show_changed_only, &changed_only_lbl);

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let search_hint = tr_text(
                lang,
                "تصفية مسارات السجل أو مفاتيح التعديلات...",
                "Filter registry paths or tweak keys...",
            );
            localized_text_edit_singleline(ui, diff_search, &search_hint, 260.0);
            inline_icon(ui, VectorIcon::Search, 13.0, palette.muted_text);
        });
    });

    ui.add_space(8.0);

    let filtered = filter_diff_items(report, *show_changed_only, diff_search);

    // Scrollable Monospace Diff Table
    sub_card_frame(palette).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("plan_diffs_table_scroll")
            .max_height(210.0)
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
                    egui::Grid::new("plan_registry_diffs_grid")
                        .num_columns(4)
                        .striped(true)
                        .spacing([12.0, 6.0])
                        .min_col_width(70.0)
                        .show(ui, |ui| {
                            let h_tweak = tr_text(lang, "التعديل", "TWEAK");
                            let h_path =
                                tr_text(lang, "مسار السجل والقيمة", "REGISTRY PATH & VALUE");
                            let h_cur = tr_text(lang, "الحالي", "CURRENT");
                            let h_prop = tr_text(lang, "المقترح", "PROPOSED");

                            localized_label_styled(ui, &h_tweak, false, |rt| {
                                rt.strong().size(11.5).color(palette.muted_text)
                            });
                            localized_label_styled(ui, &h_path, false, |rt| {
                                rt.strong().size(11.5).color(palette.muted_text)
                            });
                            localized_label_styled(ui, &h_cur, false, |rt| {
                                rt.strong().size(11.5).color(palette.muted_text)
                            });
                            localized_label_styled(ui, &h_prop, false, |rt| {
                                rt.strong().size(11.5).color(palette.muted_text)
                            });
                            ui.end_row();

                            for item in filtered {
                                ui.label(
                                    egui::RichText::new(&item.tweak_key)
                                        .monospace()
                                        .size(12.0)
                                        .color(palette.accent_secondary),
                                );

                                let val_name = if item.name.is_empty() {
                                    "(Default)"
                                } else {
                                    item.name.as_str()
                                };
                                let full_path = format!("{}\\{}", item.path, val_name);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(full_path).monospace().size(12.0),
                                    )
                                    .wrap(),
                                );

                                match &item.current_value {
                                    Some(v) => {
                                        ui.label(
                                            egui::RichText::new(format_diff_value(v))
                                                .monospace()
                                                .size(12.0)
                                                .color(palette.muted_text),
                                        );
                                    }
                                    None => {
                                        let not_set = tr_text(lang, "<غير محدد>", "<Not Set>");
                                        localized_label_styled(ui, &not_set, false, |rt| {
                                            rt.italics().size(12.0).color(palette.muted_text)
                                        });
                                    }
                                }

                                let prop_str = format_diff_value(&item.proposed_value);
                                if item.will_change {
                                    egui::Frame::none()
                                        .fill(palette.proposed_fill)
                                        .stroke(egui::Stroke::new(1.0, palette.proposed_border))
                                        .rounding(egui::Rounding::same(4.0))
                                        .inner_margin(egui::Margin::symmetric(6.0, 2.0))
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(prop_str)
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(palette.accent_primary),
                                            );
                                        });
                                } else {
                                    ui.label(
                                        egui::RichText::new(prop_str)
                                            .monospace()
                                            .size(12.0)
                                            .color(palette.muted_text),
                                    );
                                }
                                ui.end_row();
                            }
                        });
                }
            });
    });

    // Collapsible Non-Registry System Operations section
    if !report.uncovered_operations.is_empty() {
        ui.add_space(8.0);
        sub_card_frame(palette).show(ui, |ui| {
            let ops_count = report.uncovered_operations.len();
            let chevron = if *ops_expanded { "▾" } else { "▸" };
            let ops_header = tr_text_lazy(
                lang,
                || format!("{} عمليات النظام خارج السجل ({})", chevron, ops_count),
                || format!("{} Non-Registry System Operations ({})", chevron, ops_count),
            );
            ui.horizontal(|ui| {
                if localized_button(ui, &ops_header).clicked() {
                    *ops_expanded = !*ops_expanded;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let subtitle = tr_text(
                        lang,
                        "مهام الخدمات و PowerShell",
                        "PowerShell & Service Tasks",
                    );
                    localized_label_styled(ui, &subtitle, false, |rt| {
                        rt.size(11.5).color(palette.muted_text)
                    });
                });
            });

            if *ops_expanded {
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("plan_uncovered_ops_scroll")
                    .max_height(88.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for op in &report.uncovered_operations {
                            if let Some((key, desc)) = op.split_once(':') {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("{}:", key.trim()))
                                            .monospace()
                                            .strong()
                                            .size(12.0)
                                            .color(palette.warn_text),
                                    );
                                    ui.label(
                                        egui::RichText::new(desc.trim())
                                            .monospace()
                                            .size(12.0)
                                            .color(palette.muted_text),
                                    );
                                });
                            } else {
                                ui.label(
                                    egui::RichText::new(op)
                                        .monospace()
                                        .size(12.0)
                                        .color(palette.muted_text),
                                );
                            }
                        }
                    });
            }
        });
    }
}

fn render_action_confirm_window(
    ctx: &egui::Context,
    state: &ActionConfirmModalState,
    lang: AppLang,
    palette: ModalPalette,
    is_admin: bool,
    is_busy: bool,
) -> ModalAction {
    let mut action = ModalAction::None;
    let screen_size = ctx.screen_rect().size();
    let modal_width = (screen_size.x - 64.0).clamp(420.0, 620.0);
    let is_rtl = lang == AppLang::Arabic;

    let (header_icon, dialog_name_ar, dialog_name_en, title_ar, title_en, warn_ar, warn_en) =
        match &state.action {
            PendingConfirmAction::RestoreAllDefaults => (
                VectorIcon::Rollback,
                "تأكيد استرجاع الإعدادات الافتراضية",
                "Confirm Restore Defaults Dialog",
                "تأكيد استرجاع الإعدادات الافتراضية (Rollback)",
                "Confirm Restore Defaults (Rollback)",
                "سيتم استرجاع جميع تعديلات السجل والخدمات المسجلة إلى قيمها الأصلية المحفوظة في اللقطات.",
                "All recorded registry, service, and system tweaks will be reverted to their saved snapshot values.",
            ),
            PendingConfirmAction::RestoreSnapshotSelected { .. } => (
                VectorIcon::Rollback,
                "تأكيد استرجاع التعديلات المحددة",
                "Confirm Restore Selected Tweaks Dialog",
                "تأكيد استرجاع التعديلات المحددة",
                "Confirm Restore Selected Tweaks",
                "سيتم استرجاع التعديلات المحددة فقط من هذه اللقطة إلى قيمها الأصلية المسجلة.",
                "Only the selected tweaks from this snapshot will be reverted to their original recorded values.",
            ),
            PendingConfirmAction::RestoreSnapshotFull { .. } => (
                VectorIcon::Rollback,
                "تأكيد استرجاع اللقطة بالكامل",
                "Confirm Restore Full Snapshot Dialog",
                "تأكيد استرجاع اللقطة بالكامل",
                "Confirm Restore Full Snapshot",
                "سيتم استرجاع جميع التعديلات المتبقية في هذه اللقطة إلى حالتها السابقة المحفوظة.",
                "All pending tweaks recorded in this snapshot will be reverted to their saved original state.",
            ),
            PendingConfirmAction::UpgradeAllApps => (
                VectorIcon::Refresh,
                "تأكيد ترقية جميع التطبيقات المثبتة",
                "Confirm Upgrade All Installed Apps Dialog",
                "تأكيد ترقية جميع التطبيقات المثبتة",
                "Confirm Upgrade All Installed Apps",
                "سيتم تشغيل WinGet لترقية جميع التطبيقات المثبتة على النظام بصمت؛ قد تُغلق بعض البرامج المفتوحة أثناء التحديث.",
                "WinGet will silently upgrade all installed applications on this system; open applications may close or restart during updates.",
            ),
            PendingConfirmAction::Repair(kind) => match kind {
                RepairTaskKind::MicrosoftStore => (
                    kind.icon(),
                    "تأكيد إصلاح متجر مايكروسوفت",
                    "Confirm Repair Microsoft Store Dialog",
                    "تأكيد إصلاح متجر مايكروسوفت",
                    "Confirm Repair Microsoft Store",
                    "سيتم إعادة تسجيل حزم متجر مايكروسوفت ومسح ذاكرة التخزين المؤقت (wsreset).",
                    "This will re-register Microsoft Store AppX packages and reset the Store cache (wsreset).",
                ),
                RepairTaskKind::WindowsUpdate => (
                    kind.icon(),
                    "تأكيد إصلاح تحديثات ويندوز",
                    "Confirm Repair Windows Update Dialog",
                    "تأكيد إصلاح تحديثات ويندوز",
                    "Confirm Repair Windows Update",
                    "سيتم إيقاف خدمات تحديث ويندوز مؤقتاً وتفريغ مجلد SoftwareDistribution ثم إعادة تشغيل الخدمات.",
                    "Windows Update services will be stopped temporarily, the SoftwareDistribution cache cleared, and services restored.",
                ),
                RepairTaskKind::AudioAndNetwork => (
                    kind.icon(),
                    "تأكيد إصلاح الصوت والشبكة",
                    "Confirm Repair Audio & Network Dialog",
                    "تأكيد إصلاح الصوت والشبكة",
                    "Confirm Repair Audio & Network",
                    "سيتم إعادة تشغيل خدمات الصوت وإعادة ضبط Winsock ومكدس TCP/IP؛ قد ينقطع الاتصال بالإنترنت مؤقتاً.",
                    "Audio services will be restarted and the Winsock & TCP/IP stack reset; active network connections may briefly drop.",
                ),
                RepairTaskKind::PrintSpooler => (
                    kind.icon(),
                    "تأكيد إصلاح قائمة انتظار الطباعة",
                    "Confirm Repair Print Spooler Dialog",
                    "تأكيد إصلاح قائمة انتظار الطباعة",
                    "Confirm Repair Print Spooler",
                    "سيتم إيقاف خدمة الطباعة ومسح مهام الطباعة العالقة ثم إعادة تشغيل الخدمة.",
                    "The Print Spooler service will be stopped, stuck print queue jobs purged, and the service restarted.",
                ),
                RepairTaskKind::SystemFiles => (
                    kind.icon(),
                    "تأكيد فحص وإصلاح ملفات النظام",
                    "Confirm Repair System Files Dialog",
                    "تأكيد فحص وإصلاح ملفات النظام (SFC & DISM)",
                    "Confirm Repair System Files (SFC & DISM)",
                    "سيتم تشغيل فحص ملفات النظام SFC وفحص صورة النظام DISM؛ قد تستغرق العملية عدة دقائق.",
                    "System File Checker (SFC) and DISM image health restore will run; this operation may take several minutes.",
                ),
            },
        };

    let dialog_name = raw_text(lang, dialog_name_ar, dialog_name_en);
    let is_rollback = matches!(
        state.action,
        PendingConfirmAction::RestoreAllDefaults
            | PendingConfirmAction::RestoreSnapshotSelected { .. }
            | PendingConfirmAction::RestoreSnapshotFull { .. }
    );
    let requires_winget = matches!(state.action, PendingConfirmAction::UpgradeAllApps);

    egui::Window::new("action_confirm_modal")
        .id(egui::Id::new("action_confirm_modal_window"))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .min_width(modal_width)
        .max_width(modal_width)
        .frame(
            egui::Frame::window(&ctx.style())
                .rounding(egui::Rounding::same(10.0))
                .stroke(egui::Stroke::new(1.0, palette.border))
                .inner_margin(egui::Margin::same(0.0)),
        )
        .show(ctx, |ui| {
            a11y::landmark_region(
                ui,
                "a11y_action_confirm_dialog",
                Role::Dialog,
                dialog_name,
                |ui| {
                    // Header
                    egui::Frame::none()
                        .fill(palette.header_fill)
                        .inner_margin(egui::Margin::symmetric(16.0, 12.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let title = tr_text(lang, title_ar, title_en);
                                localized_label_with_icon_styled(
                                    ui,
                                    header_icon,
                                    is_rtl,
                                    16.0,
                                    palette.warn_text,
                                    &title,
                                    false,
                                    |rt| rt.strong().size(16.5),
                                );

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if vector_close_button(
                                            ui,
                                            raw_text(lang, "إغلاق النافذة", "Close modal"),
                                            palette.muted_text,
                                        )
                                        .clicked()
                                        {
                                            action = ModalAction::Close;
                                        }
                                    },
                                );
                            });
                        });

                    ui.separator();

                    // Body
                    egui::Frame::none()
                        .inner_margin(egui::Margin::symmetric(16.0, 12.0))
                        .show(ui, |ui| {
                            let max_chars = ((modal_width - 56.0) / 7.5).max(32.0) as usize;

                            egui::Frame::none()
                                .fill(palette.warn_fill)
                                .stroke(egui::Stroke::new(1.0, palette.warn_border))
                                .rounding(egui::Rounding::same(8.0))
                                .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                                .show(ui, |ui| {
                                    let warn = tr_text_wrapped(lang, warn_ar, warn_en, max_chars);
                                    localized_label_with_icon_styled(
                                        ui,
                                        VectorIcon::Warning,
                                        is_rtl,
                                        14.0,
                                        palette.warn_text,
                                        &warn,
                                        true,
                                        |rt| rt.strong().color(palette.warn_text),
                                    );
                                });

                            ui.add_space(10.0);

                            panel_card_frame(ui, palette).show(ui, |ui| {
                                match &state.action {
                                    PendingConfirmAction::RestoreAllDefaults => {
                                        let snap_hdr = tr_text(
                                            lang,
                                            "مسار آخر لقطة استرجاع:",
                                            "Last Saved Snapshot Path:",
                                        );
                                        localized_label_with_icon_styled(
                                            ui,
                                            VectorIcon::Folder,
                                            is_rtl,
                                            14.0,
                                            palette.accent_secondary,
                                            &snap_hdr,
                                            false,
                                            |rt| rt.strong(),
                                        );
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
                                            let fallback = tr_text_wrapped(
                                                lang,
                                                "لم تُحفظ لقطة جديدة في هذه الجلسة؛ سيستخدم الاسترجاع أحدث لقطة محفوظة في مجلد النسخ الاحتياطي.",
                                                "No new snapshot saved in this session; rollback will use the latest recorded snapshot in your backup folder.",
                                                max_chars,
                                            );
                                            localized_label_styled(ui, &fallback, true, |rt| {
                                                rt.color(palette.muted_text)
                                            });
                                        }
                                    }
                                    PendingConfirmAction::RestoreSnapshotSelected {
                                        filename,
                                        keys,
                                        ..
                                    } => {
                                        let scope_hdr = tr_text(
                                            lang,
                                            "نطاق الاسترجاع الانتقائي:",
                                            "Selective Rollback Scope:",
                                        );
                                        localized_label_with_icon_styled(
                                            ui,
                                            VectorIcon::Folder,
                                            is_rtl,
                                            14.0,
                                            palette.accent_secondary,
                                            &scope_hdr,
                                            false,
                                            |rt| rt.strong(),
                                        );
                                        ui.add_space(4.0);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(filename)
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(palette.accent_secondary),
                                            )
                                            .wrap(),
                                        );
                                        ui.add_space(4.0);
                                        let count_lbl = tr_text_lazy(
                                            lang,
                                            || {
                                                format!(
                                                    "عدد التعديلات المحددة للاسترجاع: {}",
                                                    keys.len()
                                                )
                                            },
                                            || format!("Selected tweaks to revert: {}", keys.len()),
                                        );
                                        localized_wrapped_label(ui, &count_lbl);
                                        ui.add_space(4.0);
                                        egui::ScrollArea::vertical()
                                            .id_salt("confirm_selected_keys_scroll")
                                            .max_height(84.0)
                                            .show(ui, |ui| {
                                                let joined = keys.join(", ");
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(joined)
                                                            .monospace()
                                                            .size(11.5)
                                                            .color(palette.muted_text),
                                                    )
                                                    .wrap(),
                                                );
                                            });
                                    }
                                    PendingConfirmAction::RestoreSnapshotFull {
                                        filename, ..
                                    } => {
                                        let scope_hdr = tr_text(
                                            lang,
                                            "اللقطة المستهدفة للاسترجاع الكامل:",
                                            "Target Snapshot for Full Rollback:",
                                        );
                                        localized_label_with_icon_styled(
                                            ui,
                                            VectorIcon::Folder,
                                            is_rtl,
                                            14.0,
                                            palette.accent_secondary,
                                            &scope_hdr,
                                            false,
                                            |rt| rt.strong(),
                                        );
                                        ui.add_space(4.0);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(filename)
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(palette.accent_secondary),
                                            )
                                            .wrap(),
                                        );
                                    }
                                    PendingConfirmAction::UpgradeAllApps => {
                                        let scope_hdr = tr_text(
                                            lang,
                                            "النطاق المتأثر:",
                                            "Affected Scope:",
                                        );
                                        localized_strong(ui, &scope_hdr);
                                        ui.add_space(4.0);
                                        let scope_desc = tr_text_wrapped(
                                            lang,
                                            "سيتم تنفيذ أمر WinGet لترقية كافة الحزم والتطبيقات المثبتة التي يتوفر لها إصدار أحدث.",
                                            "Executes WinGet upgrade across all installed packages that have newer official versions available.",
                                            max_chars,
                                        );
                                        localized_label_styled(ui, &scope_desc, true, |rt| {
                                            rt.color(palette.muted_text)
                                        });
                                    }
                                    PendingConfirmAction::Repair(kind) => {
                                        let scope_hdr = tr_text(
                                            lang,
                                            "المكونات والخدمات المتأثرة:",
                                            "Affected Subsystems & Services:",
                                        );
                                        localized_strong(ui, &scope_hdr);
                                        ui.add_space(4.0);
                                        let (ar, en) = match kind {
                                            RepairTaskKind::MicrosoftStore => (
                                                "حزم AppX لمتجر مايكروسوفت وذاكرة التخزين المؤقت (wsreset.exe).",
                                                "Microsoft Store AppX manifests and Store cache (wsreset.exe).",
                                            ),
                                            RepairTaskKind::WindowsUpdate => (
                                                "خدمات wuauserv و bits و cryptsvc ومجلد SoftwareDistribution.",
                                                "wuauserv, bits, and cryptsvc services and the SoftwareDistribution folder.",
                                            ),
                                            RepairTaskKind::AudioAndNetwork => (
                                                "خدمات Audiosrv و AudioEndpointBuilder وإعدادات Winsock ومكدس TCP/IP.",
                                                "Audiosrv and AudioEndpointBuilder services, Winsock catalog, and TCP/IP stack.",
                                            ),
                                            RepairTaskKind::PrintSpooler => (
                                                "خدمة Print Spooler ومجلد ملفات انتظار الطباعة (PRINTERS).",
                                                "Print Spooler service and queued print job files in the PRINTERS directory.",
                                            ),
                                            RepairTaskKind::SystemFiles => (
                                                "ملفات نظام ويندوز المحمية وصورة النظام (sfc.exe و dism.exe من System32).",
                                                "Protected Windows system files and OS image via trusted System32 sfc.exe and dism.exe.",
                                            ),
                                        };
                                        let scope_desc = tr_text_wrapped(lang, ar, en, max_chars);
                                        localized_label_styled(ui, &scope_desc, true, |rt| {
                                            rt.color(palette.muted_text)
                                        });
                                    }
                                }

                                if is_rollback {
                                    ui.add_space(10.0);
                                    let (daemon_icon, daemon_color, daemon_notice) =
                                        if state.daemon_running {
                                            (
                                                VectorIcon::Stop,
                                                palette.warn_text,
                                                tr_text_wrapped(
                                                    lang,
                                                    "المحسّن التلقائي (Auto-Boost) يعمل حالياً في الخلفية وسيتم إيقافه تلقائياً قبل بدء الاسترجاع.",
                                                    "Background Auto-Boost is currently running and will be stopped automatically before rollback begins.",
                                                    max_chars,
                                                ),
                                            )
                                        } else {
                                            (
                                                VectorIcon::Info,
                                                palette.accent_secondary,
                                                tr_text_wrapped(
                                                    lang,
                                                    "سيتم التأكد من إيقاف المحسّن التلقائي (Auto-Boost) في الخلفية قبل بدء عملية الاسترجاع.",
                                                    "Background Auto-Boost will be stopped before rollback starts.",
                                                    max_chars,
                                                ),
                                            )
                                        };
                                    localized_label_with_icon_styled(
                                        ui,
                                        daemon_icon,
                                        is_rtl,
                                        13.0,
                                        daemon_color,
                                        &daemon_notice,
                                        true,
                                        |rt| rt,
                                    );
                                }
                            });
                        });

                    ui.separator();

                    // Footer
                    let can_confirm =
                        is_admin && !is_busy && (!requires_winget || state.winget_available);
                    let confirm_label = match &state.action {
                        PendingConfirmAction::RestoreAllDefaults
                        | PendingConfirmAction::RestoreSnapshotSelected { .. }
                        | PendingConfirmAction::RestoreSnapshotFull { .. } => {
                            tr_text(lang, "تأكيد والاسترجاع", "Confirm & Restore")
                        }
                        PendingConfirmAction::UpgradeAllApps => {
                            tr_text(lang, "تأكيد وترقية الكل", "Confirm & Upgrade All")
                        }
                        PendingConfirmAction::Repair(_) => {
                            tr_text(lang, "تأكيد وبدء الإصلاح", "Confirm & Run Repair")
                        }
                    };

                    egui::Frame::none()
                        .fill(palette.header_fill)
                        .inner_margin(egui::Margin::symmetric(16.0, 10.0))
                        .show(ui, |ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let confirm_resp = if can_confirm {
                                    let btn = egui::Button::new(
                                        egui::RichText::new(confirm_label.visual())
                                            .strong()
                                            .color(palette.primary_btn_text),
                                    )
                                    .fill(palette.warn_border);
                                    let r = ui.add(btn);
                                    a11y::set_accessible_name(
                                        ui.ctx(),
                                        r.id,
                                        confirm_label.logical(),
                                    );
                                    r
                                } else {
                                    localized_button_styled(ui, &confirm_label, false, |rt| {
                                        rt.strong()
                                    })
                                };
                                if confirm_resp.clicked() && can_confirm {
                                    action = ModalAction::ConfirmAction(state.action.clone());
                                }

                                let cancel_label = tr_text(lang, "إلغاء", "Cancel");
                                if localized_button(ui, &cancel_label).clicked() {
                                    action = ModalAction::Close;
                                }
                            });

                            if !is_admin {
                                ui.add_space(4.0);
                                let admin_note = tr_text(
                                    lang,
                                    "صلاحيات المسؤول مطلوبة لتنفيذ هذا الإجراء.",
                                    "Administrator privileges are required to perform this action.",
                                );
                                localized_label_with_icon_styled(
                                    ui,
                                    VectorIcon::Warning,
                                    is_rtl,
                                    13.0,
                                    palette.warn_text,
                                    &admin_note,
                                    true,
                                    |rt| rt.color(palette.warn_text),
                                );
                            } else if requires_winget && !state.winget_available {
                                ui.add_space(4.0);
                                let winget_note = tr_text(
                                    lang,
                                    "أداة WinGet مطلوبة لترقية التطبيقات.",
                                    "WinGet is required to upgrade installed applications.",
                                );
                                localized_label_with_icon_styled(
                                    ui,
                                    VectorIcon::Warning,
                                    is_rtl,
                                    13.0,
                                    palette.warn_text,
                                    &winget_note,
                                    true,
                                    |rt| rt.color(palette.warn_text),
                                );
                            }
                        });
                },
            );
        });

    action
}
