//! Win-Tweak-GUI: Native Windows 10 & 11 Tweak Tool GUI (egui/eframe)
//! 100% Rust implementation with Arabic typography shaping and BiDi support.

pub mod a11y;
pub mod bidi;
pub mod icons;
pub mod layout;
mod modal_shell;
mod review_modal;
pub mod theme;
pub mod widgets;

pub use theme::{AppTheme, CardVisualState, ThemePalette};

use bidi::{shape_arabic, LocalizedText};
use eframe::egui;
use eframe::egui::accesskit::Role;
use icons::{inline_icon, vector_close_button, VectorIcon};
use modal_shell::{ModalFocusController, ModalKind, ModalShell, ModalShellConfig};
use review_modal::{
    render_active_modal, render_pending_restart_banner, ActionConfirmModalState, ActiveModal,
    ModalAction, PendingConfirmAction, PlanReviewModalState, RepairTaskKind, ReviewModalTab,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use theme::{named_text_style, TEXT_STYLE_SECTION, TEXT_STYLE_SUBTITLE};
use widgets::{
    localized_button, localized_button_styled, localized_button_with_icon_styled,
    localized_checkbox, localized_checkbox_with_description,
    localized_checkbox_with_lazy_description, localized_colored_label, localized_heading_level,
    localized_heading_styled, localized_label, localized_label_styled,
    localized_label_with_icon_styled, localized_labeled_combo_box_text,
    localized_labeled_text_edit_singleline, localized_primary_button_with_icon,
    localized_secondary_button_with_icon, localized_selectable_label, localized_selectable_value,
    localized_strong, localized_tab_with_icon, localized_warning_button_with_icon,
    localized_wrapped_heading_styled, localized_wrapped_label, localized_wrapped_label_styled,
    set_root_language, MIN_TARGET_SIZE,
};
use win_tweak_core::catalog::{catalog_slice, find_tweak, RiskTier, TweakDefinition};
use win_tweak_core::get_hardware_profile;
use win_tweak_core::is_elevated;
use win_tweak_core::journal::{Journal, RevertReport};
use win_tweak_core::maintenance::{
    export_html_benchmark_report, export_system_report, install_curated_winget_apps,
    install_directx_runtimes, install_visual_cpp_all_in_one, repair_audio_and_network,
    repair_microsoft_store, repair_spooler, repair_system_files, repair_windows_update,
    test_disk_health, test_winget_available, upgrade_all_winget_apps, DiskHealthInfo,
    CURATED_WINGET_SOURCE,
};
use win_tweak_core::measure_system_responsiveness;
use win_tweak_core::models::{ProfileDiffReport, Snapshot};
use win_tweak_core::network::benchmark_dns_providers;
use win_tweak_core::network::DnsBenchmarkResult;
use win_tweak_core::operations::{invoke_tweak_batch, BatchItemStatus, BatchResult};
use win_tweak_core::plan::{get_tweak_plan, TweakPlan};
use win_tweak_core::presets::{
    diff_keys, export_profile, import_profile_with_info, presets_map, validate_keys,
};
use win_tweak_core::recommend_preset;
use win_tweak_core::{
    audit_anticheat_compliance, get_current_process_memory_mb, get_startup_programs,
    probe_all_tweaks, query_timer_resolution, restore_daemon_boosted_processes,
    run_daemon_single_cycle, set_startup_program_state, trim_all_background_working_sets,
    AntiCheatComplianceReport, ComplianceStatus, CpuVendor, DaemonConfig, DaemonEvent, DaemonState,
    DaemonStopSignal, DpcLatencyReport, HardwareProfile, LatencyRating, LiveStateReport,
    PresetRecommendation, SnapshotSummary, StartupProgram, SystemTelemetrySampler,
    TimerResolutionInfo, TweakLiveState, TweakLiveStatus, WriteBlockCause,
};
use win_tweak_core::{create_system_restore_point, RestorePointResult};

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum AppLang {
    Arabic,
    English,
}

#[derive(PartialEq, Eq, Clone, Copy, Debug, Default)]
pub enum RiskFilter {
    #[default]
    All,
    Safe,
    Caution,
    Advanced,
}

impl RiskFilter {
    pub fn matches(self, tier: RiskTier) -> bool {
        match self {
            RiskFilter::All => true,
            RiskFilter::Safe => tier == RiskTier::Safe,
            RiskFilter::Caution => tier == RiskTier::Caution,
            RiskFilter::Advanced => tier == RiskTier::Advanced,
        }
    }
}

impl AppLang {
    /// Returns the BCP-47 language tag for AccessKit root node metadata.
    pub fn bcp47_code(self) -> &'static str {
        match self {
            AppLang::Arabic => "ar",
            AppLang::English => "en",
        }
    }

    /// Returns `true` when this language uses right-to-left (RTL) layout.
    pub fn is_rtl(self) -> bool {
        matches!(self, AppLang::Arabic)
    }
}

#[derive(PartialEq, Eq, Clone, Copy, Debug, Default)]
pub enum LiveStateFilter {
    #[default]
    All,
    Active,
    Inactive,
    Blocked,
    ActionOnly,
    Unscanned,
}

impl LiveStateFilter {
    pub fn matches(self, status: Option<TweakLiveStatus>) -> bool {
        match self {
            LiveStateFilter::All => true,
            LiveStateFilter::Active => matches!(
                status,
                Some(TweakLiveStatus::Active | TweakLiveStatus::Partial)
            ),
            LiveStateFilter::Inactive => matches!(status, Some(TweakLiveStatus::Inactive)),
            LiveStateFilter::Blocked => matches!(
                status,
                Some(TweakLiveStatus::Blocked | TweakLiveStatus::Error)
            ),
            LiveStateFilter::ActionOnly => matches!(status, Some(TweakLiveStatus::ActionOnly)),
            LiveStateFilter::Unscanned => status.is_none(),
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy, Debug, Serialize, Deserialize)]
pub enum ActiveTab {
    Security,
    Gaming,
    CpuTune,
    Cleanup,
    Network,
    Win11Ui,
    Debloat,
    Apps,
    Startup,
    Repair,
    Hardening,
    Restore,
}

impl ActiveTab {
    pub const ALL: [ActiveTab; 12] = [
        ActiveTab::Security,
        ActiveTab::Gaming,
        ActiveTab::CpuTune,
        ActiveTab::Cleanup,
        ActiveTab::Network,
        ActiveTab::Win11Ui,
        ActiveTab::Debloat,
        ActiveTab::Apps,
        ActiveTab::Startup,
        ActiveTab::Repair,
        ActiveTab::Hardening,
        ActiveTab::Restore,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&t| t == self).unwrap_or(0)
    }

    pub fn step_index(current: usize, delta: isize) -> usize {
        let max_idx = Self::ALL.len().saturating_sub(1) as isize;
        (current as isize + delta).clamp(0, max_idx) as usize
    }

    pub fn navigate_index(current: usize, key: egui::Key) -> Option<usize> {
        match key {
            egui::Key::ArrowUp => Some(Self::step_index(current, -1)),
            egui::Key::ArrowDown => Some(Self::step_index(current, 1)),
            egui::Key::Home => Some(0),
            egui::Key::End => Some(Self::ALL.len().saturating_sub(1)),
            _ => None,
        }
    }

    pub fn keys(&self) -> &'static [&'static str] {
        match self {
            ActiveTab::Security => &[
                "safe",
                "telemetry",
                "privacysensors",
                "coreisolation",
                "copilot",
            ],
            ActiveTab::Gaming => &[
                "performance",
                "gamemode",
                "cs2",
                "autoBooster",
                "msimode",
                "timerres",
                "stickykeys",
                "inputlatency",
                "xboxoverlays",
                "gamedvr_capture",
                "gpu_priority",
                "gfx_pipeline",
                "hags_boost",
            ],
            ActiveTab::CpuTune => &["cpu_unpark", "cpu_pcores", "cpu_quantum", "cpu_throttling"],
            ActiveTab::Cleanup => &[
                "cleanup",
                "extcleanup",
                "shadercache",
                "winsxs",
                "rebuildicons",
                "ramopt",
                "autoRamClean",
            ],
            ActiveTab::Network => &[
                "network",
                "tcp_latency",
                "gaming_nic",
                "doh_encrypted",
                "dns_cf",
                "dns_cf_malware",
                "dns_cf_family",
                "dns_gg",
                "dns_quad9",
                "dns_adguard",
            ],
            ActiveTab::Win11Ui => &[
                "win11ui",
                "contextmenu",
                "background",
                "bing_search",
                "visual_effects_perf",
            ],
            ActiveTab::Debloat => &[
                "debloat",
                "onedrive",
                "edge_purge",
                "ai_recall",
                "provisioned_app",
            ],
            ActiveTab::Apps => &["ceip_telemetry", "fast_startup"],
            ActiveTab::Startup => &["startup", "services"],
            ActiveTab::Repair => &[
                "storage_latency",
                "disk_io",
                "ntfs_perf",
                "memory_mgmt",
                "large_system_cache",
                "aggressive",
            ],
            ActiveTab::Hardening => &[
                "harden_ransomware",
                "harden_autorun",
                "harden_smb",
                "harden_llmnr",
                "harden_scripthost",
                "harden_lsa",
                "harden_rdp",
                "harden_dma",
                "harden_remote",
                "asr_rules",
                "exploit_guard",
                "net_exposure",
            ],
            ActiveTab::Restore => &[],
        }
    }

    pub fn title(&self, lang: AppLang) -> &'static str {
        match (self, lang) {
            (ActiveTab::Security, AppLang::Arabic) => "الأمان والخصوصية",
            (ActiveTab::Security, AppLang::English) => "Security & Privacy",
            (ActiveTab::Gaming, AppLang::Arabic) => "الألعاب والأداء",
            (ActiveTab::Gaming, AppLang::English) => "Gaming & Boost",
            (ActiveTab::CpuTune, AppLang::Arabic) => "توجيه المعالج",
            (ActiveTab::CpuTune, AppLang::English) => "CPU Tuning",
            (ActiveTab::Cleanup, AppLang::Arabic) => "تنظيف النظام",
            (ActiveTab::Cleanup, AppLang::English) => "Disk & Cache",
            (ActiveTab::Network, AppLang::Arabic) => "الشبكة والـ DNS",
            (ActiveTab::Network, AppLang::English) => "Network & DNS",
            (ActiveTab::Win11Ui, AppLang::Arabic) => "واجهة ويندوز 11",
            (ActiveTab::Win11Ui, AppLang::English) => "Windows 11 UI",
            (ActiveTab::Debloat, AppLang::Arabic) => "إزالة المخلفات",
            (ActiveTab::Debloat, AppLang::English) => "Deep Debloat",
            (ActiveTab::Apps, AppLang::Arabic) => "إدارة التطبيقات",
            (ActiveTab::Apps, AppLang::English) => "App Manager",
            (ActiveTab::Startup, AppLang::Arabic) => "بدء التشغيل والخدمات",
            (ActiveTab::Startup, AppLang::English) => "Startup & Services",
            (ActiveTab::Repair, AppLang::Arabic) => "الصيانة والإصلاح",
            (ActiveTab::Repair, AppLang::English) => "System Repair",
            (ActiveTab::Hardening, AppLang::Arabic) => "التصليد الأمني (ASR)",
            (ActiveTab::Hardening, AppLang::English) => "Hardening & ASR",
            (ActiveTab::Restore, AppLang::Arabic) => "اللقطات والاسترجاع",
            (ActiveTab::Restore, AppLang::English) => "Snapshots & Rollback",
        }
    }

    pub fn icon(&self) -> VectorIcon {
        match self {
            ActiveTab::Security => VectorIcon::Shield,
            ActiveTab::Gaming => VectorIcon::Gamepad,
            ActiveTab::CpuTune => VectorIcon::Bolt,
            ActiveTab::Cleanup => VectorIcon::Broom,
            ActiveTab::Network => VectorIcon::Globe,
            ActiveTab::Win11Ui => VectorIcon::Palette,
            ActiveTab::Debloat => VectorIcon::Trash,
            ActiveTab::Apps => VectorIcon::Package,
            ActiveTab::Startup => VectorIcon::Rocket,
            ActiveTab::Repair => VectorIcon::Wrench,
            ActiveTab::Hardening => VectorIcon::Lock,
            ActiveTab::Restore => VectorIcon::Disk,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DaemonUiSnapshot {
    pub running: bool,
    pub active_games: Vec<String>,
    pub timer_locked: bool,
    pub cycles_completed: u64,
    pub total_trimmed: usize,
    pub last_event_ar: Option<String>,
    pub last_event_en: Option<String>,
}

fn apply_daemon_cycle_events(
    snap: &mut DaemonUiSnapshot,
    state: &DaemonState,
    events: Vec<DaemonEvent>,
) -> bool {
    let mut should_repaint = false;

    if state.active_boosted.is_empty() {
        if !snap.active_games.is_empty() {
            snap.active_games.clear();
            should_repaint = true;
        }
    } else {
        let mut games: Vec<String> = state
            .active_boosted
            .values()
            .map(|p| format!("{} ({})", p.name, p.pid))
            .collect();
        games.sort();
        if snap.active_games != games {
            snap.active_games = games;
            should_repaint = true;
        }
    }

    let timer_locked = state.timer_lock.is_some();
    if snap.timer_locked != timer_locked {
        snap.timer_locked = timer_locked;
        should_repaint = true;
    }

    for ev in events {
        match ev {
            DaemonEvent::GameDetectedAndBoosted { name, pid, .. } => {
                snap.last_event_ar = Some(format!("تم تعزيز اللعبة: {} (PID {})", name, pid));
                snap.last_event_en = Some(format!("Boosted game: {} (PID {})", name, pid));
                should_repaint = true;
            }
            DaemonEvent::GameExited { name, pid } => {
                snap.last_event_ar = Some(format!("انتهت اللعبة: {} (PID {})", name, pid));
                snap.last_event_en = Some(format!("Game exited: {} (PID {})", name, pid));
                should_repaint = true;
            }
            DaemonEvent::TimerResolutionLocked { period_ms } => {
                snap.timer_locked = true;
                snap.last_event_ar =
                    Some(format!("تم تثبيت المؤقت على {:.2} مللي ثانية", period_ms));
                snap.last_event_en = Some(format!("Timer locked at {:.2} ms", period_ms));
                should_repaint = true;
            }
            DaemonEvent::TimerResolutionRestored => {
                snap.timer_locked = false;
                should_repaint = true;
            }
            DaemonEvent::WorkingSetsTrimmed { trimmed_count } => {
                snap.total_trimmed += trimmed_count;
                snap.last_event_ar = Some(format!("تم تحرير ذاكرة {} عملية خلفية", trimmed_count));
                snap.last_event_en = Some(format!(
                    "Trimmed RAM for {} background processes",
                    trimmed_count
                ));
                should_repaint = true;
            }
            DaemonEvent::CycleCompleted { .. } => {
                snap.cycles_completed += 1;
            }
            DaemonEvent::PriorityRestored { .. } => {}
            DaemonEvent::PriorityRestoreFailed { name, reason, .. } => {
                snap.last_event_ar = Some(format!("تعذر استعادة أولوية {}: {}", name, reason));
                snap.last_event_en = Some(format!(
                    "Failed to restore priority for {}: {}",
                    name, reason
                ));
                should_repaint = true;
            }
        }
    }

    should_repaint
}

pub struct DaemonController {
    stop_signal: Arc<DaemonStopSignal>,
    gaming_panel_visible: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    snapshot: Arc<Mutex<DaemonUiSnapshot>>,
    pub config: DaemonConfig,
}

impl Default for DaemonController {
    fn default() -> Self {
        Self {
            stop_signal: Arc::new(DaemonStopSignal::new()),
            gaming_panel_visible: Arc::new(AtomicBool::new(false)),
            thread: None,
            snapshot: Arc::new(Mutex::new(DaemonUiSnapshot::default())),
            config: DaemonConfig::default(),
        }
    }
}

impl DaemonController {
    pub fn set_gaming_panel_visible(&self, visible: bool) {
        self.gaming_panel_visible.store(visible, Ordering::Relaxed);
    }

    pub fn is_gaming_panel_visible(&self) -> bool {
        self.gaming_panel_visible.load(Ordering::Relaxed)
    }

    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|h| !h.is_finished())
    }

    pub fn snapshot(&self) -> DaemonUiSnapshot {
        self.snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn start(&mut self, ctx: Option<egui::Context>) -> std::result::Result<(), String> {
        if self.is_running() {
            return Ok(());
        }
        // Reap any previously finished handle cleanly
        if let Some(old) = self.thread.take() {
            let _ = old.join();
        }

        // Allocate a fresh stop signal per start so any prior begin_stop() thread stays signaled
        let stop_signal = Arc::new(DaemonStopSignal::new());
        self.stop_signal = Arc::clone(&stop_signal);
        {
            let mut snap = self.snapshot.lock().unwrap_or_else(|p| p.into_inner());
            snap.running = true;
            snap.active_games.clear();
            snap.timer_locked = false;
            snap.cycles_completed = 0;
            snap.total_trimmed = 0;
            snap.last_event_ar = Some("تم تشغيل المحسّن التلقائي ومراقبة الألعاب...".to_string());
            snap.last_event_en =
                Some("Auto-Boost daemon started and monitoring games...".to_string());
        }

        let gaming_panel_visible = Arc::clone(&self.gaming_panel_visible);
        let snapshot = Arc::clone(&self.snapshot);
        let config = self.config.clone();

        let handle = std::thread::Builder::new()
            .name("win-tweak-autoboost-daemon".to_string())
            .spawn(move || {
                let mut state = DaemonState::default();
                let interval =
                    std::time::Duration::from_millis(config.poll_interval_ms.clamp(500, 10000));

                while !stop_signal.is_stopped() {
                    let events = run_daemon_single_cycle(&mut state, &config);
                    let should_repaint = {
                        let mut snap = snapshot.lock().unwrap_or_else(|p| p.into_inner());
                        apply_daemon_cycle_events(&mut snap, &state, events)
                    };

                    if should_repaint && gaming_panel_visible.load(Ordering::Relaxed) {
                        if let Some(ref c) = ctx {
                            c.request_repaint();
                        }
                    }

                    if stop_signal.wait_timeout(interval) {
                        break;
                    }
                }

                let _restored = restore_daemon_boosted_processes(&mut state);
                {
                    let mut snap = snapshot.lock().unwrap_or_else(|p| p.into_inner());
                    snap.running = false;
                    snap.active_games.clear();
                    snap.timer_locked = false;
                    snap.last_event_ar = Some(
                        "تم إيقاف المحسّن التلقائي واستعادة أولوية العمليات والمؤقت.".to_string(),
                    );
                    snap.last_event_en =
                        Some("Auto-Boost stopped and process/timer state restored.".to_string());
                }
                if gaming_panel_visible.load(Ordering::Relaxed) {
                    if let Some(ref c) = ctx {
                        c.request_repaint();
                    }
                }
            })
            .map_err(|e| {
                self.snapshot
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .running = false;
                format!("Failed to spawn daemon thread: {e}")
            })?;

        self.thread = Some(handle);
        Ok(())
    }

    pub fn begin_stop(&mut self) -> Option<std::thread::JoinHandle<()>> {
        self.stop_signal.request_stop();
        self.thread.take()
    }

    pub fn stop(&mut self) {
        self.stop_signal.request_stop();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        let mut snap = self.snapshot.lock().unwrap_or_else(|p| p.into_inner());
        snap.running = false;
        snap.active_games.clear();
        snap.timer_locked = false;
    }
}

impl Drop for DaemonController {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Debug)]
struct ProfileDiffPayload {
    report: ProfileDiffReport,
    validated_keys: Vec<String>,
    profile_version: u32,
}

#[derive(Clone, Debug)]
struct ProfileDiffModalState {
    payload: ProfileDiffPayload,
    changes_only: bool,
    filter_query: String,
}

fn export_profile_to_path(
    path: &std::path::Path,
    keys: &[String],
) -> std::result::Result<(std::path::PathBuf, usize), String> {
    export_profile(path, keys)
        .map(|()| (path.to_path_buf(), keys.len()))
        .map_err(|e| e.to_string())
}

fn load_and_diff_profile_for_gui(
    path: &std::path::Path,
) -> std::result::Result<ProfileDiffPayload, String> {
    let info = import_profile_with_info(path).map_err(|e| e.to_string())?;
    let catalog = catalog_slice();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();
    validate_keys(&info.keys, &catalog_keys, true).map_err(|e| e.to_string())?;

    let mut report = diff_keys(&info.keys, true).map_err(|e| e.to_string())?;
    report.profile_path = Some(path.display().to_string());
    report.checksum_verified = info.checksum_verified;
    report.expected_checksum = info.expected_checksum;
    report.calculated_checksum = Some(info.calculated_checksum);

    Ok(ProfileDiffPayload {
        report,
        validated_keys: info.keys,
        profile_version: info.version,
    })
}

#[derive(Debug, PartialEq)]
enum StartupToggleOutcome {
    Updated(Vec<StartupProgram>),
    RefreshFailed(String),
    ToggleFailed(String),
}

fn execute_startup_program_toggle<FToggle, FReload, E1, E2>(
    toggle: FToggle,
    reload: FReload,
) -> StartupToggleOutcome
where
    FToggle: FnOnce() -> std::result::Result<(), E1>,
    FReload: FnOnce() -> std::result::Result<Vec<StartupProgram>, E2>,
    E1: std::fmt::Display,
    E2: std::fmt::Display,
{
    match toggle() {
        Ok(()) => match reload() {
            Ok(progs) => StartupToggleOutcome::Updated(progs),
            Err(e) => StartupToggleOutcome::RefreshFailed(e.to_string()),
        },
        Err(e) => StartupToggleOutcome::ToggleFailed(e.to_string()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WorkerKind {
    Busy,
    AntiCheat,
    LiveState,
    Winget,
    StartupLoad,
    StartupToggle,
    Snapshots,
    DaemonStop,
    PlanReview { request_id: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WorkerSpec {
    name: &'static str,
    kind: WorkerKind,
    clears_busy: bool,
    clears_daemon_stopping: bool,
}

impl WorkerSpec {
    fn new(name: &'static str, kind: WorkerKind, clears_busy: bool) -> Self {
        Self {
            name,
            kind,
            clears_busy,
            clears_daemon_stopping: matches!(kind, WorkerKind::DaemonStop),
        }
    }

    fn busy(name: &'static str) -> Self {
        Self {
            name,
            kind: WorkerKind::Busy,
            clears_busy: true,
            clears_daemon_stopping: false,
        }
    }

    fn busy_with_daemon(name: &'static str, clears_daemon_stopping: bool) -> Self {
        Self {
            name,
            kind: WorkerKind::Busy,
            clears_busy: true,
            clears_daemon_stopping,
        }
    }
}

fn extract_panic_payload(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(msg) = payload.downcast_ref::<&str>() {
        if !msg.is_empty() {
            return (*msg).to_string();
        }
    } else if let Some(msg) = payload.downcast_ref::<String>() {
        if !msg.is_empty() {
            return msg.clone();
        }
    }
    "unknown panic payload".to_string()
}

fn spawn_worker(
    worker_tx: &mpsc::Sender<WorkerMessage>,
    ctx: Option<&egui::Context>,
    spec: WorkerSpec,
    work: impl FnOnce(mpsc::Sender<WorkerMessage>) + Send + 'static,
) -> bool {
    let tx = worker_tx.clone();
    let ctx_clone = ctx.cloned();
    std::thread::Builder::new()
        .name(spec.name.to_string())
        .spawn(move || {
            let work_tx = tx.clone();
            if let Err(payload) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || work(work_tx)))
            {
                let details = extract_panic_payload(payload.as_ref());
                eprintln!(
                    "[win-tweak-gui] background worker '{}' panicked: {}",
                    spec.name, details
                );
                let _ = tx.send(WorkerMessage::WorkerPanicked {
                    kind: spec.kind,
                    worker_name: spec.name,
                    clears_busy: spec.clears_busy,
                    clears_daemon_stopping: spec.clears_daemon_stopping,
                    details,
                });
            }
            if let Some(c) = ctx_clone {
                c.request_repaint();
            }
        })
        .is_ok()
}

/// Exercises the real worker in a separate release-profile process without
/// creating a GUI or touching settings.
#[doc(hidden)]
#[cfg(feature = "worker-panic-smoke")]
pub fn run_worker_panic_smoke() {
    let (tx, rx) = mpsc::channel();
    assert!(spawn_worker(
        &tx,
        None,
        WorkerSpec::busy("release-panic-smoke"),
        |_| panic!("release-panic-smoke-marker"),
    ));
    assert!(matches!(
        rx.recv_timeout(std::time::Duration::from_secs(10)),
        Ok(WorkerMessage::WorkerPanicked {
            worker_name: "release-panic-smoke",
            clears_busy: true,
            details,
            ..
        }) if details == "release-panic-smoke-marker"
    ));
}

enum WorkerMessage {
    WingetProbed(bool),
    AntiCheatAudit {
        generation: u64,
        report: AntiCheatComplianceReport,
        timer: TimerResolutionInfo,
        announce: bool,
        clears_busy: bool,
    },
    PlanPreviewReady {
        request_id: u64,
        plan: TweakPlan,
        diff: std::result::Result<ProfileDiffReport, String>,
    },
    ApplyComplete {
        result: std::result::Result<BatchResult, String>,
        error_ar: Option<String>,
        enable_auto_booster: bool,
        enable_auto_ram: bool,
        restore_point_notice: Option<(String, String)>,
        restore_daemon_on_failure: Option<DaemonConfig>,
    },
    RestoreComplete {
        result: std::result::Result<RevertReport, String>,
        timer: TimerResolutionInfo,
    },
    DpcMeasured(DpcLatencyReport),
    DnsBenchmarked(Vec<DnsBenchmarkResult>),
    DiskHealthChecked(std::result::Result<Vec<DiskHealthInfo>, String>),
    RestorePointCreated(std::result::Result<RestorePointResult, String>),
    ReportExported {
        is_html: bool,
        result: std::result::Result<std::path::PathBuf, String>,
    },
    ActionStatus {
        ar: String,
        en: String,
        is_error: bool,
    },
    DaemonStopped {
        timer: TimerResolutionInfo,
    },
    StartupProgramsLoaded {
        result: std::result::Result<Vec<StartupProgram>, String>,
        announce: bool,
        clears_busy: bool,
    },
    StartupProgramToggled {
        name: String,
        location: String,
        enable: bool,
        outcome: StartupToggleOutcome,
    },
    ProfileExported(Option<std::result::Result<(std::path::PathBuf, usize), String>>),
    ProfileDiffLoaded(Option<std::result::Result<ProfileDiffPayload, String>>),
    SnapshotsLoaded {
        generation: u64,
        result: std::result::Result<Vec<SnapshotSummary>, String>,
        announce: bool,
        clears_busy: bool,
    },
    SnapshotRestoreComplete {
        snapshot_filename: String,
        requested_keys: Vec<String>,
        result: std::result::Result<RevertReport, String>,
        timer: TimerResolutionInfo,
    },
    LiveStateProbed {
        generation: u64,
        report: LiveStateReport,
        announce: bool,
        clears_busy: bool,
    },
    WorkerPanicked {
        kind: WorkerKind,
        worker_name: &'static str,
        clears_busy: bool,
        clears_daemon_stopping: bool,
        details: String,
    },
    RamFlushed {
        trimmed: usize,
        process_memory_mb: (f64, f64),
    },
    AdminRelaunchComplete {
        succeeded: bool,
    },
}

fn tr_text(lang: AppLang, ar: &str, en: &str) -> LocalizedText {
    if lang == AppLang::Arabic {
        LocalizedText::shaped(ar)
    } else {
        LocalizedText::plain(en)
    }
}

fn tr_text_lazy(
    lang: AppLang,
    ar: impl FnOnce() -> String,
    en: impl FnOnce() -> String,
) -> LocalizedText {
    if lang == AppLang::Arabic {
        LocalizedText::shaped(ar())
    } else {
        LocalizedText::plain(en())
    }
}

fn tr_text_wrapped(lang: AppLang, ar: &str, en: &str, max_chars: usize) -> LocalizedText {
    if lang == AppLang::Arabic {
        LocalizedText::shaped_wrapped(ar, max_chars)
    } else {
        LocalizedText::plain(en)
    }
}

struct CatalogSearchEntry {
    def: &'static TweakDefinition,
    key_norm: String,
    name_en_norm: String,
    name_ar_norm: String,
    description_en_norm: String,
    description_ar_norm: String,
}

impl CatalogSearchEntry {
    fn matches_normalized_query(&self, normalized_query: &str) -> bool {
        normalized_query.is_empty()
            || self.key_norm.contains(normalized_query)
            || self.name_en_norm.contains(normalized_query)
            || self.name_ar_norm.contains(normalized_query)
            || self.description_en_norm.contains(normalized_query)
            || self.description_ar_norm.contains(normalized_query)
    }
}

fn catalog_search_index() -> &'static [CatalogSearchEntry] {
    static INDEX: OnceLock<Vec<CatalogSearchEntry>> = OnceLock::new();
    INDEX.get_or_init(|| {
        catalog_slice()
            .iter()
            .map(|def| CatalogSearchEntry {
                def,
                key_norm: bidi::normalize_search_text(def.key),
                name_en_norm: bidi::normalize_search_text(def.name_en),
                name_ar_norm: bidi::normalize_search_text(def.name_ar),
                description_en_norm: bidi::normalize_search_text(def.description_en),
                description_ar_norm: bidi::normalize_search_text(def.description_ar),
            })
            .collect()
    })
}

#[derive(Default)]
struct SearchFilterCache {
    trimmed_query: String,
    risk_filter: RiskFilter,
    matches: Vec<&'static TweakDefinition>,
    valid: bool,
}

fn raw_text<'a>(lang: AppLang, ar: &'a str, en: &'a str) -> &'a str {
    if lang == AppLang::Arabic {
        ar
    } else {
        en
    }
}

pub fn latency_rating_text(lang: AppLang, rating: &LatencyRating) -> &'static str {
    match rating {
        LatencyRating::Optimal => raw_text(lang, "ممتاز", "Optimal"),
        LatencyRating::Good => raw_text(lang, "جيد", "Good"),
        LatencyRating::Acceptable => raw_text(lang, "مقبول", "Acceptable"),
        LatencyRating::HighLatency => raw_text(lang, "تأخير مرتفع", "High Latency"),
        LatencyRating::SevereStutter => raw_text(lang, "تقطيع شديد", "Severe Stutter"),
    }
}

pub fn latency_rating_label(lang: AppLang, rating: &LatencyRating) -> LocalizedText {
    tr_text(
        lang,
        latency_rating_text(AppLang::Arabic, rating),
        latency_rating_text(AppLang::English, rating),
    )
}

fn inline_requirement_note(
    ui: &mut egui::Ui,
    palette: &ThemePalette,
    lang: AppLang,
    ar: &str,
    en: &str,
) {
    let text = if lang == AppLang::Arabic && !ar.is_empty() {
        ar
    } else {
        en
    };
    localized_wrapped_label_styled(ui, text, |rt| rt.small().color(palette.text_muted));
}

fn disabled_reason_caption(
    ui: &mut egui::Ui,
    palette: &ThemePalette,
    lang: AppLang,
    ar: &str,
    en: &str,
) {
    localized_wrapped_label_styled(ui, raw_text(lang, ar, en), |rt| {
        rt.small().color(palette.text_muted)
    });
}

fn render_inline_loading_row(
    ui: &mut egui::Ui,
    palette: &ThemePalette,
    lang: AppLang,
    ar: &str,
    en: &str,
) {
    ui.horizontal(|ui| {
        ui.spinner();
        localized_wrapped_label_styled(ui, raw_text(lang, ar, en), |rt| rt.color(palette.info_fg));
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveBackgroundTask {
    DpcTest,
    DnsBenchmark,
    AppsAction,
    RepairAction,
    StartupToggle,
    SnapshotRestore,
}

fn is_hklm_startup(prog: &StartupProgram) -> bool {
    prog.reg_path.to_ascii_uppercase().starts_with("HKLM:")
        || prog.location.to_ascii_uppercase().contains("HKLM")
}

fn resolve_startup_selection_idx(
    programs: &[StartupProgram],
    name: &str,
    location: &str,
) -> Option<usize> {
    programs
        .iter()
        .position(|prog| prog.name == name && prog.location == location)
}

fn panel_card_frame(ui: &egui::Ui, palette: &ThemePalette) -> egui::Frame {
    palette.card_frame(ui.style())
}

fn sub_card_frame(palette: &ThemePalette) -> egui::Frame {
    palette.inner_card_frame()
}

fn format_snapshot_timestamp(raw: Option<&str>) -> String {
    let Some(s) = raw else {
        return "--".to_string();
    };
    if s.is_empty() {
        return "--".to_string();
    }
    let bytes = s.as_bytes();
    let has_valid_iso_prefix = bytes.len() >= 16
        && s.is_char_boundary(16)
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && bytes[13] == b':'
        && [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15]
            .into_iter()
            .all(|i| bytes[i].is_ascii_digit());
    if has_valid_iso_prefix {
        format!("{} {} UTC", &s[0..10], &s[11..16])
    } else {
        s.to_string()
    }
}

fn snapshot_status_badge(
    lang: AppLang,
    snap: &SnapshotSummary,
    palette: &ThemePalette,
) -> (LocalizedText, egui::Color32) {
    if snap.is_corrupt() {
        return (tr_text(lang, "تالف", "Corrupt"), palette.danger_fg);
    }
    match snap.status.as_str() {
        "Applied" => (tr_text(lang, "مطبّق", "Applied"), palette.success_fg),
        "PartiallyRestored" => (
            tr_text(lang, "مسترجع جزئياً", "Partially Restored"),
            palette.info_fg,
        ),
        "Restored" => (tr_text(lang, "مسترجع", "Restored"), palette.text_muted),
        "Completed" => (tr_text(lang, "مكتمل", "Completed"), palette.success_fg),
        "InProgress" => (
            tr_text(lang, "قيد التنفيذ", "In Progress"),
            palette.warning_fg,
        ),
        other => (LocalizedText::plain(other), palette.text_muted),
    }
}

fn render_status_pill(ui: &mut egui::Ui, text: &LocalizedText, accent: egui::Color32) {
    egui::Frame::none()
        .fill(accent.gamma_multiply(0.14))
        .stroke(egui::Stroke::new(1.0_f32, accent.gamma_multiply(0.45)))
        .rounding(egui::Rounding::same(9.0))
        .inner_margin(egui::Margin::symmetric(8.0, 2.0))
        .show(ui, |ui| {
            localized_label_styled(ui, text, false, |rt| rt.small().color(accent).strong());
        });
}

/// Default initial logical window size that fits the header on two rows and a 1366x768 screen.
pub const DEFAULT_WINDOW_INNER_SIZE: [f32; 2] = [1200.0, 720.0];
/// Minimum logical window size allowing comfortable fit at 150%–200% Windows DPI scaling.
pub const MIN_WINDOW_INNER_SIZE: [f32; 2] = [480.0, 320.0];
/// Logical viewport width threshold below which compact chrome mode activates.
pub const COMPACT_WIDTH_THRESHOLD: f32 = 760.0;
/// Logical viewport height threshold below which compact chrome mode activates.
pub const COMPACT_HEIGHT_THRESHOLD: f32 = 540.0;

/// Returns `true` when the logical viewport should use compact chrome layout.
pub fn is_compact_viewport(screen_size: egui::Vec2) -> bool {
    screen_size.x < COMPACT_WIDTH_THRESHOLD || screen_size.y < COMPACT_HEIGHT_THRESHOLD
}

#[cfg(test)]
type DiskHealthTestQuery = fn() -> std::result::Result<Vec<DiskHealthInfo>, String>;

pub struct TweakToolApp {
    journal: Arc<Journal>,
    is_admin: bool,
    theme: AppTheme,
    applied_theme: Option<AppTheme>,
    applied_compact: bool,
    lang: AppLang,
    active_tab: ActiveTab,
    selected_keys: HashSet<String>,
    search_query: String,
    search_cache: SearchFilterCache,
    risk_filter: RiskFilter,
    telemetry: SystemTelemetrySampler,
    status_message: String,
    status_bilingual: Option<(String, String)>,
    status_is_error: bool,
    status_a11y: a11y::StatusLiveState,
    last_snapshot: Option<String>,
    last_batch_result: Option<BatchResult>,
    last_batch_result_is_worker_produced: bool,
    show_batch_results_modal: bool,
    batch_report_copied_at: Option<std::time::Instant>,
    last_telemetry_refresh: std::time::Instant,
    was_minimized: bool,
    was_unfocused: bool,
    cpu_banner_ar: String,
    cpu_banner_en: String,
    recommendation: PresetRecommendation,
    dpc_report: Option<DpcLatencyReport>,
    #[cfg(test)]
    disk_health_test_query: Option<DiskHealthTestQuery>,
    dns_benchmarks: Option<Vec<DnsBenchmarkResult>>,
    anticheat_report: Option<AntiCheatComplianceReport>,
    anticheat_probing: bool,
    anticheat_generation: u64,
    timer_info: Option<TimerResolutionInfo>,
    daemon: DaemonController,
    daemon_stopping: bool,
    process_memory_mb: (f64, f64),
    is_busy: bool,
    active_bg_task: Option<ActiveBackgroundTask>,
    winget_available: Option<bool>,
    winget_probing: bool,
    startup_programs: Option<Vec<StartupProgram>>,
    startup_loading: bool,
    startup_selected_idx: Option<usize>,
    snapshots: Option<Vec<SnapshotSummary>>,
    snapshots_loading: bool,
    snapshots_generation: u64,
    pending_snapshots_load: Option<bool>,
    selected_snapshot_path: Option<std::path::PathBuf>,
    snapshot_checked_keys: HashSet<String>,
    apps_selected: HashSet<String>,
    live_states: HashMap<String, TweakLiveState>,
    expanded_probe_keys: HashSet<String>,
    live_state_probing: bool,
    live_state_generation: u64,
    pending_live_state_probe: Option<bool>,
    live_state_filter: LiveStateFilter,
    last_live_scan_at: Option<String>,
    last_apply_blocks: HashMap<String, (WriteBlockCause, String)>,
    active_modal: Option<ActiveModal>,
    next_plan_request_id: u64,
    pending_restart_keys: Vec<String>,
    profile_diff_modal: Option<ProfileDiffModalState>,
    modal_focus: ModalFocusController,
    background_workers_disabled: bool,
    sidebar_open: bool,
    last_compact_mode: Option<bool>,
    compact_tools_open: bool,
    compact_more_actions_open: bool,
    worker_tx: mpsc::Sender<WorkerMessage>,
    worker_rx: mpsc::Receiver<WorkerMessage>,
    lang_pref_writer: Option<LangPrefWriter>,
}

fn lang_pref_path() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|d| {
        std::path::PathBuf::from(d)
            .join("WindowsTweakTool")
            .join("language.txt")
    })
}

fn parse_lang_pref(s: &str) -> Option<AppLang> {
    match s.trim() {
        "en" => Some(AppLang::English),
        "ar" => Some(AppLang::Arabic),
        _ => None,
    }
}

/// Saved choice first; otherwise follow the Windows display language (Arabic → Arabic, else English).
fn load_lang_pref() -> AppLang {
    lang_pref_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| parse_lang_pref(&s))
        .unwrap_or(if win_tweak_core::is_arabic_ui_language() {
            AppLang::Arabic
        } else {
            AppLang::English
        })
}

fn save_lang_pref_to(path: &std::path::Path, lang: AppLang) {
    // Best-effort: a failed write only means the default language is used next launch.
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let code = match lang {
        AppLang::English => "en",
        AppLang::Arabic => "ar",
    };
    let _ = std::fs::write(path, code);
}

enum LangPrefCommand {
    Save(AppLang),
    Flush(mpsc::Sender<()>),
}

struct LangPrefWriter {
    tx: Option<mpsc::Sender<LangPrefCommand>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl LangPrefWriter {
    fn spawn_with<F>(mut write_fn: F) -> Option<Self>
    where
        F: FnMut(AppLang) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<LangPrefCommand>();
        let handle = std::thread::Builder::new()
            .name("win-tweak-lang-pref".to_string())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    let mut latest = None;
                    let mut command = Some(first);
                    while let Some(item) = command {
                        match item {
                            LangPrefCommand::Save(lang) => latest = Some(lang),
                            LangPrefCommand::Flush(done) => {
                                if let Some(lang) = latest.take() {
                                    write_fn(lang);
                                }
                                let _ = done.send(());
                            }
                        }
                        command = rx.try_recv().ok();
                    }
                    if let Some(lang) = latest {
                        write_fn(lang);
                    }
                }
            })
            .ok()?;
        Some(Self {
            tx: Some(tx),
            handle: Some(handle),
        })
    }

    fn spawn_for_path(path: std::path::PathBuf) -> Option<Self> {
        Self::spawn_with(move |lang| save_lang_pref_to(&path, lang))
    }

    fn send(&self, lang: AppLang) -> bool {
        self.tx
            .as_ref()
            .is_some_and(|tx| tx.send(LangPrefCommand::Save(lang)).is_ok())
    }
}

impl Drop for LangPrefWriter {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn theme_pref_path() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|d| {
        std::path::PathBuf::from(d)
            .join("WindowsTweakTool")
            .join("theme.txt")
    })
}

fn parse_theme_pref(s: &str) -> Option<AppTheme> {
    match s.trim() {
        "system" => Some(AppTheme::System),
        "fluent_light" => Some(AppTheme::FluentLight),
        "dark_obsidian" => Some(AppTheme::DarkObsidian),
        "midnight_oled" => Some(AppTheme::MidnightOled),
        "cyber_neon" => Some(AppTheme::CyberNeon),
        _ => None,
    }
}

fn theme_pref_code(theme: AppTheme) -> &'static str {
    match theme {
        AppTheme::System => "system",
        AppTheme::FluentLight => "fluent_light",
        AppTheme::DarkObsidian => "dark_obsidian",
        AppTheme::MidnightOled => "midnight_oled",
        AppTheme::CyberNeon => "cyber_neon",
    }
}

fn load_theme_pref_from(path: &std::path::Path) -> AppTheme {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| parse_theme_pref(&s))
        .unwrap_or(AppTheme::System)
}

/// Saved choice first; otherwise follow the Windows system light/dark theme.
fn load_theme_pref() -> AppTheme {
    theme_pref_path()
        .map(|p| load_theme_pref_from(&p))
        .unwrap_or(AppTheme::System)
}

fn save_theme_pref_to(path: &std::path::Path, theme: AppTheme) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, theme_pref_code(theme));
}

fn save_theme_pref(theme: AppTheme) {
    // Best-effort: a failed write only means the default System theme is used next launch.
    if let Some(path) = theme_pref_path() {
        save_theme_pref_to(&path, theme);
    }
}

fn theme_display_label(lang: AppLang, theme: AppTheme) -> LocalizedText {
    match theme {
        AppTheme::System => tr_text(lang, "النظام", "System"),
        AppTheme::FluentLight => tr_text(lang, "فاتح فلوينت", "Fluent Light"),
        AppTheme::DarkObsidian => tr_text(lang, "أوبسيديان داكن", "Dark Obsidian"),
        AppTheme::MidnightOled => tr_text(lang, "داكن منتصف الليل", "Midnight OLED"),
        AppTheme::CyberNeon => tr_text(lang, "سايبر نيون", "Cyber Neon"),
    }
}

const RELAUNCH_SESSION_MAX_AGE_SECS: u64 = 120;
const RELAUNCH_ADMIN_ARGS: &str = "--gui --restore-session";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct RelaunchSession {
    selected_keys: Vec<String>,
    active_tab: ActiveTab,
    theme: AppTheme,
    search_query: String,
    apps_selected: Vec<String>,
    saved_at_unix_secs: u64,
}

fn unix_timestamp_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn relaunch_session_path() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|d| {
        std::path::PathBuf::from(d)
            .join("WindowsTweakTool")
            .join("relaunch_session.json")
    })
}

fn has_reparse_point_component(path: &std::path::Path) -> bool {
    if win_tweak_core::cleaner::is_reparse_point(path) {
        return true;
    }
    if let Some(parent) = path.parent() {
        if win_tweak_core::cleaner::is_reparse_point(parent) {
            return true;
        }
    }
    false
}

fn save_relaunch_session_to(path: &std::path::Path, session: &RelaunchSession) -> bool {
    if let Some(dir) = path.parent() {
        if win_tweak_core::cleaner::is_reparse_point(dir) {
            return false;
        }
        if std::fs::create_dir_all(dir).is_err() {
            return false;
        }
        if win_tweak_core::cleaner::is_reparse_point(dir) {
            return false;
        }
    }
    if win_tweak_core::cleaner::is_reparse_point(path) {
        return false;
    }
    let Ok(json) = serde_json::to_string(session) else {
        return false;
    };
    std::fs::write(path, json).is_ok()
}

fn remove_relaunch_session_at(path: &std::path::Path) {
    if has_reparse_point_component(path) {
        return;
    }
    let _ = std::fs::remove_file(path);
}

fn consume_relaunch_session_at(
    path: &std::path::Path,
    now_unix_secs: u64,
) -> Option<RelaunchSession> {
    if has_reparse_point_component(path) {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    remove_relaunch_session_at(path);

    let session: RelaunchSession = serde_json::from_str(&raw).ok()?;
    if now_unix_secs.abs_diff(session.saved_at_unix_secs) > RELAUNCH_SESSION_MAX_AGE_SECS {
        return None;
    }
    Some(session)
}

fn dirs_or_desktop() -> std::path::PathBuf {
    if let Ok(userprofile) = std::env::var("USERPROFILE") {
        let desk = std::path::PathBuf::from(userprofile).join("Desktop");
        if desk.is_dir() {
            return desk;
        }
    }
    std::env::temp_dir()
}

pub fn format_cpu_banner(hw: &HardwareProfile, lang: AppLang) -> String {
    if hw.cpu.is_intel_hybrid {
        match lang {
            AppLang::Arabic => format!(
                "معالج Intel هجين (P: {}, E: {})",
                hw.cpu.p_cores, hw.cpu.e_cores
            ),
            AppLang::English => format!(
                "Intel Hybrid (P: {}, E: {})",
                hw.cpu.p_cores, hw.cpu.e_cores
            ),
        }
    } else if hw.cpu.is_amd_x3d {
        match lang {
            AppLang::Arabic => "معالج AMD 3D V-Cache (للألعاب)".to_string(),
            AppLang::English => "AMD 3D V-Cache (Gaming)".to_string(),
        }
    } else if !hw.cpu.brand_name.is_empty() {
        hw.cpu.brand_name.clone()
    } else {
        let vendor_name = match &hw.cpu.vendor {
            CpuVendor::Intel => "Intel",
            CpuVendor::Amd => "AMD",
            CpuVendor::Other(name) if !name.is_empty() => name.as_str(),
            CpuVendor::Other(_) => match lang {
                AppLang::Arabic => "معالج",
                AppLang::English => "CPU",
            },
        };
        match lang {
            AppLang::Arabic => format!("{} ({} نواة)", vendor_name, hw.cpu.logical_cores),
            AppLang::English => format!("{} ({} Cores)", vendor_name, hw.cpu.logical_cores),
        }
    }
}

impl TweakToolApp {
    pub fn new(ctx: Option<egui::Context>) -> Self {
        Self::with_journal_and_ctx(Arc::new(Journal::default()), ctx)
    }

    /// Creates a `TweakToolApp` backed by a caller-supplied `Journal`
    /// (e.g., an isolated temporary snapshot directory for headless tests and benchmarks).
    pub fn with_journal(journal: Arc<Journal>) -> Self {
        Self::with_journal_and_ctx(journal, None)
    }

    /// Creates a deterministic `TweakToolApp` without spawning background probe/audit
    /// initialization workers or periodic telemetry refreshes (useful for UI/a11y tests).
    pub fn new_without_background_workers() -> Self {
        Self::with_journal_and_ctx_opts(Arc::new(Journal::new_dry_run()), None, false)
    }

    fn with_journal_and_ctx(journal: Arc<Journal>, ctx: Option<egui::Context>) -> Self {
        Self::with_journal_and_ctx_opts(journal, ctx, true)
    }

    fn with_journal_and_ctx_opts(
        journal: Arc<Journal>,
        ctx: Option<egui::Context>,
        spawn_init_workers: bool,
    ) -> Self {
        let is_admin = is_elevated();
        let mut telemetry = SystemTelemetrySampler::new();
        telemetry.refresh();

        let hardware_profile = get_hardware_profile();
        let cpu_banner_ar = format_cpu_banner(&hardware_profile, AppLang::Arabic);
        let cpu_banner_en = format_cpu_banner(&hardware_profile, AppLang::English);
        let recommendation = recommend_preset(&hardware_profile);
        let timer_info = Some(query_timer_resolution());
        let process_memory_mb = get_current_process_memory_mb();

        // Default to Safe preset
        let presets = presets_map();
        let default_keys: HashSet<String> = presets["Safe"].keys.iter().cloned().collect();

        let default_ar = "جاهز لتطبيق أو استرجاع التعديلات بأمان تام.".to_string();
        let default_en = "Ready to apply or rollback tweaks safely.".to_string();

        let (worker_tx, worker_rx) = mpsc::channel();
        let anticheat_generation = 0u64;
        let live_state_generation = 0u64;
        let (anticheat_probing, live_state_probing) = if spawn_init_workers {
            let shared_bcd = Arc::new(win_tweak_core::SharedBcdSnapshot::new());
            let anticheat_bcd = Arc::clone(&shared_bcd);
            let anticheat_probing = spawn_worker(
                &worker_tx,
                ctx.as_ref(),
                WorkerSpec::new("win-tweak-init-anticheat", WorkerKind::AntiCheat, false),
                move |tx| {
                    let report =
                        win_tweak_core::audit_anticheat_compliance_with_bcd(&anticheat_bcd);
                    let timer = query_timer_resolution();
                    let _ = tx.send(WorkerMessage::AntiCheatAudit {
                        generation: anticheat_generation,
                        report,
                        timer,
                        announce: false,
                        clears_busy: false,
                    });
                },
            );

            let live_state_probing = spawn_worker(
                &worker_tx,
                ctx.as_ref(),
                WorkerSpec::new("win-tweak-init-live-state", WorkerKind::LiveState, false),
                move |tx| {
                    let report = win_tweak_core::probe_all_tweaks_with_bcd(&shared_bcd);
                    let _ = tx.send(WorkerMessage::LiveStateProbed {
                        generation: live_state_generation,
                        report,
                        announce: false,
                        clears_busy: false,
                    });
                },
            );
            (anticheat_probing, live_state_probing)
        } else {
            (false, false)
        };

        Self {
            journal,
            is_admin,
            theme: AppTheme::DarkObsidian,
            applied_theme: None,
            applied_compact: false,
            lang: AppLang::Arabic,
            active_tab: ActiveTab::Security,
            selected_keys: default_keys,
            search_query: String::new(),
            search_cache: SearchFilterCache::default(),
            risk_filter: RiskFilter::All,
            telemetry,
            status_message: default_ar.clone(),
            status_bilingual: Some((default_ar.clone(), default_en)),
            status_is_error: false,
            status_a11y: a11y::StatusLiveState::new(default_ar, false),
            last_snapshot: None,
            last_batch_result: None,
            last_batch_result_is_worker_produced: false,
            show_batch_results_modal: false,
            batch_report_copied_at: None,
            last_telemetry_refresh: std::time::Instant::now(),
            was_minimized: false,
            was_unfocused: false,
            cpu_banner_ar,
            cpu_banner_en,
            recommendation,
            dpc_report: None,
            #[cfg(test)]
            disk_health_test_query: None,
            dns_benchmarks: None,
            anticheat_report: None,
            anticheat_probing,
            anticheat_generation,
            timer_info,
            daemon: DaemonController::default(),
            daemon_stopping: false,
            process_memory_mb,
            is_busy: false,
            active_bg_task: None,
            winget_available: None,
            winget_probing: false,
            startup_programs: None,
            startup_loading: false,
            startup_selected_idx: None,
            snapshots: None,
            snapshots_loading: false,
            snapshots_generation: 0,
            pending_snapshots_load: None,
            selected_snapshot_path: None,
            snapshot_checked_keys: HashSet::new(),
            apps_selected: HashSet::new(),
            live_states: HashMap::new(),
            expanded_probe_keys: HashSet::new(),
            live_state_probing,
            live_state_generation,
            pending_live_state_probe: None,
            live_state_filter: LiveStateFilter::All,
            last_live_scan_at: None,
            last_apply_blocks: HashMap::new(),
            active_modal: None,
            next_plan_request_id: 0,
            pending_restart_keys: Vec::new(),
            profile_diff_modal: None,
            modal_focus: ModalFocusController::default(),
            background_workers_disabled: !spawn_init_workers,
            sidebar_open: true,
            last_compact_mode: None,
            compact_tools_open: false,
            compact_more_actions_open: false,
            worker_tx,
            worker_rx,
            lang_pref_writer: None,
        }
    }
}

impl Default for TweakToolApp {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Drop for TweakToolApp {
    fn drop(&mut self) {
        self.daemon.stop();
    }
}

impl TweakToolApp {
    /// Formats and shapes Arabic text for correct visual RTL rendering in egui
    /// while preserving the logical Unicode string for AccessKit and clipboard actions.
    pub fn tr(&self, text: &str) -> LocalizedText {
        LocalizedText::shaped(text)
    }

    /// Selects and shapes text based on active language (skips Arabic shaping in English mode)
    pub fn tr_fmt(&self, ar: &str, en: &str) -> LocalizedText {
        tr_text(self.lang, ar, en)
    }

    /// Lazily formats only the active language string, avoiding dual `format!()` allocations
    fn tr_lazy(&self, ar: impl FnOnce() -> String, en: impl FnOnce() -> String) -> LocalizedText {
        tr_text_lazy(self.lang, ar, en)
    }
    /// Selects, wraps raw Arabic at word boundaries before shaping, or returns English for native wrapping
    pub fn tr_wrapped(&self, ar: &str, en: &str, max_chars: usize) -> LocalizedText {
        tr_text_wrapped(self.lang, ar, en, max_chars)
    }

    /// Stores a raw, unshaped bilingual status message matching `self.lang`
    /// so the bottom status bar applies `shape_arabic` exactly once at render time.
    pub fn set_status(&mut self, ar: impl Into<String>, en: impl Into<String>, is_error: bool) {
        let ar = ar.into();
        let en = en.into();
        self.status_message = match self.lang {
            AppLang::Arabic => ar.clone(),
            AppLang::English => en.clone(),
        };
        self.status_bilingual = Some((ar, en));
        self.status_is_error = is_error;
    }

    /// Switches the UI language and re-selects the current bilingual status message.
    pub fn set_lang(&mut self, lang: AppLang) {
        self.lang = lang;
        if let Some((ref ar, ref en)) = self.status_bilingual {
            self.status_message = match lang {
                AppLang::Arabic => ar.clone(),
                AppLang::English => en.clone(),
            };
        }
    }

    /// Stores a raw, unshaped dynamic status message (e.g. engine error string).
    pub fn set_status_raw(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status_message = msg.into();
        self.status_bilingual = None;
        self.status_is_error = is_error;
    }

    /// Returns the monotonic live-region announcement revision counter.
    pub fn status_revision(&self) -> u64 {
        self.status_a11y.revision()
    }

    /// Sets the active category tab.
    pub fn set_active_tab(&mut self, tab: ActiveTab) {
        self.active_tab = tab;
    }

    /// Returns the active category tab.
    pub fn active_tab(&self) -> ActiveTab {
        self.active_tab
    }

    /// Returns the snapshot directory used by this app's restore journal.
    pub fn journal_dir(&self) -> &std::path::Path {
        self.journal.snapshot_dir()
    }

    /// Returns the loaded snapshot summaries for the Restore tab, if loaded.
    pub fn loaded_snapshots(&self) -> Option<&[SnapshotSummary]> {
        self.snapshots.as_deref()
    }

    /// Sets the search query filter text.
    pub fn set_search_query(&mut self, query: impl Into<String>) {
        self.search_query = query.into();
    }

    /// Sets the active risk-tier filter chip.
    pub fn set_risk_filter(&mut self, filter: RiskFilter) {
        self.risk_filter = filter;
    }

    /// Returns the active risk-tier filter chip.
    pub fn risk_filter(&self) -> RiskFilter {
        self.risk_filter
    }

    /// Replaces the currently selected tweak keys (useful for tests and presets).
    pub fn set_selected_keys(&mut self, keys: HashSet<String>) {
        self.selected_keys = keys;
    }

    /// Opens the pre-apply plan review modal for the currently selected tweaks.
    pub fn open_plan_preview(&mut self) {
        self.preview_plan();
    }

    /// Closes the pre-apply plan review modal if open.
    pub fn close_plan_preview(&mut self) {
        if matches!(self.active_modal, Some(ActiveModal::PlanReview(_))) {
            self.active_modal = None;
        }
    }

    /// Returns true while the pre-apply plan review modal is open.
    pub fn is_plan_modal_open(&self) -> bool {
        matches!(self.active_modal, Some(ActiveModal::PlanReview(_)))
    }

    fn active_modal_kind(&self) -> Option<ModalKind> {
        if self.profile_diff_modal.is_some() {
            Some(ModalKind::ProfileDiff)
        } else if self.show_batch_results_modal && self.last_batch_result.is_some() {
            Some(ModalKind::BatchResults)
        } else {
            match self.active_modal {
                Some(ActiveModal::PlanReview(_)) => Some(ModalKind::PlanReview),
                Some(ActiveModal::ActionConfirm(_)) => Some(ModalKind::ActionConfirm),
                None => None,
            }
        }
    }

    /// Returns true while any modal dialog is open.
    pub fn has_active_modal(&self) -> bool {
        self.active_modal_kind().is_some()
    }

    /// Opens the rollback confirmation modal.
    pub fn open_restore_confirm_modal(&mut self) {
        self.open_restore_confirm();
    }

    /// Populates a batch execution result and opens the BatchResults modal.
    pub fn open_batch_results_modal(&mut self, result: BatchResult) {
        self.set_last_batch_result(Some(result), true);
    }

    /// Opens the ProfileDiff preview modal with the supplied report and validated keys.
    pub fn open_profile_diff_modal(
        &mut self,
        report: ProfileDiffReport,
        validated_keys: Vec<String>,
        profile_version: u32,
    ) {
        self.profile_diff_modal = Some(ProfileDiffModalState {
            payload: ProfileDiffPayload {
                report,
                validated_keys,
                profile_version,
            },
            changes_only: false,
            filter_query: String::new(),
        });
    }

    /// Closes all active modal dialogs.
    pub fn close_active_modals(&mut self) {
        self.active_modal = None;
        self.show_batch_results_modal = false;
        self.profile_diff_modal = None;
    }

    /// Sets whether a background worker operation is currently marked busy.
    pub fn set_is_busy(&mut self, busy: bool) {
        self.is_busy = busy;
    }

    /// Sets the active visual theme.
    pub fn set_theme(&mut self, theme: AppTheme) {
        self.theme = theme;
    }

    /// Returns whether the category navigation sidebar is currently expanded.
    pub fn is_sidebar_open(&self) -> bool {
        self.sidebar_open
    }

    /// Expands or collapses the category navigation sidebar.
    pub fn set_sidebar_open(&mut self, open: bool) {
        self.sidebar_open = open;
    }

    /// Sets the live state filter chip selection.
    pub fn set_live_state_filter(&mut self, filter: LiveStateFilter) {
        self.live_state_filter = filter;
    }

    /// Updates cached Arabic and English CPU banner strings from a hardware profile.
    pub fn set_cpu_banner_from_profile(&mut self, hw: &HardwareProfile) {
        self.cpu_banner_ar = format_cpu_banner(hw, AppLang::Arabic);
        self.cpu_banner_en = format_cpu_banner(hw, AppLang::English);
    }

    /// Sets the DPC latency report displayed in the Gaming tab.
    pub fn set_dpc_report(&mut self, report: Option<DpcLatencyReport>) {
        self.dpc_report = report;
    }

    /// Sets the DNS benchmark results displayed in the Network tab.
    pub fn set_dns_benchmarks(&mut self, benchmarks: Option<Vec<DnsBenchmarkResult>>) {
        self.dns_benchmarks = benchmarks;
    }

    /// Sets the Anti-Cheat compliance report displayed in the Security tab.
    pub fn set_anticheat_report(&mut self, report: Option<AntiCheatComplianceReport>) {
        self.anticheat_generation = self.anticheat_generation.wrapping_add(1);
        self.anticheat_report = report;
        self.anticheat_probing = false;
    }

    /// Opens the Profile Diff modal for a given report.
    pub fn open_profile_diff_report(&mut self, report: ProfileDiffReport) {
        self.profile_diff_modal = Some(ProfileDiffModalState {
            payload: ProfileDiffPayload {
                report,
                validated_keys: Vec::new(),
                profile_version: 2,
            },
            changes_only: false,
            filter_query: String::new(),
        });
    }

    /// Sets a display-only batch result and optionally opens the results modal.
    pub fn set_last_batch_result(&mut self, result: Option<BatchResult>, show_modal: bool) {
        self.last_batch_result = result;
        self.last_batch_result_is_worker_produced = false;
        self.show_batch_results_modal = show_modal;
    }

    /// Inserts or updates a tweak's live probe state (useful for deterministic UI tests).
    pub fn set_live_state(&mut self, key: impl Into<String>, state: TweakLiveState) {
        self.live_state_generation = self.live_state_generation.wrapping_add(1);
        self.pending_live_state_probe = None;
        self.live_states.insert(key.into(), state);
    }

    /// Expands or collapses inline live probe details for a tweak key.
    pub fn set_probe_details_expanded(&mut self, key: &str, expanded: bool) {
        if expanded {
            self.expanded_probe_keys.insert(key.to_owned());
        } else {
            self.expanded_probe_keys.remove(key);
        }
    }

    /// Returns true if inline live probe details are currently expanded for `key`.
    pub fn is_probe_details_expanded(&self, key: &str) -> bool {
        self.expanded_probe_keys.contains(key)
    }

    /// Sets the displayed Windows timer resolution info (useful for deterministic UI tests).
    pub fn set_timer_info(&mut self, info: Option<TimerResolutionInfo>) {
        self.last_telemetry_refresh = std::time::Instant::now();
        self.timer_info = info;
    }

    /// Sets the displayed snapshots list (useful for deterministic UI tests).
    pub fn set_snapshots_for_display(&mut self, snapshots: Vec<SnapshotSummary>) {
        if !self.background_workers_disabled {
            return;
        }
        self.snapshots_generation = self.snapshots_generation.wrapping_add(1);
        self.pending_snapshots_load = None;
        self.selected_snapshot_path = snapshots.first().map(|s| s.path.clone());
        self.snapshots = Some(snapshots);
        self.snapshots_loading = false;
    }

    /// Opens the Plan Review modal directly on the Registry Diffs tab with a synthetic report.
    pub fn open_plan_diffs_with_report(&mut self, keys: Vec<String>, report: ProfileDiffReport) {
        if !self.background_workers_disabled {
            return;
        }
        self.next_plan_request_id = self.next_plan_request_id.wrapping_add(1);
        let catalog_keys: Vec<&str> = catalog_slice().iter().map(|t| t.key).collect();
        let plan = get_tweak_plan(&keys, &catalog_keys, true);
        let mut state = PlanReviewModalState::loading(self.next_plan_request_id, true, keys);
        state.loading = false;
        state.plan = Some(plan);
        state.diff = Some(Ok(report));
        state.active_tab = ReviewModalTab::Diffs;
        self.active_modal = Some(ActiveModal::PlanReview(Box::new(state)));
    }

    /// Returns the effective live status for a tweak key, factoring in any recent
    /// post-write read-back block recorded on apply.
    fn effective_live_status(&self, key: &str) -> Option<TweakLiveStatus> {
        if self.last_apply_blocks.contains_key(key) {
            return Some(TweakLiveStatus::Blocked);
        }
        self.live_states.get(key).map(|s| s.status)
    }

    /// Recomputes `(active, partial, inactive, blocked)` status bar counts across the
    /// catalog using each tweak's effective live status so `last_apply_blocks` overrides
    /// move tweaks out of their probed bucket instead of double-counting them.
    fn effective_live_state_counts(&self) -> (usize, usize, usize, usize) {
        let mut active = 0usize;
        let mut partial = 0usize;
        let mut inactive = 0usize;
        let mut blocked = 0usize;
        for def in catalog_slice() {
            match self.effective_live_status(def.key) {
                Some(TweakLiveStatus::Active) => active += 1,
                Some(TweakLiveStatus::Partial) => partial += 1,
                Some(TweakLiveStatus::Inactive) => inactive += 1,
                Some(TweakLiveStatus::Blocked) => blocked += 1,
                Some(TweakLiveStatus::ActionOnly | TweakLiveStatus::Error) | None => {}
            }
        }
        (active, partial, inactive, blocked)
    }

    fn spawn_worker(
        &self,
        ctx: Option<&egui::Context>,
        spec: WorkerSpec,
        work: impl FnOnce(mpsc::Sender<WorkerMessage>) + Send + 'static,
    ) -> bool {
        spawn_worker(&self.worker_tx, ctx, spec, work)
    }

    fn start_live_state_probe(&mut self, ctx: Option<&egui::Context>, announce: bool) {
        if announce && self.is_busy {
            return;
        }
        self.live_state_generation = self.live_state_generation.wrapping_add(1);
        if self.live_state_probing {
            let merged_announce = self.pending_live_state_probe.unwrap_or(false) || announce;
            self.pending_live_state_probe = Some(merged_announce);
            return;
        }
        let generation = self.live_state_generation;
        self.live_state_probing = true;
        if announce {
            self.is_busy = true;
            self.set_status(
                "جارٍ فحص حالة تعديلات النظام الحالية...",
                "Scanning live Windows tweak state...",
                false,
            );
        }
        if !self.spawn_worker(
            ctx,
            WorkerSpec::new(
                "win-tweak-live-state-probe",
                WorkerKind::LiveState,
                announce,
            ),
            move |tx| {
                let report = probe_all_tweaks();
                let _ = tx.send(WorkerMessage::LiveStateProbed {
                    generation,
                    report,
                    announce,
                    clears_busy: announce,
                });
            },
        ) {
            self.live_state_probing = false;
            if announce {
                self.is_busy = false;
            }
        }
    }

    pub fn refresh_anticheat_audit(&mut self) {
        self.anticheat_generation = self.anticheat_generation.wrapping_add(1);
        self.anticheat_report = Some(audit_anticheat_compliance());
        self.timer_info = Some(query_timer_resolution());
        self.anticheat_probing = false;
    }

    fn poll_worker_results(&mut self, ctx: Option<&egui::Context>) {
        while let Ok(msg) = self.worker_rx.try_recv() {
            match msg {
                WorkerMessage::WingetProbed(ok) => {
                    self.winget_available = Some(ok);
                    self.winget_probing = false;
                }
                WorkerMessage::AntiCheatAudit {
                    generation,
                    report,
                    timer,
                    announce,
                    clears_busy,
                } => {
                    if generation != self.anticheat_generation {
                        continue;
                    }
                    let score = report.compliance_score;
                    let safe = report.is_safe_to_play;
                    self.anticheat_report = Some(report);
                    self.timer_info = Some(timer);
                    self.anticheat_probing = false;
                    if clears_busy {
                        self.is_busy = false;
                    }
                    if announce {
                        self.set_status(
                            format!("تم تحديث فحص مكافحة الغش: {}/100", score),
                            format!("Anti-Cheat compliance audit updated: {}/100", score),
                            !safe,
                        );
                    }
                }
                WorkerMessage::PlanPreviewReady {
                    request_id,
                    plan,
                    diff,
                } => {
                    let status_update = if let Some(ActiveModal::PlanReview(ref mut modal)) =
                        self.active_modal
                    {
                        if modal.request_id == request_id {
                            let summary = (plan.success, plan.items.len(), plan.message.clone());
                            modal.apply_result(plan, diff);
                            Some(summary)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some((success, count, message)) = status_update {
                        if success {
                            self.set_status(
                                format!("الخطة جاهزة: {} خيار مدعوم جاهز للتطبيق.", count),
                                format!("Plan ready: {} supported tweak(s) ready to apply.", count),
                                false,
                            );
                        } else {
                            self.set_status(
                                format!("تعذر تجهيز الخطة: {}", message),
                                message,
                                true,
                            );
                        }
                    }
                }
                WorkerMessage::ApplyComplete {
                    result,
                    error_ar,
                    enable_auto_booster,
                    enable_auto_ram,
                    restore_point_notice,
                    restore_daemon_on_failure,
                } => {
                    self.is_busy = false;
                    self.daemon_stopping = false;
                    match result {
                        Ok(res) => {
                            if let Some(p) = &res.snapshot_path {
                                self.last_snapshot = Some(p.display().to_string());
                                self.selected_snapshot_path = Some(p.clone());
                            }
                            self.invalidate_and_refresh_snapshots(ctx);
                            for item in &res.results {
                                if item.success {
                                    self.last_apply_blocks.remove(&item.key);
                                } else if let Some(cause) = item.block_cause {
                                    self.last_apply_blocks
                                        .insert(item.key.clone(), (cause, item.message.clone()));
                                }
                            }
                            let succeeded_keys: Vec<String> = res
                                .results
                                .iter()
                                .filter(|item| item.success)
                                .map(|item| item.key.clone())
                                .collect();
                            if !succeeded_keys.is_empty() {
                                let catalog = catalog_slice();
                                let catalog_keys: Vec<&str> =
                                    catalog.iter().map(|t| t.key).collect();
                                let applied_plan =
                                    get_tweak_plan(&succeeded_keys, &catalog_keys, true);
                                for item in applied_plan.items {
                                    if item.requires_restart
                                        && !self.pending_restart_keys.contains(&item.key)
                                    {
                                        self.pending_restart_keys.push(item.key);
                                    }
                                }
                            }
                            self.last_batch_result = Some(res.clone());
                            self.last_batch_result_is_worker_produced = true;
                            if res.success {
                                self.show_batch_results_modal = false;
                                if enable_auto_booster || enable_auto_ram {
                                    if enable_auto_booster {
                                        self.daemon.config.boost_priority = true;
                                    }
                                    if enable_auto_ram {
                                        self.daemon.config.trim_working_sets = true;
                                    }
                                    if let Err(e) = self.daemon.start(ctx.cloned()) {
                                        self.set_status(format!("حُفظت لقطة الاسترجاع، وتعذّر تشغيل المراقب:\n{e}"), format!("Rollback snapshot saved, but the daemon failed to start:\n{e}"), true);
                                        self.start_live_state_probe(ctx, false);
                                        continue;
                                    }
                                }
                                let count = res.results.len();
                                let verified = res.verified_count;
                                let (ar_msg, en_msg) = match restore_point_notice {
                                    Some((rp_ar, rp_en)) => (
                                        format!(
                                            "تم تطبيق والتحقق من {} من {} خياراً بنجاح وحفظ لقطة الاسترجاع. ({})",
                                            verified, count, rp_ar
                                        ),
                                        format!(
                                            "Verified {} of {} applied tweak(s) and saved rollback snapshot. ({})",
                                            verified, count, rp_en
                                        ),
                                    ),
                                    None => (
                                        format!(
                                            "تم تطبيق والتحقق من {} من {} خياراً بنجاح وحفظ لقطة الاسترجاع.",
                                            verified, count
                                        ),
                                        format!(
                                            "Verified {} of {} applied tweak(s) and saved rollback snapshot.",
                                            verified, count
                                        ),
                                    ),
                                };
                                self.set_status(ar_msg, en_msg, false);
                            } else if res.blocked_count > 0 {
                                self.show_batch_results_modal = true;
                                let verified = res.verified_count;
                                let total = res.results.len();
                                let blocked = res.blocked_count;
                                let mut ar_msg = format!(
                                    "تم التحقق من {} من {} تعديلات. تم حظر {} بواسطة سياسة النظام:\n{}",
                                    verified, total, blocked, res.message
                                );
                                let mut en_msg = format!(
                                    "Verified {} of {} writes. {} blocked:\n{}",
                                    verified, total, blocked, res.message
                                );
                                self.restore_daemon_after_apply_failure(
                                    ctx,
                                    restore_daemon_on_failure,
                                    &mut ar_msg,
                                    &mut en_msg,
                                );
                                self.set_status(ar_msg, en_msg, true);
                            } else {
                                self.show_batch_results_modal = true;
                                let applied = res.applied_count();
                                let failed = res.failed_count();
                                let skipped = res.skipped_count();
                                let first_failed = res
                                    .results
                                    .iter()
                                    .find(|r| r.status == BatchItemStatus::Failed);
                                let (failed_ar, failed_en) = first_failed
                                    .map(|item| {
                                        find_tweak(&item.key)
                                            .map(|def| {
                                                (def.name_ar.to_string(), def.name_en.to_string())
                                            })
                                            .unwrap_or_else(|| (item.key.clone(), item.key.clone()))
                                    })
                                    .unwrap_or_else(|| ("تعديل".to_string(), "tweak".to_string()));
                                let mut ar_msg = format!(
                                    "توقف تطبيق الدفعة: تم تطبيق {}، فشل {} ({})، تم تخطي {}. راجع نافذة النتائج للتفاصيل.",
                                    applied, failed, failed_ar, skipped
                                );
                                let mut en_msg = format!(
                                    "Batch execution halted: {} applied, {} failed ({}), {} skipped. See results modal for details.",
                                    applied, failed, failed_en, skipped
                                );
                                self.restore_daemon_after_apply_failure(
                                    ctx,
                                    restore_daemon_on_failure,
                                    &mut ar_msg,
                                    &mut en_msg,
                                );
                                self.set_status(ar_msg, en_msg, true);
                            }
                            self.start_live_state_probe(ctx, false);
                        }
                        Err(e) => {
                            let mut ar_msg =
                                error_ar.unwrap_or_else(|| format!("خطأ أثناء التطبيق:\n{}", e));
                            let mut en_msg = format!("Error while applying:\n{}", e);
                            self.restore_daemon_after_apply_failure(
                                ctx,
                                restore_daemon_on_failure,
                                &mut ar_msg,
                                &mut en_msg,
                            );
                            self.set_status(ar_msg, en_msg, true);
                        }
                    }
                }
                WorkerMessage::RestoreComplete { result, timer } => {
                    self.is_busy = false;
                    self.active_bg_task = None;
                    self.daemon_stopping = false;
                    self.timer_info = Some(timer);
                    self.snapshot_checked_keys.clear();
                    self.invalidate_and_refresh_snapshots(ctx);
                    match result {
                        Ok(report) => {
                            let count = report.restored_count;
                            self.last_apply_blocks.clear();
                            self.show_batch_results_modal = false;
                            self.last_batch_result = None;
                            self.last_batch_result_is_worker_produced = false;
                            self.pending_restart_keys.clear();
                            if report.manual_appx_pending {
                                self.set_status(
                                    format!("استرجاع جزئي: تمت استعادة إعدادات مسجلة (العدد: {count}). بعض تغييرات تطبيقات ويندوز تحتاج مراجعة يدوية."),
                                    format!("Partial restore: restored {count} recorded setting(s). Provisioned package changes need manual review."),
                                    false,
                                );
                            } else {
                                self.set_status(
                                    format!("تم استرجاع {count} خياراً مسجلاً بنجاح إلى حالتها الأصلية."),
                                    format!("Successfully restored {count} recorded setting(s) to original state."),
                                    false,
                                );
                            }
                        }
                        Err(e) => {
                            self.set_status(
                                format!("فشل الاسترجاع:\n{}", e),
                                format!("Restore failed:\n{}", e),
                                true,
                            );
                        }
                    }
                    self.start_live_state_probe(ctx, false);
                }
                WorkerMessage::DpcMeasured(report) => {
                    self.is_busy = false;
                    self.active_bg_task = None;
                    let score = report.responsiveness_score;
                    self.dpc_report = Some(report);
                    self.set_status(
                        format!("نتيجة فحص الاستجابة: {}/100", score),
                        format!("DPC responsiveness score: {}/100", score),
                        false,
                    );
                }
                WorkerMessage::DnsBenchmarked(results) => {
                    self.is_busy = false;
                    self.active_bg_task = None;
                    let fastest_status = results.first().map(|fastest| match fastest.ping_ms {
                        Some(ms) => (
                            format!("أسرع مزود DNS هو: {} ({:.1} ms)", fastest.name, ms),
                            format!("Fastest DNS provider: {} ({:.1} ms)", fastest.name, ms),
                            false,
                        ),
                        None => (
                            "تعذر الوصول إلى مزودي الـ DNS حالياً.".to_string(),
                            "All benchmarked DNS providers are currently unreachable.".to_string(),
                            true,
                        ),
                    });
                    self.dns_benchmarks = Some(results);
                    if let Some((ar, en, is_err)) = fastest_status {
                        self.set_status(ar, en, is_err);
                    }
                }
                WorkerMessage::RamFlushed {
                    trimmed,
                    process_memory_mb,
                } => {
                    self.is_busy = false;
                    self.process_memory_mb = process_memory_mb;
                    let (ws, _priv_b) = process_memory_mb;
                    self.set_status(
                        format!(
                            "تم تحرير ذاكرة العمل لـ {} عملية بنجاح ({:.2} MB). لم يتم تفريغ Standby list.",
                            trimmed, ws
                        ),
                        format!(
                            "Trimmed working sets of {} processes successfully ({:.2} MB). Standby list was not purged.",
                            trimmed, ws
                        ),
                        false,
                    );
                }
                WorkerMessage::AdminRelaunchComplete { succeeded } => {
                    if self.handle_admin_relaunch_complete(succeeded) {
                        std::process::exit(0);
                    }
                }
                WorkerMessage::DiskHealthChecked(res) => {
                    self.is_busy = false;
                    match res {
                        Ok(disks) => {
                            if disks.is_empty() {
                                self.set_status(
                                    "لا توجد أقراص صلبة تم الإبلاغ عنها.",
                                    "No physical disks reported.",
                                    false,
                                );
                            } else {
                                let summary: Vec<String> = disks
                                    .iter()
                                    .map(|d| {
                                        format!(
                                            "{}: {} ({})",
                                            d.friendly_name, d.health_status, d.operational_status
                                        )
                                    })
                                    .collect();
                                let msg = summary.join(" | ");
                                self.set_status(
                                    format!("حالة الأقراص: {}", msg),
                                    format!("Disk Health: {}", msg),
                                    false,
                                );
                            }
                        }
                        Err(e) => {
                            self.set_status(
                                format!("تعذر فحص صحة الأقراص: {}", e),
                                format!("Failed to query disk health: {}", e),
                                true,
                            );
                        }
                    }
                }
                WorkerMessage::RestorePointCreated(res) => {
                    self.is_busy = false;
                    match res {
                        Ok(outcome) => {
                            self.set_status(
                                outcome.message_ar(),
                                outcome.message_en(),
                                outcome == RestorePointResult::Failed,
                            );
                        }
                        Err(e) => {
                            self.set_status(
                                format!("فشل إنشاء نقطة الاستعادة: {}", e),
                                format!("Failed to create restore point: {}", e),
                                true,
                            );
                        }
                    }
                }
                WorkerMessage::ReportExported { is_html, result } => {
                    self.is_busy = false;
                    match result {
                        Ok(p) => {
                            if is_html {
                                self.set_status(
                                    format!("تم تصدير تقرير HTML بنجاح إلى: {}", p.display()),
                                    format!("Exported HTML benchmark report to: {}", p.display()),
                                    false,
                                );
                            } else {
                                self.set_status(
                                    format!("تم تصدير تقرير النظام بنجاح إلى: {}", p.display()),
                                    format!("Exported system report to: {}", p.display()),
                                    false,
                                );
                            }
                        }
                        Err(e) => {
                            if is_html {
                                self.set_status(
                                    format!("فشل تصدير تقرير HTML: {}", e),
                                    format!("Failed to export HTML report: {}", e),
                                    true,
                                );
                            } else {
                                self.set_status(
                                    format!("فشل تصدير التقرير النصي: {}", e),
                                    format!("Failed to export text report: {}", e),
                                    true,
                                );
                            }
                        }
                    }
                }
                WorkerMessage::ActionStatus { ar, en, is_error } => {
                    self.is_busy = false;
                    self.active_bg_task = None;
                    self.set_status(ar, en, is_error);
                }
                WorkerMessage::DaemonStopped { timer } => {
                    self.daemon_stopping = false;
                    if !self.is_busy && !self.status_is_error {
                        self.timer_info = Some(timer);
                        self.set_status(
                            "تم إيقاف المحسّن التلقائي واستعادة أولوية العمليات والمؤقت.",
                            "Auto-Boost daemon stopped and process/timer state restored.",
                            false,
                        );
                    }
                }
                WorkerMessage::StartupProgramsLoaded {
                    result,
                    announce,
                    clears_busy,
                } => {
                    self.startup_loading = false;
                    if clears_busy {
                        self.is_busy = false;
                    }
                    match result {
                        Ok(progs) => {
                            let next_selected_idx = if announce {
                                None
                            } else {
                                self.startup_selected_idx
                                    .and_then(|idx| {
                                        self.startup_programs
                                            .as_ref()
                                            .and_then(|existing| existing.get(idx))
                                    })
                                    .and_then(|prog| {
                                        resolve_startup_selection_idx(
                                            &progs,
                                            &prog.name,
                                            &prog.location,
                                        )
                                    })
                            };
                            self.startup_programs = Some(progs);
                            self.startup_selected_idx = next_selected_idx;
                            if announce {
                                self.set_status(
                                    "تم تحديث قائمة برامج بدء التشغيل بنجاح.",
                                    "Startup programs list refreshed successfully.",
                                    false,
                                );
                            }
                        }
                        Err(e) => {
                            if self.startup_programs.is_none() {
                                self.startup_programs = Some(Vec::new());
                            }
                            if announce {
                                self.set_status(
                                    format!("فشل تحديث القائمة: {}", e),
                                    format!("Failed to refresh: {}", e),
                                    true,
                                );
                            } else {
                                self.set_status(
                                    format!("فشل قراءة برامج بدء التشغيل: {}", e),
                                    format!("Failed to query startup programs: {}", e),
                                    true,
                                );
                            }
                        }
                    }
                }
                WorkerMessage::StartupProgramToggled {
                    name,
                    location,
                    enable,
                    outcome,
                } => {
                    self.is_busy = false;
                    self.active_bg_task = None;
                    self.startup_loading = false;
                    match outcome {
                        StartupToggleOutcome::Updated(progs) => {
                            let next_selected_idx = self.startup_selected_idx.and_then(|idx| {
                                let (sel_name, sel_location) = self
                                    .startup_programs
                                    .as_ref()
                                    .and_then(|existing| existing.get(idx))
                                    .map(|prog| (prog.name.as_str(), prog.location.as_str()))
                                    .unwrap_or((name.as_str(), location.as_str()));
                                resolve_startup_selection_idx(&progs, sel_name, sel_location)
                            });
                            self.startup_programs = Some(progs);
                            self.startup_selected_idx = next_selected_idx;
                            let (ar, en) = if enable {
                                (
                                    format!("تم تفعيل برنامج بدء التشغيل: {}", name),
                                    format!("Enabled startup program: {}", name),
                                )
                            } else {
                                (
                                    format!("تم تعطيل برنامج بدء التشغيل: {}", name),
                                    format!("Disabled startup program: {}", name),
                                )
                            };
                            self.set_status(ar, en, false);
                        }
                        StartupToggleOutcome::RefreshFailed(e) => {
                            let (ar, en) = if enable {
                                (
                                    format!(
                                        "تم تفعيل برنامج بدء التشغيل {} لكن فشل تحديث القائمة: {}",
                                        name, e
                                    ),
                                    format!(
                                        "Enabled startup program {}, but failed to refresh list: {}",
                                        name, e
                                    ),
                                )
                            } else {
                                (
                                    format!(
                                        "تم تعطيل برنامج بدء التشغيل {} لكن فشل تحديث القائمة: {}",
                                        name, e
                                    ),
                                    format!(
                                        "Disabled startup program {}, but failed to refresh list: {}",
                                        name, e
                                    ),
                                )
                            };
                            self.set_status(ar, en, true);
                        }
                        StartupToggleOutcome::ToggleFailed(e) => {
                            self.set_status(
                                format!("فشل تغيير حالة البرنامج: {}", e),
                                format!("Failed to toggle program state: {}", e),
                                true,
                            );
                        }
                    }
                }
                WorkerMessage::LiveStateProbed {
                    generation,
                    report,
                    announce,
                    clears_busy,
                } => {
                    self.live_state_probing = false;
                    if clears_busy {
                        self.is_busy = false;
                    }
                    if generation >= self.live_state_generation {
                        self.live_states = report.states.into_iter().collect();
                        self.last_live_scan_at = Some(Self::current_scan_timestamp());
                        if announce {
                            let (active, partial, inactive, blocked) =
                                self.effective_live_state_counts();
                            self.set_status(
                                format!(
                                    "تم تحديث حالة النظام: {} نشط، {} جزئي، {} غير نشط، {} محظور.",
                                    active, partial, inactive, blocked
                                ),
                                format!(
                                    "System state refreshed: {} active, {} partial, {} inactive, {} blocked.",
                                    active, partial, inactive, blocked
                                ),
                                false,
                            );
                        }
                    }
                    if let Some(pending_announce) = self.pending_live_state_probe.take() {
                        let announce = pending_announce && !self.is_busy;
                        self.start_live_state_probe(ctx, announce);
                    }
                }
                WorkerMessage::ProfileExported(outcome) => {
                    self.is_busy = false;
                    match outcome {
                        Some(Ok((path, count))) => {
                            self.set_status(
                                format!(
                                    "تم تصدير ملف التعديلات ({} خيار) بنجاح إلى: {}",
                                    count,
                                    path.display()
                                ),
                                format!(
                                    "Exported profile ({} tweak(s)) successfully to: {}",
                                    count,
                                    path.display()
                                ),
                                false,
                            );
                        }
                        Some(Err(e)) => {
                            self.set_status(
                                format!("فشل تصدير ملف التعديلات: {}", e),
                                format!("Failed to export profile: {}", e),
                                true,
                            );
                        }
                        None => {
                            self.set_status(
                                "تم إلغاء تصدير ملف التعديلات.",
                                "Profile export cancelled.",
                                false,
                            );
                        }
                    }
                }
                WorkerMessage::ProfileDiffLoaded(outcome) => {
                    self.is_busy = false;
                    match outcome {
                        Some(Ok(payload)) => {
                            let total = payload.report.total_options;
                            let changes = payload.report.changes_count;
                            self.profile_diff_modal = Some(ProfileDiffModalState {
                                payload,
                                changes_only: false,
                                filter_query: String::new(),
                            });
                            self.set_status(
                                format!(
                                    "تم تحميل معاينة الملف: {} خيار ({} تغيير بالسجل). راجع الفروق قبل التحميل.",
                                    total, changes
                                ),
                                format!(
                                    "Loaded profile diff preview: {} option(s) ({} registry change(s)). Review before loading.",
                                    total, changes
                                ),
                                false,
                            );
                        }
                        Some(Err(e)) => {
                            self.set_status(
                                format!("فشل استيراد أو فحص ملف التعديلات: {}", e),
                                format!("Failed to import or diff profile: {}", e),
                                true,
                            );
                        }
                        None => {
                            self.set_status(
                                "تم إلغاء اختيار ملف التعديلات.",
                                "Profile selection cancelled.",
                                false,
                            );
                        }
                    }
                }
                WorkerMessage::SnapshotsLoaded {
                    generation,
                    result,
                    announce,
                    clears_busy,
                } => {
                    self.snapshots_loading = false;
                    if clears_busy {
                        self.is_busy = false;
                    }
                    if generation >= self.snapshots_generation {
                        match result {
                            Ok(list) => {
                                let count = list.len();
                                let selection_valid = self
                                    .selected_snapshot_path
                                    .as_ref()
                                    .is_some_and(|p| list.iter().any(|s| &s.path == p));
                                if !selection_valid {
                                    self.selected_snapshot_path =
                                        list.first().map(|s| s.path.clone());
                                    self.snapshot_checked_keys.clear();
                                } else if let Some(sel_path) = self.selected_snapshot_path.as_ref()
                                {
                                    if let Some(sel) = list.iter().find(|s| &s.path == sel_path) {
                                        if sel.supports_selective_restore() {
                                            self.snapshot_checked_keys
                                                .retain(|k| sel.pending_keys.contains(k));
                                        } else {
                                            self.snapshot_checked_keys.clear();
                                        }
                                    }
                                }
                                if !self.last_apply_blocks.is_empty() {
                                    let pending_anywhere: HashSet<&str> = list
                                        .iter()
                                        .flat_map(|snap| {
                                            snap.pending_keys.iter().map(String::as_str)
                                        })
                                        .collect();
                                    for snap in &list {
                                        for key in &snap.restored_keys {
                                            if !pending_anywhere.contains(key.as_str()) {
                                                self.last_apply_blocks.remove(key);
                                            }
                                        }
                                    }
                                }
                                self.snapshots = Some(list);
                                if announce {
                                    self.set_status(
                                        format!("تم تحديث سجل اللقطات ({} لقطة).", count),
                                        format!(
                                            "Snapshot timeline refreshed ({} snapshot(s)).",
                                            count
                                        ),
                                        false,
                                    );
                                }
                            }
                            Err(e) => {
                                if self.snapshots.is_none() {
                                    self.snapshots = Some(Vec::new());
                                }
                                self.set_status(
                                    format!("فشل قراءة سجل اللقطات: {}", e),
                                    format!("Failed to load saved snapshots: {}", e),
                                    true,
                                );
                            }
                        }
                    }
                    if let Some(pending_announce) = self.pending_snapshots_load.take() {
                        let announce = pending_announce && !self.is_busy;
                        self.start_snapshots_load_opt(ctx, announce);
                    }
                }
                WorkerMessage::SnapshotRestoreComplete {
                    snapshot_filename,
                    requested_keys,
                    result,
                    timer,
                } => {
                    self.is_busy = false;
                    self.active_bg_task = None;
                    self.daemon_stopping = false;
                    self.timer_info = Some(timer);
                    match result {
                        Ok(report) => {
                            self.snapshot_checked_keys.clear();
                            if report.manual_appx_pending {
                                let count = report.restored_count;
                                self.set_status(
                                    format!("استرجاع جزئي للقطة {snapshot_filename}: تمت استعادة {count} إعدادات مسجلة. بعض تغييرات تطبيقات ويندوز تحتاج مراجعة يدوية."),
                                    format!("Partial restore of {snapshot_filename}: restored {count} recorded setting(s). Provisioned package changes need manual review."),
                                    true,
                                );
                            } else if requested_keys.is_empty() {
                                self.last_apply_blocks.clear();
                                self.pending_restart_keys.clear();
                                self.last_batch_result = None;
                                self.last_batch_result_is_worker_produced = false;
                                self.show_batch_results_modal = false;
                                self.set_status(
                                    format!(
                                        "تم استرجاع اللقطة بالكامل بنجاح: {}",
                                        snapshot_filename
                                    ),
                                    format!(
                                        "Successfully restored full snapshot: {}",
                                        snapshot_filename
                                    ),
                                    false,
                                );
                            } else {
                                for key in &requested_keys {
                                    self.last_apply_blocks.remove(key);
                                }
                                self.pending_restart_keys
                                    .retain(|k| !requested_keys.contains(k));
                                let matches_restored_snapshot = self
                                    .last_batch_result
                                    .as_ref()
                                    .and_then(|batch| batch.snapshot_path.as_deref())
                                    .and_then(|path| path.file_name())
                                    .and_then(|name| name.to_str())
                                    .is_some_and(|name| {
                                        name.eq_ignore_ascii_case(&snapshot_filename)
                                    });
                                if matches_restored_snapshot {
                                    self.last_batch_result = None;
                                    self.last_batch_result_is_worker_produced = false;
                                    self.show_batch_results_modal = false;
                                }
                                let n = requested_keys.len();
                                self.set_status(
                                    format!(
                                        "تم استرجاع {} تعديلاً محدداً من اللقطة {} بنجاح.",
                                        n, snapshot_filename
                                    ),
                                    format!(
                                        "Successfully restored {} selected tweak(s) from {}.",
                                        n, snapshot_filename
                                    ),
                                    false,
                                );
                            }
                        }
                        Err(e) => {
                            self.set_status(
                                format!("فشل استرجاع اللقطة {}:\n{}", snapshot_filename, e),
                                format!("Failed to restore snapshot {}:\n{}", snapshot_filename, e),
                                true,
                            );
                        }
                    }
                    self.invalidate_and_refresh_snapshots(ctx);
                    self.start_live_state_probe(ctx, false);
                }
                WorkerMessage::WorkerPanicked {
                    kind,
                    worker_name,
                    clears_busy,
                    clears_daemon_stopping,
                    details,
                } => {
                    match kind {
                        WorkerKind::Busy => {}
                        WorkerKind::AntiCheat => {
                            self.anticheat_probing = false;
                        }
                        WorkerKind::LiveState => {
                            self.live_state_probing = false;
                            self.pending_live_state_probe = None;
                        }
                        WorkerKind::Winget => {
                            self.winget_probing = false;
                            if self.winget_available.is_none() {
                                self.winget_available = Some(false);
                            }
                        }
                        WorkerKind::StartupLoad => {
                            self.startup_loading = false;
                            if self.startup_programs.is_none() {
                                self.startup_programs = Some(Vec::new());
                            }
                        }
                        WorkerKind::StartupToggle => {
                            self.startup_loading = false;
                        }
                        WorkerKind::Snapshots => {
                            self.snapshots_loading = false;
                            self.pending_snapshots_load = None;
                            if self.snapshots.is_none() {
                                self.snapshots = Some(Vec::new());
                            }
                        }
                        WorkerKind::DaemonStop => {
                            self.daemon_stopping = false;
                        }
                        WorkerKind::PlanReview { request_id } => {
                            if matches!(
                                self.active_modal,
                                Some(ActiveModal::PlanReview(ref modal))
                                    if modal.loading && modal.request_id == request_id
                            ) {
                                self.active_modal = None;
                            }
                        }
                    }
                    if clears_busy {
                        self.is_busy = false;
                        self.active_bg_task = None;
                    }
                    if clears_daemon_stopping {
                        self.daemon_stopping = false;
                    }
                    self.set_status(
                        format!(
                            "توقفت مهمة الخلفية ({}) بشكل غير متوقع: {}",
                            worker_name, details
                        ),
                        format!(
                            "Background worker ({}) failed unexpectedly: {}",
                            worker_name, details
                        ),
                        true,
                    );
                }
            }
        }
        if !self.is_busy {
            if let Some(path) = self.journal.take_moved_untrusted_dir() {
                self.append_moved_backup_notice(&path);
            }
        }
    }

    /// Tells the user where their old backups went after an untrusted folder was replaced.
    fn append_moved_backup_notice(&mut self, path: &std::path::Path) {
        let path = path.display();
        let (ar, en) = self
            .status_bilingual
            .clone()
            .unwrap_or_else(|| (self.status_message.clone(), self.status_message.clone()));
        self.set_status(
            format!("{ar}\nمجلد النسخ القديم لم يكن محمياً، فأُنشئ مجلد جديد محمي وحُفظ القديم في:\n{path}"),
            format!("{en}\nThe old backup folder was not protected, so a new protected one was created. The old one was kept at:\n{path}"),
            self.status_is_error,
        );
    }

    fn start_winget_probe(&mut self, ctx: &egui::Context) {
        if self.winget_available.is_some() || self.winget_probing {
            return;
        }
        self.winget_probing = true;
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::new("win-tweak-winget-probe", WorkerKind::Winget, false),
            move |tx| {
                let ok = test_winget_available();
                let _ = tx.send(WorkerMessage::WingetProbed(ok));
            },
        ) {
            self.winget_probing = false;
            self.winget_available = Some(false);
        }
    }

    fn start_anticheat_audit(&mut self, ctx: &egui::Context, announce: bool) {
        if self.anticheat_probing || (announce && self.is_busy) {
            return;
        }
        self.anticheat_probing = true;
        self.anticheat_generation = self.anticheat_generation.wrapping_add(1);
        let generation = self.anticheat_generation;
        if announce {
            self.is_busy = true;
            self.set_status(
                "جارٍ فحص توافق مكافحة الغش...",
                "Running Anti-Cheat compliance audit...",
                false,
            );
        }
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::new("win-tweak-anticheat-audit", WorkerKind::AntiCheat, announce),
            move |tx| {
                let report = audit_anticheat_compliance();
                let timer = query_timer_resolution();
                let _ = tx.send(WorkerMessage::AntiCheatAudit {
                    generation,
                    report,
                    timer,
                    announce,
                    clears_busy: announce,
                });
            },
        ) {
            self.anticheat_probing = false;
            if announce {
                self.is_busy = false;
            }
        }
    }

    fn start_startup_programs_load(&mut self, ctx: &egui::Context, announce: bool) {
        if self.startup_loading || (announce && self.is_busy) {
            return;
        }
        self.startup_loading = true;
        if announce {
            self.is_busy = true;
            self.set_status(
                "جارٍ تحديث قائمة برامج بدء التشغيل...",
                "Refreshing startup programs list...",
                false,
            );
        }
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::new("win-tweak-startup-load", WorkerKind::StartupLoad, announce),
            move |tx| {
                let result = get_startup_programs().map_err(|e| e.to_string());
                let _ = tx.send(WorkerMessage::StartupProgramsLoaded {
                    result,
                    announce,
                    clears_busy: announce,
                });
            },
        ) {
            self.startup_loading = false;
            if announce {
                self.is_busy = false;
            }
            if self.startup_programs.is_none() {
                self.startup_programs = Some(Vec::new());
            }
            self.set_status(
                "تعذّر بدء فحص برامج بدء التشغيل في الخلفية.",
                "Failed to start background startup programs scan.",
                true,
            );
        }
    }

    fn start_startup_program_toggle(
        &mut self,
        ctx: &egui::Context,
        target: StartupProgram,
        enable: bool,
    ) {
        if is_hklm_startup(&target) && !self.is_admin {
            self.set_status(
                "تعديل برامج HKLM يتطلب صلاحيات المسؤول.",
                "Administrator privileges are required to modify HKLM startup entries.",
                true,
            );
            return;
        }
        if self.is_busy || self.startup_loading {
            return;
        }
        self.is_busy = true;
        self.active_bg_task = Some(ActiveBackgroundTask::StartupToggle);
        self.startup_loading = true;
        let name = target.name.clone();
        let location = target.location.clone();
        if enable {
            self.set_status(
                format!("جارٍ تفعيل برنامج بدء التشغيل: {}...", name),
                format!("Enabling startup program: {}...", name),
                false,
            );
        } else {
            self.set_status(
                format!("جارٍ تعطيل برنامج بدء التشغيل: {}...", name),
                format!("Disabling startup program: {}...", name),
                false,
            );
        }
        let journal = Arc::clone(&self.journal);
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::new("win-tweak-startup-toggle", WorkerKind::StartupToggle, true),
            move |tx| {
                let outcome = execute_startup_program_toggle(
                    || set_startup_program_state(&target, enable, &journal),
                    get_startup_programs,
                );
                let _ = tx.send(WorkerMessage::StartupProgramToggled {
                    name,
                    location,
                    enable,
                    outcome,
                });
            },
        ) {
            self.is_busy = false;
            self.active_bg_task = None;
            self.startup_loading = false;
            self.set_status(
                "تعذّر بدء عملية تغيير حالة برنامج بدء التشغيل في الخلفية.",
                "Failed to start background startup program toggle.",
                true,
            );
        }
    }

    fn restore_daemon_after_apply_failure(
        &mut self,
        ctx: Option<&egui::Context>,
        prior_config: Option<DaemonConfig>,
        ar_msg: &mut String,
        en_msg: &mut String,
    ) {
        if let Some(config) = prior_config {
            self.daemon.config = config;
            if let Err(daemon_err) = self.daemon.start(ctx.cloned()) {
                ar_msg.push_str(&format!(
                    "\nتحذير: تعذّر إعادة تشغيل المحسّن التلقائي: {}",
                    daemon_err
                ));
                en_msg.push_str(&format!(
                    "\nWarning: failed to restart Auto-Boost daemon: {}",
                    daemon_err
                ));
            }
        }
    }

    fn stop_daemon_async(&mut self, ctx: &egui::Context) {
        if self.daemon_stopping || self.is_busy {
            return;
        }
        self.daemon_stopping = true;
        let handle = self.daemon.begin_stop();
        let snap = Arc::clone(&self.daemon.snapshot);
        self.set_status(
            "جارٍ إيقاف المحسّن التلقائي واستعادة الحالة...",
            "Stopping Auto-Boost daemon and restoring state...",
            false,
        );
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::new("win-tweak-daemon-stop", WorkerKind::DaemonStop, false),
            move |tx| {
                if let Some(h) = handle {
                    let _ = h.join();
                }
                {
                    let mut s = snap.lock().unwrap_or_else(|p| p.into_inner());
                    s.running = false;
                    s.active_games.clear();
                    s.timer_locked = false;
                }
                let timer = query_timer_resolution();
                let _ = tx.send(WorkerMessage::DaemonStopped { timer });
            },
        ) {
            self.daemon_stopping = false;
        }
    }

    fn start_dpc_test(&mut self, ctx: &egui::Context) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.active_bg_task = Some(ActiveBackgroundTask::DpcTest);
        self.set_status(
            "جارٍ قياس استجابة النظام وتأخير النواة (DPC)...",
            "Measuring system responsiveness and DPC latency...",
            false,
        );
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy("win-tweak-dpc-bench"),
            move |tx| {
                let report = measure_system_responsiveness(1000);
                let _ = tx.send(WorkerMessage::DpcMeasured(report));
            },
        ) {
            self.is_busy = false;
            self.active_bg_task = None;
        }
    }

    fn start_dns_benchmark(&mut self, ctx: &egui::Context) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.active_bg_task = Some(ActiveBackgroundTask::DnsBenchmark);
        self.set_status(
            "جارٍ اختبار سرعة استجابة سيرفرات DNS...",
            "Benchmarking DNS provider latencies...",
            false,
        );
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy("win-tweak-dns-bench"),
            move |tx| {
                let results = benchmark_dns_providers(1200);
                let _ = tx.send(WorkerMessage::DnsBenchmarked(results));
            },
        ) {
            self.is_busy = false;
            self.active_bg_task = None;
        }
    }

    fn start_flush_ram(&mut self, ctx: &egui::Context) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.set_status(
            "جارٍ تفريغ ذاكرة العمل للعمليات في الخلفية...",
            "Flushing background process working sets...",
            false,
        );
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy("win-tweak-flush-ram"),
            move |tx| {
                let trimmed = trim_all_background_working_sets();
                let process_memory_mb = get_current_process_memory_mb();
                let _ = tx.send(WorkerMessage::RamFlushed {
                    trimmed,
                    process_memory_mb,
                });
            },
        ) {
            self.is_busy = false;
            self.set_status(
                "تعذر بدء مهمة تفريغ الرام في الخلفية.",
                "Failed to start background RAM flush worker.",
                true,
            );
        }
    }

    fn start_disk_health_check(&mut self, ctx: &egui::Context) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.set_status(
            "جارٍ فحص صحة الأقراص الصلبة...",
            "Checking physical disk health...",
            false,
        );
        #[cfg(test)]
        let test_query = self.disk_health_test_query;

        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy("win-tweak-disk-health"),
            move |tx| {
                let query = || test_disk_health().map_err(|e| e.to_string());
                #[cfg(test)]
                let res = test_query.map_or_else(query, |test_query| test_query());
                #[cfg(not(test))]
                let res = query();
                let _ = tx.send(WorkerMessage::DiskHealthChecked(res));
            },
        ) {
            self.is_busy = false;
        }
    }

    fn start_restore_point(&mut self, ctx: &egui::Context) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.set_status(
            "جارٍ إنشاء نقطة استعادة ويندوز...",
            "Creating Windows System Restore Point...",
            false,
        );
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy("win-tweak-restore-point"),
            move |tx| {
                let res = create_system_restore_point("Manual Restore Point from Win10-Tweak-Tool")
                    .map_err(|e| e.to_string());
                let _ = tx.send(WorkerMessage::RestorePointCreated(res));
            },
        ) {
            self.is_busy = false;
        }
    }

    fn start_report_export(&mut self, ctx: &egui::Context, is_html: bool) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        if is_html {
            self.set_status(
                "جارٍ إنشاء وتصدير تقرير HTML...",
                "Generating and exporting HTML benchmark report...",
                false,
            );
        } else {
            self.set_status(
                "جارٍ إنشاء وتصدير التقرير النصي...",
                "Generating and exporting system text report...",
                false,
            );
        }
        let out_dir = dirs_or_desktop();
        let english = self.lang == AppLang::English;
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy("win-tweak-report-export"),
            move |tx| {
                let result = if is_html {
                    export_html_benchmark_report(&out_dir, english)
                } else {
                    export_system_report(&out_dir, english)
                }
                .map_err(|e| e.to_string());
                let _ = tx.send(WorkerMessage::ReportExported { is_html, result });
            },
        ) {
            self.is_busy = false;
        }
    }

    fn start_background_action(
        &mut self,
        ctx: &egui::Context,
        task_kind: ActiveBackgroundTask,
        busy_ar: &str,
        busy_en: &str,
        work: impl FnOnce() -> (String, String, bool) + Send + 'static,
    ) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.active_bg_task = Some(task_kind);
        self.set_status(busy_ar, busy_en, false);
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy("win-tweak-bg-action"),
            move |tx| {
                let (ar, en, is_error) = work();
                let _ = tx.send(WorkerMessage::ActionStatus { ar, en, is_error });
            },
        ) {
            self.is_busy = false;
            self.active_bg_task = None;
        }
    }

    fn start_upgrade_all_apps(&mut self, ctx: &egui::Context) {
        if !self.is_admin || !self.winget_available.unwrap_or(false) {
            return;
        }
        self.start_background_action(
            ctx,
            ActiveBackgroundTask::AppsAction,
            "جارٍ ترقية جميع البرامج المثبتة عبر WinGet...",
            "Upgrading all installed applications via WinGet...",
            || match upgrade_all_winget_apps() {
                Ok(msg) => ("تمت ترقية البرامج المثبتة بنجاح.".to_string(), msg, false),
                Err(e) => (
                    format!("فشل ترقية البرامج: {}", e),
                    format!("Upgrade all failed: {}", e),
                    true,
                ),
            },
        );
    }

    fn start_repair_action(&mut self, ctx: &egui::Context, kind: RepairTaskKind) {
        if !self.is_admin {
            return;
        }
        match kind {
            RepairTaskKind::MicrosoftStore => self.start_background_action(
                ctx,
                ActiveBackgroundTask::RepairAction,
                "جارٍ إصلاح متجر مايكروسوفت...",
                "Repairing Microsoft Store...",
                || match repair_microsoft_store() {
                    Ok(msg) => ("تم إصلاح متجر مايكروسوفت بنجاح.".to_string(), msg, false),
                    Err(e) => (
                        format!("فشل إصلاح المتجر: {}", e),
                        format!("Store repair failed: {}", e),
                        true,
                    ),
                },
            ),
            RepairTaskKind::WindowsUpdate => self.start_background_action(
                ctx,
                ActiveBackgroundTask::RepairAction,
                "جارٍ إصلاح تحديثات ويندوز...",
                "Repairing Windows Update...",
                || match repair_windows_update() {
                    Ok(msg) => ("تم إصلاح تحديثات ويندوز بنجاح.".to_string(), msg, false),
                    Err(e) => (
                        format!("فشل إصلاح تحديثات ويندوز: {}", e),
                        format!("WU repair failed: {}", e),
                        true,
                    ),
                },
            ),
            RepairTaskKind::AudioAndNetwork => self.start_background_action(
                ctx,
                ActiveBackgroundTask::RepairAction,
                "جارٍ إصلاح الصوت والشبكة...",
                "Repairing Audio & Network stack...",
                || match repair_audio_and_network() {
                    Ok(msg) => ("تم إصلاح مكدس الصوت والشبكة بنجاح.".to_string(), msg, false),
                    Err(e) => (
                        format!("فشل إصلاح الصوت والشبكة: {}", e),
                        format!("Audio/Net repair failed: {}", e),
                        true,
                    ),
                },
            ),
            RepairTaskKind::PrintSpooler => self.start_background_action(
                ctx,
                ActiveBackgroundTask::RepairAction,
                "جارٍ إصلاح قائمة انتظار الطباعة...",
                "Repairing Print Spooler...",
                || match repair_spooler() {
                    Ok(msg) => (
                        "تم إصلاح قائمة انتظار الطباعة بنجاح.".to_string(),
                        msg,
                        false,
                    ),
                    Err(e) => (
                        format!("فشل إصلاح الطباعة: {}", e),
                        format!("Spooler repair failed: {}", e),
                        true,
                    ),
                },
            ),
            RepairTaskKind::SystemFiles => self.start_background_action(
                ctx,
                ActiveBackgroundTask::RepairAction,
                "جارٍ فحص وإصلاح ملفات النظام (SFC & DISM)...",
                "Running SFC & DISM system file repair...",
                || match repair_system_files() {
                    Ok(msg) => ("تم فحص وإصلاح ملفات النظام بنجاح.".to_string(), msg, false),
                    Err(e) => (
                        format!("فشل فحص ملفات النظام: {}", e),
                        format!("SFC/DISM failed: {}", e),
                        true,
                    ),
                },
            ),
        }
    }

    fn resolved_theme(&self) -> AppTheme {
        match self.theme {
            AppTheme::System => self.applied_theme.unwrap_or(AppTheme::DarkObsidian),
            concrete => concrete,
        }
    }

    fn palette(&self) -> ThemePalette {
        self.resolved_theme().palette()
    }

    fn current_scan_timestamp() -> String {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let day_secs = secs % 86_400;
        let hours = day_secs / 3_600;
        let mins = (day_secs % 3_600) / 60;
        let rem_secs = day_secs % 60;
        format!("{:02}:{:02}:{:02} UTC", hours, mins, rem_secs)
    }

    /// Returns the formatted timestamp of the most recent completed live-state scan, if any.
    pub fn last_live_scan_at(&self) -> Option<&str> {
        self.last_live_scan_at.as_deref()
    }

    fn can_skip_active_tweaks(&self) -> bool {
        !self.is_busy && !self.live_state_probing
    }

    /// Unchecks all currently selected tweaks whose live status is `TweakLiveStatus::Active`.
    /// Returns the number of tweaks unchecked.
    pub fn skip_already_active_tweaks(&mut self) -> usize {
        if !self.can_skip_active_tweaks() {
            return 0;
        }
        let active_selected: Vec<String> = self
            .selected_keys
            .iter()
            .filter(|k| self.effective_live_status(k) == Some(TweakLiveStatus::Active))
            .cloned()
            .collect();
        let removed = active_selected.len();
        for key in active_selected {
            self.selected_keys.remove(&key);
        }
        removed
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        let resolved = self.theme.resolve(ctx.system_theme());
        let has_fluent_styles = ctx
            .style()
            .text_styles
            .contains_key(&named_text_style(theme::TEXT_STYLE_TITLE));
        let compact = is_compact_viewport(ctx.screen_rect().size());
        if self.applied_theme == Some(resolved)
            && self.applied_compact == compact
            && has_fluent_styles
        {
            return;
        }
        // egui picks a style slot as OS appearance changes. Populate both so
        // a concrete app theme cannot briefly pick up egui's default colors
        // or miss the centralized Fluent type ramp.
        let palette = resolved.palette();
        ctx.style_mut_of(egui::Theme::Light, |style| {
            palette.apply_to_style(style);
            ThemePalette::apply_spacing(style, compact);
        });
        ctx.style_mut_of(egui::Theme::Dark, |style| {
            palette.apply_to_style(style);
            ThemePalette::apply_spacing(style, compact);
        });
        self.applied_theme = Some(resolved);
        self.applied_compact = compact;
    }

    fn capture_relaunch_session(&self, saved_at_unix_secs: u64) -> RelaunchSession {
        let mut selected_keys: Vec<String> = self.selected_keys.iter().cloned().collect();
        selected_keys.sort();
        let mut apps_selected: Vec<String> = self.apps_selected.iter().cloned().collect();
        apps_selected.sort();
        RelaunchSession {
            selected_keys,
            active_tab: self.active_tab,
            theme: self.theme,
            search_query: self.search_query.clone(),
            apps_selected,
            saved_at_unix_secs,
        }
    }

    fn apply_relaunch_session(&mut self, session: RelaunchSession) {
        self.selected_keys.clear();
        for key in session.selected_keys {
            if find_tweak(&key).is_some() {
                self.select_key(&key);
            }
        }
        self.active_tab = session.active_tab;
        self.theme = session.theme;
        self.applied_theme = None;
        self.search_query = session.search_query;
        self.apps_selected = session.apps_selected.into_iter().collect();
        self.set_status(
            "تمت الترقية لمسؤول واستعادة جلستك السابقة.",
            "Elevated to Administrator and restored your previous session.",
            false,
        );
    }

    fn restore_relaunch_session_from(
        &mut self,
        path: &std::path::Path,
        now_unix_secs: u64,
    ) -> bool {
        if let Some(session) = consume_relaunch_session_at(path, now_unix_secs) {
            self.apply_relaunch_session(session);
            true
        } else {
            false
        }
    }

    fn restore_relaunch_session(&mut self) -> bool {
        let Some(path) = relaunch_session_path() else {
            return false;
        };
        self.restore_relaunch_session_from(&path, unix_timestamp_now())
    }

    fn save_lang_pref_async(&mut self, lang: AppLang) {
        if let Some(writer) = &self.lang_pref_writer {
            if writer.send(lang) {
                return;
            }
            self.lang_pref_writer = None;
        }
        if let Some(path) = lang_pref_path() {
            if let Some(writer) = LangPrefWriter::spawn_for_path(path) {
                if writer.send(lang) {
                    self.lang_pref_writer = Some(writer);
                }
            }
        }
    }

    fn handle_admin_relaunch_complete(&mut self, succeeded: bool) -> bool {
        self.is_busy = false;
        if succeeded {
            self.daemon.stop();
            true
        } else {
            self.set_status(
                "تم إلغاء أو فشل طلب الترقية لمسؤول (UAC).",
                "UAC elevation was cancelled or failed.",
                true,
            );
            false
        }
    }

    fn start_relaunch_as_admin_with<F>(
        &mut self,
        ctx: Option<&egui::Context>,
        session_path: Option<std::path::PathBuf>,
        relaunch: F,
    ) where
        F: FnOnce(&str) -> bool + Send + 'static,
    {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.set_status(
            "جارٍ طلب صلاحيات المسؤول (UAC)...",
            "Requesting Administrator privileges (UAC)...",
            false,
        );
        let session = self.capture_relaunch_session(unix_timestamp_now());
        let lang_pref_tx = self
            .lang_pref_writer
            .as_ref()
            .and_then(|writer| writer.tx.clone());
        if !self.spawn_worker(
            ctx,
            WorkerSpec::busy("win-tweak-admin-relaunch"),
            move |tx| {
                if let Some(tx) = lang_pref_tx {
                    let (done_tx, done_rx) = mpsc::channel();
                    if tx.send(LangPrefCommand::Flush(done_tx)).is_ok() {
                        let _ = done_rx.recv();
                    }
                }
                let saved = session_path
                    .as_deref()
                    .map(|path| save_relaunch_session_to(path, &session))
                    .unwrap_or(false);
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    relaunch(RELAUNCH_ADMIN_ARGS)
                }));
                if !matches!(&outcome, Ok(true)) && saved {
                    if let Some(path) = session_path.as_deref() {
                        remove_relaunch_session_at(path);
                    }
                }
                let succeeded = match outcome {
                    Ok(succeeded) => succeeded,
                    Err(payload) => std::panic::resume_unwind(payload),
                };
                let _ = tx.send(WorkerMessage::AdminRelaunchComplete { succeeded });
            },
        ) {
            self.is_busy = false;
            self.set_status(
                "تعذر بدء مهمة الترقية لمسؤول في الخلفية.",
                "Failed to start background UAC elevation worker.",
                true,
            );
        }
    }

    fn start_relaunch_as_admin(&mut self, ctx: &egui::Context) {
        self.start_relaunch_as_admin_with(
            Some(ctx),
            relaunch_session_path(),
            win_tweak_core::relaunch_as_admin_with_args,
        );
    }

    fn is_dns_key(key: &str) -> bool {
        key.starts_with("dns_") || key == "doh_encrypted"
    }

    /// Catalog entries kept only for old-profile compatibility; never selectable.
    fn is_retired_key(key: &str) -> bool {
        key == "msimode" || key == "large_system_cache"
    }

    fn select_key(&mut self, key: &str) {
        if Self::is_retired_key(key) {
            return;
        }
        if Self::is_dns_key(key) {
            self.selected_keys.retain(|k| !Self::is_dns_key(k));
        } else if key == "coreisolation" {
            self.selected_keys.remove("harden_dma");
        } else if key == "harden_dma" {
            self.selected_keys.remove("coreisolation");
        }
        self.selected_keys.insert(key.to_string());
    }

    fn select_all_in_tab(&mut self, tab: ActiveTab) {
        let mut skipped_conflict = false;
        let mut has_dns_selected = self.selected_keys.iter().any(|k| Self::is_dns_key(k));

        for &k in tab.keys() {
            if Self::is_retired_key(k) {
                continue;
            }
            if Self::is_dns_key(k) {
                if has_dns_selected {
                    skipped_conflict = true;
                    continue;
                }
                self.selected_keys.insert(k.to_string());
                has_dns_selected = true;
                continue;
            }
            if (k == "coreisolation" && self.selected_keys.contains("harden_dma"))
                || (k == "harden_dma" && self.selected_keys.contains("coreisolation"))
            {
                skipped_conflict = true;
                continue;
            }
            self.selected_keys.insert(k.to_string());
        }

        if skipped_conflict {
            self.set_status(
                "تم تحديد الخيارات المتوافقة تلقائياً وتجاوز الخيارات المتعارضة (مثل مزودي DNS المتعددين أو تعارض عزل النواة مع حماية DMA).",
                "Selected compatible tweaks automatically and skipped conflicting options (e.g. multiple DNS providers or Core Isolation vs Kernel DMA).",
                false,
            );
        }
    }

    fn ordered_selected_keys(&self) -> Vec<String> {
        let catalog = catalog_slice();
        let mut ordered_keys: Vec<String> = Vec::with_capacity(self.selected_keys.len());
        for tweak in catalog {
            if self.selected_keys.contains(tweak.key) {
                ordered_keys.push(tweak.key.to_string());
            }
        }
        for key in &self.selected_keys {
            if !ordered_keys.contains(key) {
                ordered_keys.push(key.clone());
            }
        }
        ordered_keys
    }

    fn is_plan_review_loading(&self) -> bool {
        matches!(
            self.active_modal,
            Some(ActiveModal::PlanReview(ref m)) if m.loading
        )
    }

    fn open_plan_review(&mut self, ctx: &egui::Context, confirm_mode: bool) {
        let ordered_keys = self.ordered_selected_keys();
        self.next_plan_request_id = self.next_plan_request_id.wrapping_add(1);
        let request_id = self.next_plan_request_id;

        self.active_modal = Some(ActiveModal::PlanReview(Box::new(
            PlanReviewModalState::loading(request_id, confirm_mode, ordered_keys.clone()),
        )));

        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::new(
                "win-tweak-plan-preview",
                WorkerKind::PlanReview { request_id },
                false,
            ),
            move |tx| {
                let catalog = catalog_slice();
                let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();
                let plan = get_tweak_plan(&ordered_keys, &catalog_keys, true);
                let diff = if plan.success {
                    diff_keys(&ordered_keys, true).map_err(|e| e.to_string())
                } else {
                    Err(plan.message.clone())
                };
                let _ = tx.send(WorkerMessage::PlanPreviewReady {
                    request_id,
                    plan,
                    diff,
                });
            },
        ) {
            self.active_modal = None;
            self.set_status(
                "تعذر تشغيل مهمة فحص الخطة في الخلفية.",
                "Failed to spawn background plan review worker.",
                true,
            );
        }
    }

    fn open_action_confirm(&mut self, action: PendingConfirmAction) {
        self.active_modal = Some(ActiveModal::ActionConfirm(ActionConfirmModalState {
            action,
            last_snapshot: self.last_snapshot.clone(),
            daemon_running: self.daemon.is_running(),
            winget_available: self.winget_available.unwrap_or(false),
        }));
    }

    fn open_restore_confirm(&mut self) {
        self.open_action_confirm(PendingConfirmAction::RestoreAllDefaults);
    }

    fn start_profile_export(&mut self, ctx: &egui::Context) {
        if self.is_busy {
            return;
        }
        let keys = self.ordered_selected_keys();
        if keys.is_empty() {
            self.set_status(
                "لا يمكن تصدير ملف فارغ. اختر تعديلاً واحداً على الأقل.",
                "Cannot export an empty profile. Select at least one tweak first.",
                true,
            );
            return;
        }
        self.is_busy = true;
        self.set_status(
            "جارٍ فتح نافذة حفظ ملف التعديلات...",
            "Opening save dialog to export profile...",
            false,
        );
        let initial_dir = dirs_or_desktop();
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy("win-tweak-profile-export"),
            move |tx| {
                let picked = rfd::FileDialog::new()
                    .add_filter("JSON Profile", &["json"])
                    .set_file_name("win-tweak-profile.json")
                    .set_directory(initial_dir)
                    .save_file();
                let outcome = picked.map(|path| export_profile_to_path(&path, &keys));
                let _ = tx.send(WorkerMessage::ProfileExported(outcome));
            },
        ) {
            self.is_busy = false;
            self.set_status(
                "تعذّر بدء عملية تصدير ملف التعديلات في الخلفية.",
                "Failed to start background profile export.",
                true,
            );
        }
    }

    fn start_profile_open_and_diff(&mut self, ctx: &egui::Context) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.set_status(
            "جارٍ فتح ملف التعديلات وفحص التكامل والفروق...",
            "Opening profile dialog and verifying checksum & registry diff...",
            false,
        );
        let initial_dir = dirs_or_desktop();
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy("win-tweak-profile-diff"),
            move |tx| {
                let picked = rfd::FileDialog::new()
                    .add_filter("JSON Profile", &["json"])
                    .set_directory(initial_dir)
                    .pick_file();
                let outcome = picked.map(|path| load_and_diff_profile_for_gui(&path));
                let _ = tx.send(WorkerMessage::ProfileDiffLoaded(outcome));
            },
        ) {
            self.is_busy = false;
            self.set_status(
                "تعذّر بدء عملية استيراد وفحص ملف التعديلات في الخلفية.",
                "Failed to start background profile import/diff.",
                true,
            );
        }
    }

    fn apply_profile_diff_selection(&mut self) {
        let Some(state) = self.profile_diff_modal.take() else {
            return;
        };
        let total = state.payload.validated_keys.len();
        let loadable: Vec<String> = state
            .payload
            .validated_keys
            .into_iter()
            .filter(|k| !Self::is_retired_key(k))
            .collect();
        let skipped_retired = total.saturating_sub(loadable.len());
        let loaded_count = loadable.len();

        if loaded_count == 0 {
            self.set_status(
                format!(
                    "لم يتم تحميل أي تعديل: جميع الخيارات ({}) متقاعدة وتم تجاوزها.",
                    skipped_retired
                ),
                format!(
                    "No tweaks loaded: all {} option(s) in this profile are retired and were skipped.",
                    skipped_retired
                ),
                true,
            );
            return;
        }

        self.selected_keys = loadable.into_iter().collect();
        if skipped_retired > 0 {
            self.set_status(
                format!(
                    "تم تحميل {} خياراً إلى التحديد وتجاوز {} خياراً متقاعداً. اضغط «تطبيق التعديلات المختارة» للتنفيذ.",
                    loaded_count, skipped_retired
                ),
                format!(
                    "Loaded {} tweak(s) into selection and skipped {} retired option(s). Click Apply Selected to apply changes.",
                    loaded_count, skipped_retired
                ),
                false,
            );
        } else {
            self.set_status(
                format!(
                    "تم تحميل {} خياراً إلى التحديد بنجاح. اضغط «تطبيق التعديلات المختارة» للتنفيذ.",
                    loaded_count
                ),
                format!(
                    "Loaded {} tweak(s) into selection. Click Apply Selected to apply changes.",
                    loaded_count
                ),
                false,
            );
        }
    }

    fn apply_selected_keys(
        &mut self,
        ctx: &egui::Context,
        ordered_keys: Vec<String>,
        create_restore_point: bool,
    ) {
        if self.is_busy || self.daemon_stopping {
            return;
        }

        if ordered_keys.is_empty() {
            return;
        }
        self.is_busy = true;

        let enable_auto_booster = ordered_keys.iter().any(|k| k == "autoBooster");
        let enable_auto_ram = ordered_keys.iter().any(|k| k == "autoRamClean");

        let needs_restart = (enable_auto_booster || enable_auto_ram)
            && self.daemon.is_running()
            && ((enable_auto_booster && !self.daemon.config.boost_priority)
                || (enable_auto_ram && !self.daemon.config.trim_working_sets));
        let (old_daemon_handle, restore_daemon_on_failure) = if needs_restart {
            let prior_config = self.daemon.config.clone();
            self.daemon_stopping = true;
            (self.daemon.begin_stop(), Some(prior_config))
        } else {
            (None, None)
        };
        let daemon_snap = Arc::clone(&self.daemon.snapshot);

        if create_restore_point {
            self.set_status(
                "جارٍ إنشاء نقطة استعادة النظام ثم تطبيق التعديلات المختارة...",
                "Creating Windows System Restore Point and applying selected tweaks...",
                false,
            );
        } else {
            self.set_status(
                "جارٍ تطبيق التعديلات المختارة وحفظ لقطة الاسترجاع...",
                "Applying selected tweaks and saving rollback snapshot...",
                false,
            );
        }

        let journal = Arc::clone(&self.journal);
        let stopping_daemon = old_daemon_handle.is_some();

        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy_with_daemon("win-tweak-apply-batch", stopping_daemon),
            move |tx| {
                if let Some(h) = old_daemon_handle {
                    let _ = h.join();
                    let mut s = daemon_snap.lock().unwrap_or_else(|p| p.into_inner());
                    s.running = false;
                    s.active_games.clear();
                    s.timer_locked = false;
                }

                let mut restore_point_notice = None;
                if create_restore_point {
                    match create_system_restore_point("Win10-Tweak-Tool Pre-Apply Restore Point") {
                        Ok(RestorePointResult::Created) => {}
                        Ok(RestorePointResult::Throttled) => {
                            restore_point_notice = Some((
                                RestorePointResult::Throttled.message_ar().to_string(),
                                RestorePointResult::Throttled.message_en().to_string(),
                            ));
                        }
                        Ok(
                            other @ (RestorePointResult::SkippedDisabled
                            | RestorePointResult::Failed),
                        ) => {
                            let _ = tx.send(WorkerMessage::ApplyComplete {
                                result: Err(other.message_en().to_string()),
                                error_ar: Some(other.message_ar().to_string()),
                                enable_auto_booster,
                                enable_auto_ram,
                                restore_point_notice: None,
                                restore_daemon_on_failure,
                            });
                            return;
                        }
                        Err(e) => {
                            let err_str = e.to_string();
                            let _ = tx.send(WorkerMessage::ApplyComplete {
                                result: Err(format!(
                                    "Failed to create System Restore Point: {}",
                                    err_str
                                )),
                                error_ar: Some(format!(
                                    "فشل إنشاء نقطة استعادة النظام قبل التطبيق: {}",
                                    err_str
                                )),
                                enable_auto_booster,
                                enable_auto_ram,
                                restore_point_notice: None,
                                restore_daemon_on_failure,
                            });
                            return;
                        }
                    }
                }

                let result =
                    invoke_tweak_batch(&ordered_keys, true, &journal).map_err(|e| e.to_string());
                let _ = tx.send(WorkerMessage::ApplyComplete {
                    result,
                    error_ar: None,
                    enable_auto_booster,
                    enable_auto_ram,
                    restore_point_notice,
                    restore_daemon_on_failure,
                });
            },
        ) {
            self.is_busy = false;
            self.daemon_stopping = false;
        }
    }

    /// Applies an explicit key list without creating a new restore point
    /// (used when retrying the remaining items of an earlier batch).
    fn apply_keys(&mut self, ctx: &egui::Context, ordered_keys: Vec<String>) {
        self.apply_selected_keys(ctx, ordered_keys, false);
    }

    fn retry_remaining_batch(&mut self, ctx: &egui::Context) {
        if !self.last_batch_result_is_worker_produced
            || self.is_busy
            || self.daemon_stopping
            || !self.is_admin
        {
            return;
        }
        let Some(remaining) = self
            .last_batch_result
            .as_ref()
            .map(BatchResult::remaining_keys)
        else {
            return;
        };
        if remaining.is_empty() {
            return;
        }
        self.apply_keys(ctx, remaining);
    }

    fn find_loaded_snapshot(&self, snapshot_path: &std::path::Path) -> Option<&SnapshotSummary> {
        let snaps = self.snapshots.as_deref()?;
        if let Some(exact) = snaps.iter().find(|s| s.path == snapshot_path) {
            return Some(exact);
        }
        let target_name = snapshot_path.file_name().and_then(|n| n.to_str())?;
        snaps
            .iter()
            .find(|s| s.filename.eq_ignore_ascii_case(target_name))
    }

    fn pending_batch_rollback_keys(&self, batch: &BatchResult) -> Vec<String> {
        let keys = batch.rollback_applied_keys();
        let Some(snapshot_path) = batch.snapshot_path.as_deref() else {
            return Vec::new();
        };
        let Some(snap) = self.find_loaded_snapshot(snapshot_path) else {
            return keys;
        };
        if snap.is_corrupt() || snap.status == "Restored" {
            return Vec::new();
        }
        keys.into_iter()
            .filter(|k| snap.pending_keys.contains(k))
            .collect()
    }

    fn filter_pending_snapshot_keys(snapshot: &Snapshot, requested_keys: &[String]) -> Vec<String> {
        if snapshot.status == "Restored" {
            return Vec::new();
        }
        requested_keys
            .iter()
            .filter(|key| {
                snapshot.options.contains(key)
                    && !snapshot.restored_keys.contains(key)
                    && (snapshot.version != 3 || snapshot.key_has_captured_entries(key))
            })
            .cloned()
            .collect()
    }

    fn restore_pending_batch_keys_from_snapshot(
        journal: &Journal,
        snapshot_path: &std::path::Path,
        requested_keys: &[String],
    ) -> Result<usize, String> {
        let snapshot = Journal::read_json_snapshot(snapshot_path).map_err(|e| e.to_string())?;
        let pending_keys = Self::filter_pending_snapshot_keys(&snapshot, requested_keys);
        if pending_keys.is_empty() {
            return Ok(0);
        }
        let count = pending_keys.len();
        journal
            .restore_snapshot(snapshot_path, &pending_keys)
            .map(|()| count)
            .map_err(|e| e.to_string())
    }

    fn rollback_applied_batch(&mut self, ctx: &egui::Context) {
        if !self.last_batch_result_is_worker_produced
            || self.is_busy
            || self.daemon_stopping
            || self.snapshots_loading
            || !self.is_admin
        {
            return;
        }
        let Some(batch) = self.last_batch_result.as_ref() else {
            return;
        };
        let Some(snapshot) = batch.snapshot_path.clone() else {
            return;
        };
        let rollback_keys = self.pending_batch_rollback_keys(batch);
        if rollback_keys.is_empty() {
            return;
        }
        self.is_busy = true;
        let daemon_handle = if self.daemon.is_running() {
            self.daemon_stopping = true;
            self.daemon.begin_stop()
        } else {
            None
        };
        let daemon_snap = Arc::clone(&self.daemon.snapshot);
        let count = rollback_keys.len();
        self.set_status(
            format!("جارٍ التراجع عن تغييرات {} خيار من الدفعة...", count),
            format!("Rolling back changes to {} batch option(s)...", count),
            false,
        );

        let journal = Arc::clone(&self.journal);
        let stopping_daemon = daemon_handle.is_some();
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy_with_daemon("win-tweak-batch-rollback", stopping_daemon),
            move |tx| {
                if let Some(h) = daemon_handle {
                    let _ = h.join();
                    let mut s = daemon_snap.lock().unwrap_or_else(|p| p.into_inner());
                    s.running = false;
                    s.active_games.clear();
                    s.timer_locked = false;
                }
                let result = Self::restore_pending_batch_keys_from_snapshot(
                    &journal,
                    &snapshot,
                    &rollback_keys,
                )
                .map(|count| RevertReport {
                    restored_count: count,
                    manual_appx_pending: false,
                });
                let timer = query_timer_resolution();
                let _ = tx.send(WorkerMessage::RestoreComplete { result, timer });
            },
        ) {
            self.is_busy = false;
            self.daemon_stopping = false;
        }
    }

    fn preview_plan(&mut self) {
        let catalog = catalog_slice();
        let ordered_keys = self.ordered_selected_keys();
        let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();
        let plan = get_tweak_plan(&ordered_keys, &catalog_keys, true);
        let diff = if plan.success {
            diff_keys(&ordered_keys, true).map_err(|e| e.to_string())
        } else {
            Err(plan.message.clone())
        };

        if plan.success {
            let count = plan.items.len();
            self.set_status(
                format!("الخطة جاهزة: {} خيار مدعوم جاهز للتطبيق.", count),
                format!("Plan ready: {} supported tweak(s) ready to apply.", count),
                false,
            );
        } else {
            self.set_status(
                format!("تعذر تجهيز الخطة: {}", plan.message),
                plan.message.clone(),
                true,
            );
        }
        self.next_plan_request_id = self.next_plan_request_id.wrapping_add(1);
        let request_id = self.next_plan_request_id;
        self.active_modal = Some(ActiveModal::PlanReview(Box::new(
            PlanReviewModalState::ready(request_id, false, ordered_keys, plan, diff),
        )));
    }

    fn invalidate_and_refresh_snapshots(&mut self, ctx: Option<&egui::Context>) {
        if let Some(ctx) = ctx {
            self.start_snapshots_load(ctx, false);
        } else {
            self.snapshots = None;
            self.snapshots_generation = self.snapshots_generation.wrapping_add(1);
            if self.snapshots_loading {
                let merged_announce = self.pending_snapshots_load.unwrap_or(false);
                self.pending_snapshots_load = Some(merged_announce);
            }
        }
    }

    fn refresh_snapshots_on_restore_entry(&mut self, ctx: &egui::Context) {
        // An in-flight refresh already covers this tab. Do not invalidate its
        // generation or suppress the completion notice for a manual refresh.
        if !self.snapshots_loading {
            self.start_snapshots_load(ctx, false);
        }
    }

    fn start_snapshots_load(&mut self, ctx: &egui::Context, announce: bool) {
        self.start_snapshots_load_opt(Some(ctx), announce);
    }

    fn start_snapshots_load_opt(&mut self, ctx: Option<&egui::Context>, announce: bool) {
        if announce && self.is_busy {
            return;
        }
        self.snapshots_generation = self.snapshots_generation.wrapping_add(1);
        if self.snapshots_loading {
            let merged_announce = self.pending_snapshots_load.unwrap_or(false) || announce;
            self.pending_snapshots_load = Some(merged_announce);
            return;
        }
        let generation = self.snapshots_generation;
        self.snapshots_loading = true;
        if announce {
            self.is_busy = true;
            self.set_status(
                "جارٍ تحديث قائمة اللقطات المحفوظة...",
                "Refreshing saved snapshots...",
                false,
            );
        }
        let journal = Arc::clone(&self.journal);
        if !self.spawn_worker(
            ctx,
            WorkerSpec::new("win-tweak-snapshots-load", WorkerKind::Snapshots, announce),
            move |tx| {
                let result = journal.list_snapshots().map_err(|e| e.to_string());
                let _ = tx.send(WorkerMessage::SnapshotsLoaded {
                    generation,
                    result,
                    announce,
                    clears_busy: announce,
                });
            },
        ) {
            self.snapshots_loading = false;
            if announce {
                self.is_busy = false;
            }
        }
    }

    fn start_snapshot_restore(
        &mut self,
        ctx: &egui::Context,
        snapshot_path: std::path::PathBuf,
        snapshot_filename: String,
        keys: Vec<String>,
    ) {
        if !self.is_admin || self.is_busy || self.daemon_stopping || self.snapshots_loading {
            return;
        }
        self.is_busy = true;
        self.active_bg_task = Some(ActiveBackgroundTask::SnapshotRestore);
        let daemon_handle = if self.daemon.is_running() {
            self.daemon_stopping = true;
            self.daemon.begin_stop()
        } else {
            None
        };
        let daemon_snap = Arc::clone(&self.daemon.snapshot);
        if keys.is_empty() {
            self.set_status(
                format!("جارٍ استرجاع اللقطة بالكامل: {}...", snapshot_filename),
                format!("Restoring full snapshot: {}...", snapshot_filename),
                false,
            );
        } else {
            let n = keys.len();
            self.set_status(
                format!("جارٍ استرجاع {} تعديلاً محدداً من {}...", n, snapshot_filename),
                format!(
                    "Restoring {} selected tweak(s) from {}...",
                    n, snapshot_filename
                ),
                false,
            );
        }

        let journal = Arc::clone(&self.journal);
        let stopping_daemon = daemon_handle.is_some();
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy_with_daemon("win-tweak-snapshot-restore", stopping_daemon),
            move |tx| {
                if let Some(h) = daemon_handle {
                    let _ = h.join();
                    let mut s = daemon_snap.lock().unwrap_or_else(|p| p.into_inner());
                    s.running = false;
                    s.active_games.clear();
                    s.timer_locked = false;
                }
                let result = journal
                    .restore_snapshot_with_report(&snapshot_path, &keys)
                    .map_err(|e| e.to_string());
                let timer = query_timer_resolution();
                let _ = tx.send(WorkerMessage::SnapshotRestoreComplete {
                    snapshot_filename,
                    requested_keys: keys,
                    result,
                    timer,
                });
            },
        ) {
            self.is_busy = false;
            self.active_bg_task = None;
            self.daemon_stopping = false;
        }
    }

    fn restore_defaults(&mut self, ctx: &egui::Context) {
        if self.is_busy || self.daemon_stopping {
            return;
        }
        self.is_busy = true;
        self.active_bg_task = Some(ActiveBackgroundTask::SnapshotRestore);
        let daemon_handle = if self.daemon.is_running() {
            self.daemon_stopping = true;
            self.daemon.begin_stop()
        } else {
            None
        };
        let daemon_snap = Arc::clone(&self.daemon.snapshot);
        self.set_status(
            "جارٍ استرجاع الإعدادات المحفوظة...",
            "Restoring recorded settings...",
            false,
        );

        let journal = Arc::clone(&self.journal);
        let stopping_daemon = daemon_handle.is_some();
        if !self.spawn_worker(
            Some(ctx),
            WorkerSpec::busy_with_daemon("win-tweak-restore", stopping_daemon),
            move |tx| {
                if let Some(h) = daemon_handle {
                    let _ = h.join();
                    let mut s = daemon_snap.lock().unwrap_or_else(|p| p.into_inner());
                    s.running = false;
                    s.active_games.clear();
                    s.timer_locked = false;
                }
                let result = journal.revert_with_report(&[]).map_err(|e| e.to_string());
                let timer = query_timer_resolution();
                let _ = tx.send(WorkerMessage::RestoreComplete { result, timer });
            },
        ) {
            self.is_busy = false;
            self.active_bg_task = None;
            self.daemon_stopping = false;
        }
    }

    fn refresh_telemetry(&mut self, force_timer: bool) {
        self.telemetry.refresh();
        self.process_memory_mb = get_current_process_memory_mb();
        if force_timer
            || self.active_tab == ActiveTab::Security
            || self.active_tab == ActiveTab::Gaming
        {
            self.timer_info = Some(query_timer_resolution());
        }
        self.last_telemetry_refresh = std::time::Instant::now();
    }

    /// Returns `true` only when one of the `ui.spinner()` call sites is actively visible.
    fn has_visible_spinner(&self) -> bool {
        let in_search = !self.search_query.trim().is_empty();
        // 1. Bottom status bar busy spinner (a11y.rs) & in-card busy spinners (lib.rs)
        self.is_busy
            // 2. Plan Review dry-run loading modal spinner (review_modal.rs)
            || self.is_plan_review_loading()
            // 3. Initial live-state scan spinner (render_live_state_toolbar; hidden on Restore tab or cached refresh)
            || (self.active_tab != ActiveTab::Restore
                && self.live_state_probing
                && self.live_states.is_empty())
            // 4. Initial anti-cheat compliance audit spinner (render_anticheat_widget on Security/Gaming)
            || (!in_search
                && matches!(self.active_tab, ActiveTab::Security | ActiveTab::Gaming)
                && self.anticheat_probing
                && self.anticheat_report.is_none())
            // 5. Initial snapshots list loading spinner (render_snapshots_view on Restore tab)
            || (!in_search
                && self.active_tab == ActiveTab::Restore
                && self.snapshots_loading
                && self.snapshots.is_none())
            // 6. Startup programs loading/refreshing spinner (render_startup_view on Startup tab)
            || (!in_search && self.active_tab == ActiveTab::Startup && self.startup_loading)
            // 7. WinGet availability probe spinner (render_apps_tab on Apps tab)
            || (!in_search
                && self.active_tab == ActiveTab::Apps
                && self.winget_available.is_none())
    }

    const TELEMETRY_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(3);

    fn periodic_repaint_delay(
        minimized: bool,
        focused: bool,
        has_spinner: bool,
    ) -> Option<std::time::Duration> {
        if minimized {
            None
        } else if has_spinner {
            Some(std::time::Duration::from_millis(50))
        } else if focused {
            Some(Self::TELEMETRY_REFRESH_INTERVAL)
        } else {
            None
        }
    }

    /// `(used GiB, total GiB, percent)` of physical memory.
    fn ram_usage(&self) -> (f32, f32, f32) {
        const GIB: f32 = 1024.0 * 1024.0 * 1024.0;
        let total = self.telemetry.total_memory() as f32 / GIB;
        let used = self.telemetry.used_memory() as f32 / GIB;
        let percent = if total > 0.0 {
            used / total * 100.0
        } else {
            0.0
        };
        (used, total, percent)
    }

    fn telemetry_labels(&self) -> (LocalizedText, LocalizedText, LocalizedText) {
        let (used, total, percent) = self.ram_usage();
        let cpu = self.telemetry.cpu_usage();
        (
            self.tr_lazy(
                || format!("الذاكرة: {used:.1} / {total:.1} جيجابايت ({percent:.0}%)"),
                || format!("RAM: {used:.1} / {total:.1} GB ({percent:.0}%)"),
            ),
            self.tr_lazy(
                || format!("المعالج: {cpu:.1}%"),
                || format!("CPU: {cpu:.1}%"),
            ),
            self.tr_lazy(
                || format!("العتاد: {}", self.cpu_banner_ar),
                || format!("Hardware: {}", self.cpu_banner_en),
            ),
        )
    }

    /// Single-row telemetry used when the sidebar meters are not visible.
    fn render_telemetry_row(&self, ui: &mut egui::Ui) {
        let rtl = self.lang.is_rtl();
        let palette = self.palette();
        let (ram, cpu, hardware) = self.telemetry_labels();
        layout::horizontal_wrapped_dir(ui, rtl, |ui| {
            for (icon, color, label) in [
                (VectorIcon::Chart, palette.success_fg, &ram),
                (VectorIcon::Bolt, palette.warning_fg, &cpu),
                (VectorIcon::Cpu, palette.info_fg, &hardware),
            ] {
                localized_label_with_icon_styled(ui, icon, rtl, 13.0, color, label, false, |rt| {
                    rt.color(palette.text_muted)
                });
                ui.add_space(8.0);
            }
        });
    }

    /// Live RAM and CPU meters pinned to the bottom of the sidebar.
    fn render_system_meters(&self, ui: &mut egui::Ui) {
        let rtl = self.lang.is_rtl();
        let palette = self.palette();
        let (ram, cpu, hardware) = self.telemetry_labels();
        let align = if rtl {
            egui::Align::Max
        } else {
            egui::Align::Min
        };
        ui.with_layout(egui::Layout::top_down(align), |ui| {
            for (label, percent) in [
                (&ram, self.ram_usage().2),
                (&cpu, self.telemetry.cpu_usage()),
            ] {
                localized_label_styled(ui, label, false, |rt| {
                    rt.small().color(palette.text_primary)
                });
                let color = if percent >= 90.0 {
                    palette.danger_fg
                } else if percent >= 75.0 {
                    palette.warning_fg
                } else {
                    palette.active_bg
                };
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 5.0),
                    egui::Sense::hover(),
                );
                let rounding = egui::Rounding::same(2.5);
                ui.painter().rect_filled(rect, rounding, palette.divider());
                let filled = rect.width() * (percent / 100.0).clamp(0.0, 1.0);
                let mut bar = rect;
                if rtl {
                    bar.min.x = rect.max.x - filled;
                } else {
                    bar.max.x = rect.min.x + filled;
                }
                ui.painter().rect_filled(bar, rounding, color);
                ui.add_space(3.0);
            }
            localized_wrapped_label_styled(ui, hardware.logical(), |rt| {
                rt.small().color(palette.text_muted)
            });
        });
    }

    pub fn render_ui(&mut self, ctx: &egui::Context) {
        self.poll_worker_results(Some(ctx));
        self.apply_theme(ctx);
        set_root_language(ctx, self.lang.bcp47_code());
        let (is_minimized, is_focused) = ctx.input(|i| {
            let vp = i.viewport();
            (vp.minimized.unwrap_or(false), vp.focused.unwrap_or(true))
        });
        let just_restored_or_focused =
            !is_minimized && (self.was_minimized || (is_focused && self.was_unfocused));
        self.was_minimized = is_minimized;
        self.was_unfocused = !is_focused;

        if !self.background_workers_disabled
            && !is_minimized
            && (just_restored_or_focused
                || (is_focused
                    && self.last_telemetry_refresh.elapsed() >= Self::TELEMETRY_REFRESH_INTERVAL))
        {
            self.refresh_telemetry(just_restored_or_focused);
        }

        self.modal_focus
            .sync_before_frame(ctx, self.active_modal_kind());
        let any_modal_open = self.has_active_modal();
        let screen_size = ctx.screen_rect().size();
        let is_compact = is_compact_viewport(screen_size);
        if self.last_compact_mode != Some(is_compact) {
            self.last_compact_mode = Some(is_compact);
            self.sidebar_open = !is_compact;
            if is_compact {
                self.compact_tools_open = false;
                self.compact_more_actions_open = false;
            }
        }

        let chrome_fill = self.palette().chrome_fill();
        let chrome_frame = egui::Frame::side_top_panel(&ctx.style())
            .fill(chrome_fill)
            .inner_margin(egui::Margin::symmetric(
                if is_compact { 8.0 } else { 12.0 },
                2.0,
            ));
        let meters_in_sidebar =
            self.sidebar_open && !is_compact && screen_size.x >= 1120.0 && screen_size.y >= 700.0;

        // ---------------- TOP PANEL: Header, Controls & Telemetry ----------------
        egui::TopBottomPanel::top("top_header")
            .frame(chrome_frame)
            .show(ctx, |ui| {
                if any_modal_open {
                    ui.disable();
                }
                let banner_name = raw_text(
                    self.lang,
                    "رأس التطبيق وأدوات التحكم والقياس",
                    "Application Header, Controls & Telemetry",
                );
                a11y::landmark_region(
                    ui,
                    "a11y_landmark_banner",
                    Role::Banner,
                    banner_name,
                    |ui| {
                        ui.add_space(if is_compact { 4.0 } else { 6.0 });
                        let header_title = if is_compact {
                            self.tr_fmt("أداة تحسين ويندوز", "Win10/11 Tweak Tool")
                        } else {
                            self.tr_fmt("أداة تحسين ويندوز 10 و 11", "Windows 10 & 11 Tweak Tool")
                        };

                        let render_sidebar_toggle =
                            |ui: &mut egui::Ui, lang: AppLang, sidebar_open: bool| -> bool {
                                let toggle_label = if sidebar_open {
                                    LocalizedText::new(
                                        if lang == AppLang::Arabic {
                                            shape_arabic("☰ الفئات")
                                        } else {
                                            "☰ Categories".to_string()
                                        },
                                        raw_text(lang, "إخفاء قائمة الفئات", "Hide categories"),
                                    )
                                } else {
                                    LocalizedText::new(
                                        if lang == AppLang::Arabic {
                                            shape_arabic("☰ الفئات")
                                        } else {
                                            "☰ Categories".to_string()
                                        },
                                        raw_text(lang, "إظهار قائمة الفئات", "Show categories"),
                                    )
                                };
                                let resp = localized_button(ui, &toggle_label);
                                ui.ctx().accesskit_node_builder(resp.id, |builder| {
                                    builder.set_expanded(sidebar_open);
                                });
                                ui.ctx().data_mut(|d| {
                                    d.insert_temp(egui::Id::new("sidebar_toggle_btn_id"), resp.id);
                                });
                                resp.clicked()
                            };
                        let render_header_controls = |ui: &mut egui::Ui, this: &mut Self| {
                            // Language Toggle
                            let lang_btn_label = if this.lang == AppLang::Arabic {
                                LocalizedText::new(
                                    "English",
                                    "التبديل إلى اللغة الإنجليزية (English)",
                                )
                            } else {
                                LocalizedText::new(
                                    shape_arabic("العربية"),
                                    "Switch to Arabic (العربية)",
                                )
                            };
                            if ui
                                .add_enabled_ui(!this.is_busy, |ui| {
                                    localized_button(ui, &lang_btn_label)
                                })
                                .inner
                                .clicked()
                            {
                                let next = match this.lang {
                                    AppLang::Arabic => AppLang::English,
                                    AppLang::English => AppLang::Arabic,
                                };
                                this.set_lang(next);
                                set_root_language(ui.ctx(), next.bcp47_code());
                                this.save_lang_pref_async(next);
                            }

                            // Theme selector
                            let theme_label = this.tr_fmt("المظهر:", "Theme:");
                            let selected_theme_label = theme_display_label(this.lang, this.theme);
                            let prev_theme = this.theme;
                            localized_labeled_combo_box_text(
                                ui,
                                "theme_selector",
                                &theme_label,
                                &selected_theme_label,
                                |ui| {
                                    for option in AppTheme::ALL_OPTIONS {
                                        let option_label = theme_display_label(this.lang, option);
                                        localized_selectable_value(
                                            ui,
                                            &mut this.theme,
                                            option,
                                            &option_label,
                                        );
                                    }
                                },
                            );
                            if this.theme != prev_theme {
                                save_theme_pref(this.theme);
                                this.apply_theme(ui.ctx());
                            }

                            // Admin / Privilege Indicator (always visible without hover)
                            let palette = this.palette();
                            let ctrl_rtl = this.lang == AppLang::Arabic;
                            if this.is_admin {
                                let badge = if is_compact {
                                    this.tr_fmt("مسؤول", "Admin")
                                } else {
                                    this.tr_fmt("كامل الصلاحيات (مسؤول)", "Administrator")
                                };
                                localized_label_with_icon_styled(
                                    ui,
                                    VectorIcon::Shield,
                                    ctrl_rtl,
                                    14.0,
                                    palette.success_fg,
                                    &badge,
                                    false,
                                    |rt| rt.color(palette.success_fg),
                                );
                            } else {
                                let badge = this.tr_fmt("قراءة فقط", "Read Only");
                                localized_label_with_icon_styled(
                                    ui,
                                    VectorIcon::Warning,
                                    ctrl_rtl,
                                    14.0,
                                    palette.danger_fg,
                                    &badge,
                                    false,
                                    |rt| rt.color(palette.danger_fg),
                                );

                                let elevate_btn = this.tr_fmt("الترقية لمسؤول", "Run as Admin");
                                if localized_button_with_icon_styled(
                                    ui,
                                    VectorIcon::Shield,
                                    ctrl_rtl,
                                    &elevate_btn,
                                    !this.is_busy,
                                    |rt| rt.color(palette.warning_fg),
                                )
                                .clicked()
                                {
                                    this.start_relaunch_as_admin(ui.ctx());
                                }
                            }

                            if is_compact {
                                let drawer_label = if this.compact_tools_open {
                                    this.tr_fmt("الأدوات ▾", "Tools ▾")
                                } else {
                                    this.tr_fmt("الأدوات ▸", "Tools ▸")
                                };
                                let resp = localized_button_with_icon_styled(
                                    ui,
                                    VectorIcon::Chart,
                                    ctrl_rtl,
                                    &drawer_label,
                                    true,
                                    |rt| rt,
                                );
                                ui.ctx().accesskit_node_builder(resp.id, |builder| {
                                    builder.set_expanded(this.compact_tools_open);
                                });
                                if resp.clicked() {
                                    this.compact_tools_open = !this.compact_tools_open;
                                }
                            }
                        };

                        let rtl = self.lang.is_rtl();
                        let sidebar_lang = self.lang;
                        let sidebar_open = self.sidebar_open;
                        let mut sidebar_toggled = false;
                        if is_compact && ui.available_width() < 600.0 {
                            // Keep the icon-bearing privilege badge in a fresh control row.
                            layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                                sidebar_toggled |=
                                    render_sidebar_toggle(ui, sidebar_lang, sidebar_open);
                                localized_heading_styled(ui, &header_title, 1, |rt| rt.strong());
                            });
                            layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                                render_header_controls(ui, self);
                            });
                        } else if is_compact {
                            layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                                sidebar_toggled |=
                                    render_sidebar_toggle(ui, sidebar_lang, sidebar_open);
                                localized_heading_styled(ui, &header_title, 1, |rt| rt.strong());
                                render_header_controls(ui, self);
                            });
                        } else if ui.available_width() < 940.0 {
                            layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                                sidebar_toggled |=
                                    render_sidebar_toggle(ui, sidebar_lang, sidebar_open);
                                localized_heading_level(ui, &header_title, 1);
                            });
                            ui.add_space(4.0);
                            layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                                render_header_controls(ui, self);
                            });
                        } else {
                            layout::split_header_row(
                                ui,
                                "top_header_row",
                                rtl,
                                |ui| {
                                    sidebar_toggled |=
                                        render_sidebar_toggle(ui, sidebar_lang, sidebar_open);
                                    localized_heading_level(ui, &header_title, 1);
                                },
                                |ui| {
                                    render_header_controls(ui, self);
                                },
                            );
                        }
                        if sidebar_toggled {
                            self.sidebar_open = !self.sidebar_open;
                        }

                        let show_secondary_header = !is_compact || self.compact_tools_open;
                        if show_secondary_header {
                            ui.add_space(4.0);

                            if !meters_in_sidebar {
                                self.render_telemetry_row(ui);
                                ui.add_space(4.0);
                            }

                            let palette = self.palette();
                            let render_profile_buttons = |ui: &mut egui::Ui, this: &mut Self| {
                                let import_label = this.tr_fmt("استيراد ملف", "Import Profile");
                                let export_label = this.tr_fmt("تصدير ملف", "Export Profile");
                                let diff_label = this.tr_fmt("فحص الفروق", "Diff Profile");
                                let can_open = !this.is_busy;
                                let can_export = !this.selected_keys.is_empty() && !this.is_busy;

                                if localized_button_styled(ui, &import_label, can_open, |rt| rt)
                                    .clicked()
                                {
                                    this.start_profile_open_and_diff(ui.ctx());
                                }
                                if localized_button_styled(ui, &export_label, can_export, |rt| rt)
                                    .clicked()
                                {
                                    this.start_profile_export(ui.ctx());
                                }
                                if localized_button_styled(ui, &diff_label, can_open, |rt| {
                                    rt.color(palette.info_fg)
                                })
                                .clicked()
                                {
                                    this.start_profile_open_and_diff(ui.ctx());
                                }
                            };

                            let render_presets = |ui: &mut egui::Ui, this: &mut Self| {
                                let presets = presets_map();
                                let lang = this.lang;
                                for name in [
                                    "Safe",
                                    "Balanced",
                                    "Gaming",
                                    "Performance",
                                    "LowRam",
                                    "Privacy",
                                    "Max",
                                ] {
                                    if let Some(p) = presets.get(name) {
                                        let label = this.tr_fmt(&p.name_ar, &p.name_en);
                                        let preset_count = p.keys.len();
                                        let tooltip = || match lang {
                                            AppLang::Arabic => {
                                                format!(
                                                    "{} ({} خيار)",
                                                    p.description_ar, preset_count
                                                )
                                            }
                                            AppLang::English => {
                                                format!(
                                                    "{} ({} tweaks)",
                                                    p.description_en, preset_count
                                                )
                                            }
                                        };
                                        let resp = localized_button(ui, &label);
                                        ui.ctx().accesskit_node_builder(resp.id, |builder| {
                                            builder.set_description(tooltip());
                                        });
                                        if resp.clicked() {
                                            this.close_plan_preview();
                                            this.selected_keys = p.keys.iter().cloned().collect();
                                            this.set_status(
                                                format!("تم اختيار تجهيز: {}", p.name_ar),
                                                format!("Selected preset: {}", p.name_en),
                                                false,
                                            );
                                        }
                                        if resp.has_focus() && !resp.hovered() {
                                            egui::show_tooltip_for(
                                                ui.ctx(),
                                                ui.layer_id(),
                                                resp.id.with("kbd_tooltip"),
                                                &resp.rect,
                                                |ui| {
                                                    localized_wrapped_label_styled(
                                                        ui,
                                                        &tooltip(),
                                                        |rt| rt,
                                                    );
                                                },
                                            );
                                        }
                                        resp.on_hover_ui(|ui| {
                                            localized_wrapped_label_styled(ui, &tooltip(), |rt| rt);
                                        });
                                    }
                                }
                            };

                            let render_recommended = |ui: &mut egui::Ui, this: &mut Self| {
                                // One-click Auto-Tune Preset Recommendation
                                let rec_btn_text = this.tr_lazy(
                                    || {
                                        format!(
                                            "التجهيز الموصى به: {} (تطبيق سريع)",
                                            this.recommendation.name_ar
                                        )
                                    },
                                    || {
                                        format!(
                                            "Recommended Preset: {} (Auto-Select)",
                                            this.recommendation.name_en
                                        )
                                    },
                                );

                                if localized_button_with_icon_styled(
                                    ui,
                                    VectorIcon::Bolt,
                                    rtl,
                                    &rec_btn_text,
                                    true,
                                    |rt| rt.color(palette.success_fg).strong(),
                                )
                                .clicked()
                                {
                                    let presets = presets_map();
                                    if let Some(p) = presets.get(&this.recommendation.preset_id) {
                                        this.selected_keys = p.keys.iter().cloned().collect();
                                        this.set_status(
                                            format!("تم اختيار التجهيز الموصى به: {}", p.name_ar),
                                            format!("Selected recommended preset: {}", p.name_en),
                                            false,
                                        );
                                    }
                                }
                            };

                            let rtl = self.lang.is_rtl();
                            if ui.available_width() < 1120.0 {
                                layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                                    render_recommended(ui, self);
                                    render_presets(ui, self);
                                    ui.separator();
                                    render_profile_buttons(ui, self);
                                });
                            } else {
                                // Both halves need `self`, so they share it through a cell.
                                let this = std::cell::RefCell::new(&mut *self);
                                layout::split_header_row(
                                    ui,
                                    "presets_profiles_row",
                                    rtl,
                                    |ui| {
                                        render_recommended(ui, &mut this.borrow_mut());
                                        render_presets(ui, &mut this.borrow_mut());
                                    },
                                    |ui| render_profile_buttons(ui, &mut this.borrow_mut()),
                                );
                            }
                        }
                        ui.add_space(if is_compact { 4.0 } else { 6.0 });
                    },
                );

                // Preserve AccessKit Navigation + TabList landmarks when sidebar is collapsed
                if !self.sidebar_open {
                    let nav_name = raw_text(self.lang, "التنقل بين الفئات", "Category Navigation");
                    let tablist_name =
                        raw_text(self.lang, "قائمة فئات التعديلات", "Tweak Categories");
                    a11y::landmark_region(
                        ui,
                        "a11y_landmark_navigation",
                        Role::Navigation,
                        nav_name,
                        |ui| {
                            a11y::landmark_region(
                                ui,
                                "a11y_landmark_tablist",
                                Role::TabList,
                                tablist_name,
                                |_ui| {},
                            );
                        },
                    );
                }
            });

        // ---------------- BOTTOM PANEL: Action Bar & Live Status ----------------
        egui::TopBottomPanel::bottom("bottom_actions")
            .frame(chrome_frame)
            .show(ctx, |ui| {
                if any_modal_open {
                    ui.disable();
                }
                let toolbar_name = raw_text(
                    self.lang,
                    "شريط الإجراءات والحالة",
                    "Action Toolbar & Status",
                );
                a11y::landmark_region(
                    ui,
                    "a11y_landmark_toolbar",
                    Role::Toolbar,
                    toolbar_name,
                    |ui| {
                        ui.add_space(if is_compact { 4.0 } else { 6.0 });
                        let rtl = self.lang.is_rtl();
                        let render_secondary_actions = |ui: &mut egui::Ui, this: &mut Self| {
                            let sec_rtl = this.lang.is_rtl();
                            let sec_palette = this.palette();
                            // Quick Flush RAM
                            let flush_label = this.tr_fmt("تفريغ الرام", "Flush RAM");
                            if localized_secondary_button_with_icon(
                                ui,
                                VectorIcon::Broom,
                                sec_rtl,
                                &flush_label,
                                !this.is_busy,
                                &sec_palette,
                            )
                            .clicked()
                            {
                                this.start_flush_ram(ctx);
                            }

                            // Quick Disk Health
                            let disk_label = this.tr_fmt("صحة القرص", "Disk Health");
                            if localized_secondary_button_with_icon(
                                ui,
                                VectorIcon::Disk,
                                sec_rtl,
                                &disk_label,
                                !this.is_busy,
                                &sec_palette,
                            )
                            .clicked()
                            {
                                this.start_disk_health_check(ctx);
                            }

                            // Quick HTML Report
                            let html_label = this.tr_fmt("تقرير HTML", "HTML Report");
                            if localized_secondary_button_with_icon(
                                ui,
                                VectorIcon::Chart,
                                sec_rtl,
                                &html_label,
                                !this.is_busy,
                                &sec_palette,
                            )
                            .clicked()
                            {
                                this.start_report_export(ctx, true);
                            }

                            // Quick Text Report
                            let txt_label = this.tr_fmt("تقرير نصي", "Text Report");
                            if localized_secondary_button_with_icon(
                                ui,
                                VectorIcon::Document,
                                sec_rtl,
                                &txt_label,
                                !this.is_busy,
                                &sec_palette,
                            )
                            .clicked()
                            {
                                this.start_report_export(ctx, false);
                            }
                        };

                        layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                            let palette = self.palette();
                            // Apply Button (Primary Fluent Accent)
                            let sel_len = self.selected_keys.len();
                            let apply_label = if is_compact {
                                self.tr_lazy(
                                    || format!("تطبيق ({})", sel_len),
                                    || format!("Apply ({})", sel_len),
                                )
                            } else {
                                self.tr_lazy(
                                    || format!("تطبيق التعديلات المختارة ({})", sel_len),
                                    || format!("Apply Selected ({})", sel_len),
                                )
                            };
                            let can_apply = self.is_admin
                                && !self.selected_keys.is_empty()
                                && !self.is_busy
                                && !self.daemon_stopping;
                            let apply_btn = localized_primary_button_with_icon(
                                ui,
                                VectorIcon::Rocket,
                                rtl,
                                &apply_label,
                                can_apply,
                                &palette,
                            );
                            if apply_btn.clicked() {
                                self.open_plan_review(ctx, true);
                            }

                            // If not admin, show prominent Run as Admin warning button right next to Apply
                            if !self.is_admin {
                                let elevate_label = if is_compact {
                                    self.tr_fmt("كمسؤول", "Run as Admin")
                                } else {
                                    self.tr_fmt(
                                        "تشغيل كمسؤول لتطبيق التعديلات",
                                        "Run as Admin to Apply",
                                    )
                                };
                                if localized_warning_button_with_icon(
                                    ui,
                                    VectorIcon::Shield,
                                    rtl,
                                    &elevate_label,
                                    !self.is_busy,
                                    &palette,
                                )
                                .clicked()
                                {
                                    self.start_relaunch_as_admin(ctx);
                                }
                            }

                            // Plan Preview Button (Secondary)
                            let plan_label = self.tr_fmt("معاينة الخطة", "Preview Plan");
                            if localized_secondary_button_with_icon(
                                ui,
                                VectorIcon::Clipboard,
                                rtl,
                                &plan_label,
                                true,
                                &palette,
                            )
                            .clicked()
                            {
                                self.open_plan_review(ctx, false);
                            }

                            // Rollback / Restore Button (Warning Accent)
                            let rollback_label = if is_compact {
                                self.tr_fmt("استرجاع", "Restore")
                            } else {
                                self.tr_fmt("استرجاع الإعدادات", "Restore Defaults (Rollback)")
                            };
                            let restore_btn = localized_warning_button_with_icon(
                                ui,
                                VectorIcon::Rollback,
                                rtl,
                                &rollback_label,
                                self.is_admin && !self.is_busy && !self.daemon_stopping,
                                &palette,
                            );
                            if restore_btn.clicked() {
                                self.open_restore_confirm();
                            }

                            if is_compact {
                                let more_label = if self.compact_more_actions_open {
                                    self.tr_fmt("⋯ المزيد ▾", "⋯ More ▾")
                                } else {
                                    self.tr_fmt("⋯ المزيد ▸", "⋯ More ▸")
                                };
                                let resp = localized_button(ui, &more_label);
                                ui.ctx().accesskit_node_builder(resp.id, |builder| {
                                    builder.set_expanded(self.compact_more_actions_open);
                                });
                                if resp.clicked() {
                                    self.compact_more_actions_open =
                                        !self.compact_more_actions_open;
                                }
                            } else {
                                render_secondary_actions(ui, self);
                            }
                        });

                        if is_compact && self.compact_more_actions_open {
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                render_secondary_actions(ui, self);
                            });
                        }

                        ui.add_space(if is_compact { 2.0 } else { 4.0 });

                        // Dedicated full-width Status Message Strip — shaped ONCE here from raw unshaped `status_message`
                        let palette = self.palette();
                        let color = if self.status_is_error {
                            palette.danger_fg
                        } else {
                            palette.success_fg
                        };
                        let has_batch_errors = self
                            .last_batch_result
                            .as_ref()
                            .is_some_and(|res| !res.success);
                        a11y::accessible_status_region(
                            ui,
                            "a11y_status_region",
                            &mut self.status_a11y,
                            &self.status_message,
                            self.status_is_error,
                            self.is_busy,
                            color,
                        );
                        if has_batch_errors {
                            ui.add_space(2.0);
                            let view_btn_label =
                                self.tr_fmt("عرض نتائج الدفعة", "View Batch Results");
                            layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                                if localized_button_with_icon_styled(
                                    ui,
                                    VectorIcon::Clipboard,
                                    rtl,
                                    &view_btn_label,
                                    true,
                                    |rt| rt.color(palette.danger_fg),
                                )
                                .clicked()
                                {
                                    self.show_batch_results_modal = true;
                                }
                            });
                        }
                        ui.add_space(if is_compact { 4.0 } else { 6.0 });
                    },
                );
            });

        // ---------------- CATEGORY SIDEBAR: 12 Category Tabs (Right in Arabic, Left in English) ----------------
        if self.sidebar_open {
            let (sidebar_default_w, sidebar_range) = if is_compact {
                let max_w = (screen_size.x * 0.55).max(160.0);
                let def_w = (screen_size.x * 0.42).clamp(150.0, 210.0).min(max_w);
                (def_w, 140.0..=max_w)
            } else {
                (235.0, 180.0..=360.0)
            };
            layout::side_panel("tabs_panel", self.lang.is_rtl())
                .frame(egui::Frame::side_top_panel(&ctx.style()).fill(chrome_fill))
                .resizable(true)
                .default_width(sidebar_default_w)
                .width_range(sidebar_range)
                .show(ctx, |ui| {
                    if any_modal_open {
                        ui.disable();
                    }
                    if meters_in_sidebar {
                        egui::TopBottomPanel::bottom("sidebar_meters")
                            .frame(
                                egui::Frame::none().inner_margin(egui::Margin::symmetric(4.0, 8.0)),
                            )
                            .show_inside(ui, |ui| self.render_system_meters(ui));
                    }
                    let nav_name = raw_text(self.lang, "التنقل بين الفئات", "Category Navigation");
                    let tablist_name =
                        raw_text(self.lang, "قائمة فئات التعديلات", "Tweak Categories");
                    a11y::landmark_region(
                        ui,
                        "a11y_landmark_navigation",
                        Role::Navigation,
                        nav_name,
                        |ui| {
                            a11y::landmark_region(
                                ui,
                                "a11y_landmark_tablist",
                                Role::TabList,
                                tablist_name,
                                |ui| {
                                    ui.add_space(8.0);
                                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                    ui.spacing_mut().item_spacing.y = 1.0;

                                    egui::ScrollArea::vertical()
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            let mut tab_ids =
                                                [egui::Id::NULL; ActiveTab::ALL.len()];
                                            let mut tab_rects =
                                                [egui::Rect::NOTHING; ActiveTab::ALL.len()];
                                            let mut focused_tab_idx: Option<usize> = None;

                                            for (idx, tab) in
                                                ActiveTab::ALL.iter().copied().enumerate()
                                            {
                                                let is_active = self.active_tab == tab;
                                                let raw_title = tab.title(self.lang);

                                                // Show selected count badge for category
                                                let tab_keys = tab.keys();
                                                let selected_in_tab = tab_keys
                                                    .iter()
                                                    .filter(|k| self.selected_keys.contains(**k))
                                                    .count();

                                                let label_text = if self.lang == AppLang::Arabic {
                                                    if !tab_keys.is_empty() && selected_in_tab > 0 {
                                                        LocalizedText::shaped(format!(
                                                            "{} ({})",
                                                            raw_title, selected_in_tab
                                                        ))
                                                    } else {
                                                        LocalizedText::shaped(raw_title)
                                                    }
                                                } else if !tab_keys.is_empty()
                                                    && selected_in_tab > 0
                                                {
                                                    LocalizedText::plain(format!(
                                                        "{} ({})",
                                                        raw_title, selected_in_tab
                                                    ))
                                                } else {
                                                    LocalizedText::plain(raw_title)
                                                };

                                                let resp = localized_tab_with_icon(
                                                    ui,
                                                    is_active,
                                                    tab.icon(),
                                                    self.lang.is_rtl(),
                                                    &self.palette(),
                                                    &label_text,
                                                );
                                                tab_ids[idx] = resp.id;
                                                tab_rects[idx] = resp.rect;
                                                ui.ctx().data_mut(|d| {
                                                    d.insert_temp(
                                                        egui::Id::new(("sidebar_tab_id", idx)),
                                                        resp.id,
                                                    );
                                                });

                                                if resp.has_focus() {
                                                    focused_tab_idx = Some(idx);
                                                    ui.memory_mut(|mem| {
                                                        mem.set_focus_lock_filter(
                                                            resp.id,
                                                            egui::EventFilter {
                                                                vertical_arrows: true,
                                                                ..Default::default()
                                                            },
                                                        );
                                                    });
                                                }

                                                if resp.clicked() {
                                                    let entering_restore = tab
                                                        == ActiveTab::Restore
                                                        && self.active_tab != ActiveTab::Restore;
                                                    self.active_tab = tab;
                                                    self.search_query.clear();
                                                    if entering_restore {
                                                        self.refresh_snapshots_on_restore_entry(
                                                            ctx,
                                                        );
                                                    }
                                                }
                                                ui.add_space(2.0);
                                            }

                                            if let Some(focused_idx) = focused_tab_idx {
                                                let nav_key = ui.input_mut(|input| {
                                                    [
                                                        egui::Key::ArrowUp,
                                                        egui::Key::ArrowDown,
                                                        egui::Key::Home,
                                                        egui::Key::End,
                                                    ]
                                                    .into_iter()
                                                    .find(|&key| {
                                                        input
                                                            .consume_key(egui::Modifiers::NONE, key)
                                                    })
                                                });

                                                if let Some(next_idx) = nav_key.and_then(|key| {
                                                    ActiveTab::navigate_index(focused_idx, key)
                                                }) {
                                                    let next_tab = ActiveTab::ALL[next_idx];
                                                    let entering_restore = next_tab
                                                        == ActiveTab::Restore
                                                        && self.active_tab != ActiveTab::Restore;
                                                    self.active_tab = next_tab;
                                                    self.search_query.clear();
                                                    if entering_restore {
                                                        self.refresh_snapshots_on_restore_entry(
                                                            ctx,
                                                        );
                                                    }
                                                    ui.memory_mut(|mem| {
                                                        mem.request_focus(tab_ids[next_idx]);
                                                    });
                                                    ui.scroll_to_rect(tab_rects[next_idx], None);
                                                    ui.ctx().request_repaint();
                                                }
                                            }
                                        });
                                },
                            );
                        },
                    );
                });
        }

        // ---------------- CENTRAL PANEL: Search & Tweak Cards ----------------
        egui::CentralPanel::default().show(ctx, |ui| {
            if any_modal_open {
                ui.disable();
            }
            let main_name = raw_text(self.lang, "المحتوى الرئيسي والتعديلات", "Main Tweak Content");
            a11y::landmark_region(ui, "a11y_landmark_main", Role::Main, main_name, |ui| {
                let align = if self.lang.is_rtl() {
                    egui::Align::Max
                } else {
                    egui::Align::Min
                };
                ui.with_layout(egui::Layout::top_down(align), |ui| {
                    let render_central_controls = |ui: &mut egui::Ui, this: &mut Self| {
                        render_pending_restart_banner(
                            ui,
                            this.lang,
                            this.palette(),
                            &mut this.pending_restart_keys,
                        );
                        // Top Toolbar: Search Bar + Select All / Deselect All
                        ui.add_space(if is_compact { 2.0 } else { 6.0 });
                        let rtl = this.lang.is_rtl();
                        layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                            let palette = this.palette();
                            let search_label = this.tr_fmt("البحث:", "Search:");
                            let search_hint =
                                this.tr_fmt("ابحث في التعديلات...", "Search tweaks...");
                            let search_w = if is_compact {
                                (ui.available_width() - 96.0).clamp(110.0, 200.0)
                            } else {
                                220.0
                            };
                            inline_icon(ui, VectorIcon::Search, 14.0, palette.text_muted);
                            localized_labeled_text_edit_singleline(
                                ui,
                                &mut this.search_query,
                                &search_label,
                                &search_hint,
                                search_w,
                            );

                            if !this.search_query.is_empty()
                                && vector_close_button(
                                    ui,
                                    raw_text(this.lang, "مسح البحث", "Clear search"),
                                    palette.text_muted,
                                )
                                .clicked()
                            {
                                this.search_query.clear();
                            }

                            if this.active_tab != ActiveTab::Restore && this.search_query.is_empty()
                            {
                                let tab_keys = this.active_tab.keys();

                                let sel_all_text = this.tr_fmt("تحديد الكل", "Select All");
                                if localized_button(ui, &sel_all_text).clicked() {
                                    this.select_all_in_tab(this.active_tab);
                                }

                                let desel_all_text = this.tr_fmt("إلغاء التحديد", "Deselect All");
                                if localized_button(ui, &desel_all_text).clicked() {
                                    for k in tab_keys {
                                        this.selected_keys.remove(*k);
                                    }
                                }

                                let selected_in_tab = tab_keys
                                    .iter()
                                    .filter(|k| this.selected_keys.contains(**k))
                                    .count();
                                let tab_len = tab_keys.len();
                                let stats_badge = this.tr_lazy(
                                    || format!("({} من {} خيار)", selected_in_tab, tab_len),
                                    || format!("({} of {} tweaks)", selected_in_tab, tab_len),
                                );
                                localized_colored_label(
                                    ui,
                                    this.palette().text_muted,
                                    &stats_badge,
                                );
                            } else if !this.search_query.trim().is_empty() {
                                this.sync_search_cache();
                                let match_count = this
                                    .search_cache
                                    .matches
                                    .iter()
                                    .filter(|t| {
                                        this.live_state_filter
                                            .matches(this.effective_live_status(t.key))
                                    })
                                    .count();
                                let total_count = catalog_slice().len();
                                let match_badge = this.tr_lazy(
                                    || format!("({} مطابقة من {})", match_count, total_count),
                                    || {
                                        if match_count == 1 {
                                            format!("(1 match of {})", total_count)
                                        } else {
                                            format!("({} matches of {})", match_count, total_count)
                                        }
                                    },
                                );
                                localized_colored_label(
                                    ui,
                                    this.palette().text_muted,
                                    &match_badge,
                                );
                            }

                            // Risk-tier filter (All / Safe / Caution / Advanced)
                            if this.active_tab != ActiveTab::Restore
                                || !this.search_query.is_empty()
                            {
                                ui.add_space(12.0);
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let filter_lbl = this.tr_fmt("مستوى الخطورة:", "Risk Filter:");
                                localized_colored_label(ui, this.palette().text_muted, &filter_lbl);
                                for (variant, ar, en) in [
                                    (RiskFilter::All, "الكل", "All"),
                                    (RiskFilter::Safe, "آمن", "Safe"),
                                    (RiskFilter::Caution, "حذر", "Caution"),
                                    (RiskFilter::Advanced, "متقدم", "Advanced"),
                                ] {
                                    let chip_label = this.tr_fmt(ar, en);
                                    if localized_selectable_label(
                                        ui,
                                        this.risk_filter == variant,
                                        &chip_label,
                                    )
                                    .clicked()
                                    {
                                        this.risk_filter = variant;
                                    }
                                }
                            }
                        });

                        ui.add_space(if is_compact { 4.0 } else { 6.0 });
                        if this.active_tab != ActiveTab::Restore
                            || !this.search_query.trim().is_empty()
                        {
                            this.render_live_state_toolbar(ui);
                        }
                        ui.separator();
                        ui.add_space(if is_compact { 4.0 } else { 6.0 });
                    };

                    if !is_compact {
                        render_central_controls(ui, self);
                    }

                    let scroll_out = egui::ScrollArea::vertical()
                        .id_salt(("main_content_scroll", self.active_tab.index()))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if is_compact {
                                render_central_controls(ui, self);
                            }
                            self.render_content(ui);
                        });
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(
                            egui::Id::new("tweak_list_scroll_rect"),
                            scroll_out.inner_rect,
                        );
                    });
                });
            });
        });

        // ---------------- MODAL OVERLAYS: Plan Review, Rollback Confirm & Profile Diff ----------------
        let modal_palette = self.palette();
        // Render the top dialog once. If it closes, the dialog underneath
        // receives input starting on the next frame.
        match self.active_modal_kind() {
            Some(ModalKind::ProfileDiff) => self.render_profile_diff_modal(ctx),
            Some(ModalKind::BatchResults) => self.render_batch_results_modal(ctx),
            Some(ModalKind::PlanReview | ModalKind::ActionConfirm) => {
                let modal_action = if let Some(ref mut modal) = self.active_modal {
                    render_active_modal(
                        ctx,
                        modal,
                        &mut self.modal_focus,
                        self.lang,
                        modal_palette,
                        self.is_admin,
                        self.is_busy || self.daemon_stopping,
                    )
                } else {
                    ModalAction::None
                };

                match modal_action {
                    ModalAction::None => {}
                    ModalAction::Close => {
                        self.active_modal = None;
                    }
                    ModalAction::ConfirmApply {
                        keys,
                        create_restore_point,
                    } => {
                        self.active_modal = None;
                        self.apply_selected_keys(ctx, keys, create_restore_point);
                    }
                    ModalAction::ConfirmAction(pending) => {
                        self.active_modal = None;
                        match pending {
                            PendingConfirmAction::RestoreAllDefaults => {
                                self.restore_defaults(ctx);
                            }
                            PendingConfirmAction::RestoreSnapshotSelected {
                                path,
                                filename,
                                keys,
                            } => {
                                self.start_snapshot_restore(ctx, path, filename, keys);
                            }
                            PendingConfirmAction::RestoreSnapshotFull { path, filename } => {
                                self.start_snapshot_restore(ctx, path, filename, Vec::new());
                            }
                            PendingConfirmAction::UpgradeAllApps => {
                                self.start_upgrade_all_apps(ctx);
                            }
                            PendingConfirmAction::Repair(kind) => {
                                self.start_repair_action(ctx, kind);
                            }
                        }
                    }
                }
            }
            None => {}
        }

        self.modal_focus
            .sync_after_frame(ctx, self.active_modal_kind());

        // Update daemon visibility flag and schedule next repaint only when visible
        let gaming_panel_visible = !is_minimized
            && self.active_tab == ActiveTab::Gaming
            && self.search_query.trim().is_empty();
        self.daemon.set_gaming_panel_visible(gaming_panel_visible);

        if let Some(delay) = Self::periodic_repaint_delay(
            is_minimized,
            is_focused,
            !is_minimized && self.has_visible_spinner(),
        ) {
            ctx.request_repaint_after(delay);
        }
    }

    fn format_batch_diagnostic_report(res: &BatchResult, lang: AppLang) -> String {
        use std::fmt::Write as _;

        let mut report = String::new();
        let _ = writeln!(
            report,
            "Win10-Tweak-Tool - Batch Execution Diagnostic Report"
        );
        let _ = writeln!(
            report,
            "Summary: {} Applied | {} Failed | {} Skipped",
            res.applied_count(),
            res.failed_count(),
            res.skipped_count()
        );
        if let Some(snap) = &res.snapshot_path {
            let _ = writeln!(report, "Snapshot: {}", snap.display());
        }
        let _ = writeln!(
            report,
            "------------------------------------------------------------"
        );
        for item in &res.results {
            let display_name = find_tweak(&item.key)
                .map(|def| {
                    if lang == AppLang::Arabic {
                        format!("{} ({})", def.name_ar, def.name_en)
                    } else {
                        def.name_en.to_string()
                    }
                })
                .unwrap_or_else(|| item.key.clone());
            let status = match item.status {
                BatchItemStatus::Applied => "Applied",
                BatchItemStatus::Failed => "Failed",
                BatchItemStatus::Skipped => "Skipped",
            };
            let _ = writeln!(
                report,
                "[{}] {} (key: {}, reversible: {}) - {}",
                status, display_name, item.key, item.reversible, item.message
            );
        }
        report
    }

    const BATCH_BADGE_BG_ALPHA: u8 = 36;

    fn batch_status_badge_style(
        palette: ThemePalette,
        status: BatchItemStatus,
    ) -> (egui::Color32, egui::Color32, egui::Color32) {
        match status {
            BatchItemStatus::Applied => (
                palette.success_fg,
                ThemePalette::tint(palette.success_fg, Self::BATCH_BADGE_BG_ALPHA),
                palette.success_fg,
            ),
            BatchItemStatus::Failed => (
                palette.danger_fg,
                ThemePalette::tint(palette.danger_fg, Self::BATCH_BADGE_BG_ALPHA),
                palette.danger_fg,
            ),
            BatchItemStatus::Skipped => (
                palette.warning_fg,
                ThemePalette::tint(palette.warning_fg, Self::BATCH_BADGE_BG_ALPHA),
                palette.warning_fg,
            ),
        }
    }

    fn render_batch_results_modal(&mut self, ctx: &egui::Context) {
        if !self.show_batch_results_modal {
            return;
        }
        let Some(res) = self.last_batch_result.clone() else {
            self.show_batch_results_modal = false;
            return;
        };

        let lang = self.lang;
        let palette = self.palette();
        let screen_rect = ctx.screen_rect();

        let applied_count = res.applied_count();
        let failed_count = res.failed_count();
        let skipped_count = res.skipped_count();
        let rollback_keys = self.pending_batch_rollback_keys(&res);
        let remaining_keys = res.remaining_keys();
        let can_rollback = self.last_batch_result_is_worker_produced
            && res.snapshot_path.is_some()
            && !rollback_keys.is_empty()
            && !self.is_busy
            && !self.daemon_stopping
            && !self.snapshots_loading
            && self.is_admin;
        let can_retry = self.last_batch_result_is_worker_produced
            && !remaining_keys.is_empty()
            && !self.is_busy
            && !self.daemon_stopping
            && self.is_admin;

        let modal_bounds = review_modal::viewport_modal_bounds(
            screen_rect.size(),
            egui::vec2(24.0, 24.0),
            egui::vec2(760.0, 640.0),
        );
        let modal_width = modal_bounds.x;
        let modal_max_height = modal_bounds.y;
        let rtl = lang.is_rtl();
        let is_compact_modal = modal_width < 680.0 || modal_max_height < 480.0;
        let pad_x = if is_compact_modal { 10.0 } else { 16.0 };
        let pad_y = if is_compact_modal { 8.0 } else { 12.0 };
        let modal_frame = egui::Frame::window(&ctx.style())
            .fill(palette.modal_surface)
            .stroke(egui::Stroke::new(1.0_f32, palette.modal_border))
            .rounding(egui::Rounding::same(8.0))
            .inner_margin(egui::Margin::same(0.0));

        let mut copy_clicked = false;
        let mut rollback_clicked = false;
        let mut retry_clicked = false;

        let recently_copied = self
            .batch_report_copied_at
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2));

        let dialog_name = raw_text(lang, "نتائج تنفيذ الدفعة", "Batch Execution Results");

        let shell_resp = ModalShell::show(
            ctx,
            &mut self.modal_focus,
            ModalShellConfig {
                kind: ModalKind::BatchResults,
                window_id: egui::Id::new("batch_execution_results_modal"),
                window_name: "Batch Execution Results",
                backdrop_id: egui::Id::new("batch_results_modal_backdrop"),
                a11y_id_salt: "a11y_batch_results_dialog",
                header_id_salt: "batch_results_modal_header",
                dialog_name: dialog_name.to_owned(),
                close_label: ModalShellConfig::default_close_label(lang),
                backdrop_color: palette.modal_backdrop,
                window_frame: Some(modal_frame),
                header_frame: Some(
                    egui::Frame::none()
                        .fill(palette.modal_header_fill)
                        .inner_margin(egui::Margin::symmetric(pad_x, pad_y)),
                ),
                viewport_bounds: modal_bounds,
            },
            |ui| {
                let title = tr_text(lang, "نتائج تنفيذ الدفعة", "Batch Execution Results");
                localized_heading_styled(ui, &title, 2, |rt| {
                    rt.strong()
                        .text_style(named_text_style(TEXT_STYLE_SUBTITLE))
                        .size(if is_compact_modal { 14.5 } else { 16.0 })
                        .color(palette.text_primary)
                });
            },
            |ui| {
                ui.separator();

                // Summary bar
                egui::Frame::none()
                    .fill(palette.modal_surface)
                    .inner_margin(egui::Margin::symmetric(
                        pad_x,
                        if is_compact_modal { 6.0 } else { 10.0 },
                    ))
                    .show(ui, |ui| {
                        layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                            let applied_lbl = tr_text_lazy(
                                lang,
                                || format!("{} تم تطبيقها", applied_count),
                                || format!("{} Applied", applied_count),
                            );
                            let failed_lbl = tr_text_lazy(
                                lang,
                                || format!("{} فشلت", failed_count),
                                || format!("{} Failed", failed_count),
                            );
                            let skipped_lbl = tr_text_lazy(
                                lang,
                                || format!("{} تم تخطيها", skipped_count),
                                || format!("{} Skipped", skipped_count),
                            );
                            localized_label_styled(ui, &applied_lbl, false, |rt| {
                                rt.strong().color(palette.success_fg)
                            });
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new("·").color(palette.text_muted),
                                )
                                .extend(),
                            );
                            localized_label_styled(ui, &failed_lbl, false, |rt| {
                                rt.strong().color(palette.danger_fg)
                            });
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new("·").color(palette.text_muted),
                                )
                                .extend(),
                            );
                            localized_label_styled(ui, &skipped_lbl, false, |rt| {
                                rt.strong().color(palette.warning_fg)
                            });

                            if !is_compact_modal && modal_width >= 700.0 {
                                if let Some(snap_path) = &res.snapshot_path {
                                    let filename = snap_path
                                        .file_name()
                                        .and_then(|f| f.to_str())
                                        .unwrap_or("snapshot.json");
                                    let snap_lbl = tr_text_lazy(
                                        lang,
                                        || format!("تم حفظ اللقطة: {}", filename),
                                        || format!("Snapshot saved: {}", filename),
                                    );
                                    layout::trailing_controls_row(ui, rtl, |ui| {
                                        localized_label_styled(ui, &snap_lbl, false, |rt| {
                                            rt.small().color(palette.text_muted)
                                        });
                                    });
                                }
                            }
                        });
                        if is_compact_modal || modal_width < 700.0 {
                            if let Some(snap_path) = &res.snapshot_path {
                                let filename = snap_path
                                    .file_name()
                                    .and_then(|f| f.to_str())
                                    .unwrap_or("snapshot.json");
                                let snap_max_chars =
                                    ((modal_width - pad_x * 2.0 - 16.0) / 9.5).max(20.0) as usize;
                                let snap_lbl = tr_text_wrapped(
                                    lang,
                                    &format!("تم حفظ اللقطة: {}", filename),
                                    &format!("Snapshot saved: {}", filename),
                                    snap_max_chars,
                                );
                                localized_label_styled(ui, &snap_lbl, true, |rt| {
                                    rt.small().color(palette.text_muted)
                                });
                            }
                        }
                    });

                ui.separator();

                // 3-column per-tweak table (dynamic height + horizontal scroll on narrow viewports)
                let footer_reserved = if is_compact_modal { 84.0 } else { 58.0 };
                let chrome_reserved = if is_compact_modal { 224.0 } else { 196.0 };
                let table_max_h = (ui.available_height() - footer_reserved - pad_y * 2.0 - 28.0)
                    .min(modal_max_height - chrome_reserved)
                    .clamp(56.0, 320.0);
                egui::Frame::none()
                    .fill(palette.modal_surface)
                    .inner_margin(egui::Margin::symmetric(pad_x, pad_y))
                    .show(ui, |ui| {
                        egui::Frame::none()
                            .fill(palette.inner_card_fill)
                            .stroke(egui::Stroke::new(1.0_f32, palette.modal_border))
                            .rounding(egui::Rounding::same(6.0))
                            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                let inner_table_w = (modal_width - pad_x * 2.0 - 40.0).max(240.0);
                                let tweak_col_width = 180.0_f32;
                                let detail_col_width =
                                    (inner_table_w - tweak_col_width - 130.0).max(180.0);
                                if is_compact_modal {
                                    egui::ScrollArea::vertical()
                                        .id_salt("batch_results_table_scroll")
                                        .max_height(table_max_h)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            for item in &res.results {
                                                let tweak_logical = find_tweak(&item.key)
                                                    .map(|def| {
                                                        raw_text(lang, def.name_ar, def.name_en)
                                                    })
                                                    .unwrap_or(item.key.as_str());
                                                let badge_text = match item.status {
                                                    BatchItemStatus::Applied => {
                                                        tr_text(lang, "تم التطبيق", "Applied")
                                                    }
                                                    BatchItemStatus::Failed => {
                                                        tr_text(lang, "فشل", "Failed")
                                                    }
                                                    BatchItemStatus::Skipped => {
                                                        tr_text(lang, "تم التخطي", "Skipped")
                                                    }
                                                };
                                                let (fg, bg, border) =
                                                    Self::batch_status_badge_style(
                                                        palette,
                                                        item.status,
                                                    );
                                                let (detail_logical, detail_color) = match item
                                                    .status
                                                {
                                                    BatchItemStatus::Applied => (
                                                        raw_text(
                                                            lang,
                                                            "تم التطبيق بنجاح",
                                                            "Applied successfully",
                                                        ),
                                                        palette.text_muted,
                                                    ),
                                                    BatchItemStatus::Failed => {
                                                        (item.message.as_str(), palette.danger_fg)
                                                    }
                                                    BatchItemStatus::Skipped => (
                                                        raw_text(
                                                            lang,
                                                            "تم التخطي بعد فشل سابق",
                                                            &item.message,
                                                        ),
                                                        palette.text_muted,
                                                    ),
                                                };

                                                localized_wrapped_label_styled(
                                                    ui,
                                                    tweak_logical,
                                                    |rt| rt.strong().color(palette.text_primary),
                                                );
                                                egui::Frame::none()
                                                    .fill(bg)
                                                    .stroke(egui::Stroke::new(1.0_f32, border))
                                                    .rounding(egui::Rounding::same(4.0))
                                                    .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                                                    .show(ui, |ui| {
                                                        localized_label_styled(
                                                            ui,
                                                            &badge_text,
                                                            false,
                                                            |rt| rt.small().color(fg),
                                                        );
                                                    });
                                                localized_wrapped_label_styled(
                                                    ui,
                                                    detail_logical,
                                                    |rt| rt.small().color(detail_color),
                                                );
                                                ui.separator();
                                            }
                                        });
                                } else {
                                    egui::ScrollArea::both()
                                        .id_salt("batch_results_table_scroll")
                                        .max_height(table_max_h)
                                        .show(ui, |ui| {
                                            let table_name = raw_text(
                                                lang,
                                                "نتائج تنفيذ الدفعة",
                                                "Batch Execution Results",
                                            );
                                            let row_count = res.results.len() + 1;
                                            a11y::table_container(
                                                ui,
                                                "a11y_batch_results_table",
                                                table_name,
                                                row_count,
                                                3,
                                                |ui| {
                                                    egui::Grid::new("batch_results_table_grid")
                                                        .num_columns(3)
                                                        .spacing([14.0, 10.0])
                                                        .striped(true)
                                                        .min_col_width(90.0)
                                                        .show(ui, |ui| {
                                                            // Header row
                                                            let col_tweak =
                                                                tr_text(lang, "التعديل", "Tweak");
                                                            let col_status =
                                                                tr_text(lang, "الحالة", "Status");
                                                            let col_details = tr_text(
                                                                lang,
                                                                "التفاصيل",
                                                                "Details",
                                                            );
                                                            a11y::table_row(
                                                                ui,
                                                                ("a11y_batch_row", 0usize),
                                                                0,
                                                                |ui| {
                                                                    a11y::table_column_header(
                                                                        ui,
                                                                        ("a11y_batch_hdr", 0usize),
                                                                        0,
                                                                        col_tweak.logical(),
                                                                        |ui| {
                                                                            localized_label_styled(
                                                                                ui,
                                                                                &col_tweak,
                                                                                false,
                                                                                |rt| {
                                                                                    rt.strong()
                                                                                        .color(
                                                                                            palette
                                                                                                .text_muted,
                                                                                        )
                                                                                },
                                                                            )
                                                                        },
                                                                    );
                                                                    a11y::table_column_header(
                                                                        ui,
                                                                        ("a11y_batch_hdr", 1usize),
                                                                        1,
                                                                        col_status.logical(),
                                                                        |ui| {
                                                                            localized_label_styled(
                                                                                ui,
                                                                                &col_status,
                                                                                false,
                                                                                |rt| {
                                                                                    rt.strong()
                                                                                        .color(
                                                                                            palette
                                                                                                .text_muted,
                                                                                        )
                                                                                },
                                                                            )
                                                                        },
                                                                    );
                                                                    a11y::table_column_header(
                                                                        ui,
                                                                        ("a11y_batch_hdr", 2usize),
                                                                        2,
                                                                        col_details.logical(),
                                                                        |ui| {
                                                                            localized_label_styled(
                                                                                ui,
                                                                                &col_details,
                                                                                false,
                                                                                |rt| {
                                                                                    rt.strong()
                                                                                        .color(
                                                                                            palette
                                                                                                .text_muted,
                                                                                        )
                                                                                },
                                                                            )
                                                                        },
                                                                    );
                                                                    ui.end_row();
                                                                },
                                                            );

                                                            // Data rows
                                                            for (idx, item) in
                                                                res.results.iter().enumerate()
                                                            {
                                                                let row_index = idx + 1;
                                                                a11y::table_row(
                                                                    ui,
                                                                    ("a11y_batch_row", row_index),
                                                                    row_index,
                                                                    |ui| {
                                                                        let tweak_logical =
                                                                            find_tweak(&item.key)
                                                                                .map(|def| {
                                                                                    raw_text(
                                                                                        lang,
                                                                                        def.name_ar,
                                                                                        def.name_en,
                                                                                    )
                                                                                })
                                                                                .unwrap_or(
                                                                                    item.key
                                                                                        .as_str(),
                                                                                );
                                                                        a11y::table_cell(
                                                                            ui,
                                                                            (
                                                                                "a11y_batch_cell",
                                                                                row_index,
                                                                                0usize,
                                                                            ),
                                                                            row_index,
                                                                            0,
                                                                            tweak_logical,
                                                                            |ui| {
                                                                                ui.scope(|ui| {
                                                                                    ui.set_max_width(
                                                                                        tweak_col_width,
                                                                                    );
                                                                                    localized_wrapped_label_styled(
                                                                                        ui,
                                                                                        tweak_logical,
                                                                                        |rt| {
                                                                                            rt.strong()
                                                                                                .color(
                                                                                                    palette
                                                                                                        .text_primary,
                                                                                                )
                                                                                        },
                                                                                    );
                                                                                })
                                                                                .response
                                                                            },
                                                                        );

                                                                        // Status badge pill
                                                                        let badge_text =
                                                                            match item.status {
                                                                                BatchItemStatus::Applied => {
                                                                                    tr_text(
                                                                                        lang,
                                                                                        "تم التطبيق",
                                                                                        "Applied",
                                                                                    )
                                                                                }
                                                                                BatchItemStatus::Failed => {
                                                                                    tr_text(
                                                                                        lang,
                                                                                        "فشل",
                                                                                        "Failed",
                                                                                    )
                                                                                }
                                                                                BatchItemStatus::Skipped => {
                                                                                    tr_text(
                                                                                        lang,
                                                                                        "تم التخطي",
                                                                                        "Skipped",
                                                                                    )
                                                                                }
                                                                            };
                                                                        let (fg, bg, border) =
                                                                            Self::batch_status_badge_style(
                                                                                palette,
                                                                                item.status,
                                                                            );

                                                                        a11y::table_cell(
                                                                            ui,
                                                                            (
                                                                                "a11y_batch_cell",
                                                                                row_index,
                                                                                1usize,
                                                                            ),
                                                                            row_index,
                                                                            1,
                                                                            badge_text.logical(),
                                                                            |ui| {
                                                                                egui::Frame::none()
                                                                                    .fill(bg)
                                                                                    .stroke(
                                                                                        egui::Stroke::new(
                                                                                            1.0_f32,
                                                                                            border,
                                                                                        ),
                                                                                    )
                                                                                    .rounding(
                                                                                        egui::Rounding::same(
                                                                                            4.0,
                                                                                        ),
                                                                                    )
                                                                                    .inner_margin(
                                                                                        egui::Margin::symmetric(
                                                                                            8.0,
                                                                                            2.0,
                                                                                        ),
                                                                                    )
                                                                                    .show(
                                                                                        ui,
                                                                                        |ui| {
                                                                                            localized_label_styled(
                                                                                                ui,
                                                                                                &badge_text,
                                                                                                false,
                                                                                                |rt| {
                                                                                                    rt.small()
                                                                                                        .color(
                                                                                                            fg,
                                                                                                        )
                                                                                                },
                                                                                            );
                                                                                        },
                                                                                    )
                                                                                    .response
                                                                            },
                                                                        );

                                                                        // Details column
                                                                        let (
                                                                            detail_logical,
                                                                            detail_color,
                                                                        ) = match item.status {
                                                                            BatchItemStatus::Applied => {
                                                                                (
                                                                                    raw_text(
                                                                                        lang,
                                                                                        "تم التطبيق بنجاح",
                                                                                        "Applied successfully",
                                                                                    ),
                                                                                    palette
                                                                                        .text_muted,
                                                                                )
                                                                            }
                                                                            BatchItemStatus::Failed => {
                                                                                (
                                                                                    item.message
                                                                                        .as_str(),
                                                                                    palette
                                                                                        .danger_fg,
                                                                                )
                                                                            }
                                                                            BatchItemStatus::Skipped => {
                                                                                (
                                                                                    raw_text(
                                                                                        lang,
                                                                                        "تم التخطي بعد فشل سابق",
                                                                                        &item.message,
                                                                                    ),
                                                                                    palette
                                                                                        .text_muted,
                                                                                )
                                                                            }
                                                                        };

                                                                        a11y::table_cell(
                                                                            ui,
                                                                            (
                                                                                "a11y_batch_cell",
                                                                                row_index,
                                                                                2usize,
                                                                            ),
                                                                            row_index,
                                                                            2,
                                                                            detail_logical,
                                                                            |ui| {
                                                                                ui.scope(|ui| {
                                                                                    ui.set_max_width(
                                                                                        detail_col_width,
                                                                                    );
                                                                                    localized_wrapped_label_styled(
                                                                                        ui,
                                                                                        detail_logical,
                                                                                        |rt| {
                                                                                            rt.color(
                                                                                                detail_color,
                                                                                            )
                                                                                        },
                                                                                    );
                                                                                })
                                                                                .response
                                                                            },
                                                                        );

                                                                        ui.end_row();
                                                                    },
                                                                );
                                                            }
                                                        });
                                                },
                                            );
                                        });
                                }
                            });
                    });

                ui.separator();

                // Footer action bar
                egui::Frame::none()
                    .fill(palette.modal_header_fill)
                    .inner_margin(egui::Margin::symmetric(pad_x, pad_y))
                    .show(ui, |ui| {
                        let (copy_icon, copy_label) = if recently_copied {
                            (
                                VectorIcon::Check,
                                tr_text(lang, "تم النسخ إلى الحافظة", "Copied to Clipboard"),
                            )
                        } else {
                            (
                                VectorIcon::Clipboard,
                                tr_text(lang, "نسخ تقرير التشخيص", "Copy Diagnostic Report"),
                            )
                        };
                        let retry_count = remaining_keys.len();
                        let retry_label = tr_text_lazy(
                            lang,
                            || format!("إعادة محاولة المتبقي ({})", retry_count),
                            || format!("Retry Remaining ({})", retry_count),
                        );
                        let rollback_count = rollback_keys.len();
                        let rollback_label = tr_text_lazy(
                            lang,
                            || format!("التراجع عن التغييرات ({})", rollback_count),
                            || format!("Undo Changes ({})", rollback_count),
                        );

                        if is_compact_modal {
                            layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                                if localized_button_with_icon_styled(
                                    ui,
                                    copy_icon,
                                    rtl,
                                    &copy_label,
                                    true,
                                    |rt| rt.color(palette.text_primary),
                                )
                                .clicked()
                                {
                                    copy_clicked = true;
                                }
                                if localized_button_styled(
                                    ui,
                                    &rollback_label,
                                    can_rollback,
                                    |rt| rt.color(palette.danger_fg),
                                )
                                .clicked()
                                {
                                    rollback_clicked = true;
                                }
                                if localized_button_styled(ui, &retry_label, can_retry, |rt| {
                                    rt.strong().color(palette.success_fg)
                                })
                                .clicked()
                                {
                                    retry_clicked = true;
                                }
                            });
                        } else {
                            layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                                if localized_button_with_icon_styled(
                                    ui,
                                    copy_icon,
                                    rtl,
                                    &copy_label,
                                    true,
                                    |rt| rt.color(palette.text_primary),
                                )
                                .clicked()
                                {
                                    copy_clicked = true;
                                }

                                layout::trailing_controls_row(ui, rtl, |ui| {
                                    if localized_button_styled(ui, &retry_label, can_retry, |rt| {
                                        rt.strong().color(palette.success_fg)
                                    })
                                    .clicked()
                                    {
                                        retry_clicked = true;
                                    }

                                    if localized_button_styled(
                                        ui,
                                        &rollback_label,
                                        can_rollback,
                                        |rt| rt.color(palette.danger_fg),
                                    )
                                    .clicked()
                                    {
                                        rollback_clicked = true;
                                    }
                                });
                            });
                        }
                    });
            },
        );

        if shell_resp.closed {
            self.show_batch_results_modal = false;
        }
        if copy_clicked {
            let report = Self::format_batch_diagnostic_report(&res, lang);
            ctx.copy_text(report);
            self.batch_report_copied_at = Some(std::time::Instant::now());
        }
        if rollback_clicked {
            self.rollback_applied_batch(ctx);
        }
        if retry_clicked {
            self.retry_remaining_batch(ctx);
        }
    }

    fn render_profile_diff_modal(&mut self, ctx: &egui::Context) {
        if self.profile_diff_modal.is_none() {
            return;
        }
        let lang = self.lang;
        let palette = self.palette();
        let screen = ctx.screen_rect();
        let modal_bounds = review_modal::viewport_modal_bounds(
            screen.size(),
            egui::vec2(24.0, 24.0),
            egui::vec2(920.0, 680.0),
        );
        let modal_w = modal_bounds.x;
        let modal_h = modal_bounds.y;
        let is_compact_modal = modal_w < 700.0 || modal_h < 520.0;

        let mut close_requested = false;
        let mut load_requested = false;

        if let Some(state) = self.profile_diff_modal.as_mut() {
            let dialog_name = raw_text(lang, "معاينة فروق ملف التعديلات", "Profile Diff Preview");
            let shell_resp = ModalShell::show(
                ctx,
                &mut self.modal_focus,
                ModalShellConfig {
                    kind: ModalKind::ProfileDiff,
                    window_id: egui::Id::new("profile_diff_preview_modal"),
                    window_name: "profile_diff_preview_window",
                    backdrop_id: egui::Id::new("profile_diff_modal_backdrop"),
                    a11y_id_salt: "a11y_profile_diff_dialog",
                    header_id_salt: "profile_diff_modal_header",
                    dialog_name: dialog_name.to_owned(),
                    close_label: ModalShellConfig::default_close_label(lang),
                    backdrop_color: palette.modal_backdrop,
                    window_frame: Some(
                        egui::Frame::window(&ctx.style())
                            .fill(palette.modal_surface)
                            .stroke(egui::Stroke::new(1.0_f32, palette.modal_border)),
                    ),
                    header_frame: Some(
                        egui::Frame::none()
                            .fill(palette.modal_header_fill)
                            .inner_margin(egui::Margin::same(8.0)),
                    ),
                    viewport_bounds: modal_bounds,
                },
                |ui| {
                    let title = raw_text(lang, "معاينة فروق ملف التعديلات", "Profile Diff Preview");
                    ui.set_max_width((modal_w - 60.0).max(1.0));
                    localized_wrapped_heading_styled(ui, title, 2, |rt| rt.strong());
                },
                |ui| {
                    let outer_body_h = (ui.available_height() - 68.0)
                        .min(modal_h - 116.0)
                        .max(72.0);
                    let mut render_profile_diff_body = |ui: &mut egui::Ui| {
                        // Profile path + SHA-256 verification badge + summary stats
                        let report = &state.payload.report;
                        let path_str = report
                            .profile_path
                            .as_deref()
                            .unwrap_or("<in-memory profile>");
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(path_str)
                                    .monospace()
                                    .color(palette.info_fg),
                            )
                            .wrap(),
                        );

                        let (badge_text, badge_color) = match report.checksum_verified {
                            Some(true) => (
                                tr_text(lang, "✓ تم التحقق من SHA-256", "✓ SHA-256 Verified"),
                                palette.success_fg,
                            ),
                            None => (
                                tr_text_lazy(
                                    lang,
                                    || {
                                        format!(
                                            "⚠ ملف قديم غير موقّع (v{})",
                                            state.payload.profile_version
                                        )
                                    },
                                    || {
                                        format!(
                                            "⚠ Unsigned Legacy Profile (v{})",
                                            state.payload.profile_version
                                        )
                                    },
                                ),
                                palette.warning_fg,
                            ),
                            Some(false) => (
                                tr_text(
                                    lang,
                                    "✖ فشل التحقق من SHA-256",
                                    "✖ SHA-256 Verification Failed",
                                ),
                                palette.danger_fg,
                            ),
                        };
                        localized_colored_label(ui, badge_color, &badge_text);

                        ui.add_space(2.0);
                        let summary = tr_text_lazy(
                            lang,
                            || {
                                format!(
                                    "{} خيار | {} تغيير بالسجل | {} مطابق حالياً",
                                    report.total_options,
                                    report.changes_count,
                                    report.unchanged_count
                                )
                            },
                            || {
                                format!(
                                    "{} options | {} registry changes | {} already match",
                                    report.total_options,
                                    report.changes_count,
                                    report.unchanged_count
                                )
                            },
                        );
                        localized_colored_label(ui, palette.text_muted, &summary);

                        let retired_count = state
                            .payload
                            .validated_keys
                            .iter()
                            .filter(|k| Self::is_retired_key(k))
                            .count();
                        if retired_count > 0 {
                            let notice_ar = format!(
                                "ملاحظة: سيتم تجاوز {} خيار متقاعد عند التحميل إلى التحديد.",
                                retired_count
                            );
                            let notice_en = format!(
                                "Note: {} retired option(s) will be skipped when loading into selection.",
                                retired_count
                            );
                            localized_wrapped_label_styled(
                                ui,
                                raw_text(lang, &notice_ar, &notice_en),
                                |rt| rt.color(palette.warning_fg),
                            );
                        }

                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(4.0);

                        // Compact filter toolbar: Changes Only / All toggle + search input
                        ui.horizontal_wrapped(|ui| {
                            let changes_only_lbl = tr_text(lang, "التغييرات فقط", "Changes Only");
                            if localized_selectable_label(ui, state.changes_only, &changes_only_lbl)
                                .clicked()
                            {
                                state.changes_only = true;
                            }

                            let all_lbl = tr_text(lang, "الكل", "All");
                            if localized_selectable_label(ui, !state.changes_only, &all_lbl)
                                .clicked()
                            {
                                state.changes_only = false;
                            }

                            ui.add_space(8.0);

                            let filter_label = tr_text(lang, "تصفية:", "Filter:");
                            let filter_hint = tr_text(
                                lang,
                                "تصفية باسم التعديل أو المفتاح أو المسار...",
                                "Filter by tweak name, key, or path...",
                            );
                            let search_w = (modal_w - 260.0).clamp(110.0, 260.0);
                            localized_labeled_text_edit_singleline(
                                ui,
                                &mut state.filter_query,
                                &filter_label,
                                &filter_hint,
                                search_w,
                            );
                            if !state.filter_query.is_empty()
                                && vector_close_button(
                                    ui,
                                    raw_text(lang, "مسح التصفية", "Clear filter"),
                                    palette.text_muted,
                                )
                                .clicked()
                            {
                                state.filter_query.clear();
                            }
                        });

                        ui.add_space(6.0);

                        // Keep #68's normalized bilingual predicate in both viewport layouts.
                        let reserved_h = if retired_count > 0 { 260.0 } else { 230.0 };
                        let scroll_max_h = (modal_h - reserved_h).max(56.0);
                        let filtered_items = review_modal::filter_diff_items(
                            report,
                            state.changes_only,
                            &state.filter_query,
                        );
                        let render_rows = |ui: &mut egui::Ui| {
                            let shown_rows = filtered_items.len();
                            for item in &filtered_items {
                                let diff_value_text = tr_text_lazy(
                                    lang,
                                    || {
                                        let cur = match &item.current_value {
                                            Some(v) => v.to_string(),
                                            None => "<غير محدد>".to_string(),
                                        };
                                        format!("{} -> {}", cur, item.proposed_value)
                                    },
                                    || {
                                        let cur = match &item.current_value {
                                            Some(v) => v.to_string(),
                                            None => "<Not Set>".to_string(),
                                        };
                                        format!("{} -> {}", cur, item.proposed_value)
                                    },
                                );
                                let val_name_text = if item.name.is_empty() {
                                    tr_text(lang, "(افتراضي)", "(Default)")
                                } else {
                                    LocalizedText::plain(item.name.as_str())
                                };
                                let (tag_text, accent) = if item.will_change {
                                    (tr_text(lang, "[تغيير]", "[CHANGE]"), palette.warning_fg)
                                } else {
                                    (tr_text(lang, "[متطابق]", "[OK]"), palette.success_fg)
                                };

                                sub_card_frame(&palette).show(ui, |ui| {
                                    layout::horizontal_wrapped_dir(ui, lang.is_rtl(), |ui| {
                                        localized_label_styled(ui, &tag_text, true, |rt| {
                                            rt.monospace().strong().color(accent)
                                        });
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&item.tweak_key)
                                                    .monospace()
                                                    .strong(),
                                            )
                                            .wrap(),
                                        );
                                        localized_label_styled(ui, &diff_value_text, true, |rt| {
                                            rt.monospace().color(accent)
                                        });
                                    });
                                    layout::horizontal_wrapped_dir(ui, lang.is_rtl(), |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&item.path)
                                                    .monospace()
                                                    .small()
                                                    .color(palette.text_muted),
                                            )
                                            .wrap(),
                                        );
                                        localized_label_styled(ui, &val_name_text, true, |rt| {
                                            rt.monospace().small().color(palette.info_fg)
                                        });
                                    });
                                });
                                ui.add_space(4.0);
                            }

                            if shown_rows == 0 {
                                let empty_lbl = raw_text(
                                    lang,
                                    "لا توجد تغييرات سجل تطابق التصفية الحالية.",
                                    "No registry entries match the current filter.",
                                );
                                localized_wrapped_label_styled(ui, empty_lbl, |rt| {
                                    rt.color(palette.text_muted)
                                });
                            }

                            if !report.uncovered_operations.is_empty() {
                                ui.add_space(6.0);
                                panel_card_frame(ui, &palette).show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    let ops_count = report.uncovered_operations.len();
                                    let non_reg_title = tr_text_lazy(
                                        lang,
                                        || format!("عمليات غير متعلقة بالسجل ({})", ops_count),
                                        || format!("Non-Registry Operations ({})", ops_count),
                                    );
                                    localized_strong(ui, &non_reg_title);
                                    ui.add_space(4.0);
                                    for op in &report.uncovered_operations {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(format!("• {}", op))
                                                    .monospace()
                                                    .small()
                                                    .color(palette.text_muted),
                                            )
                                            .wrap(),
                                        );
                                    }
                                });
                            }
                        };

                        if is_compact_modal {
                            render_rows(ui);
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("profile_diff_scroll")
                                .max_height(scroll_max_h)
                                .show(ui, render_rows);
                        }
                    };

                    egui::ScrollArea::vertical()
                        .id_salt("profile_diff_outer_body_scroll")
                        .max_height(outer_body_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            render_profile_diff_body(ui);
                        });

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Footer actions: Close + Load Into Selection in active reading direction
                    layout::split_header_row(
                        ui,
                        "profile_diff_modal_footer",
                        lang.is_rtl(),
                        |_| {},
                        |ui| {
                            let close_lbl = tr_text(lang, "إغلاق", "Close");
                            if localized_button(ui, &close_lbl).clicked() {
                                close_requested = true;
                            }

                            let load_lbl =
                                tr_text(lang, "تحميل إلى التحديد", "Load Into Selection");
                            if localized_button_styled(ui, &load_lbl, true, |rt| {
                                rt.color(palette.success_fg).strong()
                            })
                            .clicked()
                            {
                                load_requested = true;
                            }
                        },
                    );
                },
            );
            close_requested |= shell_resp.closed;
        }

        if load_requested {
            self.apply_profile_diff_selection();
        } else if close_requested {
            self.profile_diff_modal = None;
        }
    }
}

impl eframe::App for TweakToolApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.render_ui(ctx);
    }

    fn on_exit(&mut self) {
        self.daemon.stop();
    }
}

impl TweakToolApp {
    /// Updates `self.search_cache` using the pre-normalized catalog index when the trimmed
    /// search query or risk filter changed, so the header badge, `render_live_state_toolbar`,
    /// and `render_content` share a single filtered result without repeated full-catalog scans.
    fn sync_search_cache(&mut self) {
        let trimmed = self.search_query.trim();
        if self.search_cache.valid
            && self.search_cache.risk_filter == self.risk_filter
            && self.search_cache.trimmed_query == trimmed
        {
            return;
        }

        self.search_cache.trimmed_query.clear();
        self.search_cache.trimmed_query.push_str(trimmed);
        self.search_cache.risk_filter = self.risk_filter;
        self.search_cache.matches.clear();

        if !trimmed.is_empty() {
            let normalized_query = bidi::normalize_search_text(trimmed);
            let risk_filter = self.risk_filter;
            for entry in catalog_search_index() {
                if risk_filter.matches(entry.def.risk_tier)
                    && entry.matches_normalized_query(&normalized_query)
                {
                    self.search_cache.matches.push(entry.def);
                }
            }
        }
        self.search_cache.valid = true;
    }

    /// Returns catalog tweaks matching `search_query` and `risk_filter` (before `live_state_filter`),
    /// shared by both search rendering and the live-state toolbar counters.
    #[cfg(test)]
    pub(crate) fn search_matches_before_live_filter(&self) -> Vec<&'static TweakDefinition> {
        let normalized_query = bidi::normalize_search_text(&self.search_query);
        catalog_search_index()
            .iter()
            .filter(|entry| {
                self.risk_filter.matches(entry.def.risk_tier)
                    && entry.matches_normalized_query(&normalized_query)
            })
            .map(|entry| entry.def)
            .collect()
    }

    /// Returns catalog tweaks matching `search_query`, `risk_filter`, and `live_state_filter`.
    #[cfg(test)]
    pub(crate) fn search_matches(&self) -> Vec<&'static TweakDefinition> {
        self.search_matches_before_live_filter()
            .into_iter()
            .filter(|t| {
                self.live_state_filter
                    .matches(self.effective_live_status(t.key))
            })
            .collect()
    }

    /// Resets search query, risk filter, and live-state filter back to defaults.
    pub fn reset_all_filters(&mut self) {
        self.search_query.clear();
        self.risk_filter = RiskFilter::All;
        self.live_state_filter = LiveStateFilter::All;
        self.search_cache.valid = false;
    }

    /// Counts tweaks matching active `risk_filter` and `live_state_filter` across tabs other than `self.active_tab`.
    pub fn count_matching_tweaks_in_other_tabs(&self) -> usize {
        ActiveTab::ALL
            .iter()
            .filter(|&&tab| tab != self.active_tab && tab != ActiveTab::Restore)
            .flat_map(|tab| tab.keys().iter().copied())
            .filter(|key| {
                find_tweak(key).is_some_and(|def| {
                    self.risk_filter.matches(def.risk_tier)
                        && self
                            .live_state_filter
                            .matches(self.effective_live_status(def.key))
                })
            })
            .count()
    }

    fn active_filters_summary(&self) -> String {
        let mut parts_ar: Vec<String> = Vec::new();
        let mut parts_en: Vec<String> = Vec::new();

        let trimmed_query = self.search_query.trim();
        if !trimmed_query.is_empty() {
            parts_ar.push(format!("البحث: \"{}\"", trimmed_query));
            parts_en.push(format!("Search: \"{}\"", trimmed_query));
        }

        if self.risk_filter != RiskFilter::All {
            let (ar, en) = match self.risk_filter {
                RiskFilter::All => ("الكل", "All"),
                RiskFilter::Safe => ("آمن", "Safe"),
                RiskFilter::Caution => ("حذر", "Caution"),
                RiskFilter::Advanced => ("متقدم", "Advanced"),
            };
            parts_ar.push(format!("الخطورة: {}", ar));
            parts_en.push(format!("Risk: {}", en));
        }

        if self.live_state_filter != LiveStateFilter::All {
            let (ar, en) = match self.live_state_filter {
                LiveStateFilter::All => ("الكل", "All"),
                LiveStateFilter::Active => ("مطبّق", "Active"),
                LiveStateFilter::Inactive => ("غير مطبّق", "Inactive"),
                LiveStateFilter::Blocked => ("محظور/خطأ", "Blocked"),
                LiveStateFilter::ActionOnly => ("إجراء فقط", "Action Only"),
                LiveStateFilter::Unscanned => ("غير مفحوص", "Unscanned"),
            };
            parts_ar.push(format!("الحالة: {}", ar));
            parts_en.push(format!("Status: {}", en));
        }

        let ar_summary = if parts_ar.is_empty() {
            "الفلاتر النشطة: لا يوجد".to_string()
        } else {
            format!("الفلاتر النشطة: {}", parts_ar.join(" • "))
        };
        let en_summary = if parts_en.is_empty() {
            "Active filters: None".to_string()
        } else {
            format!("Active filters: {}", parts_en.join(" • "))
        };

        if self.lang == AppLang::Arabic {
            ar_summary
        } else {
            en_summary
        }
    }

    fn render_empty_filter_state(&mut self, ui: &mut egui::Ui, is_search_mode: bool) {
        let palette = self.palette();
        let mut reset_clicked = false;

        egui::Frame::none()
            .fill(palette.card_fill)
            .stroke(egui::Stroke::new(1.0_f32, palette.divider()))
            .rounding(egui::Rounding::same(8.0))
            .inner_margin(egui::Margin::symmetric(14.0, 12.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width().max(240.0));

                let headline = if is_search_mode {
                    raw_text(
                        self.lang,
                        "لم يتم العثور على أي تعديل يطابق بحثك والفلاتر المحددة.",
                        "No tweaks match your search and active filters.",
                    )
                } else {
                    raw_text(
                        self.lang,
                        "لا توجد تعديلات تطابق الفلاتر المحددة في هذه الفئة.",
                        "No tweaks match the selected filters in this category.",
                    )
                };
                localized_wrapped_label_styled(ui, headline, |rt| {
                    rt.strong().color(palette.text_primary)
                });

                ui.add_space(4.0);
                let summary = self.active_filters_summary();
                localized_wrapped_label_styled(ui, &summary, |rt| rt.color(palette.text_muted));

                if !is_search_mode {
                    let other_matches = self.count_matching_tweaks_in_other_tabs();
                    let cross_tab_ar = if other_matches > 0 {
                        format!(
                            "يوجد {} تعديل يطابق هذه الفلاتر في التبويبات الأخرى.",
                            other_matches
                        )
                    } else {
                        "لا توجد تعديلات مطابقة في التبويبات الأخرى أيضاً.".to_string()
                    };
                    let cross_tab_en = if other_matches == 1 {
                        "1 matching tweak exists in other tabs.".to_string()
                    } else if other_matches > 1 {
                        format!("{} matching tweaks exist in other tabs.", other_matches)
                    } else {
                        "No matching tweaks exist in other tabs either.".to_string()
                    };
                    let cross_tab_msg = raw_text(self.lang, &cross_tab_ar, &cross_tab_en);
                    ui.add_space(4.0);
                    localized_wrapped_label_styled(ui, cross_tab_msg, |rt| {
                        rt.color(palette.info_fg)
                    });
                }

                ui.add_space(8.0);
                let reset_btn = self.tr_fmt("إعادة تعيين جميع الفلاتر", "Reset All Filters");
                if localized_button(ui, &reset_btn).clicked() {
                    reset_clicked = true;
                }
            });

        if reset_clicked {
            self.reset_all_filters();
        }
    }

    fn render_content(&mut self, ui: &mut egui::Ui) {
        // 1. Search Mode: display matching tweaks across all categories
        if !self.search_query.trim().is_empty() {
            self.sync_search_cache();

            let mut rendered = 0usize;
            let match_count = self.search_cache.matches.len();
            for i in 0..match_count {
                let def = self.search_cache.matches[i];
                if self
                    .live_state_filter
                    .matches(self.effective_live_status(def.key))
                {
                    self.render_tweak_card(ui, def);
                    rendered += 1;
                }
            }

            if rendered == 0 {
                self.render_empty_filter_state(ui, true);
            }
            return;
        }

        // 2. Snapshots & Rollback Tab
        if self.active_tab == ActiveTab::Restore {
            self.render_snapshots_view(ui);
            return;
        }

        // 3. When filters hide every tweak, say so above the category widgets, not below the fold.
        let target_keys = self.active_tab.keys();
        let visible: Vec<_> = target_keys
            .iter()
            .filter_map(|key| find_tweak(key))
            .filter(|def| {
                self.risk_filter.matches(def.risk_tier)
                    && self
                        .live_state_filter
                        .matches(self.effective_live_status(def.key))
            })
            .collect();
        if !target_keys.is_empty() && visible.is_empty() {
            self.render_empty_filter_state(ui, false);
            ui.add_space(8.0);
        }

        // 4. Category interactive widgets
        match self.active_tab {
            ActiveTab::Security => {
                self.render_anticheat_widget(ui);
            }
            ActiveTab::Gaming => {
                // The Gaming tab's primary Start/Stop control precedes audit findings.
                self.render_auto_boost_daemon_widget(ui);
                self.render_anticheat_widget(ui);
                self.render_dpc_widget(ui);
            }
            ActiveTab::CpuTune => {
                self.render_dpc_widget(ui);
            }
            ActiveTab::Network => {
                self.render_dns_bench_widget(ui);
            }
            ActiveTab::Startup => {
                self.render_startup_tab(ui);
            }
            ActiveTab::Apps => {
                self.render_apps_tab(ui);
            }
            ActiveTab::Repair => {
                self.render_repair_tab(ui);
            }
            _ => {}
        }

        // 5. Tweak cards
        for def in visible {
            self.render_tweak_card(ui, def);
        }
    }

    fn render_live_state_toolbar(&mut self, ui: &mut egui::Ui) {
        let mut refresh_clicked = false;
        let can_refresh = !self.live_state_probing && !self.is_busy;

        // Compute counts for the currently visible scope (search or active tab)
        let mut active_cnt = 0usize;
        let mut partial_cnt = 0usize;
        let mut inactive_cnt = 0usize;
        let mut blocked_cnt = 0usize;
        let mut action_only_cnt = 0usize;
        let mut unscanned_cnt = 0usize;
        let mut total_cnt = 0usize;

        if !self.search_query.trim().is_empty() {
            self.sync_search_cache();
            total_cnt = self.search_cache.matches.len();
            for def in &self.search_cache.matches {
                match self.effective_live_status(def.key) {
                    Some(TweakLiveStatus::Active) => active_cnt += 1,
                    Some(TweakLiveStatus::Partial) => partial_cnt += 1,
                    Some(TweakLiveStatus::Inactive) => inactive_cnt += 1,
                    Some(TweakLiveStatus::Blocked | TweakLiveStatus::Error) => blocked_cnt += 1,
                    Some(TweakLiveStatus::ActionOnly) => action_only_cnt += 1,
                    None => unscanned_cnt += 1,
                }
            }
        } else {
            for &k in self.active_tab.keys() {
                let risk_matches = find_tweak(k)
                    .map(|d| self.risk_filter.matches(d.risk_tier))
                    .unwrap_or(true);
                if !risk_matches {
                    continue;
                }
                total_cnt += 1;
                match self.effective_live_status(k) {
                    Some(TweakLiveStatus::Active) => active_cnt += 1,
                    Some(TweakLiveStatus::Partial) => partial_cnt += 1,
                    Some(TweakLiveStatus::Inactive) => inactive_cnt += 1,
                    Some(TweakLiveStatus::Blocked | TweakLiveStatus::Error) => blocked_cnt += 1,
                    Some(TweakLiveStatus::ActionOnly) => action_only_cnt += 1,
                    None => unscanned_cnt += 1,
                }
            }
        }
        let active_or_partial_cnt = active_cnt + partial_cnt;
        let checked_active_cnt = self
            .selected_keys
            .iter()
            .filter(|k| self.effective_live_status(k) == Some(TweakLiveStatus::Active))
            .count();
        let mut skip_active_clicked = false;
        let palette = self.palette();
        let toolbar_name = raw_text(
            self.lang,
            "شريط حالة النظام والفلترة",
            "Live System State & Filter Toolbar",
        );
        a11y::landmark_region(
            ui,
            "a11y_live_state_toolbar",
            Role::Region,
            toolbar_name,
            |ui| {
                let rtl = self.lang.is_rtl();
                layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                    if self.live_state_probing && self.live_states.is_empty() {
                        ui.spinner();
                        let scanning =
                            self.tr_fmt("جارٍ فحص حالة النظام...", "Scanning system state...");
                        localized_colored_label(ui, palette.text_muted, &scanning);
                    } else {
                        let hdr_lbl = self.tr_fmt("حالة النظام:", "System State:");
                        localized_colored_label(ui, palette.text_primary, &hdr_lbl);

                        let active_seg = self.tr_lazy(
                            || format!("{} نشط", active_cnt),
                            || format!("{} Active", active_cnt),
                        );
                        localized_colored_label(ui, palette.success_fg, &active_seg);

                        let partial_seg = self.tr_lazy(
                            || format!("{} جزئي", partial_cnt),
                            || format!("{} Partial", partial_cnt),
                        );
                        localized_colored_label(ui, palette.warning_fg, &partial_seg);

                        let inactive_seg = self.tr_lazy(
                            || format!("{} غير نشط", inactive_cnt),
                            || format!("{} Inactive", inactive_cnt),
                        );
                        localized_colored_label(ui, palette.text_muted, &inactive_seg);

                        let blocked_seg = self.tr_lazy(
                            || format!("{} محظور", blocked_cnt),
                            || format!("{} Blocked", blocked_cnt),
                        );
                        localized_colored_label(ui, palette.danger_fg, &blocked_seg);

                        let action_seg = self.tr_lazy(
                            || format!("{} إجراء فوري", action_only_cnt),
                            || format!("{} Action Only", action_only_cnt),
                        );
                        localized_colored_label(ui, palette.info_fg, &action_seg);
                    }

                    let scan_ts_lbl = match self.last_live_scan_at.as_deref() {
                        Some(ts) => self.tr_lazy(
                            || format!("• آخر فحص: {}", ts),
                            || format!("• Last scan: {}", ts),
                        ),
                        None => self.tr_fmt("• لم يتم الفحص بعد", "• Not scanned yet"),
                    };
                    localized_colored_label(ui, palette.text_muted, &scan_ts_lbl);
                });

                ui.add_space(4.0);

                layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                    let all_lbl = self.tr_lazy(
                        || format!("الكل ({})", total_cnt),
                        || format!("All ({})", total_cnt),
                    );
                    if localized_selectable_label(
                        ui,
                        self.live_state_filter == LiveStateFilter::All,
                        &all_lbl,
                    )
                    .clicked()
                    {
                        self.live_state_filter = LiveStateFilter::All;
                    }

                    let active_lbl = self.tr_lazy(
                        || format!("نشط ({})", active_or_partial_cnt),
                        || format!("Active ({})", active_or_partial_cnt),
                    );
                    if localized_selectable_label(
                        ui,
                        self.live_state_filter == LiveStateFilter::Active,
                        &active_lbl,
                    )
                    .clicked()
                    {
                        self.live_state_filter = LiveStateFilter::Active;
                    }

                    let inactive_lbl = self.tr_lazy(
                        || format!("غير نشط ({})", inactive_cnt),
                        || format!("Inactive ({})", inactive_cnt),
                    );
                    if localized_selectable_label(
                        ui,
                        self.live_state_filter == LiveStateFilter::Inactive,
                        &inactive_lbl,
                    )
                    .clicked()
                    {
                        self.live_state_filter = LiveStateFilter::Inactive;
                    }

                    let blocked_lbl = self.tr_lazy(
                        || format!("محظور ({})", blocked_cnt),
                        || format!("Blocked ({})", blocked_cnt),
                    );
                    if localized_selectable_label(
                        ui,
                        self.live_state_filter == LiveStateFilter::Blocked,
                        &blocked_lbl,
                    )
                    .clicked()
                    {
                        self.live_state_filter = LiveStateFilter::Blocked;
                    }

                    let action_only_lbl = self.tr_lazy(
                        || format!("إجراء فوري ({})", action_only_cnt),
                        || format!("Action Only ({})", action_only_cnt),
                    );
                    if localized_selectable_label(
                        ui,
                        self.live_state_filter == LiveStateFilter::ActionOnly,
                        &action_only_lbl,
                    )
                    .clicked()
                    {
                        self.live_state_filter = LiveStateFilter::ActionOnly;
                    }

                    let unscanned_lbl = self.tr_lazy(
                        || format!("غير مفحوص ({})", unscanned_cnt),
                        || format!("Unscanned ({})", unscanned_cnt),
                    );
                    if localized_selectable_label(
                        ui,
                        self.live_state_filter == LiveStateFilter::Unscanned,
                        &unscanned_lbl,
                    )
                    .clicked()
                    {
                        self.live_state_filter = LiveStateFilter::Unscanned;
                    }

                    let skip_lbl = self.tr_lazy(
                        || format!("تخطي النشطة ({})", checked_active_cnt),
                        || format!("Skip Active ({})", checked_active_cnt),
                    );
                    if localized_secondary_button_with_icon(
                        ui,
                        VectorIcon::Check,
                        rtl,
                        &skip_lbl,
                        checked_active_cnt > 0 && self.can_skip_active_tweaks(),
                        &palette,
                    )
                    .clicked()
                    {
                        skip_active_clicked = true;
                    }

                    let (refresh_icon, refresh_lbl) = if self.live_state_probing {
                        (
                            VectorIcon::Clock,
                            self.tr_fmt("جارٍ التحديث...", "Scanning..."),
                        )
                    } else {
                        (
                            VectorIcon::Refresh,
                            self.tr_fmt("تحديث الحالة", "Refresh State"),
                        )
                    };
                    if localized_secondary_button_with_icon(
                        ui,
                        refresh_icon,
                        rtl,
                        &refresh_lbl,
                        can_refresh,
                        &palette,
                    )
                    .clicked()
                    {
                        refresh_clicked = true;
                    }
                });
            },
        );
        ui.add_space(4.0);

        if skip_active_clicked {
            let removed = self.skip_already_active_tweaks();
            if removed > 0 {
                self.set_status(
                    format!("تم إلغاء تحديد {} تعديل نشط بالفعل على النظام.", removed),
                    format!("Unchecked {} tweak(s) already active on Windows.", removed),
                    false,
                );
            }
        }

        if refresh_clicked {
            self.start_live_state_probe(Some(ui.ctx()), true);
        }
    }

    fn render_anticheat_widget(&mut self, ui: &mut egui::Ui) {
        if !self.background_workers_disabled
            && self.anticheat_report.is_none()
            && !self.anticheat_probing
        {
            self.start_anticheat_audit(ui.ctx(), false);
        }
        let lang = self.lang;
        let palette = self.palette();
        let can_audit = !self.is_busy && !self.anticheat_probing;
        let mut refresh_clicked = false;

        let Some(report) = self.anticheat_report.as_ref() else {
            panel_card_frame(ui, &palette).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let loading_max_chars = ((ui.available_width() - 28.0) / 9.5).max(20.0) as usize;
                let title = tr_text_wrapped(
                    lang,
                    "فحص توافق مكافحة الغش (Anti-Cheat Compliance)",
                    "Anti-Cheat Compliance Audit",
                    loading_max_chars,
                );
                localized_label_with_icon_styled(
                    ui,
                    VectorIcon::Shield,
                    lang.is_rtl(),
                    15.0,
                    palette.info_fg,
                    &title,
                    true,
                    |rt| rt.strong(),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spinner();
                    let loading = tr_text_wrapped(
                        lang,
                        "جارٍ فحص حالة الإقلاع الآمن ومكافحة الغش في الخلفية...",
                        "Scanning SecureBoot and Anti-Cheat compliance in background...",
                        loading_max_chars.saturating_sub(4).max(18),
                    );
                    localized_label_styled(ui, &loading, false, |rt| rt.color(palette.text_muted));
                });
            });
            ui.add_space(8.0);
            return;
        };
        let timer = self.timer_info.as_ref();

        panel_card_frame(ui, &palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let title = tr_text(
                lang,
                "فحص توافق مكافحة الغش (Anti-Cheat Compliance)",
                "Anti-Cheat Compliance Audit",
            );
            let score_color = if report.is_fully_compliant {
                palette.success_fg
            } else if report.is_safe_to_play {
                palette.warning_fg
            } else {
                palette.danger_fg
            };
            let status_badge = if report.is_fully_compliant {
                tr_text(lang, "[PASS - آمن للعب]", "[PASS - SAFE]")
            } else if report.is_safe_to_play {
                tr_text(lang, "[WARN - آمن مع توصيات]", "[WARN - SAFE]")
            } else {
                tr_text(lang, "[FAIL - تعارض حرج]", "[FAIL - CRITICAL]")
            };
            let score = report.compliance_score;
            let score_label = tr_text_lazy(
                lang,
                || format!("النتيجة: {}/100", score),
                || format!("Score: {}/100", score),
            );
            let btn_text = tr_text(lang, "فحص التوافق الآن", "Run Audit");

            let header_wrap_threshold = if lang.is_rtl() { 760.0 } else { 720.0 };
            if ui.available_width().min(ui.clip_rect().width()) < header_wrap_threshold {
                localized_label_with_icon_styled(
                    ui,
                    VectorIcon::Shield,
                    lang.is_rtl(),
                    15.0,
                    palette.info_fg,
                    &title,
                    true,
                    |rt| rt.strong(),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    localized_label_styled(ui, &score_label, false, |rt| {
                        rt.color(score_color).strong()
                    });
                    localized_label_styled(ui, &status_badge, false, |rt| {
                        rt.color(score_color).strong()
                    });
                    if localized_button_with_icon_styled(
                        ui,
                        VectorIcon::Refresh,
                        lang.is_rtl(),
                        &btn_text,
                        can_audit,
                        |rt| rt.color(palette.info_fg),
                    )
                    .clicked()
                    {
                        refresh_clicked = true;
                    }
                });
            } else {
                layout::split_header_row(
                    ui,
                    "anticheat_header_row",
                    lang.is_rtl(),
                    |ui| {
                        localized_label_with_icon_styled(
                            ui,
                            VectorIcon::Shield,
                            lang.is_rtl(),
                            15.0,
                            palette.info_fg,
                            &title,
                            false,
                            |rt| rt.strong(),
                        );
                    },
                    |ui| {
                        localized_label_styled(ui, &score_label, false, |rt| {
                            rt.color(score_color).strong()
                        });
                        localized_label_styled(ui, &status_badge, false, |rt| {
                            rt.color(score_color).strong()
                        });
                        if localized_button_with_icon_styled(
                            ui,
                            VectorIcon::Refresh,
                            lang.is_rtl(),
                            &btn_text,
                            can_audit,
                            |rt| rt.color(palette.info_fg),
                        )
                        .clicked()
                        {
                            refresh_clicked = true;
                        }
                    },
                );
            }

            ui.add_space(4.0);
            if ui.available_width() < 640.0 {
                if let Some(t) = timer {
                    let timer_color = if t.is_high_resolution {
                        palette.success_fg
                    } else {
                        palette.text_muted
                    };
                    let timer_badge = if t.is_high_resolution {
                        tr_text(lang, "[دقة عالية نشطة]", "[High-Res Active]")
                    } else {
                        tr_text(lang, "[قياسي]", "[Standard]")
                    };
                    let timer_str = tr_text_lazy(
                        lang,
                        || {
                            format!(
                                "دقة المؤقت: {:.2} ms (النطاق: {:.2}..{:.2} ms)",
                                t.current_resolution_ms, t.min_resolution_ms, t.max_resolution_ms
                            )
                        },
                        || {
                            format!(
                                "Timer Resolution: {:.2} ms (Range: {:.2}..{:.2} ms)",
                                t.current_resolution_ms, t.min_resolution_ms, t.max_resolution_ms
                            )
                        },
                    );
                    localized_label_with_icon_styled(
                        ui,
                        VectorIcon::Clock,
                        lang.is_rtl(),
                        12.0,
                        timer_color,
                        &timer_str,
                        true,
                        |rt| rt.small().color(timer_color),
                    );
                    render_status_pill(ui, &timer_badge, timer_color);
                }

                let engines_str = raw_text(
                    lang,
                    "الأنظمة المدعومة: Vanguard • EAC • BattlEye • Ricochet",
                    "Targets: Vanguard • EAC • BattlEye • Ricochet",
                );
                localized_wrapped_label_styled(ui, engines_str, |rt| {
                    rt.small().color(palette.text_muted)
                });
            } else {
                layout::horizontal_wrapped_dir(ui, lang.is_rtl(), |ui| {
                    if let Some(t) = timer {
                        let timer_color = if t.is_high_resolution {
                            palette.success_fg
                        } else {
                            palette.text_muted
                        };
                        let timer_str = tr_text_lazy(
                            lang,
                            || {
                                format!(
                                    "⏱️ دقة المؤقت: {:.2} ms (النطاق: {:.2}..{:.2} ms)",
                                    t.current_resolution_ms,
                                    t.min_resolution_ms,
                                    t.max_resolution_ms
                                )
                            },
                            || {
                                format!(
                                    "⏱️ Timer Resolution: {:.2} ms (Range: {:.2}..{:.2} ms)",
                                    t.current_resolution_ms,
                                    t.min_resolution_ms,
                                    t.max_resolution_ms
                                )
                            },
                        );
                        let timer_badge = if t.is_high_resolution {
                            tr_text(lang, "[دقة عالية نشطة]", "[High-Res Active]")
                        } else {
                            tr_text(lang, "[قياسي]", "[Standard]")
                        };
                        localized_label_styled(ui, &timer_str, false, |rt| {
                            rt.small().color(timer_color)
                        });
                        render_status_pill(ui, &timer_badge, timer_color);
                        ui.add(egui::Label::new(" | ").extend());
                    }

                    let engines_str = tr_text(
                        lang,
                        "الأنظمة المدعومة: Vanguard • EAC • BattlEye • Ricochet",
                        "Targets: Vanguard • EAC • BattlEye • Ricochet",
                    );
                    localized_label_styled(ui, &engines_str, false, |rt| {
                        rt.small().color(palette.text_muted)
                    });
                });
            }

            ui.add_space(6.0);
            sub_card_frame(&palette).show(ui, |ui| {
                for (idx, item) in report.checks.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(4.0);
                    }

                    let (badge_str, badge_color) = match item.status {
                        ComplianceStatus::Compliant => ("[PASS]", palette.success_fg),
                        ComplianceStatus::Warning => ("[WARN]", palette.warning_fg),
                        ComplianceStatus::NonCompliant => ("[FAIL]", palette.danger_fg),
                        ComplianceStatus::Unknown => ("[UNKN]", palette.text_muted),
                    };

                    let check_title = match item.id.as_str() {
                        "secure_boot" => {
                            tr_text(lang, "الإقلاع الآمن (SecureBoot)", "UEFI SecureBoot")
                        }
                        "testsigning" => {
                            tr_text(lang, "وضع توقيع الاختبار (Testsigning)", "Testsigning Mode")
                        }
                        "dse_integrity" => tr_text(
                            lang,
                            "فرض توقيع التعريفات (DSE)",
                            "Driver Signature Enforcement (DSE)",
                        ),
                        "kernel_dma" => tr_text(
                            lang,
                            "حماية الذاكرة المباشرة (Kernel DMA)",
                            "Kernel DMA Protection",
                        ),
                        "core_isolation_hvci" => tr_text(
                            lang,
                            "عزل النواة (HVCI / VBS)",
                            "Hypervisor-Protected Code Integrity (HVCI)",
                        ),
                        _ => LocalizedText::shaped(&item.name),
                    };

                    let current_value_text =
                        if lang == AppLang::Arabic && !item.current_value_ar.is_empty() {
                            LocalizedText::shaped(&item.current_value_ar)
                        } else {
                            LocalizedText::plain(&item.current_value)
                        };

                    if ui.available_width().min(ui.clip_rect().width()) < 720.0 {
                        ui.horizontal_wrapped(|ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(badge_str)
                                        .monospace()
                                        .strong()
                                        .color(badge_color),
                                )
                                .extend(),
                            );
                            localized_strong(ui, &check_title);
                        });
                        localized_label_styled(ui, &current_value_text, false, |rt| {
                            rt.small().monospace().color(badge_color)
                        });
                    } else {
                        let rtl = lang.is_rtl();
                        layout::horizontal_dir(ui, rtl, |ui| {
                            ui.colored_label(
                                badge_color,
                                egui::RichText::new(badge_str).monospace().strong(),
                            );
                            localized_strong(ui, &check_title);

                            layout::trailing_controls_row(ui, rtl, |ui| {
                                localized_label_styled(ui, &current_value_text, false, |rt| {
                                    rt.small().monospace().color(badge_color)
                                });
                            });
                        });
                    }

                    inline_requirement_note(
                        ui,
                        &palette,
                        lang,
                        &item.requirement_ar,
                        &item.requirement,
                    );

                    localized_wrapped_label_styled(
                        ui,
                        raw_text(lang, &item.details_ar, &item.details_en),
                        |rt| rt.small().color(palette.text_muted),
                    );
                }
            });

            ui.add_space(6.0);
            let summary_color = if report.is_fully_compliant {
                palette.success_fg
            } else if report.is_safe_to_play {
                palette.warning_fg
            } else {
                palette.danger_fg
            };
            localized_wrapped_label_styled(
                ui,
                raw_text(lang, &report.summary_ar, &report.summary_en),
                |rt| rt.small().color(summary_color),
            );
        });
        ui.add_space(8.0);

        if refresh_clicked {
            self.start_anticheat_audit(ui.ctx(), true);
        }
    }

    fn render_auto_boost_daemon_widget(&mut self, ui: &mut egui::Ui) {
        let is_running = self.daemon.is_running();
        let is_stopping = self.daemon_stopping;
        let snap = self.daemon.snapshot();
        let (ws_mb, priv_mb) = self.process_memory_mb;
        let monitored_count = self.daemon.config.known_games.len();
        let palette = self.palette();
        let mut toggle_clicked = false;

        panel_card_frame(ui, &palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let title = self.tr_fmt(
                "محسن الألعاب التلقائي بالخلفية (Auto-Boost Daemon)",
                "Auto-Boost Background Optimizer",
            );
            let (btn_icon, btn_label, btn_color) = if is_stopping {
                (
                    VectorIcon::Clock,
                    self.tr_fmt("جارٍ الإيقاف...", "Stopping..."),
                    palette.warning_fg,
                )
            } else if is_running {
                (
                    VectorIcon::Stop,
                    self.tr_fmt("إيقاف واستعادة الحالة", "Stop & Restore"),
                    palette.danger_fg,
                )
            } else {
                (
                    VectorIcon::Play,
                    self.tr_fmt("تشغيل المحسّن التلقائي", "Start Auto-Boost"),
                    palette.success_fg,
                )
            };
            let (state_badge, state_color) = if is_running {
                (
                    self.tr_fmt("[RUNNING - نشط]", "[RUNNING]"),
                    palette.success_fg,
                )
            } else {
                (
                    self.tr_fmt("[STOPPED - متوقف]", "[STOPPED]"),
                    palette.text_muted,
                )
            };

            let can_toggle_daemon = !is_stopping && !self.is_busy;

            if ui.available_width() < 640.0 {
                localized_label_with_icon_styled(
                    ui,
                    VectorIcon::Bolt,
                    self.lang.is_rtl(),
                    15.0,
                    palette.info_fg,
                    &title,
                    true,
                    |rt| rt.strong(),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    localized_label_styled(ui, &state_badge, false, |rt| {
                        rt.color(state_color).monospace().strong()
                    });
                    if localized_button_with_icon_styled(
                        ui,
                        btn_icon,
                        self.lang.is_rtl(),
                        &btn_label,
                        can_toggle_daemon,
                        |rt| rt.color(btn_color).strong(),
                    )
                    .clicked()
                    {
                        toggle_clicked = true;
                    }
                });
            } else {
                layout::split_header_row(
                    ui,
                    "auto_boost_header_row",
                    self.lang.is_rtl(),
                    |ui| {
                        localized_label_with_icon_styled(
                            ui,
                            VectorIcon::Bolt,
                            self.lang.is_rtl(),
                            15.0,
                            palette.info_fg,
                            &title,
                            false,
                            |rt| rt.strong(),
                        );
                    },
                    |ui| {
                        localized_label_styled(ui, &state_badge, false, |rt| {
                            rt.color(state_color).monospace().strong()
                        });
                        if localized_button_with_icon_styled(
                            ui,
                            btn_icon,
                            self.lang.is_rtl(),
                            &btn_label,
                            can_toggle_daemon,
                            |rt| rt.color(btn_color).strong(),
                        )
                        .clicked()
                        {
                            toggle_clicked = true;
                        }
                    },
                );
            }

            ui.add_space(6.0);
            // A nested icon+label is indivisible to horizontal_wrapped. Keep its
            // preferred width from widening the entire scrolling content column.
            let compact_metrics = ui.available_width().min(ui.clip_rect().width()) < 720.0;
            let rtl = self.lang.is_rtl();
            let render_metric = |ui: &mut egui::Ui, icon, color, text: &LocalizedText| {
                if compact_metrics {
                    layout::horizontal_dir(ui, rtl, |ui| {
                        inline_icon(ui, icon, 12.0, color);
                        localized_wrapped_label_styled(ui, text.logical(), |rt| {
                            rt.small().color(color)
                        });
                    });
                } else {
                    localized_label_with_icon_styled(
                        ui,
                        icon,
                        rtl,
                        12.0,
                        color,
                        text,
                        false,
                        |rt| rt.small().color(color),
                    );
                }
            };
            let render_metrics = |ui: &mut egui::Ui| {
                let ram_text = self.tr_lazy(
                    || format!("الذاكرة: {:.1} MB WS | {:.1} MB Private", ws_mb, priv_mb),
                    || {
                        format!(
                            "RAM Footprint: {:.1} MB WS | {:.1} MB Private",
                            ws_mb, priv_mb
                        )
                    },
                );
                render_metric(ui, VectorIcon::Cpu, palette.text_muted, &ram_text);
                if !compact_metrics {
                    ui.add(egui::Label::new(" | ").extend());
                }

                let games_text = self.tr_lazy(
                    || format!("ألعاب مراقبة: {}", monitored_count),
                    || format!("Monitored: {} titles", monitored_count),
                );
                render_metric(ui, VectorIcon::Gamepad, palette.text_muted, &games_text);
                if !compact_metrics {
                    ui.add(egui::Label::new(" | ").extend());
                }

                let timer_res_ms = self.daemon.config.timer_resolution_ms;
                let (timer_text, timer_color) = if snap.timer_locked {
                    (
                        self.tr_lazy(
                            || format!("المؤقت: {:.2}ms (مثبت)", timer_res_ms),
                            || format!("Timer: {:.2}ms (LOCKED)", timer_res_ms),
                        ),
                        palette.success_fg,
                    )
                } else {
                    (
                        self.tr_fmt("المؤقت: افتراضي", "Timer: Default"),
                        palette.text_muted,
                    )
                };
                render_metric(ui, VectorIcon::Clock, timer_color, &timer_text);
                if !compact_metrics {
                    ui.add(egui::Label::new(" | ").extend());
                }

                let cycles = snap.cycles_completed;
                let cycles_text = self.tr_lazy(
                    || format!("الدورات: {}", cycles),
                    || format!("Cycles: {}", cycles),
                );
                render_metric(ui, VectorIcon::Refresh, palette.text_muted, &cycles_text);
            };
            if compact_metrics {
                ui.vertical(render_metrics);
            } else {
                ui.horizontal_wrapped(render_metrics);
            }

            ui.add_space(4.0);
            ui.add_enabled_ui(!is_running && !is_stopping, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let prio_label =
                        self.tr_fmt("رفع أولوية اللعبة (High)", "Boost Game Priority (High)");
                    localized_checkbox(ui, &mut self.daemon.config.boost_priority, &prio_label);

                    let trim_label = self.tr_fmt("تحرير ذاكرة الخلفية", "Trim Background RAM");
                    localized_checkbox(ui, &mut self.daemon.config.trim_working_sets, &trim_label);

                    let timer_label = self.tr_fmt("تثبيت المؤقت (0.5ms)", "Lock 0.5ms Timer");
                    localized_checkbox(
                        ui,
                        &mut self.daemon.config.lock_timer_resolution,
                        &timer_label,
                    );
                });
            });

            if !snap.active_games.is_empty() {
                ui.add_space(4.0);
                let active_list = snap.active_games.join(", ");
                ui.horizontal_wrapped(|ui| {
                    let prefix = self.tr_fmt("ألعاب معززة حالياً:", "Active Boosted Games:");
                    localized_label_with_icon_styled(
                        ui,
                        VectorIcon::Rocket,
                        self.lang.is_rtl(),
                        12.0,
                        palette.success_fg,
                        &prefix,
                        false,
                        |rt| rt.small().strong().color(palette.success_fg),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(active_list)
                                .small()
                                .monospace()
                                .color(palette.success_fg),
                        )
                        .wrap(),
                    );
                });
            }

            if let (Some(ar_ev), Some(en_ev)) = (&snap.last_event_ar, &snap.last_event_en) {
                ui.add_space(4.0);
                localized_wrapped_label_styled(ui, raw_text(self.lang, ar_ev, en_ev), |rt| {
                    rt.small().color(palette.text_muted)
                });
            }
        });
        ui.add_space(8.0);

        if toggle_clicked {
            if is_running {
                self.stop_daemon_async(ui.ctx());
            } else {
                match self.daemon.start(Some(ui.ctx().clone())) {
                    Ok(()) => {
                        self.set_status(
                            "تم تشغيل المحسّن التلقائي في الخلفية بنجاح.",
                            "Auto-Boost background optimizer started successfully.",
                            false,
                        );
                    }
                    Err(err) => {
                        self.set_status(
                            format!("فشل تشغيل المحسّن التلقائي: {}", err),
                            format!("Failed to start Auto-Boost daemon: {}", err),
                            true,
                        );
                    }
                }
            }
        }
    }

    fn render_dpc_widget(&mut self, ui: &mut egui::Ui) {
        let mut run_clicked = false;
        let can_run = !self.is_busy;
        let dpc_running =
            self.is_busy && self.active_bg_task == Some(ActiveBackgroundTask::DpcTest);
        let lang = self.lang;
        let palette = self.palette();

        panel_card_frame(ui, &palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let title = tr_text(
                lang,
                "فحص استجابة النظام وتأخير النواة (DPC Latency Monitor)",
                "System Responsiveness & DPC Latency Monitor",
            );
            let btn_text = tr_text(lang, "بدء القياس الآن", "Run Test Now");

            if ui.available_width() < 600.0 {
                localized_label_with_icon_styled(
                    ui,
                    VectorIcon::Bolt,
                    lang.is_rtl(),
                    15.0,
                    palette.info_fg,
                    &title,
                    true,
                    |rt| rt.strong(),
                );
                ui.add_space(4.0);
                if localized_button_with_icon_styled(
                    ui,
                    VectorIcon::Bolt,
                    lang.is_rtl(),
                    &btn_text,
                    can_run,
                    |rt| rt.color(palette.info_fg),
                )
                .clicked()
                {
                    run_clicked = true;
                }
            } else {
                layout::split_header_row(
                    ui,
                    "dpc_latency_header_row",
                    lang.is_rtl(),
                    |ui| {
                        localized_label_with_icon_styled(
                            ui,
                            VectorIcon::Bolt,
                            lang.is_rtl(),
                            15.0,
                            palette.info_fg,
                            &title,
                            false,
                            |rt| rt.strong(),
                        );
                    },
                    |ui| {
                        if localized_button_with_icon_styled(
                            ui,
                            VectorIcon::Bolt,
                            lang.is_rtl(),
                            &btn_text,
                            can_run,
                            |rt| rt.color(palette.info_fg),
                        )
                        .clicked()
                        {
                            run_clicked = true;
                        }
                    },
                );
            }

            if dpc_running {
                ui.add_space(6.0);
                render_inline_loading_row(
                    ui,
                    &palette,
                    lang,
                    "جارٍ قياس استجابة النظام وتأخير النواة...",
                    "Measuring system responsiveness and DPC latency...",
                );
            }

            if let Some(report) = &self.dpc_report {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let score_color = if report.responsiveness_score >= 85 {
                        palette.success_fg
                    } else if report.responsiveness_score >= 65 {
                        palette.warning_fg
                    } else {
                        palette.danger_fg
                    };

                    let score_text = tr_text_lazy(
                        lang,
                        || {
                            format!(
                                "التقييم: {}/100 ({})",
                                report.responsiveness_score,
                                latency_rating_text(AppLang::Arabic, &report.rating)
                            )
                        },
                        || {
                            format!(
                                "Score: {}/100 ({})",
                                report.responsiveness_score,
                                latency_rating_text(AppLang::English, &report.rating)
                            )
                        },
                    );
                    localized_colored_label(ui, score_color, &score_text);

                    ui.add(egui::Label::new(" | ").extend());

                    let max_text = tr_text_lazy(
                        lang,
                        || format!("أقصى ارتفاع: {:.1} µs", report.max_latency_us),
                        || format!("Max Spike: {:.1} µs", report.max_latency_us),
                    );
                    localized_label(ui, &max_text);

                    ui.add(egui::Label::new(" | ").extend());

                    let avg_text = tr_text_lazy(
                        lang,
                        || format!("المتوسط: {:.1} µs", report.avg_latency_us),
                        || format!("Avg: {:.1} µs", report.avg_latency_us),
                    );
                    localized_label(ui, &avg_text);
                });

                localized_wrapped_label_styled(
                    ui,
                    raw_text(lang, &report.message_ar, &report.message_en),
                    |rt| rt.small().color(palette.text_muted),
                );
            }
        });
        ui.add_space(8.0);

        if run_clicked {
            self.start_dpc_test(ui.ctx());
        }
    }

    fn render_dns_bench_widget(&mut self, ui: &mut egui::Ui) {
        let mut bench_clicked = false;
        let can_bench = !self.is_busy;
        let dns_running =
            self.is_busy && self.active_bg_task == Some(ActiveBackgroundTask::DnsBenchmark);
        let lang = self.lang;
        let palette = self.palette();

        panel_card_frame(ui, &palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let dns_max_chars = ((ui.available_width() - 24.0) / 10.5).max(18.0) as usize;
            let title = tr_text_wrapped(
                lang,
                "اختبار سرعة استجابة سيرفرات DNS (DNS Latency Benchmark)",
                "DNS Latency & Ping Benchmark",
                dns_max_chars,
            );
            let btn_text = tr_text(lang, "فحص واختيار الأسرع", "Benchmark All DNS");

            if ui.available_width() < 620.0 {
                localized_label_with_icon_styled(
                    ui,
                    VectorIcon::Globe,
                    lang.is_rtl(),
                    15.0,
                    palette.info_fg,
                    &title,
                    true,
                    |rt| rt.strong(),
                );
                ui.add_space(4.0);
                if localized_button_with_icon_styled(
                    ui,
                    VectorIcon::Globe,
                    lang.is_rtl(),
                    &btn_text,
                    can_bench,
                    |rt| rt.color(palette.info_fg),
                )
                .clicked()
                {
                    bench_clicked = true;
                }
            } else {
                layout::split_header_row(
                    ui,
                    "dns_bench_header_row",
                    lang.is_rtl(),
                    |ui| {
                        localized_label_with_icon_styled(
                            ui,
                            VectorIcon::Globe,
                            lang.is_rtl(),
                            15.0,
                            palette.info_fg,
                            &title,
                            false,
                            |rt| rt.strong(),
                        );
                    },
                    |ui| {
                        if localized_button_with_icon_styled(
                            ui,
                            VectorIcon::Globe,
                            lang.is_rtl(),
                            &btn_text,
                            can_bench,
                            |rt| rt.color(palette.info_fg),
                        )
                        .clicked()
                        {
                            bench_clicked = true;
                        }
                    },
                );
            }

            if dns_running {
                ui.add_space(6.0);
                render_inline_loading_row(
                    ui,
                    &palette,
                    lang,
                    "جارٍ اختبار سرعة استجابة سيرفرات DNS...",
                    "Benchmarking DNS servers...",
                );
            }

            if let Some(bench) = &self.dns_benchmarks {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for (i, r) in bench.iter().enumerate() {
                        let is_fastest = i == 0 && r.reachable;
                        let badge_color = if is_fastest {
                            palette.success_fg
                        } else if r.reachable {
                            palette.info_fg
                        } else {
                            palette.danger_fg
                        };

                        let dns_label = match r.ping_ms {
                            Some(ms) if is_fastest => tr_text_lazy(
                                lang,
                                || format!("{}: {:.1} ms ★ [الأسرع]", r.name, ms),
                                || format!("{}: {:.1} ms ★ [Fastest]", r.name, ms),
                            ),
                            Some(ms) => LocalizedText::plain(format!("{}: {:.1} ms", r.name, ms)),
                            None => tr_text_lazy(
                                lang,
                                || format!("{}: غير متصل", r.name),
                                || format!("{}: Offline", r.name),
                            ),
                        };
                        localized_label_styled(ui, &dns_label, false, |rt| {
                            if is_fastest {
                                rt.strong().color(badge_color)
                            } else {
                                rt.color(badge_color)
                            }
                        });
                        ui.add_space(6.0);
                    }
                });
            }
        });
        ui.add_space(8.0);

        if bench_clicked {
            self.start_dns_benchmark(ui.ctx());
        }
    }

    #[cfg(test)]
    const LIVE_BADGE_BG_ALPHA: u8 = 36;

    fn format_live_badge(
        lang: AppLang,
        palette: ThemePalette,
        state: Option<&TweakLiveState>,
        apply_block: Option<&(WriteBlockCause, String)>,
        probing: bool,
    ) -> (LocalizedText, egui::Color32) {
        if let Some((cause, _)) = apply_block {
            let lbl = tr_text_lazy(
                lang,
                || format!("محظور ({})", cause.short_label_ar()),
                || format!("Blocked ({})", cause.short_label_en()),
            );
            return (lbl, palette.danger_fg);
        }

        let Some(st) = state else {
            let lbl = if probing {
                tr_text(lang, "جارٍ الفحص...", "Scanning...")
            } else {
                tr_text(lang, "غير مفحوص", "Not Scanned")
            };
            return (lbl, palette.text_muted);
        };

        let scope = st.scope.as_label();
        match st.status {
            TweakLiveStatus::Active => (
                tr_text_lazy(
                    lang,
                    || format!("نشط ({})", scope),
                    || format!("Active ({})", scope),
                ),
                palette.success_fg,
            ),
            TweakLiveStatus::Partial => (
                tr_text_lazy(
                    lang,
                    || format!("جزئي ({}/{})", st.matched_checks, st.total_checks),
                    || format!("Partial ({}/{} keys)", st.matched_checks, st.total_checks),
                ),
                palette.warning_fg,
            ),
            TweakLiveStatus::Inactive => (
                tr_text_lazy(
                    lang,
                    || format!("غير نشط ({})", scope),
                    || format!("Inactive ({})", scope),
                ),
                palette.text_muted,
            ),
            TweakLiveStatus::ActionOnly => {
                (tr_text(lang, "إجراء فوري", "Action Only"), palette.info_fg)
            }
            TweakLiveStatus::Blocked => {
                let cause = st
                    .block_cause
                    .unwrap_or(WriteBlockCause::InsufficientPrivileges);
                (
                    tr_text_lazy(
                        lang,
                        || format!("محظور ({})", cause.short_label_ar()),
                        || format!("Blocked ({})", cause.short_label_en()),
                    ),
                    palette.danger_fg,
                )
            }
            TweakLiveStatus::Error => (tr_text(lang, "خطأ فحص", "Probe Error"), palette.danger_fg),
        }
    }

    fn render_badge_pill(
        ui: &mut egui::Ui,
        label: &LocalizedText,
        fg: egui::Color32,
        bg: egui::Color32,
    ) {
        egui::Frame::none()
            .fill(bg)
            .rounding(egui::Rounding::same(10.0))
            .inner_margin(egui::Margin::symmetric(7.0, 2.0))
            .show(ui, |ui| {
                localized_label_styled(ui, label, false, |rt| rt.small().strong().color(fg));
            });
    }

    fn risk_tier_badge(&self, tier: RiskTier) -> (LocalizedText, egui::Color32, egui::Color32) {
        let palette = self.palette();
        match tier {
            RiskTier::Safe => (
                self.tr_fmt("[آمن]", "[Safe]"),
                palette.success_fg,
                ThemePalette::tint(palette.success_fg, 36),
            ),
            RiskTier::Caution => (
                self.tr_fmt("[حذر]", "[Caution]"),
                palette.warning_fg,
                ThemePalette::tint(palette.warning_fg, 36),
            ),
            RiskTier::Advanced => (
                self.tr_fmt("[متقدم]", "[Advanced]"),
                palette.danger_fg,
                ThemePalette::tint(palette.danger_fg, 40),
            ),
        }
    }

    fn render_tweak_card(
        &mut self,
        ui: &mut egui::Ui,
        def: &win_tweak_core::catalog::TweakDefinition,
    ) {
        let is_unsupported = Self::is_retired_key(def.key);
        let mut checked = if is_unsupported {
            false
        } else {
            self.selected_keys.contains(def.key)
        };

        let lang = self.lang;
        let palette = self.palette();
        let live_state = self.live_states.get(def.key);
        let apply_block = self.last_apply_blocks.get(def.key);
        let (live_badge, live_color) = Self::format_live_badge(
            lang,
            palette,
            live_state,
            apply_block,
            self.live_state_probing,
        );

        let raw_title = raw_text(lang, def.name_ar, def.name_en);
        let raw_desc = raw_text(lang, def.description_ar, def.description_en);
        let raw_advisory = match lang {
            AppLang::Arabic => def.advisory_ar,
            AppLang::English => def.advisory_en,
        };

        let queued_label = checked.then(|| self.tr_fmt("[محدد للتطبيق]", "[Queued]"));
        let (risk_label, risk_fg, _) = self.risk_tier_badge(def.risk_tier);
        let restart_label = def
            .requires_restart
            .then(|| self.tr_fmt("[إعادة تشغيل]", "[Restart]"));
        let unsupp_label = is_unsupported.then(|| self.tr_fmt("[غير متاح]", "[Unsupported]"));
        let rev_label = if !def.reversible {
            self.tr_fmt("[غير قابل للتراجع]", "[Irreversible]")
        } else {
            self.tr_fmt("[قابل للتراجع]", "[Reversible]")
        };
        let gui_label = def
            .gui_only
            .then(|| self.tr_fmt("[واجهة فقط]", "[GUI Only]"));

        let blocked_banner_detail: Option<&str> = if let Some((_, msg)) = apply_block {
            Some(msg.as_str())
        } else if let Some(st) = live_state {
            if st.status == TweakLiveStatus::Blocked {
                st.detail.as_deref()
            } else {
                None
            }
        } else {
            None
        };

        let mut selection_toggled: Option<bool> = None;

        let card_state = if apply_block.is_some()
            || matches!(
                live_state.map(|s| s.status),
                Some(TweakLiveStatus::Blocked | TweakLiveStatus::Error)
            ) {
            CardVisualState::Blocked
        } else if checked {
            CardVisualState::Queued
        } else if matches!(live_state.map(|s| s.status), Some(TweakLiveStatus::Active)) {
            CardVisualState::Active
        } else {
            CardVisualState::Idle
        };

        let badge_bg = |fg| palette.card_badge_fill(card_state, fg);

        a11y::tweak_card_group(
            ui,
            ("a11y_tweak_card", def.key),
            raw_title,
            &palette,
            card_state,
            |ui| {
                let max_chars = ((ui.available_width() - 48.0) / 8.0).max(16.0) as usize;
                let title = if lang == AppLang::Arabic {
                    LocalizedText::shaped_wrapped(def.name_ar, max_chars)
                } else {
                    LocalizedText::new(wrap_plain_words(def.name_en, max_chars), def.name_en)
                };

                let rtl = lang.is_rtl();
                // Row 1: Checkbox + Title (full card width to avoid overlap/clipping at narrow widths)
                layout::horizontal_dir(ui, rtl, |ui| {
                    let build_accessible_description = || {
                        let mut desc = String::with_capacity(raw_desc.len() + 80);
                        desc.push_str(live_badge.logical());
                        if let Some(ref lbl) = queued_label {
                            desc.push(' ');
                            desc.push_str(lbl.logical());
                        }
                        desc.push(' ');
                        desc.push_str(risk_label.logical());
                        if let Some(ref lbl) = restart_label {
                            desc.push(' ');
                            desc.push_str(lbl.logical());
                        }
                        if let Some(ref lbl) = unsupp_label {
                            desc.push(' ');
                            desc.push_str(lbl.logical());
                        }
                        desc.push(' ');
                        desc.push_str(rev_label.logical());
                        if let Some(ref lbl) = gui_label {
                            desc.push(' ');
                            desc.push_str(lbl.logical());
                        }
                        desc.push_str(" — ");
                        desc.push_str(raw_desc);
                        if let Some(st) = live_state {
                            let probe_word = if lang == AppLang::Arabic {
                                "الفحص"
                            } else {
                                "Probe"
                            };
                            desc.push_str(&format!(
                                " — {} {}/{} ({})",
                                probe_word,
                                st.matched_checks,
                                st.total_checks,
                                st.scope.as_label()
                            ));
                            if let Some(detail) = st.detail.as_deref().map(str::trim) {
                                if !detail.is_empty() {
                                    desc.push_str(": ");
                                    desc.push_str(detail);
                                }
                            }
                        }
                        if let Some(adv) = raw_advisory {
                            desc.push_str(" — ");
                            desc.push_str(adv);
                        }
                        desc
                    };
                    if is_unsupported {
                        localized_checkbox_with_lazy_description(
                            ui,
                            false,
                            &mut checked,
                            &title,
                            build_accessible_description,
                        );
                    } else if localized_checkbox_with_lazy_description(
                        ui,
                        true,
                        &mut checked,
                        &title,
                        build_accessible_description,
                    )
                    .changed()
                    {
                        selection_toggled = Some(checked);
                    }
                });

                // Row 2: Indented badge strip + wrapped localized description + optional inline advisory, disabled, & blocked callouts
                ui.add_space(3.0);
                egui::Frame::none()
                    .inner_margin(layout::start_indent_margin(22.0, rtl))
                .show(ui, |ui| {
                    let mut probe_expanded = false;
                    layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        ui.spacing_mut().item_spacing.y = 3.0;

                        let live_bg = badge_bg(live_color);
                        if let Some(st) = live_state {
                            let is_expanded = self.expanded_probe_keys.contains(def.key);
                            let chevron = if is_expanded { "▾" } else { "▸" };
                            let pill_visual = tr_text_lazy(
                                lang,
                                || format!("{} {}", chevron, live_badge.logical()),
                                || format!("{} {}", chevron, live_badge.logical()),
                            );
                            let toggle_resp = ui.add(
                                egui::Button::new(
                                    egui::RichText::new(pill_visual.visual())
                                        .small()
                                        .strong()
                                        .monospace()
                                        .color(live_color),
                                )
                                .fill(live_bg)
                                .rounding(egui::Rounding::same(10.0))
                                .min_size(MIN_TARGET_SIZE),
                            );
                            let mut next_expanded = is_expanded;
                            if toggle_resp.clicked() {
                                next_expanded = !is_expanded;
                                if next_expanded {
                                    self.expanded_probe_keys.insert(def.key.to_owned());
                                } else {
                                    self.expanded_probe_keys.remove(def.key);
                                }
                            }
                            let btn_accessible_name = if lang == AppLang::Arabic {
                                let state_word = if next_expanded { "موسّع" } else { "مطوي" };
                                format!(
                                    "{} — تفاصيل الفحص ({}/{}) — {}",
                                    live_badge.logical(),
                                    st.matched_checks,
                                    st.total_checks,
                                    state_word
                                )
                            } else {
                                let state_word = if next_expanded {
                                    "Expanded"
                                } else {
                                    "Collapsed"
                                };
                                format!(
                                    "{} — Probe details ({}/{}) — {}",
                                    live_badge.logical(),
                                    st.matched_checks,
                                    st.total_checks,
                                    state_word
                                )
                            };
                            toggle_resp.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    ui.is_enabled(),
                                    &btn_accessible_name,
                                )
                            });
                            ui.ctx().accesskit_node_builder(toggle_resp.id, |builder| {
                                builder.set_name(btn_accessible_name.clone());
                                builder.set_expanded(next_expanded);
                            });
                            if !next_expanded {
                                toggle_resp.on_hover_ui(|ui| {
                                    let hdr = tr_text_lazy(
                                        lang,
                                        || {
                                            format!(
                                                "تفاصيل الفحص ({} | {}/{})",
                                                st.scope.as_label(),
                                                st.matched_checks,
                                                st.total_checks
                                            )
                                        },
                                        || {
                                            format!(
                                                "Live Probe Details ({} | {}/{})",
                                                st.scope.as_label(),
                                                st.matched_checks,
                                                st.total_checks
                                            )
                                        },
                                    );
                                    localized_strong(ui, &hdr);
                                    if let Some(ref detail) = st.detail {
                                        let d = tr_text(lang, detail, detail);
                                        localized_wrapped_label(ui, &d);
                                    }
                                    for entry in &st.entries {
                                        let mark = if entry.matched { "✓" } else { "✗" };
                                        let line = tr_text_lazy(
                                            lang,
                                            || {
                                                let cur = entry
                                                    .current
                                                    .as_deref()
                                                    .unwrap_or("<غير موجود>");
                                                format!(
                                                    "{} [{}] {} = {} (المستهدف: {})",
                                                    mark,
                                                    entry.scope,
                                                    entry.target,
                                                    cur,
                                                    entry.expected
                                                )
                                            },
                                            || {
                                                let cur =
                                                    entry.current.as_deref().unwrap_or("<missing>");
                                                format!(
                                                    "{} [{}] {} = {} (target: {})",
                                                    mark,
                                                    entry.scope,
                                                    entry.target,
                                                    cur,
                                                    entry.expected
                                                )
                                            },
                                        );
                                        let color = if entry.matched {
                                            palette.success_fg
                                        } else {
                                            palette.warning_fg
                                        };
                                        localized_label_styled(ui, &line, true, |rt| {
                                            rt.monospace().small().color(color)
                                        });
                                    }
                                });
                            }
                            probe_expanded = next_expanded;
                        } else {
                            egui::Frame::none()
                                .fill(live_bg)
                                .rounding(egui::Rounding::same(10.0))
                                .inner_margin(egui::Margin::symmetric(7.0, 2.0))
                                .show(ui, |ui| {
                                    localized_label_styled(ui, &live_badge, false, |rt| {
                                        rt.small().strong().monospace().color(live_color)
                                    })
                                });
                        }

                        if checked {
                            if let Some(ref queued_label) = queued_label {
                                Self::render_badge_pill(
                                    ui,
                                    queued_label,
                                    palette.info_fg,
                                    badge_bg(palette.info_fg),
                                );
                            } else {
                                let freshly_queued = tr_text(lang, "[محدد للتطبيق]", "[Queued]");
                                Self::render_badge_pill(
                                    ui,
                                    &freshly_queued,
                                    palette.info_fg,
                                    badge_bg(palette.info_fg),
                                );
                            }
                        }

                        Self::render_badge_pill(ui, &risk_label, risk_fg, badge_bg(risk_fg));

                        if let Some(ref restart_label) = restart_label {
                            Self::render_badge_pill(
                                ui,
                                restart_label,
                                palette.info_fg,
                                badge_bg(palette.info_fg),
                            );
                        }

                        let (rev_fg, rev_bg) = if !def.reversible {
                            (
                                palette.warning_fg,
                                badge_bg(palette.warning_fg),
                            )
                        } else {
                            (
                                palette.success_fg,
                                badge_bg(palette.success_fg),
                            )
                        };
                        Self::render_badge_pill(ui, &rev_label, rev_fg, rev_bg);

                        if let Some(ref gui_label) = gui_label {
                            Self::render_badge_pill(
                                ui,
                                gui_label,
                                palette.info_fg,
                                badge_bg(palette.info_fg),
                            );
                        }

                        if let Some(ref unsupp_label) = unsupp_label {
                            Self::render_badge_pill(
                                ui,
                                unsupp_label,
                                palette.danger_fg,
                                badge_bg(palette.danger_fg),
                            );
                        }
                    });

                    ui.add_space(3.0);
                    localized_wrapped_label_styled(
                        ui,
                        raw_text(self.lang, def.description_ar, def.description_en),
                        |rt| rt.color(palette.text_muted),
                    );

                    if probe_expanded {
                        if let Some(st) = live_state {
                            ui.add_space(5.0);
                            sub_card_frame(&palette).show(ui, |ui| {
                                let hdr = tr_text_lazy(
                                    lang,
                                    || {
                                        format!(
                                            "تفاصيل الفحص ({} | {}/{})",
                                            st.scope.as_label(),
                                            st.matched_checks,
                                            st.total_checks
                                        )
                                    },
                                    || {
                                        format!(
                                            "Live Probe Details ({} | {}/{})",
                                            st.scope.as_label(),
                                            st.matched_checks,
                                            st.total_checks
                                        )
                                    },
                                );
                                localized_strong(ui, &hdr);
                                if let Some(ref detail) = st.detail {
                                    localized_wrapped_label_styled(ui, detail, |rt| {
                                        rt.small().color(palette.text_muted)
                                    });
                                }
                                for entry in &st.entries {
                                    let mark = if entry.matched { "✓" } else { "✗" };
                                    let cur = entry.current.as_deref().unwrap_or("<missing>");
                                    let line = format!(
                                        "{} [{}] {} = {} (target: {})",
                                        mark, entry.scope, entry.target, cur, entry.expected
                                    );
                                    let color = if entry.matched {
                                        palette.success_fg
                                    } else {
                                        palette.warning_fg
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(line)
                                                .monospace()
                                                .small()
                                                .color(color),
                                        )
                                        .wrap(),
                                    );
                                }
                            });
                        }
                    }

                    if is_unsupported {
                        ui.add_space(4.0);
                        disabled_reason_caption(
                            ui,
                            &palette,
                            self.lang,
                            "غير متاح حالياً لحماية استقرار برامج تشغيل العتاد وبطاقة الشاشة.",
                            "Currently unavailable to protect hardware and graphics driver stability.",
                        );
                    }

                    if def.advisory_ar.is_some() && def.advisory_en.is_some() {
                        if let Some(adv) = raw_advisory {
                            ui.add_space(5.0);
                            let adv_prefixed = format!("⚠ {}", adv);
                            egui::Frame::none()
                                .fill(ThemePalette::tint(palette.warning_fg, 28))
                                .stroke(egui::Stroke::new(
                                    1.0_f32,
                                    ThemePalette::tint(palette.warning_fg, 96),
                                ))
                                .rounding(egui::Rounding::same(6.0))
                                .inner_margin(egui::Margin::symmetric(8.0, 5.0))
                                .show(ui, |ui| {
                                    localized_wrapped_label_styled(ui, &adv_prefixed, |rt| {
                                        rt.small().color(palette.warning_fg)
                                    });
                                });
                        }
                    }

                    if let Some(detail) = blocked_banner_detail {
                        ui.add_space(5.0);
                        egui::Frame::none()
                            .fill(palette.danger_fill)
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                ThemePalette::tint(palette.danger_border, 120),
                            ))
                            .rounding(egui::Rounding::same(4.0))
                            .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                            .show(ui, |ui| {
                                let alert_text = format!("⚠ {}", detail);
                                localized_wrapped_label_styled(ui, &alert_text, |rt| {
                                    rt.small().monospace().color(palette.danger_fg)
                                });
                            });
                    }
                });
            },
        );

        if let Some(new_checked) = selection_toggled {
            if new_checked {
                self.select_key(def.key);
            } else {
                self.selected_keys.remove(def.key);
            }
        }

        ui.add_space(5.0);
    }

    fn render_snapshots_view(&mut self, ui: &mut egui::Ui) {
        if !self.background_workers_disabled && self.snapshots.is_none() && !self.snapshots_loading
        {
            self.start_snapshots_load(ui.ctx(), false);
        }

        let lang = self.lang;
        let palette = self.palette();
        let is_admin = self.is_admin;
        let can_mutate = is_admin && !self.is_busy && !self.daemon_stopping;
        let can_refresh = !self.is_busy && !self.snapshots_loading;
        let snapshots_loading = self.snapshots_loading;
        let is_loaded = self.snapshots.is_some();

        let mut refresh_clicked = false;
        let mut rp_clicked = false;
        let mut restore_all_clicked = false;
        let mut restore_snapshot_action: Option<(std::path::PathBuf, String, Vec<String>)> = None;
        let mut newly_selected_path: Option<std::path::PathBuf> = None;

        // Top Header: Title, Subtitle, Refresh & Restore Point actions
        let heading = raw_text(
            lang,
            "نظام اللقطات والاسترجاع الآمن (Snapshots & Rollback)",
            "Safe Snapshots & System Rollback",
        );
        let subtitle = raw_text(
            lang,
            "استعرض اللقطات المحفوظة للسجل والخدمات، أو استرجع تعديلات محددة بشكل انتقائي.",
            "Inspect recorded registry & service states, or selectively roll back applied tweaks.",
        );

        localized_wrapped_heading_styled(ui, heading, 2, |rt| rt.heading());
        ui.add_space(2.0);
        localized_wrapped_label_styled(ui, subtitle, |rt| rt.color(palette.text_muted));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let refresh_btn = tr_text(lang, "تحديث", "Refresh");
            if localized_button_with_icon_styled(
                ui,
                VectorIcon::Refresh,
                lang.is_rtl(),
                &refresh_btn,
                can_refresh,
                |rt| rt.color(palette.info_fg),
            )
            .clicked()
            {
                refresh_clicked = true;
            }

            let rp_btn_text = tr_text(
                lang,
                "إنشاء نقطة استعادة ويندوز",
                "Create System Restore Point",
            );
            if localized_button_with_icon_styled(
                ui,
                VectorIcon::Shield,
                lang.is_rtl(),
                &rp_btn_text,
                can_mutate,
                |rt| rt.color(palette.success_fg),
            )
            .clicked()
            {
                rp_clicked = true;
            }
        });

        ui.add_space(10.0);

        {
            let snaps: &[SnapshotSummary] = self.snapshots.as_deref().unwrap_or(&[]);
            let selected_path = self.selected_snapshot_path.as_deref();
            let selected_snap = selected_path
                .and_then(|p| snaps.iter().find(|s| s.path.as_path() == p))
                .or_else(|| snaps.first());
            let last_snapshot = self.last_snapshot.as_deref();
            let snapshot_checked_keys = &mut self.snapshot_checked_keys;

            let render_left_pane =
                |ui: &mut egui::Ui, newly_selected_path: &mut Option<std::path::PathBuf>| {
                    panel_card_frame(ui, &palette).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                    let count = snaps.len();
                    let list_title = tr_text_lazy(
                        lang,
                        || format!("اللقطات المحفوظة ({})", count),
                        || format!("Saved Snapshots ({})", count),
                    );
                    let newest_label = tr_text(lang, "الأحدث أولاً", "Newest first");

                    ui.horizontal_wrapped(|ui| {
                        localized_strong(ui, &list_title);
                        ui.add_space(6.0);
                        localized_label_styled(ui, &newest_label, false, |rt| {
                            rt.small().color(palette.text_muted)
                        });
                    });
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    if !is_loaded && snapshots_loading {
                        ui.horizontal_wrapped(|ui| {
                            ui.spinner();
                            let loading_txt = raw_text(
                                lang,
                                "جارٍ قراءة اللقطات المحفوظة...",
                                "Loading saved snapshots...",
                            );
                            localized_wrapped_label_styled(ui, loading_txt, |rt| {
                                rt.color(palette.text_muted)
                            });
                        });
                    } else if snaps.is_empty() {
                        let empty_txt = raw_text(
                            lang,
                            "لا توجد لقطات محفوظة على القرص بعد. قم بتطبيق أي تعديل لإنشاء لقطة استرجاع تلقائية.",
                            "No saved snapshots found on disk yet. Apply tweaks to create an automatic rollback snapshot.",
                        );
                        localized_wrapped_label_styled(ui, empty_txt, |rt| {
                            rt.color(palette.text_muted)
                        });
                        if let Some(last) = last_snapshot {
                            ui.add_space(6.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(last)
                                        .monospace()
                                        .small()
                                        .color(palette.info_fg),
                                )
                                .wrap(),
                            );
                        }
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("snapshots_timeline_scroll")
                            .max_height(380.0)
                            .show(ui, |ui| {
                                for (idx, snap) in snaps.iter().enumerate() {
                                    let is_selected = selected_snap
                                        .is_some_and(|sel| sel.path == snap.path);
                                    let card_fill = if is_selected {
                                        palette.hovered_bg
                                    } else {
                                        palette.inner_card_fill
                                    };
                                    let card_stroke = if is_selected {
                                        egui::Stroke::new(1.5_f32, palette.success_fg)
                                    } else {
                                        egui::Stroke::new(1.0_f32, palette.divider())
                                    };

                                    ui.push_id(idx, |ui| {
                                        egui::Frame::none()
                                            .fill(card_fill)
                                            .stroke(card_stroke)
                                            .rounding(egui::Rounding::same(6.0))
                                            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                let (badge_text, badge_color) =
                                                    snapshot_status_badge(lang, snap, &palette);
                                                let ts = format_snapshot_timestamp(
                                                    snap.created_at.as_deref(),
                                                );
                                                let active_count = snap.pending_keys.len();
                                                let total_count = snap.options.len();
                                                let count_label = if snap.is_corrupt() {
                                                    tr_text(lang, "ملف تالف", "Corrupt file")
                                                } else {
                                                    tr_text_lazy(
                                                        lang,
                                                        || {
                                                            format!(
                                                                "{} من {} نشط",
                                                                active_count, total_count
                                                            )
                                                        },
                                                        || {
                                                            format!(
                                                                "{} of {} tweaks active",
                                                                active_count, total_count
                                                            )
                                                        },
                                                    )
                                                };
                                                let snap_desc = format!(
                                                    "{} — {} — {}",
                                                    badge_text.logical(),
                                                    ts,
                                                    count_label.logical()
                                                );

                                                ui.horizontal_wrapped(|ui| {
                                                    let file_label =
                                                        LocalizedText::plain(&snap.filename);
                                                    let sel_resp = localized_selectable_label(
                                                        ui,
                                                        is_selected,
                                                        &file_label,
                                                    );
                                                    ui.ctx().accesskit_node_builder(
                                                        sel_resp.id,
                                                        |builder| {
                                                            builder.set_description(
                                                                snap_desc.clone(),
                                                            );
                                                        },
                                                    );
                                                    if sel_resp.clicked() {
                                                        *newly_selected_path =
                                                            Some(snap.path.clone());
                                                    }
                                                });

                                                ui.add_space(4.0);
                                                render_status_pill(ui, &badge_text, badge_color);
                                                ui.add_space(2.0);

                                                ui.horizontal_wrapped(|ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(&ts)
                                                                .monospace()
                                                                .small()
                                                                .color(palette.text_muted),
                                                        )
                                                        .extend(),
                                                    );
                                                    ui.add_space(6.0);
                                                    localized_label_styled(
                                                        ui,
                                                        &count_label,
                                                        false,
                                                        |rt| rt.small().color(palette.text_muted),
                                                    );
                                                });
                                            });
                                    });
                                    ui.add_space(6.0);
                                }
                            });
                    }
                });
                };

            let render_right_pane =
                |ui: &mut egui::Ui,
                 checked_keys: &mut HashSet<String>,
                 restore_snapshot_action: &mut Option<(
                    std::path::PathBuf,
                    String,
                    Vec<String>,
                )>,
                 restore_all_clicked: &mut bool| {
                    panel_card_frame(ui, &palette).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                if let Some(snap) = selected_snap {
                    let (badge_text, badge_color) = snapshot_status_badge(lang, snap, &palette);

                    // Detail Header
                    let rtl = lang.is_rtl();
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&snap.filename)
                                .monospace()
                                .strong()
                                .color(palette.info_fg),
                        )
                        .wrap(),
                    );
                    layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                        if snap.is_corrupt() {
                            render_status_pill(ui, &badge_text, badge_color);
                        } else {
                            let total_n = snap.options.len();
                            let entries_badge = tr_text_lazy(
                                lang,
                                || format!("{} عناصر", total_n),
                                || format!("{} Entries", total_n),
                            );
                            render_status_pill(ui, &entries_badge, palette.text_muted);
                        }
                    });
                    if snap.is_corrupt() {
                        let corrupt_sub = raw_text(
                            lang,
                            "تعذر تحليل ملف اللقطة — يمكنك استرجاع اللقطات السليمة الأخرى.",
                            "Snapshot file could not be parsed — other valid snapshots remain restorable.",
                        );
                        localized_wrapped_label_styled(ui, corrupt_sub, |rt| {
                            rt.small().color(palette.danger_fg)
                        });
                    } else {
                        let ver_str = snap
                            .version
                            .map(|v| format!("v{v}"))
                            .unwrap_or_else(|| "v?".to_string());
                        let active_n = snap.pending_keys.len();
                        let restored_n = snap.restored_keys.len();
                        let meta = match lang {
                            AppLang::Arabic => format!(
                                "مخطط {} · {} نشط · {} مسترجع", ver_str, active_n, restored_n
                            ),
                            AppLang::English => format!(
                                "Schema {} · {} Active · {} Restored", ver_str, active_n, restored_n
                            ),
                        };
                        localized_wrapped_label_styled(
                            ui,
                            &meta,
                            |rt| rt.small().color(palette.text_muted),
                        );
                    }

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    if snap.is_corrupt() {
                        sub_card_frame(&palette)
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                palette.danger_fg.gamma_multiply(0.5),
                            ))
                            .show(ui, |ui| {
                                let err_heading =
                                    tr_text(lang, "تفاصيل الخطأ:", "Read Error Details:");
                                localized_colored_label(ui, palette.danger_fg, &err_heading);
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(
                                            snap.error
                                                .as_deref()
                                                .unwrap_or("Unknown snapshot read error"),
                                        )
                                        .monospace()
                                        .small()
                                        .color(palette.danger_fg),
                                    )
                                    .wrap(),
                                );
                            });
                    } else {
                        if !snap.supports_selective_restore() {
                            sub_card_frame(&palette)
                                .stroke(egui::Stroke::new(
                                    1.0_f32,
                                    palette.warning_fg.gamma_multiply(0.5),
                                ))
                                .show(ui, |ui| {
                                    let legacy_notice = raw_text(
                                        lang,
                                        "لقطة قديمة (Schema v2): الاسترجاع الانتقائي غير مدعوم لهذا الإصدار. استخدم زر «استرجاع اللقطة بالكامل».",
                                        "Legacy Schema v2 snapshot: selective tweak rollback is disabled. Use Restore Full Snapshot instead.",
                                    );
                                    localized_wrapped_label_styled(ui, legacy_notice, |rt| {
                                        rt.small().color(palette.warning_fg)
                                    });
                                });
                            ui.add_space(6.0);
                        }

                        if snap.has_pending_ownerless {
                            let ownerless_notice = raw_text(
                                lang,
                                "تحتوي هذه اللقطة على تغييرات لا تُستعاد إلا باسترجاعها بالكامل.",
                                "This snapshot contains changes that can only be restored together.",
                            );
                            localized_wrapped_label_styled(ui, ownerless_notice, |rt| {
                                rt.color(palette.text_muted)
                            });
                        }
                        if snap.options.is_empty() && !snap.has_pending_ownerless {
                            let no_opts = raw_text(
                                lang,
                                "لا توجد تعديلات مسجلة داخل هذه اللقطة.",
                                "No tweak options recorded in this snapshot.",
                            );
                            localized_wrapped_label_styled(ui, no_opts, |rt| {
                                rt.color(palette.text_muted)
                            });
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("snapshot_detail_tweaks_scroll")
                                .max_height(290.0)
                                .show(ui, |ui| {
                                    for (idx, key) in snap.options.iter().enumerate() {
                                        let is_restored = snap.restored_keys.contains(key);
                                        let is_active = !is_restored;
                                        let checkbox_enabled = is_active
                                            && snap.supports_selective_restore()
                                            && can_mutate;

                                        let display_name = find_tweak(key).map(|def| {
                                            if lang == AppLang::Arabic {
                                                def.name_ar
                                            } else {
                                                def.name_en
                                            }
                                        });
                                        let row_text = match display_name {
                                            Some(name) => format!("{} ({})", name, key),
                                            None => key.clone(),
                                        };
                                        let row_label = if lang == AppLang::Arabic {
                                            LocalizedText::shaped(row_text)
                                        } else {
                                            LocalizedText::plain(row_text)
                                        };

                                        let mut checked =
                                            is_active && checked_keys.contains(key);

                                        ui.push_id((idx, key.as_str()), |ui| {
                                            layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                                                let cb_desc = if is_active {
                                                    if !snap.supports_selective_restore() {
                                                        raw_text(
                                                            lang,
                                                            "نشط — الاسترجاع الانتقائي غير مدعوم لهذا الإصدار",
                                                            "Active — selective rollback unsupported for legacy schema",
                                                        )
                                                    } else if !is_admin {
                                                        raw_text(
                                                            lang,
                                                            "نشط — يتطلب صلاحيات المسؤول للاسترجاع",
                                                            "Active — Administrator privileges required to restore",
                                                        )
                                                    } else if !can_mutate {
                                                        raw_text(
                                                            lang,
                                                            "نشط — عملية قيد التنفيذ، يرجى الانتظار حتى تكتمل",
                                                            "Active — operation in progress, wait until it finishes",
                                                        )
                                                    } else {
                                                        raw_text(
                                                            lang,
                                                            "نشط — جاهز للاسترجاع الانتقائي",
                                                            "Active — ready for selective rollback",
                                                        )
                                                    }
                                                } else {
                                                    raw_text(
                                                        lang,
                                                        "مسترجع بالفعل",
                                                        "Already restored",
                                                    )
                                                };
                                                let resp = localized_checkbox_with_description(
                                                    ui,
                                                    checkbox_enabled,
                                                    &mut checked,
                                                    &row_label,
                                                    Some(cb_desc),
                                                );
                                                if checkbox_enabled && resp.changed() {
                                                    if checked {
                                                        checked_keys.insert(key.clone());
                                                    } else {
                                                        checked_keys.remove(key);
                                                    }
                                                }

                                                if is_active {
                                                    let active_pill =
                                                        tr_text(lang, "نشط", "Active");
                                                    render_status_pill(
                                                        ui,
                                                        &active_pill,
                                                        palette.success_fg,
                                                    );
                                                } else {
                                                    let restored_pill =
                                                        tr_text(lang, "مسترجع", "Restored");
                                                    render_status_pill(
                                                        ui,
                                                        &restored_pill,
                                                        palette.text_muted,
                                                    );
                                                }
                                            });
                                        });
                                        ui.add_space(4.0);
                                    }
                                });
                        }
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // Footer Actions
                    let checked_count =
                        snap.pending_keys.iter().filter(|k| checked_keys.contains(*k)).count();
                    let can_restore_snapshot = can_mutate && !snapshots_loading;
                    let can_restore_selected = can_restore_snapshot
                        && snap.supports_selective_restore()
                        && checked_count > 0;
                    let can_restore_full = can_restore_snapshot && snap.can_restore_full();

                    layout::horizontal_wrapped_dir(ui, rtl, |ui| {
                        let restore_sel_text = tr_text_lazy(
                            lang,
                            || format!("استرجاع التعديلات المحددة ({})", checked_count),
                            || format!("Restore Selected Tweaks ({})", checked_count),
                        );
                        if localized_button_styled(
                            ui,
                            &restore_sel_text,
                            can_restore_selected,
                            |rt| rt.color(palette.success_fg).strong(),
                        )
                        .clicked()
                        {
                            *restore_snapshot_action = Some((
                                snap.path.clone(),
                                snap.filename.clone(),
                                snap.pending_keys
                                    .iter().filter(|k| checked_keys.contains(*k))
                                    .cloned().collect(),
                            ));
                        }

                        let restore_full_text = tr_text(
                            lang,
                            "استرجاع اللقطة بالكامل",
                            "Restore Full Snapshot",
                        );
                        if localized_button_styled(
                            ui,
                            &restore_full_text,
                            can_restore_full,
                            |rt| rt,
                        )
                        .clicked()
                        {
                            *restore_snapshot_action = Some((
                                snap.path.clone(),
                                snap.filename.clone(),
                                Vec::new(),
                            ));
                        }

                        let restore_all_text = tr_text(
                            lang,
                            "استرجاع جميع التعديلات المحفوظة الآن",
                            "Restore All Recorded Settings Now",
                        );
                        if localized_button_with_icon_styled(
                            ui,
                            VectorIcon::Rollback,
                            lang.is_rtl(),
                            &restore_all_text,
                            can_restore_snapshot,
                            |rt| rt,
                        )
                        .clicked()
                        {
                            *restore_all_clicked = true;
                        }
                    });
                } else {
                    let placeholder = raw_text(
                        lang,
                        "اختر لقطة من القائمة لعرض تفاصيل التعديلات واسترجاعها بشكل انتقائي.",
                        "Select a saved snapshot from the timeline to inspect tweaks and perform selective rollback.",
                    );
                    localized_wrapped_label_styled(ui, placeholder, |rt| {
                        rt.color(palette.text_muted)
                    });
                    ui.add_space(12.0);
                    let restore_all_text = tr_text(
                        lang,
                        "استرجاع جميع التعديلات المحفوظة الآن",
                        "Restore All Recorded Settings Now",
                    );
                    if localized_button_with_icon_styled(
                        ui,
                        VectorIcon::Rollback,
                        lang.is_rtl(),
                        &restore_all_text,
                        can_mutate && !snapshots_loading,
                        |rt| rt,
                    )
                    .clicked()
                    {
                        *restore_all_clicked = true;
                    }
                }
            });
                };

            let avail_w = ui.available_width();
            if avail_w >= 680.0 {
                let left_w = (avail_w * 0.38).clamp(240.0, 380.0);
                let right_w = (avail_w - left_w - 12.0).max(260.0);
                layout::master_detail_panes(
                    ui,
                    lang.is_rtl(),
                    left_w,
                    right_w,
                    8.0,
                    |ui| {
                        render_left_pane(ui, &mut newly_selected_path);
                    },
                    |ui| {
                        render_right_pane(
                            ui,
                            snapshot_checked_keys,
                            &mut restore_snapshot_action,
                            &mut restore_all_clicked,
                        );
                    },
                );
            } else {
                render_left_pane(ui, &mut newly_selected_path);
                ui.add_space(10.0);
                render_right_pane(
                    ui,
                    snapshot_checked_keys,
                    &mut restore_snapshot_action,
                    &mut restore_all_clicked,
                );
            }
        }

        if let Some(path) = newly_selected_path {
            if self.selected_snapshot_path.as_ref() != Some(&path) {
                self.selected_snapshot_path = Some(path);
                self.snapshot_checked_keys.clear();
            }
        }

        if refresh_clicked {
            self.start_snapshots_load(ui.ctx(), true);
        } else if let Some((path, filename, keys)) = restore_snapshot_action {
            let action = if keys.is_empty() {
                PendingConfirmAction::RestoreSnapshotFull { path, filename }
            } else {
                PendingConfirmAction::RestoreSnapshotSelected {
                    path,
                    filename,
                    keys,
                }
            };
            self.open_action_confirm(action);
        } else if restore_all_clicked {
            self.open_restore_confirm();
        } else if rp_clicked {
            self.start_restore_point(ui.ctx());
        }
    }

    fn render_startup_tab(&mut self, ui: &mut egui::Ui) {
        if !self.background_workers_disabled
            && self.startup_programs.is_none()
            && !self.startup_loading
        {
            self.start_startup_programs_load(ui.ctx(), false);
        }

        let lang = self.lang;
        let palette = self.palette();
        let is_admin = self.is_admin;
        let is_busy = self.is_busy;
        let startup_loading = self.startup_loading;
        let startup_toggling =
            is_busy && self.active_bg_task == Some(ActiveBackgroundTask::StartupToggle);
        let is_loaded = self.startup_programs.is_some();
        let mut selected_idx = self.startup_selected_idx;
        let mut reload = false;
        let mut toggle_target: Option<(StartupProgram, bool)> = None;

        {
            let progs = self.startup_programs.as_deref().unwrap_or(&[]);
            let total = progs.len();
            let enabled_count = progs.iter().filter(|p| p.enabled).count();
            let disabled_count = total.saturating_sub(enabled_count);

            panel_card_frame(ui, &palette).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let title = raw_text(
                    lang,
                    "إدارة برامج بدء التشغيل (Startup Programs)",
                    "Startup Programs & Auto-Run Management",
                );
                localized_wrapped_heading_styled(ui, title, 2, |rt| {
                    rt.strong()
                        .text_style(named_text_style(TEXT_STYLE_SUBTITLE))
                });
                ui.add_space(4.0);

                let summary = tr_text_lazy(
                    lang,
                    || {
                        format!(
                            "الإجمالي: {} | مفعّل: {} | معطّل: {}",
                            total, enabled_count, disabled_count
                        )
                    },
                    || {
                        format!(
                            "Total: {} | Enabled: {} | Disabled: {}",
                            total, enabled_count, disabled_count
                        )
                    },
                );
                localized_colored_label(ui, palette.text_muted, &summary);
                ui.add_space(6.0);

                let mut show_hklm_admin_notice = false;
                ui.horizontal_wrapped(|ui| {
                    let refresh_btn = tr_text(lang, "تحديث القائمة", "Refresh List");
                    if localized_button_with_icon_styled(
                        ui,
                        VectorIcon::Refresh,
                        lang.is_rtl(),
                        &refresh_btn,
                        !is_busy && !startup_loading,
                        |rt| rt.color(palette.info_fg),
                    )
                    .clicked()
                    {
                        reload = true;
                    }

                    if let Some(idx) = selected_idx {
                        if let Some(selected) = progs.get(idx) {
                            let requires_admin = is_hklm_startup(selected);
                            let can_toggle =
                                !is_busy && !startup_loading && (!requires_admin || is_admin);
                            if requires_admin && !is_admin {
                                show_hklm_admin_notice = true;
                            }
                            if selected.enabled {
                                let disable_btn = tr_text(lang, "تعطيل المحدد", "Disable Selected");
                                let resp = localized_button_with_icon_styled(
                                    ui,
                                    VectorIcon::Stop,
                                    lang.is_rtl(),
                                    &disable_btn,
                                    can_toggle,
                                    |rt| rt.color(palette.danger_fg),
                                );
                                if resp.clicked() {
                                    toggle_target = Some((selected.clone(), false));
                                }
                            } else {
                                let enable_btn = tr_text(lang, "تفعيل المحدد", "Enable Selected");
                                let resp = localized_button_with_icon_styled(
                                    ui,
                                    VectorIcon::Check,
                                    lang.is_rtl(),
                                    &enable_btn,
                                    can_toggle,
                                    |rt| rt.color(palette.success_fg),
                                );
                                if resp.clicked() {
                                    toggle_target = Some((selected.clone(), true));
                                }
                            }
                        }
                    }
                });

                if show_hklm_admin_notice {
                    ui.add_space(4.0);
                    disabled_reason_caption(
                        ui,
                        &palette,
                        lang,
                        "تعديل برامج HKLM يتطلب تشغيل الأداة كمسؤول.",
                        "Modifying HKLM startup entries requires Administrator privileges.",
                    );
                }

                if is_loaded && (startup_loading || startup_toggling) {
                    ui.add_space(6.0);
                    let (ar_msg, en_msg) = if startup_toggling {
                        (
                            "جارٍ تحديث حالة برنامج بدء التشغيل...",
                            "Updating startup program state...",
                        )
                    } else {
                        (
                            "جارٍ تحديث قائمة برامج بدء التشغيل...",
                            "Refreshing startup programs...",
                        )
                    };
                    render_inline_loading_row(ui, &palette, lang, ar_msg, en_msg);
                }

                ui.add_space(8.0);

                if !is_loaded && startup_loading {
                    render_inline_loading_row(
                        ui,
                        &palette,
                        lang,
                        "جارٍ تحميل برامج بدء التشغيل...",
                        "Loading startup programs...",
                    );
                } else if progs.is_empty() {
                    let empty_text = tr_text(
                        lang,
                        "لا توجد برامج مسجلة في بدء التشغيل.",
                        "No startup programs found.",
                    );
                    localized_label(ui, &empty_text);
                } else {
                    let startup_row_max = ((ui.available_width() - 28.0) / 10.0).max(18.0) as usize;
                    egui::ScrollArea::vertical()
                        .max_height(250.0)
                        .show(ui, |ui| {
                            for (idx, prog) in progs.iter().enumerate() {
                                let is_selected = selected_idx == Some(idx);
                                let status_badge = match (lang, prog.enabled) {
                                    (AppLang::Arabic, true) => "[مفعّل]",
                                    (AppLang::Arabic, false) => "[معطّل]",
                                    (AppLang::English, true) => "[Enabled]",
                                    (AppLang::English, false) => "[Disabled]",
                                };
                                let row_text =
                                    format!("{}  {} ({})", status_badge, prog.name, prog.location);
                                let row_label = if lang == AppLang::Arabic {
                                    LocalizedText::shaped_wrapped(row_text, startup_row_max)
                                } else {
                                    LocalizedText::plain(row_text)
                                };

                                if localized_selectable_label(ui, is_selected, &row_label).clicked()
                                {
                                    selected_idx = if is_selected { None } else { Some(idx) };
                                }
                                if is_selected {
                                    ui.indent("details", |ui| {
                                        let cmd_label = tr_text_lazy(
                                            lang,
                                            || format!("المسار: {}", prog.command),
                                            || format!("Command: {}", prog.command),
                                        );
                                        localized_colored_label(ui, palette.text_muted, &cmd_label);
                                    });
                                }
                            }
                        });
                }
            });
        }

        self.startup_selected_idx = selected_idx;

        if reload {
            self.start_startup_programs_load(ui.ctx(), true);
        }

        if let Some((target, enable)) = toggle_target {
            self.start_startup_program_toggle(ui.ctx(), target, enable);
        }

        ui.add_space(10.0);
    }

    fn render_apps_tab(&mut self, ui: &mut egui::Ui) {
        if !self.background_workers_disabled
            && self.winget_available.is_none()
            && !self.winget_probing
        {
            self.start_winget_probe(ui.ctx());
        }
        let winget_ok = self.winget_available.unwrap_or(false);
        let can_admin_action = self.is_admin && !self.is_busy;
        let apps_running =
            self.is_busy && self.active_bg_task == Some(ActiveBackgroundTask::AppsAction);

        enum AppAction {
            InstallVcRedist,
            InstallDirectX,
            InstallSelected(Vec<String>),
            UpgradeAll,
        }
        let mut pending_action: Option<AppAction> = None;
        let palette = self.palette();

        panel_card_frame(ui, &palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let title = raw_text(
                self.lang,
                "إدارة وتثبيت حزم التطبيقات والمكتبات البرمجية",
                "Application & Runtime Management",
            );
            localized_wrapped_heading_styled(ui, title, 2, |rt| {
                rt.strong()
                    .text_style(named_text_style(TEXT_STYLE_SUBTITLE))
            });
            ui.add_space(4.0);

            let (winget_status, winget_color) = match self.winget_available {
                Some(true) => (
                    self.tr_fmt(
                        "حالة WinGet: متوفر وجاهز للاستخدام",
                        "WinGet Status: Available & Ready",
                    ),
                    palette.success_fg,
                ),
                Some(false) => (
                    self.tr_fmt(
                        "حالة WinGet: غير متوفر في المسار الافتراضي",
                        "WinGet Status: Not Found",
                    ),
                    palette.danger_fg,
                ),
                None => (
                    self.tr_fmt(
                        "حالة WinGet: جارٍ التحقق في الخلفية...",
                        "WinGet Status: Checking in background...",
                    ),
                    palette.text_muted,
                ),
            };
            if self.winget_available.is_none() {
                ui.horizontal_wrapped(|ui| {
                    ui.spinner();
                    localized_label_styled(ui, &winget_status, false, |rt| {
                        rt.small().color(winget_color)
                    });
                });
            } else {
                localized_label_styled(ui, &winget_status, false, |rt| {
                    rt.small().color(winget_color)
                });
            }

            if !self.is_admin {
                ui.add_space(4.0);
                disabled_reason_caption(
                    ui,
                    &palette,
                    self.lang,
                    "تثبيت أو ترقية الحزم يتطلب تشغيل الأداة كمسؤول.",
                    "Installing or upgrading packages requires Administrator privileges.",
                );
            }
            if self.winget_available == Some(false) {
                ui.add_space(4.0);
                disabled_reason_caption(
                    ui,
                    &palette,
                    self.lang,
                    "إجراءات WinGet معطلة لأن WinGet غير متوفر في المسار الافتراضي.",
                    "WinGet actions are disabled because WinGet was not found in PATH.",
                );
            }
            if apps_running {
                ui.add_space(6.0);
                render_inline_loading_row(
                    ui,
                    &palette,
                    self.lang,
                    "جارٍ تنفيذ عملية حزم التطبيقات في الخلفية...",
                    "Running application package operation in background...",
                );
            }
            ui.add_space(8.0);

            // Section 1: Runtimes
            let runtimes_header = raw_text(
                self.lang,
                "حزم التشغيل الأساسية (Essential Runtimes):",
                "Essential Runtimes:",
            );
            localized_wrapped_heading_styled(ui, runtimes_header, 3, |rt| {
                rt.strong().text_style(named_text_style(TEXT_STYLE_SECTION))
            });
            ui.add_space(4.0);

            ui.horizontal_wrapped(|ui| {
                let vcredist_btn = self.tr_fmt(
                    "تثبيت حزم Visual C++ All-in-One",
                    "Install Visual C++ All-in-One",
                );
                if localized_button_with_icon_styled(
                    ui,
                    VectorIcon::Package,
                    self.lang.is_rtl(),
                    &vcredist_btn,
                    can_admin_action,
                    |rt| rt,
                )
                .clicked()
                {
                    pending_action = Some(AppAction::InstallVcRedist);
                }

                let directx_btn = self.tr_fmt(
                    "تثبيت حزم DirectX End-User Runtime",
                    "Install DirectX End-User Runtimes",
                );
                if localized_button_with_icon_styled(
                    ui,
                    VectorIcon::Gamepad,
                    self.lang.is_rtl(),
                    &directx_btn,
                    can_admin_action,
                    |rt| rt,
                )
                .clicked()
                {
                    pending_action = Some(AppAction::InstallDirectX);
                }
            });

            ui.add_space(12.0);

            // Section 2: Popular WinGet Apps Checklist
            let apps_header_ar = format!(
                "تطبيقات ويندوز الشائعة (المصدر: {}):",
                CURATED_WINGET_SOURCE
            );
            let apps_header_en =
                format!("Popular Windows Apps (Source: {}):", CURATED_WINGET_SOURCE);
            let apps_header = raw_text(self.lang, &apps_header_ar, &apps_header_en);
            localized_wrapped_heading_styled(ui, apps_header, 3, |rt| {
                rt.strong().text_style(named_text_style(TEXT_STYLE_SECTION))
            });
            ui.add_space(4.0);

            let available_apps = [
                (
                    "7zip.7zip",
                    "7-Zip (أداة ضغط وأرشفة قوية)",
                    "7-Zip (Archiver)",
                ),
                (
                    "Notepad++.Notepad++",
                    "Notepad++ (محرر نصوص برمجية خفيف)",
                    "Notepad++ (Text Editor)",
                ),
                (
                    "VideoLAN.VLC",
                    "VLC Media Player (مشغل وسائط شامل)",
                    "VLC Media Player",
                ),
                (
                    "Discord.Discord",
                    "Discord (منصة تواصل ومجتمعات)",
                    "Discord",
                ),
                (
                    "Google.Chrome",
                    "Google Chrome (متصفح الويب)",
                    "Google Chrome",
                ),
                (
                    "Mozilla.Firefox",
                    "Mozilla Firefox (متصفح سريع ومفتوح المصدر)",
                    "Mozilla Firefox",
                ),
                (
                    "Microsoft.VisualStudioCode",
                    "VS Code (بيئة تطوير متكاملة وخفيفة)",
                    "VS Code",
                ),
                (
                    "Git.Git",
                    "Git for Windows (نظام إدارة النسخ البرمجية)",
                    "Git for Windows",
                ),
            ];

            let app_row_max_chars = ((ui.available_width() - 48.0) / 11.0).max(16.0) as usize;
            let row_gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 0.0);
            for (app_id, desc_ar, desc_en) in &available_apps {
                let mut selected = self.apps_selected.contains(*app_id);
                let ar_line = format!("{} - {}", app_id, desc_ar);
                let en_line = format!("{} - {}", app_id, desc_en);
                let label = tr_text_wrapped(self.lang, &ar_line, &en_line, app_row_max_chars);
                if localized_checkbox(ui, &mut selected, &label).changed() {
                    if selected {
                        self.apps_selected.insert((*app_id).to_string());
                    } else {
                        self.apps_selected.remove(*app_id);
                    }
                }
            }
            ui.spacing_mut().item_spacing.y = row_gap;

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let selected_catalog_ids = || {
                    available_apps
                        .iter()
                        .map(|(id, _, _)| *id)
                        .filter(|id| self.apps_selected.contains(*id))
                };
                let sel_count = selected_catalog_ids().count();
                let install_sel_text = self.tr_lazy(
                    || format!("تثبيت التطبيقات المحددة ({})", sel_count),
                    || format!("Install Selected ({})", sel_count),
                );
                let can_install = can_admin_action && winget_ok && sel_count != 0;
                if localized_button_with_icon_styled(
                    ui,
                    VectorIcon::Download,
                    self.lang.is_rtl(),
                    &install_sel_text,
                    can_install,
                    |rt| rt,
                )
                .clicked()
                {
                    let ids: Vec<String> = selected_catalog_ids().map(str::to_owned).collect();
                    pending_action = Some(AppAction::InstallSelected(ids));
                }

                let upgrade_all_text = self.tr_fmt(
                    "ترقية جميع البرامج المثبتة (Upgrade All)",
                    "Upgrade All Installed Apps",
                );
                if localized_button_with_icon_styled(
                    ui,
                    VectorIcon::Refresh,
                    self.lang.is_rtl(),
                    &upgrade_all_text,
                    can_admin_action && winget_ok,
                    |rt| rt,
                )
                .clicked()
                {
                    pending_action = Some(AppAction::UpgradeAll);
                }
            });
        });
        ui.add_space(10.0);

        if let Some(action) = pending_action {
            match action {
                AppAction::InstallVcRedist => {
                    self.start_background_action(
                        ui.ctx(),
                        ActiveBackgroundTask::AppsAction,
                        "جارٍ تثبيت حزم Visual C++ All-in-One...",
                        "Installing Visual C++ All-in-One runtimes...",
                        || match install_visual_cpp_all_in_one() {
                            Ok(msg) => ("تم تثبيت حزم Visual C++ بنجاح.".to_string(), msg, false),
                            Err(e) => (
                                format!("فشل تثبيت Visual C++: {}", e),
                                format!("VC++ install failed: {}", e),
                                true,
                            ),
                        },
                    );
                }
                AppAction::InstallDirectX => {
                    self.start_background_action(
                        ui.ctx(),
                        ActiveBackgroundTask::AppsAction,
                        "جارٍ تثبيت حزم DirectX End-User Runtime...",
                        "Installing DirectX End-User runtimes...",
                        || match install_directx_runtimes() {
                            Ok(msg) => ("تم تثبيت حزم DirectX بنجاح.".to_string(), msg, false),
                            Err(e) => (
                                format!("فشل تثبيت DirectX: {}", e),
                                format!("DirectX install failed: {}", e),
                                true,
                            ),
                        },
                    );
                }
                AppAction::InstallSelected(ids) => {
                    self.start_background_action(
                        ui.ctx(),
                        ActiveBackgroundTask::AppsAction,
                        "جارٍ تثبيت التطبيقات المختارة عبر WinGet...",
                        "Installing selected applications via WinGet...",
                        move || match install_curated_winget_apps(&ids) {
                            Ok(msg) => {
                                ("تم تثبيت التطبيقات المختارة بنجاح.".to_string(), msg, false)
                            }
                            Err(e) => (
                                format!("فشل تثبيت التطبيقات: {}", e),
                                format!("Apps install failed: {}", e),
                                true,
                            ),
                        },
                    );
                }
                AppAction::UpgradeAll => {
                    self.open_action_confirm(PendingConfirmAction::UpgradeAllApps);
                }
            }
        }
    }

    fn render_repair_tab(&mut self, ui: &mut egui::Ui) {
        let can_repair = self.is_admin && !self.is_busy;
        let repair_running =
            self.is_busy && self.active_bg_task == Some(ActiveBackgroundTask::RepairAction);
        let mut clicked_action: Option<RepairTaskKind> = None;
        let palette = self.palette();

        panel_card_frame(ui, &palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
                let title = raw_text(
                    self.lang,
                    "أدوات الصيانة وإصلاح مشاكل النظام (System Repair)",
                    "System Repair & Maintenance Tools",
                );
                localized_wrapped_heading_styled(ui, title, 2, |rt| {
                    rt.strong().text_style(named_text_style(TEXT_STYLE_SUBTITLE))
                });
            ui.add_space(4.0);

            let desc = raw_text(
                self.lang,
                "أدوات إصلاح سريعة وشاملة للمكونات الحيوية في ويندوز مع التحقق الدقيق واستعادة الخدمات عند أي تعثر.",
                "Quick and safe repair operations for vital Windows subsystems with service state preservation.",
            );
            localized_wrapped_label_styled(ui, desc, |rt| rt.color(palette.text_muted));

            if !self.is_admin {
                ui.add_space(6.0);
                disabled_reason_caption(
                    ui,
                    &palette,
                    self.lang,
                    "أدوات إصلاح النظام تتطلب تشغيل الأداة كمسؤول.",
                    "System repair tools require Administrator privileges.",
                );
            }
            if repair_running {
                ui.add_space(6.0);
                render_inline_loading_row(
                    ui,
                    &palette,
                    self.lang,
                    "جارٍ تنفيذ أداة إصلاح النظام في الخلفية...",
                    "Running system repair tool in background...",
                );
            }
            ui.add_space(10.0);

            let repair_actions = [
                (
                    "إصلاح متجر مايكروسوفت",
                    "Repair Microsoft Store",
                    "إعادة تسجيل حزم متجر التطبيقات وإعادة ضبط الكاش (wsreset)",
                    "Re-registers AppX manifests and resets Store cache (wsreset)",
                    RepairTaskKind::MicrosoftStore,
                ),
                (
                    "إصلاح تحديثات ويندوز",
                    "Repair Windows Update",
                    "إيقاف الخدمات بأمان، تفريغ مجلد SoftwareDistribution، واستعادة الخدمات",
                    "Safely stops WU services, cleans SoftwareDistribution cache, and restores services",
                    RepairTaskKind::WindowsUpdate,
                ),
                (
                    "إصلاح الصوت والشبكة",
                    "Repair Audio & Network",
                    "إعادة تشغيل محرك الصوت وإعادة ضبط Winsock ومكدس بروتوكول TCP/IP",
                    "Restarts Audiosrv/EndpointBuilder and resets Winsock & TCP/IP stack",
                    RepairTaskKind::AudioAndNetwork,
                ),
                (
                    "إصلاح قائمة انتظار الطباعة",
                    "Repair Print Spooler",
                    "إيقاف خدمة Spooler، مسح الملفات العالقة في الطابعة، واستعادة الخدمة",
                    "Stops spooler service, purges stuck PRINTERS queue, and restores service",
                    RepairTaskKind::PrintSpooler,
                ),
                (
                    "فحص وإصلاح ملفات النظام",
                    "Repair System Files (SFC & DISM)",
                    "تشغيل فحص SFC وفحص صحة صورة النظام DISM عبر مسارات موثوقة",
                    "Runs SFC scan and DISM health restore using trusted system binaries",
                    RepairTaskKind::SystemFiles,
                ),
            ];

            for (btn_ar, btn_en, desc_ar, desc_en, kind) in repair_actions {
                sub_card_frame(&palette).show(ui, |ui| {
                    let btn_label = self.tr_fmt(btn_ar, btn_en);
                    let btn_resp = localized_button_with_icon_styled(
                        ui,
                        kind.icon(),
                        self.lang.is_rtl(),
                        &btn_label,
                        can_repair,
                        |rt| rt.color(palette.info_fg),
                    );
                    let desc_logical = raw_text(self.lang, desc_ar, desc_en);
                    ui.ctx().accesskit_node_builder(btn_resp.id, |builder| {
                        builder.set_description(desc_logical.to_owned());
                    });
                    if btn_resp.clicked() {
                        clicked_action = Some(kind);
                    }
                    ui.add_space(2.0);
                    localized_wrapped_label_styled(
                        ui,
                        raw_text(self.lang, desc_ar, desc_en),
                        |rt| rt.small().color(palette.text_muted),
                    );
                });
                ui.add_space(4.0);
            }
        });
        ui.add_space(10.0);

        if let Some(kind) = clicked_action {
            self.open_action_confirm(PendingConfirmAction::Repair(kind));
        }
    }
}

fn wrap_plain_words(text: &str, max_chars: usize) -> String {
    let limit = max_chars.max(20);
    let mut lines = Vec::new();
    for raw_line in text.lines() {
        if raw_line.chars().count() <= limit {
            lines.push(raw_line.to_string());
            continue;
        }
        let mut cur = String::new();
        let mut cur_len = 0usize;
        for word in raw_line.split_whitespace() {
            let w_len = word.chars().count();
            if cur.is_empty() {
                cur = word.to_string();
                cur_len = w_len;
            } else if cur_len + 1 + w_len <= limit {
                cur.push(' ');
                cur.push_str(word);
                cur_len += 1 + w_len;
            } else {
                lines.push(cur);
                cur = word.to_string();
                cur_len = w_len;
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    lines.join("\n")
}

const PRIMARY_FONT_CANDIDATES: &[(&str, &str)] = &[
    ("segoe_ui", "segoeui.ttf"),
    ("arial", "arial.ttf"),
    ("tahoma", "tahoma.ttf"),
];

const MONOSPACE_FONT_CANDIDATES: &[(&str, &str)] = &[
    ("consolas", "consola.ttf"),
    ("lucida_console", "lucon.ttf"),
    ("courier_new", "cour.ttf"),
];

/// Loads a single primary Windows proportional font from `fonts_dir` into an
/// empty `FontDefinitions`, assigning it to both `Proportional` and `Monospace`
/// so Arabic and English text render cleanly on frame zero without bundled defaults.
fn load_primary_windows_fonts(fonts_dir: &std::path::Path) -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::empty();

    for &(font_name, file_name) in PRIMARY_FONT_CANDIDATES {
        if let Ok(font_bytes) = std::fs::read(fonts_dir.join(file_name)) {
            fonts
                .font_data
                .insert(font_name.to_owned(), egui::FontData::from_owned(font_bytes));
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .push(font_name.to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push(font_name.to_owned());
            return fonts;
        }
    }

    egui::FontDefinitions::default()
}

/// Loads secondary Windows symbol, emoji, and monospace fonts from `fonts_dir`
/// and merges them into `fonts` while preserving primary fallback entries.
/// Returns `true` if at least one secondary font was loaded.
fn merge_secondary_windows_fonts(
    fonts: &mut egui::FontDefinitions,
    fonts_dir: &std::path::Path,
) -> bool {
    let mut loaded_any = false;

    // Load Segoe UI Symbol as fallback for system symbols and icons
    if let Ok(font_bytes) = std::fs::read(fonts_dir.join("seguisym.ttf")) {
        fonts.font_data.insert(
            "segoe_symbol".to_owned(),
            egui::FontData::from_owned(font_bytes),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .push("segoe_symbol".to_owned());
        loaded_any = true;
    }

    // Load Segoe UI Emoji as fallback for emoji rendering
    if let Ok(font_bytes) = std::fs::read(fonts_dir.join("seguiemj.ttf")) {
        fonts.font_data.insert(
            "segoe_emoji".to_owned(),
            egui::FontData::from_owned(font_bytes),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .push("segoe_emoji".to_owned());
        loaded_any = true;
    }

    // Load Consolas (or fallback monospace font) ahead of the primary fallback
    for &(font_name, file_name) in MONOSPACE_FONT_CANDIDATES {
        if let Ok(font_bytes) = std::fs::read(fonts_dir.join(file_name)) {
            fonts
                .font_data
                .insert(font_name.to_owned(), egui::FontData::from_owned(font_bytes));
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, font_name.to_owned());
            loaded_any = true;
            break;
        }
    }

    loaded_any
}

/// Installs the post-startup production font set before headless timing.
#[doc(hidden)]
pub fn install_steady_state_windows_fonts(ctx: &egui::Context) {
    let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let fonts_dir = std::path::PathBuf::from(sys_root).join("Fonts");
    let mut fonts = load_primary_windows_fonts(&fonts_dir);
    merge_secondary_windows_fonts(&mut fonts, &fonts_dir);
    ctx.set_fonts(fonts);
}

pub fn run_gui(restore_session: bool) -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(DEFAULT_WINDOW_INNER_SIZE)
            .with_min_inner_size(MIN_WINDOW_INNER_SIZE)
            .with_title("Windows 10 & 11 Tweak Tool (Rust Native)"),
        ..Default::default()
    };

    eframe::run_native(
        "Windows 10 & 11 Tweak Tool",
        native_options,
        Box::new(|cc| {
            let sys_root =
                std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
            let fonts_dir = std::path::PathBuf::from(sys_root).join("Fonts");

            // Load only the primary Windows font synchronously before frame zero
            let primary_fonts = load_primary_windows_fonts(&fonts_dir);
            cc.egui_ctx.set_fonts(primary_fonts.clone());

            // Load secondary symbol, emoji, and monospace fonts off the UI thread
            let font_ctx = cc.egui_ctx.clone();
            let _ = std::thread::Builder::new()
                .name("win-tweak-init-fonts".to_string())
                .spawn(move || {
                    let mut merged_fonts = primary_fonts;
                    if merge_secondary_windows_fonts(&mut merged_fonts, &fonts_dir) {
                        font_ctx.set_fonts(merged_fonts);
                        font_ctx.request_repaint();
                    }
                });

            let mut app = TweakToolApp::new(Some(cc.egui_ctx.clone()));
            app.set_lang(load_lang_pref());
            app.theme = load_theme_pref();
            if restore_session {
                app.restore_relaunch_session();
            }
            set_root_language(&cc.egui_ctx, app.lang.bcp47_code());
            Ok(Box::new(app))
        }),
    )
}

/// Aligns primary content and trailing controls on a single row in the requested
/// reading direction, preserving LTR focus order in English and RTL focus order in Arabic.
#[cfg(test)]
fn split_header_row(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    add_left: impl FnOnce(&mut egui::Ui),
    add_right: impl FnOnce(&mut egui::Ui),
) {
    layout::split_header_row(ui, id_salt, false, add_left, add_right);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::App;

    #[test]
    fn format_snapshot_timestamp_handles_valid_and_invalid_inputs() {
        // Valid RFC3339 / ISO-8601 timestamps
        assert_eq!(
            format_snapshot_timestamp(Some("2026-04-12T14:30:00Z")),
            "2026-04-12 14:30 UTC"
        );
        assert_eq!(
            format_snapshot_timestamp(Some("2026-04-12T14:30:45.123456Z")),
            "2026-04-12 14:30 UTC"
        );
        assert_eq!(
            format_snapshot_timestamp(Some("2026-04-12T14:30")),
            "2026-04-12 14:30 UTC"
        );

        // None and empty strings
        assert_eq!(format_snapshot_timestamp(None), "--");
        assert_eq!(format_snapshot_timestamp(Some("")), "--");

        // Short strings
        assert_eq!(format_snapshot_timestamp(Some("2026-04-12")), "2026-04-12");
        assert_eq!(
            format_snapshot_timestamp(Some("2026-04-12T14:3")),
            "2026-04-12T14:3"
        );

        // Malformed ASCII strings (missing ':', non-digits, wrong separators)
        assert_eq!(
            format_snapshot_timestamp(Some("2026-04-12T14-30:00Z")),
            "2026-04-12T14-30:00Z"
        );
        assert_eq!(
            format_snapshot_timestamp(Some("abcd-ef-ghTij:klZ")),
            "abcd-ef-ghTij:klZ"
        );
        assert_eq!(
            format_snapshot_timestamp(Some("2026/04/12T14:30:00Z")),
            "2026/04/12T14:30:00Z"
        );
        assert_eq!(
            format_snapshot_timestamp(Some("2026-04-12 14:30:00Z")),
            "2026-04-12 14:30:00Z"
        );
    }

    #[test]
    fn format_snapshot_timestamp_handles_multibyte_utf8_without_panicking() {
        // Arabic-Indic digits after 'T' where byte 16 lands inside a multi-byte char
        let arabic_mid_char = "2026-04-12T١٢٣";
        assert!(!arabic_mid_char.is_char_boundary(16));
        assert_eq!(
            format_snapshot_timestamp(Some(arabic_mid_char)),
            arabic_mid_char
        );

        let arabic_mixed = "2026-04-12T1١:٣٠";
        assert!(!arabic_mixed.is_char_boundary(16));
        assert_eq!(format_snapshot_timestamp(Some(arabic_mixed)), arabic_mixed);

        // Arabic-Indic digits after 'T' where byte 16 happens to be a char boundary
        let arabic_boundary = "2026-04-12T١٤:٣٠Z";
        assert_eq!(
            format_snapshot_timestamp(Some(arabic_boundary)),
            arabic_boundary
        );

        // Multi-byte emoji after 'T' where byte 16 lands inside a 4-byte char
        let emoji_mid_char = "2026-04-12T😀😀";
        assert!(!emoji_mid_char.is_char_boundary(16));
        assert_eq!(
            format_snapshot_timestamp(Some(emoji_mid_char)),
            emoji_mid_char
        );

        // Multi-byte UTF-8 in date slots where '-', '-', 'T' still align with offsets 4, 7, 10
        let arabic_date = "٢٢-04-12T14:30Z";
        assert_eq!(format_snapshot_timestamp(Some(arabic_date)), arabic_date);
    }

    #[test]
    fn lang_pref_parses_saved_codes_only() {
        assert_eq!(parse_lang_pref("en"), Some(AppLang::English));
        assert_eq!(parse_lang_pref("ar\r\n"), Some(AppLang::Arabic));
        assert_eq!(parse_lang_pref(""), None);
        assert_eq!(parse_lang_pref("fr"), None);
    }

    #[test]
    fn set_lang_switches_bilingual_status() {
        let mut app = TweakToolApp::default();
        app.set_status("مرحبا", "Hello", false);
        app.set_lang(AppLang::English);
        assert_eq!(app.status_message, "Hello");
        app.set_lang(AppLang::Arabic);
        assert_eq!(app.status_message, "مرحبا");
    }

    fn contains_presentation_forms(s: &str) -> bool {
        s.chars().any(|c| ('\u{FE70}'..='\u{FEFF}').contains(&c))
    }

    fn wait_for_worker_idle(app: &mut TweakToolApp, timeout: std::time::Duration) {
        let start = std::time::Instant::now();
        while (app.is_busy
            || app.anticheat_probing
            || app.live_state_probing
            || app.pending_live_state_probe.is_some()
            || app.startup_loading
            || app.snapshots_loading
            || app.pending_snapshots_load.is_some()
            || app.daemon_stopping)
            && start.elapsed() < timeout
        {
            app.poll_worker_results(None);
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        app.poll_worker_results(None);
    }

    #[test]
    fn test_status_message_never_double_shaped_and_matches_lang() {
        let mut app = TweakToolApp::default();

        // Default status must be raw Arabic (no U+FE70..U+FEFF presentation forms)
        assert!(!contains_presentation_forms(&app.status_message));
        let default_tr = app.tr(&app.status_message);
        assert_eq!(default_tr.visual(), bidi::shape_arabic(&app.status_message));
        assert_eq!(default_tr.logical(), app.status_message);

        // Setting status in Arabic mode stores raw Arabic; calling tr() shapes it exactly once
        let ar_msg = "تم إنشاء نقطة استعادة ويندوز بنجاح.";
        let en_msg = "Windows System Restore Point created successfully.";
        app.set_status(ar_msg, en_msg, false);
        assert_eq!(app.status_message, ar_msg);
        assert!(!contains_presentation_forms(&app.status_message));
        let ar_tr = app.tr(&app.status_message);
        assert_eq!(ar_tr.visual(), bidi::shape_arabic(ar_msg));
        assert_eq!(ar_tr.logical(), ar_msg);
        assert!(contains_presentation_forms(ar_tr.visual()));
        assert!(!contains_presentation_forms(ar_tr.logical()));

        // Switching to English updates status_message to raw English
        app.lang = AppLang::English;
        app.set_status(ar_msg, en_msg, true);
        assert_eq!(app.status_message, en_msg);
        assert!(app.status_is_error);
        let en_tr = app.tr(&app.status_message);
        assert_eq!(en_tr.visual(), en_msg);
        assert_eq!(en_tr.logical(), en_msg);

        // Preview plan stores raw unshaped text matching active language
        app.lang = AppLang::Arabic;
        app.preview_plan();
        assert!(!contains_presentation_forms(&app.status_message));
        assert!(app.status_message.contains("الخطة جاهزة"));

        // Language toggle preserves unshaped status text via bilingual status tracking
        app.set_status(ar_msg, en_msg, false);
        assert_eq!(app.status_message, ar_msg);
        app.lang = AppLang::English;
        if let Some((ref ar, ref en)) = app.status_bilingual {
            app.status_message = match app.lang {
                AppLang::Arabic => ar.clone(),
                AppLang::English => en.clone(),
            };
        }
        assert_eq!(app.status_message, en_msg);
        assert!(!contains_presentation_forms(&app.status_message));
    }

    #[test]
    fn test_headless_render_all_tabs_and_anticheat_widget() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        let report = app
            .anticheat_report
            .as_ref()
            .expect("Anti-cheat report initialized on startup");
        assert_eq!(report.checks.len(), 5);
        for expected_id in [
            "secure_boot",
            "testsigning",
            "dse_integrity",
            "kernel_dma",
            "core_isolation_hvci",
        ] {
            assert!(
                report.checks.iter().any(|c| c.id == expected_id),
                "Missing anti-cheat check {}",
                expected_id
            );
        }

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 520.0),
            )),
            ..Default::default()
        };

        let all_tabs = [
            ActiveTab::Security,
            ActiveTab::Gaming,
            ActiveTab::CpuTune,
            ActiveTab::Cleanup,
            ActiveTab::Network,
            ActiveTab::Win11Ui,
            ActiveTab::Debloat,
            ActiveTab::Apps,
            ActiveTab::Startup,
            ActiveTab::Repair,
            ActiveTab::Hardening,
            ActiveTab::Restore,
        ];

        for lang in [AppLang::Arabic, AppLang::English] {
            app.lang = lang;
            for tab in all_tabs {
                app.active_tab = tab;
                let out = ctx.run(raw_input.clone(), |ctx| {
                    app.render_ui(ctx);
                });
                assert!(
                    !out.shapes.is_empty(),
                    "Expected rendered UI shapes for {:?}",
                    tab
                );
            }
        }
    }

    #[test]
    fn test_daemon_controller_start_cycle_and_clean_shutdown() {
        let mut app = TweakToolApp::default();
        app.daemon.config = DaemonConfig {
            poll_interval_ms: 500,
            known_games: vec!["nonexistent_test_game_xyz.exe".to_string()],
            boost_priority: true,
            trim_working_sets: false,
            lock_timer_resolution: false,
            timer_resolution_ms: 0.5,
        };

        assert!(!app.daemon.is_running());
        app.daemon.start(None).expect("Daemon start should succeed");
        // Calling start again while running is a safe no-op
        app.daemon
            .start(None)
            .expect("Idempotent start should succeed");
        assert!(app.daemon.is_running());

        // Wait up to 1.5s for at least one cycle and render Gaming tab while daemon is running
        let start_wait = std::time::Instant::now();
        while app.daemon.snapshot().cycles_completed == 0
            && start_wait.elapsed() < std::time::Duration::from_millis(1500)
        {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let snap = app.daemon.snapshot();
        assert!(snap.running);
        assert!(snap.cycles_completed >= 1);

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1040.0, 720.0),
            )),
            ..Default::default()
        };
        app.active_tab = ActiveTab::Gaming;
        let out = ctx.run(raw_input, |ctx| {
            app.render_ui(ctx);
        });
        assert!(!out.shapes.is_empty());

        // Clean shutdown via on_exit stops thread and resets state
        app.on_exit();
        assert!(!app.daemon.is_running());
        let after = app.daemon.snapshot();
        assert!(!after.running);
        assert!(after.active_games.is_empty());
        assert!(!after.timer_locked);

        // Verify Drop alone also stops a running DaemonController cleanly
        let shared_snap = {
            let mut ctrl = DaemonController::default();
            ctrl.config.poll_interval_ms = 500;
            ctrl.config.known_games = vec!["nonexistent_test_game_xyz.exe".to_string()];
            ctrl.config.trim_working_sets = false;
            ctrl.config.lock_timer_resolution = false;
            let s = Arc::clone(&ctrl.snapshot);
            ctrl.start(None).unwrap();
            assert!(ctrl.is_running());
            s
        };
        let dropped_snap = shared_snap.lock().unwrap();
        assert!(!dropped_snap.running);
    }

    #[test]
    fn test_daemon_repaint_gating_and_prompt_stop() {
        let mut snap = DaemonUiSnapshot::default();
        let state = DaemonState::default();

        // Idle CycleCompleted increments cycles_completed without requesting a repaint
        let repaint = apply_daemon_cycle_events(
            &mut snap,
            &state,
            vec![DaemonEvent::CycleCompleted {
                active_games_count: 0,
            }],
        );
        assert!(!repaint);
        assert_eq!(snap.cycles_completed, 1);

        // State-changing events still request repaints
        assert!(apply_daemon_cycle_events(
            &mut snap,
            &state,
            vec![
                DaemonEvent::GameDetectedAndBoosted {
                    pid: 4242,
                    name: "cs2.exe".to_string(),
                    original_priority: 32,
                    new_priority: 128,
                },
                DaemonEvent::CycleCompleted {
                    active_games_count: 1,
                },
            ],
        ));
        assert_eq!(snap.cycles_completed, 2);

        assert!(apply_daemon_cycle_events(
            &mut snap,
            &state,
            vec![DaemonEvent::GameExited {
                pid: 4242,
                name: "cs2.exe".to_string(),
            }],
        ));
        assert!(apply_daemon_cycle_events(
            &mut snap,
            &state,
            vec![DaemonEvent::TimerResolutionLocked { period_ms: 0.5 }],
        ));
        assert!(apply_daemon_cycle_events(
            &mut snap,
            &state,
            vec![DaemonEvent::TimerResolutionRestored],
        ));
        assert!(apply_daemon_cycle_events(
            &mut snap,
            &state,
            vec![DaemonEvent::WorkingSetsTrimmed { trimmed_count: 3 }],
        ));
        assert_eq!(snap.total_trimmed, 3);
        assert!(apply_daemon_cycle_events(
            &mut snap,
            &state,
            vec![DaemonEvent::PriorityRestoreFailed {
                pid: 4242,
                name: "cs2.exe".to_string(),
                reason: "access denied".to_string(),
            }],
        ));

        // Stopping a daemon configured with a long poll interval should wake promptly via Condvar
        let mut ctrl = DaemonController::default();
        ctrl.config.poll_interval_ms = 10_000;
        ctrl.config.known_games = vec!["nonexistent_test_game_xyz.exe".to_string()];
        ctrl.config.trim_working_sets = false;
        ctrl.config.lock_timer_resolution = false;
        ctrl.start(None).expect("daemon should start");

        let wait_start = std::time::Instant::now();
        while ctrl.snapshot().cycles_completed == 0
            && wait_start.elapsed() < std::time::Duration::from_secs(2)
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(ctrl.snapshot().cycles_completed >= 1);

        let stop_start = std::time::Instant::now();
        ctrl.stop();
        assert!(
            stop_start.elapsed() < std::time::Duration::from_secs(1),
            "DaemonController::stop should wake Condvar promptly"
        );
        assert!(!ctrl.is_running());
    }

    fn load_windows_fonts(ctx: &egui::Context) {
        let mut fonts = egui::FontDefinitions::default();
        let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let fonts_dir = std::path::PathBuf::from(sys_root).join("Fonts");
        if let Ok(font_bytes) = std::fs::read(fonts_dir.join("segoeui.ttf")) {
            fonts.font_data.insert(
                "segoe_ui".to_owned(),
                egui::FontData::from_owned(font_bytes),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe_ui".to_owned());
        }
        ctx.set_fonts(fonts);
    }

    fn collect_shape_rec<'a>(
        clip_rect: egui::Rect,
        shape: &'a egui::Shape,
        out: &mut Vec<(egui::Rect, &'a egui::epaint::TextShape)>,
    ) {
        match shape {
            egui::Shape::Text(ts) => out.push((clip_rect, ts)),
            egui::Shape::Vec(v) => {
                for s in v {
                    collect_shape_rec(clip_rect, s, out);
                }
            }
            _ => {}
        }
    }

    fn raw_input_for_dpi(phys_w: f32, phys_h: f32, pixels_per_point: f32) -> egui::RawInput {
        let logical_size = egui::vec2(phys_w / pixels_per_point, phys_h / pixels_per_point);
        let mut raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, logical_size)),
            ..Default::default()
        };
        raw_input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(pixels_per_point);
        raw_input
    }

    fn collect_layout_issues(
        context_label: &str,
        lang: AppLang,
        shapes: &[egui::epaint::ClippedShape],
        issues: &mut Vec<String>,
    ) {
        let mut texts = Vec::new();
        for clipped in shapes {
            collect_shape_rec(clipped.clip_rect, &clipped.shape, &mut texts);
        }

        for (clip, ts) in &texts {
            let txt = ts.galley.text();
            let expected_lines = txt.lines().count().max(1);
            let actual_rows = ts.galley.rows.len();
            if lang == AppLang::Arabic
                && contains_presentation_forms(txt)
                && actual_rows > expected_lines
            {
                issues.push(format!(
                    "[WRAPPED_RTL] {}: rows={} > lines={} text={:?}",
                    context_label, actual_rows, expected_lines, txt
                ));
            }

            let bounds = ts.visual_bounding_rect();
            if bounds.max.x > clip.max.x + 2.0 || bounds.min.x < clip.min.x - 2.0 {
                issues.push(format!(
                    "[CLIPPED_X] {}: text_bounds={:?} clip={:?} text={:?}",
                    context_label, bounds, clip, txt
                ));
            }
        }

        for (i, &(clip_i, ts_i)) in texts.iter().enumerate() {
            let ri = ts_i.visual_bounding_rect().shrink(1.0);
            if ri.width() <= 0.0 || ri.height() <= 0.0 {
                continue;
            }
            for &(clip_j, ts_j) in texts.iter().skip(i + 1) {
                if clip_i != clip_j {
                    continue;
                }
                let rj = ts_j.visual_bounding_rect().shrink(1.0);
                if rj.width() <= 0.0 || rj.height() <= 0.0 {
                    continue;
                }
                if ri.intersects(rj) {
                    issues.push(format!(
                        "[OVERLAP] {}: {:?} ({:?}) vs {:?} ({:?})",
                        context_label,
                        ts_i.galley.text(),
                        ri,
                        ts_j.galley.text(),
                        rj
                    ));
                }
            }
        }
    }

    #[test]
    fn test_probe_gui_layout_with_segoe_ui() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.selected_keys = catalog_slice().iter().map(|t| t.key.to_string()).collect();
        app.last_snapshot = Some("C:\\Users\\AboTurki\\WindowsTweakTool_Backup\\snapshot_20261110_100000_123_abcdef123456.json".to_string());
        app.dpc_report = Some(win_tweak_core::DpcLatencyReport {
            samples_count: 500,
            elapsed_ms: 500,
            max_latency_us: 450.0,
            avg_latency_us: 120.0,
            rating: win_tweak_core::LatencyRating::Optimal,
            responsiveness_score: 96,
            message_ar:
                "استجابة النظام ممتازة وزمن تأخير النواة منخفض جداً ومناسب للألعاب التنافسية."
                    .to_string(),
            message_en: "System responsiveness is optimal with very low kernel interrupt latency."
                .to_string(),
        });
        app.dns_benchmarks = Some(vec![
            DnsBenchmarkResult {
                id: "dns_cf".to_string(),
                name: "Cloudflare (1.1.1.1)".to_string(),
                primary_ip: "1.1.1.1".to_string(),
                ping_ms: Some(12.4),
                reachable: true,
                supports_doh: true,
            },
            DnsBenchmarkResult {
                id: "dns_gg".to_string(),
                name: "Google Public DNS (8.8.8.8)".to_string(),
                primary_ip: "8.8.8.8".to_string(),
                ping_ms: None,
                reachable: false,
                supports_doh: true,
            },
        ]);
        {
            let mut snap = app.daemon.snapshot.lock().unwrap();
            snap.running = true;
            snap.timer_locked = true;
            snap.cycles_completed = 12;
            snap.active_games = vec![
                "cs2.exe (1234)".to_string(),
                "valorant-win64-shipping.exe (5678)".to_string(),
            ];
            snap.last_event_ar = Some("تم تعزيز اللعبة: cs2.exe (PID 1234)".to_string());
            snap.last_event_en = Some("Boosted game: cs2.exe (PID 1234)".to_string());
        }
        app.set_status(
            "تم استرجاع 30 خياراً مسجلاً بنجاح إلى حالتها الأصلية مع فحص جميع الإعدادات.",
            "Successfully restored 30 recorded settings back to original baseline state.",
            false,
        );

        let ctx = egui::Context::default();
        load_windows_fonts(&ctx);

        let all_tabs = ActiveTab::ALL;
        let resolutions = [
            (1024.0_f32, 768.0_f32),
            (1280.0, 720.0),
            (1366.0, 768.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
        ];
        let scales = [1.0_f32, 1.25, 1.5, 2.0];
        let themes = [
            AppTheme::DarkObsidian,
            AppTheme::MidnightOled,
            AppTheme::CyberNeon,
        ];

        let mut issues = Vec::new();
        for (phys_w, phys_h) in resolutions {
            for scale in scales {
                ctx.set_pixels_per_point(scale);
                let raw_input = raw_input_for_dpi(phys_w, phys_h, scale);
                let logical_w = phys_w / scale;
                let logical_h = phys_h / scale;

                for theme in themes {
                    app.set_theme(theme);
                    for lang in [AppLang::Arabic, AppLang::English] {
                        app.set_lang(lang);
                        for tab in all_tabs {
                            app.active_tab = tab;
                            // Warmup frame so TopBottomPanel::bottom caches its height
                            let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                            let out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));

                            let label = format!(
                                "{}x{}@{}% ({:.0}x{:.0}) {:?} {:?} {:?}",
                                phys_w as u32,
                                phys_h as u32,
                                (scale * 100.0) as u32,
                                logical_w,
                                logical_h,
                                theme,
                                lang,
                                tab
                            );
                            collect_layout_issues(&label, lang, &out.shapes, &mut issues);
                        }
                    }
                }
            }
        }

        if !issues.is_empty() {
            for iss in issues.iter().take(40) {
                eprintln!("{}", iss);
            }
            panic!(
                "Found {} GUI layout/BiDi rendering issue(s) across DPI matrix",
                issues.len()
            );
        }
    }

    fn find_text_center(shapes: &[egui::epaint::ClippedShape], needle: &str) -> Option<egui::Pos2> {
        let mut texts = Vec::new();
        for clipped in shapes {
            collect_shape_rec(clipped.clip_rect, &clipped.shape, &mut texts);
        }
        texts
            .into_iter()
            .find(|(_, ts)| ts.galley.text().contains(needle))
            .map(|(_, ts)| ts.visual_bounding_rect().center())
    }

    fn click_at(
        ctx: &egui::Context,
        app: &mut TweakToolApp,
        size: egui::Vec2,
        pos: egui::Pos2,
    ) -> egui::FullOutput {
        let press = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(press, |ctx| app.render_ui(ctx));

        let release = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        ctx.run(release, |ctx| app.render_ui(ctx))
    }

    #[test]
    fn test_interactive_gui_button_clicks_and_daemon_toggle() {
        let mut app = TweakToolApp::default();
        app.daemon.config = DaemonConfig {
            poll_interval_ms: 500,
            known_games: vec!["nonexistent_test_game_xyz.exe".to_string()],
            boost_priority: true,
            trim_working_sets: false,
            lock_timer_resolution: false,
            timer_resolution_ms: 0.5,
        };

        let ctx = egui::Context::default();
        load_windows_fonts(&ctx);
        let size = egui::vec2(1040.0, 900.0);
        let base_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        // 1. Wait for startup anticheat audit, render initial Arabic frame, and click "English"
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        let lang_pos = find_text_center(&out.shapes, "English")
            .expect("English language toggle button must be rendered");
        let out = click_at(&ctx, &mut app, size, lang_pos);
        assert_eq!(app.lang, AppLang::English);
        assert_eq!(
            app.status_message,
            "Ready to apply or rollback tweaks safely."
        );
        assert!(!contains_presentation_forms(&app.status_message));

        // 2. Click "Run Audit" in Security tab
        let audit_pos = find_text_center(&out.shapes, "Run Audit")
            .expect("Run Audit button must be rendered in Security tab");
        let _ = click_at(&ctx, &mut app, size, audit_pos);
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(app
            .status_message
            .contains("Anti-Cheat compliance audit updated:"));

        // 3. Switch to Gaming tab and click "Start Auto-Boost"
        app.active_tab = ActiveTab::Gaming;
        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        let start_pos = find_text_center(&out.shapes, "Start Auto-Boost")
            .expect("Start Auto-Boost button must be rendered in Gaming tab");
        let _ = click_at(&ctx, &mut app, size, start_pos);
        assert!(app.daemon.is_running());
        assert!(app
            .status_message
            .contains("Auto-Boost background optimizer started"));

        // Wait up to 1.5s for at least one cycle
        let start_wait = std::time::Instant::now();
        while app.daemon.snapshot().cycles_completed == 0
            && start_wait.elapsed() < std::time::Duration::from_millis(1500)
        {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(app.daemon.snapshot().cycles_completed >= 1);

        // 4. Render running Gaming tab and click "Stop & Restore"
        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(base_input, |ctx| app.render_ui(ctx));
        let stop_pos = find_text_center(&out.shapes, "Stop & Restore")
            .expect("Stop & Restore button must be rendered when daemon is running");
        let _ = click_at(&ctx, &mut app, size, stop_pos);
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.daemon.is_running());
        assert!(app.status_message.contains("Auto-Boost daemon stopped"));
    }

    #[test]
    fn test_tabs_startup_apps_repair_and_bottom_actions() {
        let mut app = TweakToolApp::default();
        app.lang = AppLang::English;
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));

        let ctx = egui::Context::default();
        load_windows_fonts(&ctx);
        let size = egui::vec2(1040.0, 900.0);
        let base_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        // 1. Test Startup Tab
        app.active_tab = ActiveTab::Startup;
        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out.shapes, "Startup Programs & Auto-Run Management").is_some());
        let refresh_pos = find_text_center(&out.shapes, "Refresh List")
            .expect("Refresh List button must be present in Startup tab");
        let _ = click_at(&ctx, &mut app, size, refresh_pos);
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(app
            .status_message
            .contains("Startup programs list refreshed successfully"));

        // 2. Test Apps Tab
        app.active_tab = ActiveTab::Apps;
        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out.shapes, "Application & Runtime Management").is_some());
        assert!(find_text_center(&out.shapes, "Install Visual C++ All-in-One").is_some());
        assert!(find_text_center(&out.shapes, "Install DirectX End-User Runtimes").is_some());
        assert!(find_text_center(&out.shapes, "Upgrade All Installed Apps").is_some());

        // 3. Test Repair Tab
        app.active_tab = ActiveTab::Repair;
        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out.shapes, "System Repair & Maintenance Tools").is_some());
        assert!(find_text_center(&out.shapes, "Repair Microsoft Store").is_some());
        assert!(find_text_center(&out.shapes, "Repair Windows Update").is_some());
        assert!(find_text_center(&out.shapes, "Repair Audio & Network").is_some());
        assert!(find_text_center(&out.shapes, "Repair Print Spooler").is_some());
        assert!(find_text_center(&out.shapes, "Repair System Files (SFC & DISM)").is_some());

        // 4. Test Bottom Panel Quick Action Buttons
        let flush_pos = find_text_center(&out.shapes, "Flush RAM")
            .expect("Flush RAM button must be present in bottom panel");
        let _ = click_at(&ctx, &mut app, size, flush_pos);
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.is_busy, "Flush RAM timed out: {}", app.status_message);
        assert!(app.status_message.contains("Standby list was not purged"));

        // The new status can reflow the bottom panel after the first click.
        let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        let disk_pos = find_text_center(&out.shapes, "Disk Health")
            .expect("Disk Health button must be present in bottom panel");
        app.disk_health_test_query = Some(|| {
            Ok(vec![DiskHealthInfo {
                friendly_name: "Fixture Disk".to_string(),
                health_status: "Healthy".to_string(),
                operational_status: "OK".to_string(),
                is_healthy: true,
            }])
        });
        let _ = click_at(&ctx, &mut app, size, disk_pos);
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(30));
        assert!(!app.is_busy, "Disk check timed out: {}", app.status_message);
        assert_eq!(
            app.status_message,
            "Disk Health: Fixture Disk: Healthy (OK)"
        );
    }

    #[test]
    fn test_theme_caching_hklm_gate_and_winget_lazy_probe() {
        let hklm_item = StartupProgram {
            name: "SystemTool".to_string(),
            command: "C:\\Program Files\\Tool\\tool.exe".to_string(),
            command_kind: "String".to_string(),
            location: "HKLM Run".to_string(),
            reg_path: "HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run".to_string(),
            enabled: true,
        };
        let hkcu_item = StartupProgram {
            name: "UserApp".to_string(),
            command: "C:\\Users\\Test\\app.exe".to_string(),
            command_kind: "String".to_string(),
            location: "HKCU Run".to_string(),
            reg_path: "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run".to_string(),
            enabled: true,
        };
        assert!(is_hklm_startup(&hklm_item));
        assert!(!is_hklm_startup(&hkcu_item));

        let mut app = TweakToolApp::default();
        assert_eq!(app.applied_theme, None);
        assert_eq!(app.winget_available, None);

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1040.0, 720.0),
            )),
            ..Default::default()
        };

        // First render caches DarkObsidian theme
        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        assert_eq!(app.applied_theme, Some(AppTheme::DarkObsidian));

        // Switching theme updates applied_theme on next render
        app.theme = AppTheme::CyberNeon;
        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        assert_eq!(app.applied_theme, Some(AppTheme::CyberNeon));

        // Rendering Apps tab triggers lazy background WinGet probe once
        app.active_tab = ActiveTab::Apps;
        let _ = ctx.run(raw_input, |ctx| app.render_ui(ctx));
        let start = std::time::Instant::now();
        while app.winget_available.is_none() && start.elapsed() < std::time::Duration::from_secs(60)
        {
            app.poll_worker_results(None);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(app.winget_available.is_some());
        assert!(!app.winget_probing);
    }

    #[test]
    fn test_every_preset_button_and_plan_validity() {
        let mut app = TweakToolApp::default();
        app.lang = AppLang::English;
        app.is_admin = true;
        let ctx = egui::Context::default();
        let size = egui::vec2(1280.0, 800.0);
        let base_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        let preset_names = [
            "Safe",
            "Balanced",
            "Gaming",
            "Performance",
            "LowRam",
            "Privacy",
            "Max",
        ];
        let dry_journal = Journal::new_dry_run();

        for name in preset_names {
            let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
            let pos = find_text_center(&out.shapes, &presets_map()[name].name_en)
                .unwrap_or_else(|| panic!("Preset button '{}' must be visible", name));
            let _ = click_at(&ctx, &mut app, size, pos);
            assert!(
                !app.selected_keys.is_empty(),
                "Preset '{}' must select tweaks",
                name
            );

            // Click Preview Plan button and ensure zero conflicts/errors
            let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
            let plan_pos = find_text_center(&out.shapes, "Preview Plan")
                .expect("Preview Plan button must be visible");
            let _ = click_at(&ctx, &mut app, size, plan_pos);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while app.is_plan_review_loading() && std::time::Instant::now() < deadline {
                app.poll_worker_results(None);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(
                !app.is_plan_review_loading(),
                "Preset '{}' plan review worker timed out",
                name
            );
            if let Some(ActiveModal::PlanReview(ref modal)) = app.active_modal {
                let plan = modal
                    .plan
                    .as_ref()
                    .expect("Plan review modal must populate plan");
                assert!(
                    plan.success,
                    "Preset '{}' failed Preview Plan: {}",
                    name, plan.message
                );
            }
            assert!(
                !app.status_is_error,
                "Preset '{}' failed Preview Plan: {}",
                name, app.status_message
            );
            app.active_modal = None;

            // Dry-run apply the exact preset keys
            let keys: Vec<String> = app.selected_keys.iter().cloned().collect();
            let batch = invoke_tweak_batch(&keys, true, &dry_journal)
                .unwrap_or_else(|e| panic!("Preset '{}' dry-run failed: {}", name, e));
            assert!(
                batch.success,
                "Preset '{}' dry-run had item failures: {:?}",
                name, batch.results
            );
        }
    }

    #[test]
    fn test_select_all_and_deselect_all_across_every_tab_never_conflicts() {
        let mut app = TweakToolApp::default();
        app.lang = AppLang::English;
        app.is_admin = true;
        app.selected_keys.clear();

        let ctx = egui::Context::default();
        let size = egui::vec2(1280.0, 800.0);
        let base_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        let all_tweak_tabs = [
            ActiveTab::Security,
            ActiveTab::Gaming,
            ActiveTab::CpuTune,
            ActiveTab::Cleanup,
            ActiveTab::Network,
            ActiveTab::Win11Ui,
            ActiveTab::Debloat,
            ActiveTab::Apps,
            ActiveTab::Startup,
            ActiveTab::Repair,
            ActiveTab::Hardening,
        ];

        // 1. Click "Select All" on EVERY tab sequentially (accumulating all selections)
        for tab in all_tweak_tabs {
            app.active_tab = tab;
            let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
            let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
            let sel_all_pos = find_text_center(&out.shapes, "Select All")
                .unwrap_or_else(|| panic!("Select All button must exist on {:?}", tab));
            let _ = click_at(&ctx, &mut app, size, sel_all_pos);

            // Preview Plan must ALWAYS succeed without any DNS or Security conflict
            let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
            let plan_pos = find_text_center(&out.shapes, "Preview Plan")
                .expect("Preview Plan button must exist");
            let _ = click_at(&ctx, &mut app, size, plan_pos);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while app.is_plan_review_loading() && std::time::Instant::now() < deadline {
                app.poll_worker_results(None);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(
                !app.is_plan_review_loading(),
                "Select All on {:?} plan review worker timed out",
                tab
            );
            if let Some(ActiveModal::PlanReview(ref modal)) = app.active_modal {
                let plan = modal
                    .plan
                    .as_ref()
                    .expect("Plan review modal must populate plan");
                assert!(
                    plan.success,
                    "Select All on {:?} caused plan conflict: {}",
                    tab, plan.message
                );
            }
            assert!(
                !app.status_is_error,
                "Select All on {:?} caused plan conflict: {}",
                tab, app.status_message
            );
            app.active_modal = None;
        }

        // Dry-run apply the combined Select-All set across ALL 11 tabs
        let dry_journal = Journal::new_dry_run();
        let keys: Vec<String> = app.selected_keys.iter().cloned().collect();
        assert!(
            keys.len() >= 45,
            "Expected broad selection across all tabs, got {}",
            keys.len()
        );
        let batch = invoke_tweak_batch(&keys, true, &dry_journal)
            .expect("Combined Select All across all tabs must pass dry-run batch apply");
        assert!(batch.success);

        // 2. Click "Deselect All" on every tab and confirm everything clears cleanly
        for tab in all_tweak_tabs {
            app.active_tab = tab;
            let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
            let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
            let desel_pos = find_text_center(&out.shapes, "Deselect All")
                .unwrap_or_else(|| panic!("Deselect All button must exist on {:?}", tab));
            let _ = click_at(&ctx, &mut app, size, desel_pos);
        }
        assert!(
            app.selected_keys.is_empty(),
            "Deselect All on all tabs must leave 0 selected keys, remaining: {:?}",
            app.selected_keys
        );
    }

    #[test]
    fn test_mutually_exclusive_tweaks_auto_resolve_in_gui() {
        let mut app = TweakToolApp::default();
        app.selected_keys.clear();

        let dns_keys = [
            "doh_encrypted",
            "dns_cf",
            "dns_cf_malware",
            "dns_cf_family",
            "dns_gg",
            "dns_quad9",
            "dns_adguard",
        ];
        for key in dns_keys {
            app.select_key(key);
            let active_dns: Vec<_> = app
                .selected_keys
                .iter()
                .filter(|k| TweakToolApp::is_dns_key(k))
                .collect();
            assert_eq!(active_dns.len(), 1, "Only one DNS option may be active");
            assert_eq!(active_dns[0], key);
            app.preview_plan();
            assert!(
                !app.status_is_error,
                "DNS '{}' failed plan: {}",
                key, app.status_message
            );
        }

        // Core Isolation vs Kernel DMA mutual exclusion
        app.select_key("coreisolation");
        assert!(app.selected_keys.contains("coreisolation"));
        assert!(!app.selected_keys.contains("harden_dma"));
        app.select_key("harden_dma");
        assert!(app.selected_keys.contains("harden_dma"));
        assert!(!app.selected_keys.contains("coreisolation"));
        app.preview_plan();
        assert!(
            !app.status_is_error,
            "Security toggle failed plan: {}",
            app.status_message
        );

        // msimode must always be ignored
        app.select_key("msimode");
        assert!(!app.selected_keys.contains("msimode"));
    }

    #[test]
    fn test_every_catalog_tweak_dry_run_and_plan_check() {
        let dry_journal = Journal::new_dry_run();
        let catalog = catalog_slice();
        let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

        for def in catalog {
            let keys = vec![def.key.to_string()];
            let plan = get_tweak_plan(&keys, &catalog_keys, true);
            if def.key == "msimode" || def.key == "large_system_cache" {
                assert!(!plan.success, "{} must be marked unsupported", def.key);
            } else {
                assert!(
                    plan.success,
                    "Tweak '{}' failed plan check: {}",
                    def.key, plan.message
                );
                let batch = invoke_tweak_batch(&keys, true, &dry_journal)
                    .unwrap_or_else(|e| panic!("Tweak '{}' dry-run failed: {}", def.key, e));
                assert!(batch.success, "Tweak '{}' dry-run item failed", def.key);
            }
        }
    }

    /// `accesskit_consumer` panics when a node moves to a new parent in the same update that
    /// removes its old parent, which used to crash the app while switching tabs or filters.
    #[test]
    fn test_accesskit_nodes_never_outlive_a_removed_parent() {
        use std::collections::HashMap;

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };

        let mut previous: HashMap<_, _> = HashMap::new();
        let mut moved = Vec::new();
        for lang in [AppLang::English, AppLang::Arabic] {
            for tab in ActiveTab::ALL {
                for filter in [RiskFilter::All, RiskFilter::Safe, RiskFilter::Caution] {
                    app.set_lang(lang);
                    app.set_active_tab(tab);
                    app.set_risk_filter(filter);
                    let out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    let update = out.platform_output.accesskit_update.unwrap();
                    let ids: HashSet<_> = update.nodes.iter().map(|(id, _)| *id).collect();
                    let parents: HashMap<_, _> = update
                        .nodes
                        .iter()
                        .flat_map(|(id, node)| node.children().iter().map(move |c| (*c, *id)))
                        .collect();
                    for (child, parent) in &parents {
                        if let Some(old) = previous.get(child) {
                            if old != parent && !ids.contains(old) {
                                moved.push(format!("{lang:?}/{tab:?}/{filter:?}: {child:?}"));
                            }
                        }
                    }
                    previous = parents;
                }
            }
        }
        assert!(
            moved.is_empty(),
            "{} node(s) moved out of a removed parent, e.g. {:?}",
            moved.len(),
            &moved[..moved.len().min(5)]
        );
    }

    #[test]
    fn test_accesskit_arabic_tree_has_logical_labels_and_zero_presentation_forms() {
        let mut app = TweakToolApp::default();
        app.set_lang(AppLang::Arabic);
        app.set_status(
            "تم إنشاء نقطة استعادة ويندوز بنجاح.",
            "Windows System Restore Point created successfully.",
            false,
        );
        app.startup_programs = Some(vec![StartupProgram {
            name: "SampleApp".to_string(),
            command: "C:\\Program Files\\Sample\\sample.exe".to_string(),
            command_kind: "String".to_string(),
            location: "HKCU Run".to_string(),
            reg_path: "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run".to_string(),
            enabled: true,
        }]);
        app.startup_selected_idx = Some(0);

        let ctx = egui::Context::default();
        ctx.enable_accesskit();

        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1040.0, 900.0),
            )),
            ..Default::default()
        };

        let all_tabs = [
            ActiveTab::Security,
            ActiveTab::Gaming,
            ActiveTab::CpuTune,
            ActiveTab::Cleanup,
            ActiveTab::Network,
            ActiveTab::Win11Ui,
            ActiveTab::Debloat,
            ActiveTab::Apps,
            ActiveTab::Startup,
            ActiveTab::Repair,
            ActiveTab::Hardening,
            ActiveTab::Restore,
        ];

        let presets = presets_map();
        let safe_preset_ar = presets["Safe"].name_ar.clone();
        let first_security_tweak_ar = find_tweak("safe").expect("safe tweak exists").name_ar;

        let mut seen_status_logical = false;
        let mut seen_preset_logical = false;
        let mut seen_tab_logical = false;
        let mut seen_tweak_checkbox_logical = false;
        let mut seen_startup_row_logical = false;
        let mut seen_startup_cmd_logical = false;

        for tab in all_tabs {
            app.active_tab = tab;
            let out = ctx.run(raw_input.clone(), |ctx| {
                app.render_ui(ctx);
            });
            let update = out
                .platform_output
                .accesskit_update
                .expect("AccessKit TreeUpdate must be generated when enabled");

            for (_, node) in &update.nodes {
                if let Some(name) = node.name() {
                    assert!(
                        !contains_presentation_forms(name),
                        "AccessKit node on {:?} leaked Presentation Forms-B: {:?}",
                        tab,
                        name
                    );
                    if name == "تم إنشاء نقطة استعادة ويندوز بنجاح." {
                        seen_status_logical = true;
                    }
                    if name == safe_preset_ar {
                        seen_preset_logical = true;
                    }
                    if name.starts_with(ActiveTab::Security.title(AppLang::Arabic)) {
                        seen_tab_logical = true;
                    }
                    if name == first_security_tweak_ar {
                        seen_tweak_checkbox_logical = true;
                    }
                    if name == "[مفعّل]  SampleApp (HKCU Run)" {
                        seen_startup_row_logical = true;
                    }
                    if name == "المسار: C:\\Program Files\\Sample\\sample.exe" {
                        seen_startup_cmd_logical = true;
                    }
                }
            }
        }

        assert!(
            seen_status_logical,
            "Expected logical Arabic status label in AccessKit tree"
        );
        assert!(
            seen_preset_logical,
            "Expected logical Arabic preset button in AccessKit tree"
        );
        assert!(
            seen_tab_logical,
            "Expected logical Arabic sidebar tab in AccessKit tree"
        );
        assert!(
            seen_tweak_checkbox_logical,
            "Expected logical Arabic tweak checkbox in AccessKit tree"
        );
        assert!(
            seen_startup_row_logical,
            "Expected logical Arabic startup row in AccessKit tree"
        );
        assert!(
            seen_startup_cmd_logical,
            "Expected logical Arabic startup command label in AccessKit tree"
        );
    }

    #[test]
    fn test_accesskit_root_language_tracks_app_lang_and_runtime_toggle() {
        let mut app = TweakToolApp::default();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();

        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1040.0, 720.0),
            )),
            ..Default::default()
        };

        // Default Arabic mode sets root language to "ar"
        app.set_lang(AppLang::Arabic);
        let out_ar = ctx.run(raw_input.clone(), |ctx| {
            app.render_ui(ctx);
        });
        let update_ar = out_ar
            .platform_output
            .accesskit_update
            .expect("AccessKit update expected in Arabic mode");
        let root_id = update_ar
            .tree
            .as_ref()
            .expect("Initial AccessKit update must include tree root")
            .root;
        let root_ar = update_ar
            .nodes
            .iter()
            .find(|(id, _)| *id == root_id)
            .map(|(_, node)| node)
            .expect("Root AccessKit node must exist in Arabic mode");
        assert_eq!(root_ar.language(), Some("ar"));

        // Switching to English updates root language to "en" on the next frame
        app.set_lang(AppLang::English);
        let out_en = ctx.run(raw_input.clone(), |ctx| {
            app.render_ui(ctx);
        });
        let update_en = out_en
            .platform_output
            .accesskit_update
            .expect("AccessKit update expected in English mode");
        let root_en = update_en
            .nodes
            .iter()
            .find(|(id, _)| *id == root_id)
            .map(|(_, node)| node)
            .expect("Root AccessKit node must exist in English mode");
        assert_eq!(root_en.language(), Some("en"));

        // Switching back to Arabic restores "ar"
        app.set_lang(AppLang::Arabic);
        let out_ar2 = ctx.run(raw_input, |ctx| {
            app.render_ui(ctx);
        });
        let update_ar2 = out_ar2
            .platform_output
            .accesskit_update
            .expect("AccessKit update expected after toggling back to Arabic");
        let root_ar2 = update_ar2
            .nodes
            .iter()
            .find(|(id, _)| *id == root_id)
            .map(|(_, node)| node)
            .expect("Root AccessKit node must exist after toggling back to Arabic");
        assert_eq!(root_ar2.language(), Some("ar"));
    }

    #[test]
    fn test_clipboard_copy_on_arabic_status_strip_yields_logical_unicode() {
        let mut app = TweakToolApp::default();
        app.set_lang(AppLang::Arabic);
        let ar_status = "تم إنشاء نقطة استعادة ويندوز بنجاح.";
        app.set_status(ar_status, "Restore point created.", false);

        let ctx = egui::Context::default();
        let size = egui::vec2(1040.0, 720.0);
        let base_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        // First frame measures TopBottomPanel::bottom height into PanelState;
        // second frame renders the full unclipped status strip.
        let _ = ctx.run(base_input.clone(), |ctx| {
            app.render_ui(ctx);
        });
        let out = ctx.run(base_input, |ctx| {
            app.render_ui(ctx);
        });
        let shaped_status = bidi::shape_arabic(ar_status);
        let status_pos = find_text_center(&out.shapes, &shaped_status)
            .expect("Shaped Arabic status strip must be rendered visually");

        let copy_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: vec![egui::Event::PointerMoved(status_pos), egui::Event::Copy],
            ..Default::default()
        };
        let copy_out = ctx.run(copy_input, |ctx| {
            app.render_ui(ctx);
        });

        assert_eq!(copy_out.platform_output.copied_text, ar_status);
        assert!(!contains_presentation_forms(
            &copy_out.platform_output.copied_text
        ));
    }

    #[test]
    fn test_card_frame_helpers_preserve_exact_geometry_and_fills() {
        let ctx = egui::Context::default();
        for theme in AppTheme::ALL {
            let palette = theme.palette();
            let _ = ctx.run(Default::default(), |ctx| {
                ctx.set_visuals(palette.to_visuals());
                egui::CentralPanel::default().show(ctx, |ui| {
                    let outer = panel_card_frame(ui, &palette);
                    assert_eq!(outer.fill, palette.card_fill);
                    assert_eq!(outer.rounding, egui::Rounding::same(10.0));
                    assert_eq!(outer.inner_margin, egui::Margin::symmetric(14.0, 12.0));
                    assert_eq!(outer.stroke, egui::Stroke::new(1.0_f32, palette.divider()));
                });
            });

            let inner = sub_card_frame(&palette);
            assert_eq!(inner.fill, palette.inner_card_fill);
            assert_eq!(inner.rounding, egui::Rounding::same(8.0));
            assert_eq!(inner.inner_margin, egui::Margin::symmetric(10.0, 8.0));
            assert_eq!(inner.stroke, egui::Stroke::new(1.0_f32, palette.divider()));
        }
    }

    #[test]
    fn test_startup_tab_deduplicates_loads_and_renders_loading_label() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Startup;
        app.startup_programs = None;
        app.startup_loading = true;
        app.set_status("حالة أولية", "Initial status", false);

        let ctx = egui::Context::default();
        let size = egui::vec2(1040.0, 900.0);
        let base_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        // Rendering multiple frames while a load is already in flight must not spawn duplicates
        // and must show the loading label instead of the empty-list placeholder.
        let out1 = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        let out2 = ctx.run(base_input, |ctx| app.render_ui(ctx));
        assert!(app.startup_loading);
        assert!(app.startup_programs.is_none());
        assert!(!app.is_busy);
        assert_eq!(app.status_message, "Initial status");
        assert!(find_text_center(&out1.shapes, "Loading startup programs...").is_some());
        assert!(find_text_center(&out1.shapes, "No startup programs found.").is_none());
        assert!(find_text_center(&out2.shapes, "Loading startup programs...").is_some());

        // Calling start_startup_programs_load while startup_loading is true is a no-op
        app.start_startup_programs_load(&ctx, true);
        assert!(!app.is_busy);
        assert_eq!(app.status_message, "Initial status");
    }

    #[test]
    fn test_startup_programs_loaded_message_updates_state_and_clamps_selection() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        let make_prog = |name: &str, enabled: bool| StartupProgram {
            name: name.to_string(),
            command: format!("C:\\Apps\\{}.exe", name),
            command_kind: "String".to_string(),
            location: "HKCU Run".to_string(),
            reg_path: "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run".to_string(),
            enabled,
        };

        // 1. Announced refresh clears selection, resets flags, and updates bilingual status
        app.startup_loading = true;
        app.is_busy = true;
        app.startup_selected_idx = Some(2);
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramsLoaded {
            result: Ok(vec![make_prog("AppA", true), make_prog("AppB", false)]),
            announce: true,
            clears_busy: true,
        });
        app.poll_worker_results(None);
        assert!(!app.startup_loading);
        assert!(!app.is_busy);
        assert_eq!(app.startup_selected_idx, None);
        assert_eq!(app.startup_programs.as_ref().map(Vec::len), Some(2));
        assert_eq!(
            app.status_message,
            "Startup programs list refreshed successfully."
        );
        app.set_lang(AppLang::Arabic);
        assert_eq!(
            app.status_message,
            "تم تحديث قائمة برامج بدء التشغيل بنجاح."
        );

        // 2. Non-announced load clears selection when prior index is out of bounds or absent
        app.startup_loading = true;
        app.startup_selected_idx = Some(5);
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramsLoaded {
            result: Ok(vec![make_prog("OnlyApp", true)]),
            announce: false,
            clears_busy: false,
        });
        app.poll_worker_results(None);
        assert!(!app.startup_loading);
        assert_eq!(app.startup_selected_idx, None);

        // 3. Initial load error populates empty Vec to avoid infinite per-frame retry loop
        app.set_lang(AppLang::English);
        app.startup_programs = None;
        app.startup_loading = true;
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramsLoaded {
            result: Err("registry access denied".to_string()),
            announce: false,
            clears_busy: false,
        });
        app.poll_worker_results(None);
        assert!(!app.startup_loading);
        assert_eq!(app.startup_programs, Some(Vec::new()));
        assert!(app.status_is_error);
        assert!(app
            .status_message
            .contains("Failed to query startup programs: registry access denied"));
    }

    #[test]
    fn test_startup_program_toggled_message_and_hklm_admin_gate() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        let hkcu_prog = StartupProgram {
            name: "UserApp".to_string(),
            command: "C:\\Users\\Test\\app.exe".to_string(),
            command_kind: "String".to_string(),
            location: "HKCU Run".to_string(),
            reg_path: "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run".to_string(),
            enabled: false,
        };
        let hklm_prog = StartupProgram {
            name: "SystemTool".to_string(),
            command: "C:\\Program Files\\Tool\\tool.exe".to_string(),
            command_kind: "String".to_string(),
            location: "HKLM Run".to_string(),
            reg_path: "HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run".to_string(),
            enabled: true,
        };

        // HKLM toggle without admin privileges is blocked synchronously without spawning worker
        let ctx = egui::Context::default();
        app.is_admin = false;
        app.start_startup_program_toggle(&ctx, hklm_prog, false);
        assert!(!app.is_busy);
        assert!(!app.startup_loading);
        assert!(app.status_is_error);
        assert!(app
            .status_message
            .contains("Administrator privileges are required"));

        // Toggle success updates list, re-resolves selection via toggled (name, location) fallback, and sets status
        app.is_busy = true;
        app.startup_loading = true;
        app.startup_selected_idx = Some(3);
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramToggled {
            name: "UserApp".to_string(),
            location: "HKCU Run".to_string(),
            enable: false,
            outcome: StartupToggleOutcome::Updated(vec![hkcu_prog.clone()]),
        });
        app.poll_worker_results(None);
        assert!(!app.is_busy);
        assert!(!app.startup_loading);
        assert!(!app.status_is_error);
        assert_eq!(app.startup_selected_idx, Some(0));
        assert_eq!(app.status_message, "Disabled startup program: UserApp");

        // Reload failure after toggle reports refresh error clearly without showing a success status
        app.is_busy = true;
        app.startup_loading = true;
        app.startup_selected_idx = Some(0);
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramToggled {
            name: "UserApp".to_string(),
            location: "HKCU Run".to_string(),
            enable: false,
            outcome: StartupToggleOutcome::RefreshFailed("registry query failed".to_string()),
        });
        app.poll_worker_results(None);
        assert!(!app.is_busy);
        assert!(!app.startup_loading);
        assert!(app.status_is_error);
        assert_eq!(app.startup_programs, Some(vec![hkcu_prog.clone()]));
        assert!(app
            .status_message
            .contains("failed to refresh list: registry query failed"));

        // Arabic refresh failure message is also flagged as an error
        app.set_lang(AppLang::Arabic);
        app.is_busy = true;
        app.startup_loading = true;
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramToggled {
            name: "UserApp".to_string(),
            location: "HKCU Run".to_string(),
            enable: true,
            outcome: StartupToggleOutcome::RefreshFailed("access denied".to_string()),
        });
        app.poll_worker_results(None);
        assert!(app.status_is_error);
        assert!(app
            .status_message
            .contains("فشل تحديث القائمة: access denied"));
        app.set_lang(AppLang::English);

        // Toggle success with empty reloaded list clears selection
        app.is_busy = true;
        app.startup_loading = true;
        app.startup_selected_idx = Some(0);
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramToggled {
            name: "UserApp".to_string(),
            location: "HKCU Run".to_string(),
            enable: true,
            outcome: StartupToggleOutcome::Updated(Vec::new()),
        });
        app.poll_worker_results(None);
        assert_eq!(app.startup_selected_idx, None);
        assert!(!app.status_is_error);
        assert_eq!(app.status_message, "Enabled startup program: UserApp");

        // Toggle error clears busy/loading and reports error
        app.is_busy = true;
        app.startup_loading = true;
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramToggled {
            name: "UserApp".to_string(),
            location: "HKCU Run".to_string(),
            enable: true,
            outcome: StartupToggleOutcome::ToggleFailed("lock timeout".to_string()),
        });
        app.poll_worker_results(None);
        assert!(!app.is_busy);
        assert!(!app.startup_loading);
        assert!(app.status_is_error);
        assert!(app
            .status_message
            .contains("Failed to toggle program state: lock timeout"));

        // Helper preserves reload error instead of swallowing it
        let updated = execute_startup_program_toggle(
            || Ok::<(), &str>(()),
            || Ok::<Vec<StartupProgram>, &str>(vec![hkcu_prog.clone()]),
        );
        assert_eq!(updated, StartupToggleOutcome::Updated(vec![hkcu_prog]));

        let refresh_err = execute_startup_program_toggle(
            || Ok::<(), &str>(()),
            || Err::<Vec<StartupProgram>, &str>("enumeration denied"),
        );
        assert_eq!(
            refresh_err,
            StartupToggleOutcome::RefreshFailed("enumeration denied".to_string())
        );

        let toggle_err = execute_startup_program_toggle(
            || Err::<(), &str>("write failed"),
            || Ok::<Vec<StartupProgram>, &str>(Vec::new()),
        );
        assert_eq!(
            toggle_err,
            StartupToggleOutcome::ToggleFailed("write failed".to_string())
        );
    }

    #[test]
    fn test_startup_toggle_retracks_selection_across_reorder_and_hives() {
        let mut app = TweakToolApp::new_without_background_workers();
        app.set_lang(AppLang::English);

        let make_prog = |name: &str, location: &str, enabled: bool| StartupProgram {
            name: name.to_string(),
            command: format!("C:\\Apps\\{}.exe", name),
            command_kind: "String".to_string(),
            location: location.to_string(),
            reg_path: if location.starts_with("HKLM") {
                "HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run".to_string()
            } else {
                "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run".to_string()
            },
            enabled,
        };

        // 1. Disabling index 0 moves it from enabled block to disabled block;
        //    selection must stay anchored to ("AppA", "HKCU Run") instead of retargeting to "AppB".
        app.startup_programs = Some(vec![
            make_prog("AppA", "HKCU Run", true),
            make_prog("AppB", "HKCU Run", true),
            make_prog("AppC", "HKCU Run", false),
        ]);
        app.startup_selected_idx = Some(0);
        app.is_busy = true;
        app.startup_loading = true;
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramToggled {
            name: "AppA".to_string(),
            location: "HKCU Run".to_string(),
            enable: false,
            outcome: StartupToggleOutcome::Updated(vec![
                make_prog("AppB", "HKCU Run", true),
                make_prog("AppC", "HKCU Run", false),
                make_prog("AppA", "HKCU Run", false),
            ]),
        });
        app.poll_worker_results(None);
        assert_eq!(app.startup_selected_idx, Some(2));
        let selected = app
            .startup_programs
            .as_ref()
            .and_then(|progs| progs.get(2))
            .expect("re-resolved program must exist");
        assert_eq!(selected.name, "AppA");
        assert_eq!(selected.location, "HKCU Run");
        assert!(!selected.enabled);

        // 2. Duplicate program names in different hives/locations remain distinct.
        app.startup_programs = Some(vec![
            make_prog("SharedApp", "HKCU Run", true),
            make_prog("SharedApp", "HKLM Run", true),
            make_prog("OtherApp", "HKCU Run", false),
        ]);
        app.startup_selected_idx = Some(0);
        app.is_busy = true;
        app.startup_loading = true;
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramToggled {
            name: "SharedApp".to_string(),
            location: "HKCU Run".to_string(),
            enable: false,
            outcome: StartupToggleOutcome::Updated(vec![
                make_prog("SharedApp", "HKLM Run", true),
                make_prog("OtherApp", "HKCU Run", false),
                make_prog("SharedApp", "HKCU Run", false),
            ]),
        });
        app.poll_worker_results(None);
        assert_eq!(app.startup_selected_idx, Some(2));
        let selected_hkcu = app
            .startup_programs
            .as_ref()
            .and_then(|progs| progs.get(2))
            .expect("HKCU duplicate must remain selected");
        assert_eq!(selected_hkcu.name, "SharedApp");
        assert_eq!(selected_hkcu.location, "HKCU Run");

        // 3. When the selected program is absent from the toggled reload, selection clears to None
        //    rather than retargeting onto another remaining entry.
        app.startup_programs = Some(vec![
            make_prog("RemovedApp", "HKCU Run", true),
            make_prog("RemainingApp", "HKCU Run", true),
        ]);
        app.startup_selected_idx = Some(0);
        app.is_busy = true;
        app.startup_loading = true;
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramToggled {
            name: "RemovedApp".to_string(),
            location: "HKCU Run".to_string(),
            enable: false,
            outcome: StartupToggleOutcome::Updated(vec![make_prog(
                "RemainingApp",
                "HKCU Run",
                true,
            )]),
        });
        app.poll_worker_results(None);
        assert_eq!(app.startup_selected_idx, None);
    }

    #[test]
    fn test_startup_silent_reload_retracks_and_clears_missing_selection() {
        let mut app = TweakToolApp::new_without_background_workers();
        app.set_lang(AppLang::English);

        let make_prog = |name: &str, location: &str, enabled: bool| StartupProgram {
            name: name.to_string(),
            command: format!("C:\\Apps\\{}.exe", name),
            command_kind: "String".to_string(),
            location: location.to_string(),
            reg_path: if location.starts_with("HKLM") {
                "HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run".to_string()
            } else {
                "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run".to_string()
            },
            enabled,
        };

        // Direct helper check: exact (name, location) match only
        let sample = vec![
            make_prog("SameName", "HKLM Run", true),
            make_prog("SameName", "HKCU Run", false),
        ];
        assert_eq!(
            resolve_startup_selection_idx(&sample, "SameName", "HKCU Run"),
            Some(1)
        );
        assert_eq!(
            resolve_startup_selection_idx(&sample, "SameName", "HKLM Run (32-bit)"),
            None
        );
        assert_eq!(
            resolve_startup_selection_idx(&[], "SameName", "HKCU Run"),
            None
        );

        // 1. Silent reload preserves selection across reorder while distinguishing hives
        app.startup_programs = Some(vec![
            make_prog("SameName", "HKCU Run", true),
            make_prog("SameName", "HKLM Run", true),
            make_prog("Beta", "HKCU Run", true),
        ]);
        app.startup_selected_idx = Some(0);
        app.startup_loading = true;
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramsLoaded {
            result: Ok(vec![
                make_prog("SameName", "HKLM Run", true),
                make_prog("Beta", "HKCU Run", true),
                make_prog("SameName", "HKCU Run", false),
            ]),
            announce: false,
            clears_busy: false,
        });
        app.poll_worker_results(None);
        assert!(!app.startup_loading);
        assert_eq!(app.startup_selected_idx, Some(2));

        // 2. Silent reload clears selection to None when the selected program disappears
        app.startup_loading = true;
        let _ = app.worker_tx.send(WorkerMessage::StartupProgramsLoaded {
            result: Ok(vec![
                make_prog("SameName", "HKLM Run", true),
                make_prog("Beta", "HKCU Run", true),
            ]),
            announce: false,
            clears_busy: false,
        });
        app.poll_worker_results(None);
        assert!(!app.startup_loading);
        assert_eq!(app.startup_selected_idx, None);
    }

    #[test]
    fn test_startup_tab_async_initial_load_and_refresh_complete_via_worker() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Startup;
        assert!(app.startup_programs.is_none());
        assert!(!app.startup_loading);

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1040.0, 900.0),
            )),
            ..Default::default()
        };

        // First render dispatches background load without blocking the UI thread
        let _ = ctx.run(raw_input, |ctx| app.render_ui(ctx));
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(app.startup_programs.is_some());
        assert!(!app.startup_loading);
        assert!(!app.is_busy);

        // Explicit async refresh sets busy/loading and completes via worker channel
        app.start_startup_programs_load(&ctx, true);
        assert!(app.startup_loading);
        assert!(app.is_busy);
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.startup_loading);
        assert!(!app.is_busy);
        assert!(app
            .status_message
            .contains("Startup programs list refreshed successfully"));
    }

    fn unique_test_session_path(label: &str) -> std::path::PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!(
                "win_tweak_gui_session_{}_{}_{}",
                label,
                std::process::id(),
                id
            ))
            .join("relaunch_session.json")
    }

    #[test]
    fn test_relaunch_session_round_trip_restores_state_and_deletes_file() {
        let path = unique_test_session_path("round_trip");
        let now = 1_700_000_100;

        let mut source = TweakToolApp::default();
        wait_for_worker_idle(&mut source, std::time::Duration::from_secs(60));
        source.selected_keys.clear();
        source.select_key("telemetry");
        source.select_key("gamemode");
        source.active_tab = ActiveTab::Gaming;
        source.theme = AppTheme::CyberNeon;
        source.search_query = "latency".to_string();
        source.apps_selected.insert("Git.Git".to_string());
        source.apps_selected.insert("Discord.Discord".to_string());

        let captured = source.capture_relaunch_session(now);
        assert!(save_relaunch_session_to(&path, &captured));
        assert!(path.exists());

        let mut restored = TweakToolApp::default();
        wait_for_worker_idle(&mut restored, std::time::Duration::from_secs(60));
        restored.set_lang(AppLang::English);

        assert!(restored.restore_relaunch_session_from(&path, now + 30));
        assert!(!path.exists(), "session file must be deleted after consume");
        assert_eq!(restored.active_tab, ActiveTab::Gaming);
        assert_eq!(restored.theme, AppTheme::CyberNeon);
        assert_eq!(restored.search_query, "latency");
        assert_eq!(
            restored.selected_keys,
            HashSet::from(["telemetry".to_string(), "gamemode".to_string()])
        );
        assert_eq!(
            restored.apps_selected,
            HashSet::from(["Git.Git".to_string(), "Discord.Discord".to_string()])
        );
        assert!(!restored.status_is_error);
        assert_eq!(
            restored.status_message,
            "Elevated to Administrator and restored your previous session."
        );
        restored.set_lang(AppLang::Arabic);
        assert_eq!(
            restored.status_message,
            "تمت الترقية لمسؤول واستعادة جلستك السابقة."
        );

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_relaunch_session_expired_or_malformed_falls_back_and_cleans_up() {
        let expired_path = unique_test_session_path("expired");
        let now = 1_700_000_500;
        let expired = RelaunchSession {
            selected_keys: vec!["gamemode".to_string()],
            active_tab: ActiveTab::Network,
            theme: AppTheme::MidnightOled,
            search_query: "dns".to_string(),
            apps_selected: vec!["Git.Git".to_string()],
            saved_at_unix_secs: now - (RELAUNCH_SESSION_MAX_AGE_SECS + 1),
        };
        assert!(save_relaunch_session_to(&expired_path, &expired));

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        let default_keys = app.selected_keys.clone();
        assert!(!app.restore_relaunch_session_from(&expired_path, now));
        assert!(
            !expired_path.exists(),
            "expired session file must still be deleted"
        );
        assert_eq!(app.selected_keys, default_keys);
        assert_eq!(app.active_tab, ActiveTab::Security);
        assert_eq!(app.theme, AppTheme::DarkObsidian);
        assert!(app.search_query.is_empty());
        assert!(app.apps_selected.is_empty());
        let _ = std::fs::remove_dir_all(expired_path.parent().unwrap());

        let malformed_path = unique_test_session_path("malformed");
        std::fs::create_dir_all(malformed_path.parent().unwrap()).unwrap();
        std::fs::write(&malformed_path, "{ not valid json").unwrap();
        assert!(!app.restore_relaunch_session_from(&malformed_path, now));
        assert!(
            !malformed_path.exists(),
            "malformed session file must still be deleted"
        );
        assert_eq!(app.selected_keys, default_keys);
        let _ = std::fs::remove_dir_all(malformed_path.parent().unwrap());
    }

    #[test]
    fn test_relaunch_session_filters_retired_unknown_and_conflicting_keys() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));

        let session = RelaunchSession {
            selected_keys: vec![
                "msimode".to_string(),
                "large_system_cache".to_string(),
                "nonexistent_tweak_key".to_string(),
                "dns_cf".to_string(),
                "dns_gg".to_string(),
                "coreisolation".to_string(),
                "harden_dma".to_string(),
                "telemetry".to_string(),
            ],
            active_tab: ActiveTab::Hardening,
            theme: AppTheme::MidnightOled,
            search_query: String::new(),
            apps_selected: Vec::new(),
            saved_at_unix_secs: 1_700_000_000,
        };

        app.apply_relaunch_session(session);
        assert!(!app.selected_keys.contains("msimode"));
        assert!(!app.selected_keys.contains("large_system_cache"));
        assert!(!app.selected_keys.contains("nonexistent_tweak_key"));
        assert!(app.selected_keys.contains("telemetry"));
        assert!(!app.selected_keys.contains("dns_cf"));
        assert!(app.selected_keys.contains("dns_gg"));
        assert!(!app.selected_keys.contains("coreisolation"));
        assert!(app.selected_keys.contains("harden_dma"));
    }

    #[test]
    fn test_relaunch_as_admin_cancel_deletes_saved_session() {
        let path = unique_test_session_path("uac_cancel");
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Cleanup;
        app.search_query = "cache".to_string();

        let saw_file_during_relaunch =
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let captured_args = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let saw_flag = std::sync::Arc::clone(&saw_file_during_relaunch);
        let args_slot = std::sync::Arc::clone(&captured_args);
        let check_path = path.clone();

        app.start_relaunch_as_admin_with(None, Some(path.clone()), move |args| {
            *args_slot.lock().unwrap() = args.to_string();
            saw_flag.store(check_path.exists(), std::sync::atomic::Ordering::SeqCst);
            false
        });
        assert!(
            app.is_busy,
            "relaunch worker must mark UI busy while UAC runs"
        );

        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));

        assert!(!app.is_busy, "AdminRelaunchComplete must clear busy state");
        assert_eq!(*captured_args.lock().unwrap(), RELAUNCH_ADMIN_ARGS);
        assert!(
            saw_file_during_relaunch.load(std::sync::atomic::Ordering::SeqCst),
            "session file must be persisted before ShellExecuteW"
        );
        assert!(
            !path.exists(),
            "session file must be deleted immediately on UAC cancel"
        );
        assert!(app.status_is_error);
        assert_eq!(app.status_message, "UAC elevation was cancelled or failed.");

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_worker_message_ram_flushed_updates_state_and_status() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.is_busy = true;

        app.worker_tx
            .send(WorkerMessage::RamFlushed {
                trimmed: 17,
                process_memory_mb: (42.5, 18.25),
            })
            .unwrap();
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert_eq!(app.process_memory_mb, (42.5, 18.25));
        assert!(!app.status_is_error);
        assert_eq!(
            app.status_message,
            "Trimmed working sets of 17 processes successfully (42.50 MB). Standby list was not purged."
        );

        app.set_lang(AppLang::Arabic);
        assert_eq!(
            app.status_message,
            "تم تحرير ذاكرة العمل لـ 17 عملية بنجاح (42.50 MB). لم يتم تفريغ Standby list."
        );
    }

    #[test]
    fn test_worker_message_admin_relaunch_complete_handles_failure_and_success() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.is_busy = true;

        app.worker_tx
            .send(WorkerMessage::AdminRelaunchComplete { succeeded: false })
            .unwrap();
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert_eq!(app.status_message, "UAC elevation was cancelled or failed.");

        app.set_lang(AppLang::Arabic);
        assert_eq!(
            app.status_message,
            "تم إلغاء أو فشل طلب الترقية لمسؤول (UAC)."
        );

        app.is_busy = true;
        assert!(app.handle_admin_relaunch_complete(true));
        assert!(!app.is_busy);
    }

    #[test]
    fn test_admin_relaunch_waits_for_pending_language_preference() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        let observed = std::sync::Arc::new(std::sync::Mutex::new(None));
        let writer_observed = observed.clone();
        let writer = LangPrefWriter::spawn_with(move |lang| {
            *writer_observed.lock().unwrap() = Some(lang);
        })
        .expect("LangPrefWriter should spawn");
        assert!(writer.send(AppLang::Arabic));
        app.lang_pref_writer = Some(writer);
        let (seen_tx, seen_rx) = mpsc::channel();

        app.start_relaunch_as_admin_with(None, None, move |_| {
            let _ = seen_tx.send(*observed.lock().unwrap());
            false
        });

        assert_eq!(
            seen_rx.recv_timeout(std::time::Duration::from_secs(5)),
            Ok(Some(AppLang::Arabic))
        );
        assert!(app.lang_pref_writer.is_some());
    }

    #[test]
    fn test_lang_pref_writer_persists_latest_click_in_order() {
        let path = unique_test_session_path("lang_pref_order")
            .parent()
            .unwrap()
            .join("language.txt");

        {
            let writer =
                LangPrefWriter::spawn_for_path(path.clone()).expect("LangPrefWriter should spawn");
            for lang in [
                AppLang::English,
                AppLang::Arabic,
                AppLang::English,
                AppLang::Arabic,
                AppLang::English,
            ] {
                assert!(writer.send(lang));
            }
        }
        let saved = std::fs::read_to_string(&path).expect("language.txt should be written");
        assert_eq!(parse_lang_pref(&saved), Some(AppLang::English));

        let observed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let observed_clone = std::sync::Arc::clone(&observed);
        let (first_started_tx, first_started_rx) = mpsc::channel();
        let (release_first_tx, release_first_rx) = mpsc::channel();
        let first_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let first_done_clone = std::sync::Arc::clone(&first_done);

        {
            let writer = LangPrefWriter::spawn_with(move |lang| {
                observed_clone.lock().unwrap().push(lang);
                if !first_done_clone.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    let _ = first_started_tx.send(());
                    let _ = release_first_rx.recv();
                }
            })
            .expect("LangPrefWriter should spawn");
            // Drop the sender before the writer joins if an assertion fails.
            let release_first_tx = release_first_tx;

            assert!(writer.send(AppLang::English));
            first_started_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .expect("first write should start on background thread");
            // Rapidly toggle while the first write is in flight; final write must be Arabic.
            assert!(writer.send(AppLang::Arabic));
            assert!(writer.send(AppLang::English));
            assert!(writer.send(AppLang::Arabic));
            let _ = release_first_tx.send(());
        }

        let writes = observed.lock().unwrap();
        assert_eq!(writes.first(), Some(&AppLang::English));
        assert_eq!(writes.last(), Some(&AppLang::Arabic));
        assert_eq!(
            writes.len(),
            2,
            "queued rapid toggles should coalesce to latest"
        );

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_live_state_badges_filters_blocked_banner_and_selection_independence() {
        let mut app = TweakToolApp::default();
        // Generous timeout: the startup probe is slow when the whole suite runs in parallel.
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(90));
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Security;

        // Startup worker must populate live state for all 71 catalog tweaks
        assert_eq!(app.live_states.len(), catalog_slice().len());

        // Inject a GPO read-back block on "telemetry" while keeping selected_keys independent
        let prev_selected = app.selected_keys.clone();
        app.last_apply_blocks.insert(
            "telemetry".to_string(),
            (
                WriteBlockCause::GroupPolicy,
                "Post-write read-back failed: AllowTelemetry reverted by Group Policy".to_string(),
            ),
        );
        assert_eq!(app.selected_keys, prev_selected);
        assert_eq!(
            app.effective_live_status("telemetry"),
            Some(TweakLiveStatus::Blocked)
        );

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 1600.0),
            )),
            ..Default::default()
        };

        // Filter to Blocked -> only telemetry renders, with Blocked (GPO) badge & inline alert
        app.set_live_state_filter(LiveStateFilter::Blocked);
        // Warmup frame: layout helpers cache measurements on the first pass.
        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let out_en = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out_en.shapes, "Blocked (GPO)").is_some());
        assert!(find_text_center(
            &out_en.shapes,
            // The alert wraps at narrower content widths, so match its leading words only.
            "⚠ Post-write read-back"
        )
        .is_some());

        // Switch to Arabic and verify AccessKit exposes logical names without presentation forms
        app.set_lang(AppLang::Arabic);
        let out_ar = ctx.run(raw_input, |ctx| app.render_ui(ctx));
        let update = out_ar
            .platform_output
            .accesskit_update
            .expect("AccessKit update expected");
        for (_, node) in &update.nodes {
            if let Some(name) = node.name() {
                assert!(
                    !contains_presentation_forms(name),
                    "Live state Arabic UI leaked Presentation Forms into AccessKit: {:?}",
                    name
                );
            }
        }
    }

    #[test]
    fn test_plan_review_modal_loading_ready_and_stale_request_ignored() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.is_admin = true;
        app.selected_keys = ["telemetry", "fast_startup", "debloat"]
            .into_iter()
            .map(String::from)
            .collect();

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };

        // Build a deterministic plan + diff payload
        let catalog = catalog_slice();
        let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();
        let keys = app.ordered_selected_keys();
        let plan = get_tweak_plan(&keys, &catalog_keys, true);
        let diff_report = ProfileDiffReport {
            profile_path: None,
            total_options: keys.len(),
            checksum_verified: None,
            expected_checksum: None,
            calculated_checksum: None,
            items: vec![
                win_tweak_core::models::RegistryDiffItem {
                    tweak_key: "telemetry".to_string(),
                    path: "HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection"
                        .to_string(),
                    name: "AllowTelemetry".to_string(),
                    kind: "DWord".to_string(),
                    current_value: Some(1.into()),
                    proposed_value: 0.into(),
                    will_change: true,
                },
                win_tweak_core::models::RegistryDiffItem {
                    tweak_key: "fast_startup".to_string(),
                    path: "HKLM\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Power"
                        .to_string(),
                    name: "HiberbootEnabled".to_string(),
                    kind: "DWord".to_string(),
                    current_value: Some(0.into()),
                    proposed_value: 0.into(),
                    will_change: false,
                },
            ],
            changes_count: 1,
            unchanged_count: 1,
            uncovered_operations: vec![
                "debloat: Removes user-installed bloatware packages via PowerShell AppX cmdlets"
                    .to_string(),
            ],
        };

        // Deterministically verify loading spinner UI and stale request_id filtering
        let deterministic_req_id = 9001;
        app.active_modal = Some(ActiveModal::PlanReview(Box::new(
            PlanReviewModalState::loading(deterministic_req_id, true, keys.clone()),
        )));
        assert!(!app.is_busy);
        assert!(app.is_plan_review_loading());

        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let loading_out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(
            &loading_out.shapes,
            "Analyzing execution plan and computing dry-run registry diffs..."
        )
        .is_some());

        // Stale request_id must be ignored while modal remains in loading state
        let _ = app.worker_tx.send(WorkerMessage::PlanPreviewReady {
            request_id: deterministic_req_id + 1,
            plan: plan.clone(),
            diff: Ok(diff_report.clone()),
        });
        app.poll_worker_results(None);
        assert!(app.is_plan_review_loading());

        let (unsupported, irreversible, _sensitive, restart) =
            review_modal::plan_warning_summary(&plan);
        assert_eq!(unsupported, 0);
        assert!(irreversible >= 1, "debloat must be marked irreversible");
        assert!(restart >= 1, "fast_startup must require restart");

        // Verify diff filtering helper
        assert_eq!(
            review_modal::filter_diff_items(&diff_report, true, "").len(),
            1
        );
        assert_eq!(
            review_modal::filter_diff_items(&diff_report, false, "").len(),
            2
        );
        assert_eq!(
            review_modal::filter_diff_items(&diff_report, false, "Hiberboot").len(),
            1
        );

        let _ = app.worker_tx.send(WorkerMessage::PlanPreviewReady {
            request_id: deterministic_req_id,
            plan,
            diff: Ok(diff_report),
        });
        app.poll_worker_results(None);
        assert!(!app.is_plan_review_loading());

        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let ready_out = ctx.run(raw_input, |ctx| app.render_ui(ctx));
        assert!(find_text_center(&ready_out.shapes, "AllowTelemetry").is_some());
        assert!(find_text_center(&ready_out.shapes, "Confirm & Apply (3)").is_some());

        // End-to-end background worker test via open_plan_review must not spawn apply batch
        app.open_plan_review(&ctx, true);
        assert!(!app.is_busy);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.is_plan_review_loading() && std::time::Instant::now() < deadline {
            app.poll_worker_results(None);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!app.is_plan_review_loading());
        assert!(!app.is_busy);
    }

    #[test]
    fn test_restore_confirm_modal_and_pending_restart_banner() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.is_admin = true;
        app.last_snapshot =
            Some("C:\\Users\\Test\\WindowsTweakTool_Backup\\snapshot_001.json".to_string());

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };

        // Opening restore confirmation modal must not spawn restore worker
        app.open_restore_confirm();
        assert!(!app.is_busy);
        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let modal_out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&modal_out.shapes, "Confirm & Restore").is_some());
        assert!(find_text_center(&modal_out.shapes, "snapshot_001.json").is_some());

        // Close modal and simulate ApplyComplete with restart-requiring tweaks
        app.active_modal = None;
        let batch = BatchResult {
            partial_rollback_key: None,
            verified_count: 2,
            blocked_count: 0,
            success: true,
            results: vec![
                win_tweak_core::operations::BatchResultItem {
                    key: "fast_startup".to_string(),
                    status: win_tweak_core::operations::BatchItemStatus::Applied,
                    success: true,
                    message: "Applied".to_string(),
                    reversible: true,
                    verified: true,
                    block_cause: None,
                },
                win_tweak_core::operations::BatchResultItem {
                    key: "telemetry".to_string(),
                    status: win_tweak_core::operations::BatchItemStatus::Applied,
                    success: true,
                    message: "Applied".to_string(),
                    reversible: true,
                    verified: true,
                    block_cause: None,
                },
            ],
            snapshot_path: None,
            message: "Applied 2 tweaks".to_string(),
            title: "Done".to_string(),
            icon: "Information".to_string(),
        };
        let _ = app.worker_tx.send(WorkerMessage::ApplyComplete {
            result: Ok(batch),
            error_ar: None,
            enable_auto_booster: false,
            enable_auto_ram: false,
            restore_point_notice: None,
            restore_daemon_on_failure: None,
        });
        app.poll_worker_results(None);
        assert_eq!(app.pending_restart_keys, vec!["fast_startup".to_string()]);

        let banner_out = ctx.run(raw_input, |ctx| app.render_ui(ctx));
        assert!(
            find_text_center(&banner_out.shapes, "Restart Required: 1 applied tweak(s)").is_some()
        );
        assert!(find_text_center(&banner_out.shapes, "Dismiss").is_some());
    }

    #[test]
    fn test_modals_and_restart_banner_arabic_accesskit_and_all_themes() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.is_admin = true;
        app.pending_restart_keys = vec!["fast_startup".to_string(), "gamemode".to_string()];

        let catalog = catalog_slice();
        let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();
        let keys = vec![
            "telemetry".to_string(),
            "fast_startup".to_string(),
            "debloat".to_string(),
        ];
        let plan = get_tweak_plan(&keys, &catalog_keys, true);
        let diff_report = ProfileDiffReport {
            profile_path: None,
            total_options: keys.len(),
            checksum_verified: None,
            expected_checksum: None,
            calculated_checksum: None,
            items: vec![win_tweak_core::models::RegistryDiffItem {
                tweak_key: "telemetry".to_string(),
                path: "HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection".to_string(),
                name: "AllowTelemetry".to_string(),
                kind: "DWord".to_string(),
                current_value: None,
                proposed_value: 0.into(),
                will_change: true,
            }],
            changes_count: 1,
            unchanged_count: 0,
            uncovered_operations: vec!["debloat: Removes user-installed bloatware".to_string()],
        };

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };

        let themes = AppTheme::ALL;
        let langs = [AppLang::Arabic, AppLang::English];

        for theme in themes {
            app.theme = theme;
            for lang in langs {
                app.set_lang(lang);

                // 1. Plan review modal (Diffs tab + Advisories tab)
                let mut state = PlanReviewModalState::loading(1, true, keys.clone());
                state.apply_result(plan.clone(), Ok(diff_report.clone()));
                state.active_tab = review_modal::ReviewModalTab::Diffs;
                app.active_modal = Some(ActiveModal::PlanReview(Box::new(state)));

                let out_diffs = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                let update_diffs = out_diffs
                    .platform_output
                    .accesskit_update
                    .expect("AccessKit update expected for plan review diffs tab");
                for (_, node) in &update_diffs.nodes {
                    if let Some(name) = node.name() {
                        assert!(
                            !contains_presentation_forms(name),
                            "AccessKit node leaked Presentation Forms-B in diffs modal ({:?}, {:?}): {:?}",
                            theme,
                            lang,
                            name
                        );
                    }
                }

                if let Some(ActiveModal::PlanReview(ref mut m)) = app.active_modal {
                    m.active_tab = review_modal::ReviewModalTab::Advisories;
                }
                let out_adv = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                let update_adv = out_adv
                    .platform_output
                    .accesskit_update
                    .expect("AccessKit update expected for plan review advisories tab");
                for (_, node) in &update_adv.nodes {
                    if let Some(name) = node.name() {
                        assert!(
                            !contains_presentation_forms(name),
                            "AccessKit node leaked Presentation Forms-B in advisories modal ({:?}, {:?}): {:?}",
                            theme,
                            lang,
                            name
                        );
                    }
                }

                // 2. Restore confirmation modal
                app.open_restore_confirm();
                let out_restore = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                let update_restore = out_restore
                    .platform_output
                    .accesskit_update
                    .expect("AccessKit update expected for restore confirm modal");
                for (_, node) in &update_restore.nodes {
                    if let Some(name) = node.name() {
                        assert!(
                            !contains_presentation_forms(name),
                            "AccessKit node leaked Presentation Forms-B in restore modal ({:?}, {:?}): {:?}",
                            theme,
                            lang,
                            name
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn test_arabic_modal_banners_and_status_disable_ltr_rewrap_across_resolutions() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::Arabic);
        app.pending_restart_keys = vec![
            "telemetry".to_string(),
            "debloat".to_string(),
            "hags".to_string(),
        ];
        app.set_status(
            "فشل تطبيق بعض التعديلات (Testsigning). يرجى مراجعة تفاصيل الدفعة قبل إعادة المحاولة.",
            "Some tweaks failed (Testsigning). Review batch details before retrying.",
            true,
        );

        let keys = vec!["telemetry".to_string(), "debloat".to_string()];
        let catalog_keys: Vec<&str> = catalog_slice().iter().map(|d| d.key).collect();
        let plan = get_tweak_plan(&keys, &catalog_keys, true);

        let viewports = [
            (1024.0_f32, 768.0_f32, 1.0_f32),
            (1024.0, 768.0, 1.5),
            (1280.0, 720.0, 1.25),
            (1366.0, 768.0, 1.5),
            (1920.0, 1080.0, 1.5),
            (2560.0, 1440.0, 2.0),
        ];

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

        let assert_no_arabic_ltr_rewrap = |out: &egui::FullOutput, label: &str| {
            let mut shapes = Vec::new();
            for clipped in &out.shapes {
                collect_text_shapes(&clipped.shape, &mut shapes);
            }
            for ts in shapes {
                let text = ts.galley.text();
                if contains_presentation_forms(text) {
                    let explicit_lines = text.split('\n').count();
                    assert_eq!(
                        ts.galley.rows.len(),
                        explicit_lines,
                        "{}: egui LTR re-wrapped shaped Arabic ({} rows vs {} explicit lines): {:?}",
                        label,
                        ts.galley.rows.len(),
                        explicit_lines,
                        text
                    );
                }
            }
            if let Some(update) = &out.platform_output.accesskit_update {
                for (_, node) in &update.nodes {
                    if let Some(name) = node.name() {
                        assert!(
                            !contains_presentation_forms(name),
                            "{}: AccessKit leaked presentation forms: {:?}",
                            label,
                            name
                        );
                    }
                }
            }
        };

        for (phys_w, phys_h, scale) in viewports {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(phys_w / scale, phys_h / scale),
                )),
                ..Default::default()
            };
            raw_input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(scale);

            // 1. Loading modal notice + pending restart banner + status region
            app.active_modal = Some(ActiveModal::PlanReview(Box::new(
                PlanReviewModalState::loading(1, true, keys.clone()),
            )));
            let out_loading = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
            assert_no_arabic_ltr_rewrap(
                &out_loading,
                &format!("loading {}x{}@{}x", phys_w, phys_h, scale),
            );

            // 2. Plan warning banner + registry diff error notice
            let mut err_state = PlanReviewModalState::loading(2, true, keys.clone());
            err_state.apply_result(
                plan.clone(),
                Err("Access denied reading HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection".to_string()),
            );
            err_state.active_tab = review_modal::ReviewModalTab::Diffs;
            app.active_modal = Some(ActiveModal::PlanReview(Box::new(err_state)));
            let out_diff_err = ctx.run(raw_input, |ctx| app.render_ui(ctx));
            assert_no_arabic_ltr_rewrap(
                &out_diff_err,
                &format!("diff_err {}x{}@{}x", phys_w, phys_h, scale),
            );
        }
    }

    #[test]
    fn test_theme_palettes_meet_wcag_aa_contrast() {
        for theme in AppTheme::ALL {
            let p = theme.palette();
            let visuals = p.to_visuals();
            let surfaces = [
                ("panel_fill", p.panel_fill),
                ("window_fill", p.window_fill),
                ("card_fill", p.card_fill),
                ("inner_card_fill", p.inner_card_fill),
                ("inactive_bg", p.inactive_bg),
                ("hovered_bg", p.hovered_bg),
                ("modal_surface", p.modal_surface),
                ("modal_header_fill", p.modal_header_fill),
            ];

            // WCAG 2.2 AA 1.4.3: Normal text >= 4.5:1 across all surfaces
            for (surface_name, bg) in surfaces {
                for (fg_name, fg) in [
                    ("text_primary", p.text_primary),
                    ("text_muted", p.text_muted),
                    ("danger_fg", p.danger_fg),
                    ("success_fg", p.success_fg),
                    ("warning_fg", p.warning_fg),
                    ("info_fg", p.info_fg),
                ] {
                    let ratio = theme::contrast_ratio(fg, bg);
                    assert!(
                        ratio >= 4.5,
                        "{:?}: {} on {} contrast {:.2} < 4.5",
                        theme,
                        fg_name,
                        surface_name,
                        ratio
                    );
                }

                // WCAG 2.2 AA 1.4.11: Non-text UI boundaries & focus indicator >= 3.0:1
                for (stroke_name, stroke_color) in [
                    ("inactive_border", p.inactive_border),
                    ("hovered_border", p.hovered_border),
                    ("focus_stroke", p.focus_stroke),
                    ("modal_border", p.modal_border),
                ] {
                    let ratio = theme::contrast_ratio(stroke_color, bg);
                    assert!(
                        ratio >= 3.0,
                        "{:?}: {} on {} contrast {:.2} < 3.0",
                        theme,
                        stroke_name,
                        surface_name,
                        ratio
                    );
                }
            }

            // Headings use `RichText::strong()`, which must stay readable on every surface.
            for (surface_name, bg) in surfaces
                .into_iter()
                .chain([("pressed_fill", p.pressed_fill())])
            {
                let ratio = theme::contrast_ratio(visuals.strong_text_color(), bg);
                assert!(
                    ratio >= 4.5,
                    "{theme:?}: strong text on {surface_name} contrast {ratio:.2} < 4.5"
                );
            }

            // Active button foreground on active background >= 4.5:1
            let active_ratio = theme::contrast_ratio(p.active_fg, p.active_bg);
            assert!(
                active_ratio >= 4.5,
                "{:?}: active_fg on active_bg contrast {:.2} < 4.5",
                theme,
                active_ratio
            );

            // Card state surfaces (Idle, Queued, Active, Blocked) meet WCAG 2.2 AA
            for state in [
                CardVisualState::Idle,
                CardVisualState::Queued,
                CardVisualState::Active,
                CardVisualState::Blocked,
            ] {
                let (card_bg, border_color, _) = p.card_surface_colors(state);
                for (fg_name, fg) in [
                    ("text_primary", p.text_primary),
                    ("text_muted", p.text_muted),
                    ("danger_fg", p.danger_fg),
                    ("success_fg", p.success_fg),
                    ("warning_fg", p.warning_fg),
                    ("info_fg", p.info_fg),
                ] {
                    let ratio = theme::contrast_ratio(fg, card_bg);
                    assert!(
                        theme::contrast_ratio(fg, p.card_badge_fill(state, fg)) >= 4.5,
                        "{theme:?}: {fg_name} badge on {state:?} card",
                    );
                    assert!(
                        ratio >= 4.5,
                        "{:?}: {} on {:?} card fill contrast {:.2} < 4.5",
                        theme,
                        fg_name,
                        state,
                        ratio
                    );
                }
                let border_ratio = theme::contrast_ratio(border_color, p.panel_fill);
                // The idle edge is decorative; only state-bearing borders need 3:1 (SC 1.4.11).
                assert!(
                    state == CardVisualState::Idle || border_ratio >= 3.0,
                    "{:?}: {:?} card border on panel_fill contrast {:.2} < 3.0",
                    theme,
                    state,
                    border_ratio
                );
            }

            // Fluent navigation tab active surface & leading 3px accent pill
            let nav_bg = p.nav_tab_active_fill();
            let nav_text_ratio = theme::contrast_ratio(p.text_primary, nav_bg);
            assert!(
                nav_text_ratio >= 4.5,
                "{:?}: text_primary on nav_tab_active_fill contrast {:.2} < 4.5",
                theme,
                nav_text_ratio
            );
            let nav_pill_ratio = theme::contrast_ratio(p.active_bg, nav_bg);
            assert!(
                nav_pill_ratio >= 3.0,
                "{:?}: active_bg pill on nav_tab_active_fill contrast {:.2} < 3.0",
                theme,
                nav_pill_ratio
            );

            // Warning button surface tokens
            for (name, bg) in [
                ("warning_button_fill", p.warning_button_fill()),
                (
                    "warning_button_hovered_fill",
                    p.warning_button_hovered_fill(),
                ),
            ] {
                let ratio = theme::contrast_ratio(p.warning_fg, bg);
                assert!(
                    ratio >= 4.5,
                    "{:?}: warning_fg on {} contrast {:.2} < 4.5",
                    theme,
                    name,
                    ratio
                );
            }

            // egui uses the selection stroke for the focused text input frame as well.
            let input_bg = visuals.extreme_bg_color;
            let text = visuals.widgets.inactive.fg_stroke.color;
            let selection = visuals.selection.bg_fill;
            assert!(
                theme::contrast_ratio(text, selection) >= 4.5,
                "{theme:?} selected text"
            );
            assert!(
                theme::contrast_ratio(selection, input_bg) >= 3.0,
                "{theme:?} selection highlight"
            );
            assert!(
                theme::contrast_ratio(visuals.selection.stroke.color, input_bg) >= 3.0,
                "{theme:?} focused input frame"
            );
            let selection_stroke_ratio =
                theme::contrast_ratio(visuals.selection.stroke.color, visuals.selection.bg_fill);
            assert!(
                selection_stroke_ratio >= 3.0,
                "{:?}: selection.stroke on selection.bg_fill contrast {:.2} < 3.0",
                theme,
                selection_stroke_ratio
            );
            let active_stroke_ratio = theme::contrast_ratio(
                visuals.widgets.active.bg_stroke.color,
                visuals.widgets.active.bg_fill,
            );
            assert!(
                active_stroke_ratio >= 3.0,
                "{:?}: widgets.active.bg_stroke on widgets.active.bg_fill contrast {:.2} < 3.0",
                theme,
                active_stroke_ratio
            );

            // WCAG 2.2 AA 1.4.3: Modal CTA confirmation buttons >= 4.5:1
            let primary_cta_ratio = theme::contrast_ratio(p.primary_btn_fg, p.primary_btn_fill);
            assert!(
                primary_cta_ratio >= 4.5,
                "{:?}: primary_btn_fg on primary_btn_fill contrast {:.2} < 4.5",
                theme,
                primary_cta_ratio
            );
            let warn_cta_ratio = theme::contrast_ratio(p.warn_btn_fg, p.warn_btn_fill);
            assert!(
                warn_cta_ratio >= 4.5,
                "{:?}: warn_btn_fg on warn_btn_fill contrast {:.2} < 4.5",
                theme,
                warn_cta_ratio
            );

            // WCAG 2.2 AA 1.4.3: Alpha-composited badge pills on panel_fill and card_fill >= 4.5:1
            for (surface_name, surface) in
                [("panel_fill", p.panel_fill), ("card_fill", p.card_fill)]
            {
                for (fg_name, fg) in [
                    ("danger_fg", p.danger_fg),
                    ("success_fg", p.success_fg),
                    ("warning_fg", p.warning_fg),
                    ("info_fg", p.info_fg),
                    ("text_muted", p.text_muted),
                ] {
                    for alpha in [36_u8, 40_u8] {
                        let composited_bg =
                            theme::composite_over(ThemePalette::tint(fg, alpha), surface);
                        let ratio = theme::contrast_ratio(fg, composited_bg);
                        assert!(
                            ratio >= 4.5,
                            "{:?}: {} on alpha-{} pill over {} contrast {:.2} < 4.5",
                            theme,
                            fg_name,
                            alpha,
                            surface_name,
                            ratio
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn test_format_live_badge_uses_theme_palette_tokens_with_aa_contrast() {
        let block_cause = (
            WriteBlockCause::InsufficientPrivileges,
            "Access denied".to_string(),
        );
        let mk_state = |status: TweakLiveStatus| TweakLiveState {
            key: "telemetry".to_string(),
            status,
            scope: win_tweak_core::TweakScope::Hklm,
            total_checks: 2,
            matched_checks: 1,
            mismatched_checks: 1,
            block_cause: Some(WriteBlockCause::InsufficientPrivileges),
            detail: None,
            entries: Vec::new(),
        };

        for theme in AppTheme::ALL {
            let p = theme.palette();
            let cases = [
                ("apply_block", None, Some(&block_cause), p.danger_fg),
                ("not_scanned", None, None, p.text_muted),
                (
                    "active",
                    Some(mk_state(TweakLiveStatus::Active)),
                    None,
                    p.success_fg,
                ),
                (
                    "partial",
                    Some(mk_state(TweakLiveStatus::Partial)),
                    None,
                    p.warning_fg,
                ),
                (
                    "inactive",
                    Some(mk_state(TweakLiveStatus::Inactive)),
                    None,
                    p.text_muted,
                ),
                (
                    "action_only",
                    Some(mk_state(TweakLiveStatus::ActionOnly)),
                    None,
                    p.info_fg,
                ),
                (
                    "blocked",
                    Some(mk_state(TweakLiveStatus::Blocked)),
                    None,
                    p.danger_fg,
                ),
                (
                    "probe_error",
                    Some(mk_state(TweakLiveStatus::Error)),
                    None,
                    p.danger_fg,
                ),
            ];

            for (case_name, state, apply_block, expected_fg) in cases {
                let (_label, fg) = TweakToolApp::format_live_badge(
                    AppLang::English,
                    p,
                    state.as_ref(),
                    apply_block,
                    false,
                );
                assert_eq!(
                    fg, expected_fg,
                    "{:?}: format_live_badge({}) must use ThemePalette semantic token",
                    theme, case_name
                );

                for (surface_name, surface) in
                    [("panel_fill", p.panel_fill), ("card_fill", p.card_fill)]
                {
                    let composited_bg = theme::composite_over(ThemePalette::tint(fg, 36), surface);
                    let ratio = theme::contrast_ratio(fg, composited_bg);
                    assert!(
                        ratio >= 4.5,
                        "{:?}: live badge '{}' over {} contrast {:.2} < 4.5",
                        theme,
                        case_name,
                        surface_name,
                        ratio
                    );
                }
            }
        }
    }

    #[test]
    fn test_modal_palette_meets_wcag_aa_contrast() {
        for theme in AppTheme::ALL {
            let p = theme.palette();

            // Primary action button ("Confirm & Apply") >= 4.5:1
            let apply_ratio = theme::contrast_ratio(p.primary_btn_fg, p.primary_btn_fill);
            assert!(
                apply_ratio >= 4.5,
                "{:?}: Confirm & Apply button contrast {:.2} < 4.5",
                theme,
                apply_ratio
            );

            // Warning confirmation button ("Confirm & Restore") >= 4.5:1
            let restore_ratio = theme::contrast_ratio(p.warn_btn_fg, p.warn_btn_fill);
            assert!(
                restore_ratio >= 4.5,
                "{:?}: Confirm & Restore button contrast {:.2} < 4.5",
                theme,
                restore_ratio
            );

            let modal_surfaces = [
                ("window_fill", p.window_fill),
                ("modal_header_fill", p.modal_header_fill),
                ("card_fill", p.card_fill),
                ("inner_card_fill", p.inner_card_fill),
            ];

            // WCAG 2.2 AA 1.4.11: Modal & callout borders >= 3.0:1 across modal surfaces
            for (surface_name, bg) in modal_surfaces {
                for (border_name, border) in [
                    ("modal_border", p.modal_border),
                    ("warning_border", p.warning_border),
                    ("danger_border", p.danger_border),
                    ("success_border", p.success_border),
                    ("info_border", p.info_border),
                ] {
                    let ratio = theme::contrast_ratio(border, bg);
                    assert!(
                        ratio >= 3.0,
                        "{:?}: ThemePalette.{} on {} contrast {:.2} < 3.0",
                        theme,
                        border_name,
                        surface_name,
                        ratio
                    );
                }

                // Modal text tokens on modal surfaces >= 4.5:1
                for (fg_name, fg) in [
                    ("success_fg", p.success_fg),
                    ("info_fg", p.info_fg),
                    ("text_muted", p.text_muted),
                    ("warning_fg", p.warning_fg),
                    ("danger_fg", p.danger_fg),
                ] {
                    let ratio = theme::contrast_ratio(fg, bg);
                    assert!(
                        ratio >= 4.5,
                        "{:?}: ThemePalette.{} on {} contrast {:.2} < 4.5",
                        theme,
                        fg_name,
                        surface_name,
                        ratio
                    );
                }
            }

            // Text rendered over translucent banner/pill fills composited onto modal surfaces
            for (label, fg, fill, base) in [
                (
                    "warning_fg on warning_fill/window_fill",
                    p.warning_fg,
                    p.warning_fill,
                    p.window_fill,
                ),
                (
                    "warning_fg on warning_fill/panel_fill",
                    p.warning_fg,
                    p.warning_fill,
                    p.panel_fill,
                ),
                (
                    "text_muted on warning_fill/panel_fill",
                    p.text_muted,
                    p.warning_fill,
                    p.panel_fill,
                ),
                (
                    "danger_fg on danger_fill/window_fill",
                    p.danger_fg,
                    p.danger_fill,
                    p.window_fill,
                ),
                (
                    "success_fg on success_fill/inner_card_fill",
                    p.success_fg,
                    p.success_fill,
                    p.inner_card_fill,
                ),
            ] {
                for (pipeline, blended_bg) in [
                    ("gamma", theme::composite_over(fill, base)),
                    ("linear", theme::composite_over_linear(fill, base)),
                ] {
                    let ratio = theme::contrast_ratio(fg, blended_bg);
                    assert!(
                        ratio >= 4.5,
                        "{:?}: {} ({} framebuffer) contrast {:.2} < 4.5",
                        theme,
                        label,
                        pipeline,
                        ratio
                    );
                }
            }
        }
    }

    #[test]
    fn test_format_live_badge_meets_wcag_aa_contrast() {
        let make_state =
            |status: TweakLiveStatus, block_cause: Option<WriteBlockCause>| TweakLiveState {
                key: "test_tweak".to_string(),
                status,
                scope: win_tweak_core::models::TweakScope::System,
                matched_checks: 1,
                mismatched_checks: 1,
                total_checks: 2,
                detail: None,
                block_cause,
                entries: Vec::new(),
            };

        let apply_block = (
            WriteBlockCause::InsufficientPrivileges,
            "Admin required".to_string(),
        );
        let states: Vec<(&str, Option<TweakLiveState>, bool, bool)> = vec![
            ("apply_block", None, true, false),
            ("probing", None, false, true),
            ("not_scanned", None, false, false),
            (
                "active",
                Some(make_state(TweakLiveStatus::Active, None)),
                false,
                false,
            ),
            (
                "partial",
                Some(make_state(TweakLiveStatus::Partial, None)),
                false,
                false,
            ),
            (
                "inactive",
                Some(make_state(TweakLiveStatus::Inactive, None)),
                false,
                false,
            ),
            (
                "action_only",
                Some(make_state(TweakLiveStatus::ActionOnly, None)),
                false,
                false,
            ),
            (
                "blocked",
                Some(make_state(
                    TweakLiveStatus::Blocked,
                    Some(WriteBlockCause::InsufficientPrivileges),
                )),
                false,
                false,
            ),
            (
                "error",
                Some(make_state(TweakLiveStatus::Error, None)),
                false,
                false,
            ),
        ];

        for theme in AppTheme::ALL {
            let p = theme.palette();
            for (case_name, state, has_block, probing) in &states {
                let (_, fg) = TweakToolApp::format_live_badge(
                    AppLang::English,
                    p,
                    state.as_ref(),
                    if *has_block { Some(&apply_block) } else { None },
                    *probing,
                );
                for alpha in [24_u8, TweakToolApp::LIVE_BADGE_BG_ALPHA] {
                    let tint = ThemePalette::tint(fg, alpha);
                    for (pipeline, pill_bg) in [
                        ("gamma", theme::composite_over(tint, p.card_fill)),
                        ("linear", theme::composite_over_linear(tint, p.card_fill)),
                    ] {
                        let ratio = theme::contrast_ratio(fg, pill_bg);
                        assert!(
                            ratio >= 4.5,
                            "{:?}: live badge '{}' (alpha {}, {} framebuffer) contrast {:.2} < 4.5",
                            theme,
                            case_name,
                            alpha,
                            pipeline,
                            ratio
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn test_batch_results_modal_tokens_meet_wcag_aa_contrast() {
        let statuses = [
            ("Applied", BatchItemStatus::Applied),
            ("Failed", BatchItemStatus::Failed),
            ("Skipped", BatchItemStatus::Skipped),
        ];

        for theme in AppTheme::ALL {
            let p = theme.palette();

            // Modal frame and table borders >= 3.0:1 against modal backgrounds
            for (surface_name, bg) in [
                ("window_fill", p.window_fill),
                ("panel_fill", p.panel_fill),
                ("inner_card_fill", p.inner_card_fill),
            ] {
                let border_ratio = theme::contrast_ratio(p.inactive_border, bg);
                assert!(
                    border_ratio >= 3.0,
                    "{:?}: batch results border on {} contrast {:.2} < 3.0",
                    theme,
                    surface_name,
                    border_ratio
                );
            }

            // Status badge pills over inner_card_fill (text >= 4.5:1, border >= 3.0:1)
            for (status_name, status) in statuses {
                let (fg, bg, border) = TweakToolApp::batch_status_badge_style(p, status);
                for (pipeline, blended_bg) in [
                    ("gamma", theme::composite_over(bg, p.inner_card_fill)),
                    (
                        "linear",
                        theme::composite_over_linear(bg, p.inner_card_fill),
                    ),
                ] {
                    let text_ratio = theme::contrast_ratio(fg, blended_bg);
                    assert!(
                        text_ratio >= 4.5,
                        "{:?}: batch status '{}' badge text ({} framebuffer) contrast {:.2} < 4.5",
                        theme,
                        status_name,
                        pipeline,
                        text_ratio
                    );
                }
                let border_ratio = theme::contrast_ratio(border, p.inner_card_fill);
                assert!(
                    border_ratio >= 3.0,
                    "{:?}: batch status '{}' badge border contrast {:.2} < 3.0",
                    theme,
                    status_name,
                    border_ratio
                );
            }
        }
    }

    #[test]
    fn test_apply_theme_visuals_contract() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        let ctx = egui::Context::default();

        for theme in AppTheme::ALL {
            app.theme = theme;
            app.apply_theme(&ctx);
            let p = theme.palette();
            let style = ctx.style();
            let visuals = style.visuals.clone();

            assert_eq!(visuals.dark_mode, !p.is_light);
            assert_eq!(visuals.panel_fill, p.panel_fill);
            assert_eq!(visuals.window_fill, p.window_fill);
            assert_eq!(visuals.extreme_bg_color, p.inner_card_fill);
            assert_eq!(
                visuals.override_text_color, None,
                "{:?}: override_text_color must be None so per-state fg_stroke applies",
                theme
            );
            assert_eq!(visuals.widgets.active.bg_fill, p.pressed_fill());
            assert_eq!(visuals.widgets.active.fg_stroke.color, p.text_primary);
            assert_eq!(visuals.widgets.active.bg_stroke.width, 2.0_f32);
            assert_eq!(visuals.widgets.active.bg_stroke.color, p.active_stroke);
            assert_eq!(visuals.widgets.open.bg_stroke.color, p.focus_stroke);
            assert_eq!(visuals.selection.bg_fill, p.selection_fill);
            assert_eq!(visuals.selection.stroke.width, 2.0_f32);
            assert_eq!(visuals.selection.stroke.color, p.text_primary);

            // Verify centralized Fluent type ramp is installed in egui::Style::text_styles
            for expected_style in [
                egui::TextStyle::Heading,
                egui::TextStyle::Body,
                egui::TextStyle::Button,
                egui::TextStyle::Small,
                egui::TextStyle::Monospace,
                named_text_style(theme::TEXT_STYLE_TITLE),
                named_text_style(theme::TEXT_STYLE_SUBTITLE),
                named_text_style(theme::TEXT_STYLE_SECTION),
                named_text_style(theme::TEXT_STYLE_CAPTION),
                named_text_style(theme::TEXT_STYLE_MONO_SMALL),
            ] {
                assert!(
                    style.text_styles.contains_key(&expected_style),
                    "{:?}: missing Fluent text style {:?}",
                    theme,
                    expected_style
                );
            }
        }
    }

    #[test]
    fn test_system_theme_resolution_and_runtime_switching() {
        assert_eq!(
            AppTheme::System.resolve(Some(egui::Theme::Light)),
            AppTheme::FluentLight
        );
        assert_eq!(
            AppTheme::System.resolve(Some(egui::Theme::Dark)),
            AppTheme::DarkObsidian
        );
        assert_eq!(AppTheme::System.resolve(None), AppTheme::DarkObsidian);

        for concrete in AppTheme::ALL {
            assert_eq!(concrete.resolve(Some(egui::Theme::Light)), concrete);
            assert_eq!(concrete.resolve(Some(egui::Theme::Dark)), concrete);
            assert_eq!(concrete.resolve(None), concrete);
        }

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.theme = AppTheme::System;
        let ctx = egui::Context::default();

        // Headless default (None) resolves to DarkObsidian
        let _ = ctx.run(egui::RawInput::default(), |ctx| app.apply_theme(ctx));
        assert_eq!(app.applied_theme, Some(AppTheme::DarkObsidian));
        assert!(ctx.style().visuals.dark_mode);

        // Switching OS theme to Light updates visuals to FluentLight
        let light_input = egui::RawInput {
            system_theme: Some(egui::Theme::Light),
            ..Default::default()
        };
        let _ = ctx.run(light_input, |ctx| app.apply_theme(ctx));
        assert_eq!(app.applied_theme, Some(AppTheme::FluentLight));
        assert!(!ctx.style().visuals.dark_mode);
        assert_eq!(
            ctx.style().visuals.panel_fill,
            AppTheme::FluentLight.palette().panel_fill
        );

        // Switching OS theme back to Dark updates visuals to DarkObsidian
        let dark_input = egui::RawInput {
            system_theme: Some(egui::Theme::Dark),
            ..Default::default()
        };
        let _ = ctx.run(dark_input, |ctx| app.apply_theme(ctx));
        assert_eq!(app.applied_theme, Some(AppTheme::DarkObsidian));
        assert!(ctx.style().visuals.dark_mode);
        assert_eq!(
            ctx.style().visuals.panel_fill,
            AppTheme::DarkObsidian.palette().panel_fill
        );
    }

    #[test]
    fn test_system_and_explicit_theme_keep_distinct_accessible_input_roles() {
        let mut app = TweakToolApp::default();
        let ctx = egui::Context::default();

        for option in AppTheme::ALL_OPTIONS {
            app.theme = option;
            for os in [egui::Theme::Light, egui::Theme::Dark, egui::Theme::Light] {
                let input = egui::RawInput {
                    system_theme: Some(os),
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    app.apply_theme(ctx);
                    let expected = option.palette_for(Some(os));
                    let style = ctx.style();
                    let visuals = &style.visuals;
                    let selection = visuals.selection.bg_fill;
                    let input_bg = visuals.extreme_bg_color;
                    let input_text = visuals.widgets.inactive.fg_stroke.color;
                    assert_eq!(selection, expected.selection_fill);
                    assert_eq!(visuals.selection.stroke.color, expected.text_primary);
                    assert_eq!(visuals.widgets.active.bg_fill, expected.pressed_fill());
                    assert_eq!(
                        visuals.widgets.active.bg_stroke.color,
                        expected.active_stroke
                    );
                    assert_ne!(selection, expected.active_bg);
                    assert!(theme::contrast_ratio(input_text, selection) >= 4.5);
                    assert!(theme::contrast_ratio(selection, input_bg) >= 3.0);
                    assert!(theme::contrast_ratio(expected.text_primary, input_bg) >= 3.0);
                });
            }
        }
    }

    #[test]
    fn test_theme_pref_save_load_and_relaunch_session_round_trip_all_variants() {
        let pref_path = unique_test_session_path("theme_pref").with_file_name("theme.txt");
        assert_eq!(load_theme_pref_from(&pref_path), AppTheme::System);

        for theme in AppTheme::ALL_OPTIONS {
            save_theme_pref_to(&pref_path, theme);
            assert_eq!(load_theme_pref_from(&pref_path), theme);
            assert_eq!(parse_theme_pref(theme_pref_code(theme)), Some(theme));
        }

        std::fs::write(&pref_path, "invalid_theme").unwrap();
        assert_eq!(load_theme_pref_from(&pref_path), AppTheme::System);
        let _ = std::fs::remove_dir_all(pref_path.parent().unwrap());

        for theme in AppTheme::ALL_OPTIONS {
            let session = RelaunchSession {
                selected_keys: vec!["telemetry".to_string()],
                active_tab: ActiveTab::Gaming,
                theme,
                search_query: String::new(),
                apps_selected: Vec::new(),
                saved_at_unix_secs: 1_700_000_000,
            };
            let json = serde_json::to_string(&session).expect("serialize RelaunchSession");
            let parsed: RelaunchSession =
                serde_json::from_str(&json).expect("deserialize RelaunchSession");
            assert_eq!(parsed.theme, theme);
        }
    }

    #[test]
    fn test_queued_badge_skip_active_and_extended_live_filters() {
        use egui::accesskit::Role;
        use win_tweak_core::TweakScope;

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.active_tab = ActiveTab::Security;
        app.live_states.clear();
        app.last_apply_blocks.clear();

        // Populate distinct live states on Security tab keys:
        // safe (Active), telemetry (Inactive), privacysensors (ActionOnly), coreisolation (Blocked), copilot (Unscanned)
        app.live_states.insert(
            "safe".to_string(),
            TweakLiveState {
                key: "safe".to_string(),
                status: TweakLiveStatus::Active,
                scope: TweakScope::Hklm,
                matched_checks: 1,
                mismatched_checks: 0,
                total_checks: 1,
                block_cause: None,
                detail: None,
                entries: Vec::new(),
            },
        );
        app.live_states.insert(
            "telemetry".to_string(),
            TweakLiveState {
                key: "telemetry".to_string(),
                status: TweakLiveStatus::Inactive,
                scope: TweakScope::Hklm,
                matched_checks: 0,
                mismatched_checks: 1,
                total_checks: 1,
                block_cause: None,
                detail: None,
                entries: Vec::new(),
            },
        );
        app.live_states.insert(
            "privacysensors".to_string(),
            TweakLiveState {
                key: "privacysensors".to_string(),
                status: TweakLiveStatus::ActionOnly,
                scope: TweakScope::System,
                matched_checks: 0,
                mismatched_checks: 0,
                total_checks: 0,
                block_cause: None,
                detail: None,
                entries: Vec::new(),
            },
        );
        app.live_states.insert(
            "coreisolation".to_string(),
            TweakLiveState {
                key: "coreisolation".to_string(),
                status: TweakLiveStatus::Blocked,
                scope: TweakScope::Hklm,
                matched_checks: 0,
                mismatched_checks: 1,
                total_checks: 1,
                block_cause: Some(WriteBlockCause::GroupPolicy),
                detail: Some("Blocked by policy".to_string()),
                entries: Vec::new(),
            },
        );
        app.last_live_scan_at = Some("12:34:56 UTC".to_string());

        // Check both an active tweak and an inactive tweak
        app.selected_keys.clear();
        app.selected_keys.insert("safe".to_string());
        app.selected_keys.insert("telemetry".to_string());

        // Verify LiveStateFilter::ActionOnly and LiveStateFilter::Unscanned matching
        assert!(LiveStateFilter::ActionOnly.matches(Some(TweakLiveStatus::ActionOnly)));
        assert!(!LiveStateFilter::ActionOnly.matches(Some(TweakLiveStatus::Active)));
        assert!(LiveStateFilter::Unscanned.matches(None));
        assert!(!LiveStateFilter::Unscanned.matches(Some(TweakLiveStatus::Inactive)));

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 1400.0),
            )),
            ..Default::default()
        };

        // English: queued badge renders visually and in AccessKit checkbox description,
        // and live-state toolbar displays per-chip counts + last-scanned timestamp.
        app.set_lang(AppLang::English);
        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let out_en = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out_en.shapes, "[Queued]").is_some());
        assert!(find_text_center(&out_en.shapes, "12:34:56 UTC").is_some());
        assert!(find_text_center(&out_en.shapes, "Action Only (1)").is_some());
        assert!(find_text_center(&out_en.shapes, "Unscanned (1)").is_some());
        assert!(find_text_center(&out_en.shapes, "Skip Active (1)").is_some());

        let update_en = out_en
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit update expected");
        let has_queued_desc_en = update_en.nodes.iter().any(|(_, n)| {
            n.role() == Role::CheckBox && n.description().is_some_and(|d| d.contains("[Queued]"))
        });
        assert!(
            has_queued_desc_en,
            "Checked tweak checkbox must expose [Queued] in AccessKit description"
        );

        // Arabic: queued badge exposes logical Arabic in AccessKit without Presentation Forms
        app.set_lang(AppLang::Arabic);
        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let out_ar = ctx.run(raw_input, |ctx| app.render_ui(ctx));
        let update_ar = out_ar
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit update expected");
        let has_queued_desc_ar = update_ar.nodes.iter().any(|(_, n)| {
            n.role() == Role::CheckBox
                && n.description().is_some_and(|d| {
                    d.contains("[محدد للتطبيق]") && !contains_presentation_forms(d)
                })
        });
        assert!(
            has_queued_desc_ar,
            "Checked tweak checkbox must expose logical Arabic queued badge in AccessKit description"
        );

        app.is_busy = false;
        app.live_state_probing = true;
        assert!(!app.can_skip_active_tweaks());
        assert_eq!(app.skip_already_active_tweaks(), 0);
        assert!(app.selected_keys.contains("safe"));
        assert!(app.selected_keys.contains("telemetry"));

        app.live_state_probing = false;
        app.is_busy = true;
        assert_eq!(app.skip_already_active_tweaks(), 0);
        app.is_busy = false;
        assert!(app.can_skip_active_tweaks());

        // One-click skip-already-active removes `safe` (Active) and keeps `telemetry` (Inactive)
        let removed = app.skip_already_active_tweaks();
        assert_eq!(removed, 1);
        assert!(!app.selected_keys.contains("safe"));
        assert!(app.selected_keys.contains("telemetry"));
    }

    #[test]
    fn test_anticheat_requirements_render_inline_without_hover() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Security;
        app.anticheat_report = Some(AntiCheatComplianceReport {
            is_safe_to_play: true,
            is_fully_compliant: true,
            compliance_score: 100,
            supported_anticheats: vec!["Vanguard".to_string(), "FACEIT".to_string()],
            checks: vec![win_tweak_core::anticheat::AntiCheatCheckItem {
                id: "secure_boot".to_string(),
                name: "Secure Boot".to_string(),
                status: ComplianceStatus::Compliant,
                current_value: "Enabled".to_string(),
                current_value_ar: "مفعّل".to_string(),
                requirement: "Required by Riot Vanguard and FACEIT Anti-Cheat".to_string(),
                requirement_ar: "مطلوب من Riot Vanguard و FACEIT Anti-Cheat".to_string(),
                details_ar: "الإقلاع الآمن مفعّل".to_string(),
                details_en: "Secure Boot is enabled.".to_string(),
            }],
            summary_ar: "النظام متوافق".to_string(),
            summary_en: "System is compliant.".to_string(),
            disclaimer_en: String::new(),
            disclaimer_ar: String::new(),
        });

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1040.0, 900.0),
            )),
            ..Default::default()
        };

        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(raw_input, |ctx| app.render_ui(ctx));

        assert!(
            find_text_center(
                &out.shapes,
                "Required by Riot Vanguard and FACEIT Anti-Cheat"
            )
            .is_some(),
            "Anti-cheat requirement must be rendered inline without pointer hover"
        );
    }

    #[test]
    fn test_unsupported_tweak_reason_renders_inline_without_hover() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        let unsupported_def = catalog_slice()
            .iter()
            .find(|def| TweakToolApp::is_retired_key(def.key))
            .expect("Catalog must contain at least one retired/unsupported tweak");

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1040.0, 600.0),
            )),
            ..Default::default()
        };

        let _ = ctx.run(raw_input.clone(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.render_tweak_card(ui, unsupported_def);
            });
        });
        let out = ctx.run(raw_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.render_tweak_card(ui, unsupported_def);
            });
        });

        assert!(
            find_text_center(
                &out.shapes,
                "Currently unavailable to protect hardware and graphics driver stability."
            )
            .is_some(),
            "Unsupported tweak reason must render inline without pointer hover"
        );
    }

    #[test]
    fn test_startup_hklm_admin_notice_renders_inline_without_hover() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Startup;
        app.is_admin = false;
        app.startup_loading = false;
        app.startup_programs = Some(vec![StartupProgram {
            name: "SystemDriverHelper".to_string(),
            command: "C:\\Windows\\System32\\helper.exe".to_string(),
            command_kind: "String".to_string(),
            location: "HKLM Run".to_string(),
            reg_path: "HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run".to_string(),
            enabled: true,
        }]);
        app.startup_selected_idx = Some(0);

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1040.0, 900.0),
            )),
            ..Default::default()
        };

        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(raw_input, |ctx| app.render_ui(ctx));

        assert!(
            find_text_center(&out.shapes, "Administrator privileges").is_some(),
            "HKLM startup admin notice must render inline without pointer hover"
        );
    }

    #[test]
    fn test_header_and_search_controls_expose_accesskit_metadata() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.search_query = "telemetry".to_string();

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };

        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(raw_input, |ctx| app.render_ui(ctx));
        let update = out
            .platform_output
            .accesskit_update
            .expect("AccessKit update expected when enabled");

        let has_theme_label = update.nodes.iter().any(|(_, node)| {
            node.name()
                .is_some_and(|n| n.contains("Theme:") || n.contains("Dark Obsidian"))
        });
        let has_search_label = update
            .nodes
            .iter()
            .any(|(_, node)| node.name().is_some_and(|n| n.contains("Search:")));
        let has_clear_button = update
            .nodes
            .iter()
            .any(|(_, node)| node.name().is_some_and(|n| n.contains("Clear search")));

        assert!(has_theme_label, "Theme ComboBox must expose AccessKit name");
        assert!(
            has_search_label,
            "Search TextEdit must expose AccessKit label/name"
        );
        assert!(
            has_clear_button,
            "Clear search icon button must expose AccessKit accessible name"
        );
    }

    #[test]
    fn test_active_tab_index_stepping_and_navigation() {
        assert_eq!(ActiveTab::ALL.len(), 12);
        for (i, tab) in ActiveTab::ALL.iter().enumerate() {
            assert_eq!(tab.index(), i);
        }
        assert_eq!(ActiveTab::step_index(0, -1), 0);
        assert_eq!(ActiveTab::step_index(11, 1), 11);
        assert_eq!(ActiveTab::step_index(3, 1), 4);
        assert_eq!(ActiveTab::step_index(3, -1), 2);

        assert_eq!(ActiveTab::navigate_index(0, egui::Key::ArrowDown), Some(1));
        assert_eq!(ActiveTab::navigate_index(0, egui::Key::ArrowUp), Some(0));
        assert_eq!(ActiveTab::navigate_index(5, egui::Key::Home), Some(0));
        assert_eq!(ActiveTab::navigate_index(5, egui::Key::End), Some(11));
        assert_eq!(ActiveTab::navigate_index(5, egui::Key::Enter), None);
    }

    #[test]
    fn test_split_header_row_preserves_ltr_focus_order_across_viewports() {
        let ctx = egui::Context::default();
        for width in [640.0_f32, 1040.0_f32] {
            let mut left_rect = egui::Rect::NOTHING;
            let mut right_rect = egui::Rect::NOTHING;
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 400.0),
                )),
                ..Default::default()
            };
            let _ = ctx.run(raw_input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    split_header_row(
                        ui,
                        egui::Id::new("test_split_header"),
                        |ui| {
                            left_rect = ui.button("Left Action").rect;
                        },
                        |ui| {
                            right_rect = ui.button("Right Action").rect;
                        },
                    );
                });
            });
            assert!(
                left_rect.min.x <= right_rect.min.x,
                "width {}: left control ({:?}) must precede right control ({:?}) in LTR order",
                width,
                left_rect,
                right_rect
            );
        }
    }

    #[test]
    fn test_split_header_row_mirrors_rtl_focus_order_across_viewports() {
        let ctx = egui::Context::default();
        for width in [640.0_f32, 1040.0_f32] {
            let mut primary_rect = egui::Rect::NOTHING;
            let mut secondary_rect = egui::Rect::NOTHING;
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 400.0),
                )),
                ..Default::default()
            };
            let _ = ctx.run(raw_input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    layout::split_header_row(
                        ui,
                        egui::Id::new("test_split_header_rtl"),
                        true,
                        |ui| {
                            primary_rect = ui.button("Primary Action").rect;
                        },
                        |ui| {
                            secondary_rect = ui.button("Secondary Action").rect;
                        },
                    );
                });
            });
            assert!(
                primary_rect.min.x >= secondary_rect.max.x,
                "width {}: primary control ({:?}) must sit to the right of secondary control ({:?}) in RTL order",
                width,
                primary_rect,
                secondary_rect
            );
        }
    }

    #[test]
    fn test_sidebar_arrow_home_end_navigation_moves_focus_and_clears_search() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Security;
        app.search_query = "dns".to_string();

        let ctx = egui::Context::default();
        let size = egui::vec2(1040.0, 800.0);
        let base_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        // Initial render to lay out sidebar tabs
        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));

        // Focus the Security tab button and press ArrowDown
        let security_id = ctx
            .data(|d| d.get_temp::<egui::Id>(egui::Id::new(("sidebar_tab_id", 0usize))))
            .expect("Sidebar tab 0 ID must be recorded");
        ctx.memory_mut(|m| m.request_focus(security_id));
        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));

        let arrow_down = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: vec![egui::Event::Key {
                key: egui::Key::ArrowDown,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(arrow_down, |ctx| app.render_ui(ctx));
        assert_eq!(app.active_tab, ActiveTab::Gaming);
        assert!(
            app.search_query.is_empty(),
            "Keyboard tab navigation must clear search query"
        );

        // Press End to jump to the last tab (Restore)
        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        let end_key = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: vec![egui::Event::Key {
                key: egui::Key::End,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(end_key, |ctx| app.render_ui(ctx));
        assert_eq!(app.active_tab, ActiveTab::Restore);

        // Press Home to jump back to the first tab (Security)
        let _ = ctx.run(base_input, |ctx| app.render_ui(ctx));
        let home_key = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: vec![egui::Event::Key {
                key: egui::Key::Home,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(home_key, |ctx| app.render_ui(ctx));
        assert_eq!(app.active_tab, ActiveTab::Security);
    }

    #[test]
    fn test_snapshots_tab_deduplicates_loads_and_renders_loading_state() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Restore;
        app.snapshots = None;
        app.snapshots_loading = true;
        app.set_status("حالة أولية", "Initial status", false);

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1040.0, 900.0),
            )),
            ..Default::default()
        };

        let out = ctx.run(raw_input, |ctx| app.render_ui(ctx));
        assert!(app.snapshots_loading);
        assert!(app.snapshots.is_none());
        assert!(!app.is_busy);
        assert!(find_text_center(&out.shapes, "Loading saved snapshots...").is_some());

        // Calling start_snapshots_load while already loading is a no-op
        app.start_snapshots_load(&ctx, true);
        assert!(!app.is_busy);
        assert_eq!(app.status_message, "Initial status");
    }

    #[test]
    fn test_snapshots_loaded_selects_newest_and_prunes_restored_keys() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        let snap_new = SnapshotSummary {
            filename: "snapshot_20261210_184210.json".to_string(),
            path: std::path::PathBuf::from("C:\\Backup\\snapshot_20261210_184210.json"),
            created_at: Some("2026-12-10T18:42:10Z".to_string()),
            version: Some(3),
            status: "PartiallyRestored".to_string(),
            options: vec!["timerres".to_string(), "gamemode".to_string()],
            restored_keys: vec!["gamemode".to_string()],
            pending_keys: vec!["timerres".to_string()],
            has_pending_ownerless: false,
            error: None,
        };
        let snap_corrupt = SnapshotSummary {
            filename: "snapshot_20261209_100000.json".to_string(),
            path: std::path::PathBuf::from("C:\\Backup\\snapshot_20261209_100000.json"),
            created_at: None,
            version: None,
            status: "Corrupt".to_string(),
            options: Vec::new(),
            restored_keys: Vec::new(),
            pending_keys: Vec::new(),
            has_pending_ownerless: false,
            error: Some("expected value at line 1 column 1".to_string()),
        };

        app.snapshots_loading = true;
        app.is_busy = true;
        let _ = app.worker_tx.send(WorkerMessage::SnapshotsLoaded {
            generation: app.snapshots_generation,
            result: Ok(vec![snap_new.clone(), snap_corrupt]),
            announce: true,
            clears_busy: true,
        });
        app.poll_worker_results(None);

        assert!(!app.snapshots_loading);
        assert!(!app.is_busy);
        assert_eq!(app.selected_snapshot_path, Some(snap_new.path.clone()));
        assert_eq!(app.snapshots.as_ref().map(Vec::len), Some(2));
        assert!(app
            .status_message
            .contains("Snapshot timeline refreshed (2 snapshot(s))."));

        // Pre-check one pending key and one already-restored key; reloading must prune restored key
        app.snapshot_checked_keys.insert("timerres".to_string());
        app.snapshot_checked_keys.insert("gamemode".to_string());
        app.snapshots_loading = true;
        let _ = app.worker_tx.send(WorkerMessage::SnapshotsLoaded {
            generation: app.snapshots_generation,
            result: Ok(vec![snap_new]),
            announce: false,
            clears_busy: false,
        });
        app.poll_worker_results(None);

        assert!(app.snapshot_checked_keys.contains("timerres"));
        assert!(!app.snapshot_checked_keys.contains("gamemode"));
    }

    #[test]
    fn test_snapshots_view_renders_v3_v2_and_corrupt_states_bilingually() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Restore;
        app.is_admin = true;

        let v3_path = std::path::PathBuf::from("C:\\Backup\\snapshot_20261210_184210.json");
        let v2_path = std::path::PathBuf::from("C:\\Backup\\snapshot_20261209_120000.json");
        let corrupt_path = std::path::PathBuf::from("C:\\Backup\\snapshot_20261208_090000.json");

        app.snapshots = Some(vec![
            SnapshotSummary {
                filename: "snapshot_20261210_184210.json".to_string(),
                path: v3_path.clone(),
                created_at: Some("2026-12-10T18:42:10Z".to_string()),
                version: Some(3),
                status: "PartiallyRestored".to_string(),
                options: vec!["timerres".to_string(), "gamemode".to_string()],
                restored_keys: vec!["gamemode".to_string()],
                pending_keys: vec!["timerres".to_string()],
                has_pending_ownerless: false,
                error: None,
            },
            SnapshotSummary {
                filename: "snapshot_20261209_120000.json".to_string(),
                path: v2_path.clone(),
                created_at: Some("2026-12-09T12:00:00Z".to_string()),
                version: Some(2),
                status: "Applied".to_string(),
                options: vec!["telemetry".to_string()],
                restored_keys: Vec::new(),
                pending_keys: vec!["telemetry".to_string()],
                has_pending_ownerless: false,
                error: None,
            },
            SnapshotSummary {
                filename: "snapshot_20261208_090000.json".to_string(),
                path: corrupt_path.clone(),
                created_at: None,
                version: None,
                status: "Corrupt".to_string(),
                options: Vec::new(),
                restored_keys: Vec::new(),
                pending_keys: Vec::new(),
                has_pending_ownerless: false,
                error: Some("invalid json".to_string()),
            },
        ]);
        app.selected_snapshot_path = Some(v3_path);
        app.snapshot_checked_keys.insert("timerres".to_string());

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 820.0),
            )),
            ..Default::default()
        };

        // 1. v3 snapshot shows selective restore button with count and Active/Restored badges
        let out_v3 = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out_v3.shapes, "Saved Snapshots (3)").is_some());
        assert!(find_text_center(&out_v3.shapes, "Restore Selected Tweaks (1)").is_some());
        assert!(find_text_center(&out_v3.shapes, "Active").is_some());
        assert!(find_text_center(&out_v3.shapes, "Restored").is_some());

        // 2. v2 snapshot shows legacy notice
        app.selected_snapshot_path = Some(v2_path);
        let out_v2 = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out_v2.shapes, "Legacy Schema v2 snapshot").is_some());

        // 3. Corrupt snapshot shows error details
        app.selected_snapshot_path = Some(corrupt_path);
        let out_corrupt = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out_corrupt.shapes, "Read Error Details:").is_some());
        assert!(find_text_center(&out_corrupt.shapes, "invalid json").is_some());

        // 4. Arabic mode renders without panicking
        app.set_lang(AppLang::Arabic);
        let _ = ctx.run(raw_input, |ctx| app.render_ui(ctx));
    }

    #[test]
    fn reentering_restore_keeps_manual_refresh_completion() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.snapshots_loading = true;
        app.is_busy = true;
        app.set_status_raw("Refreshing saved snapshots...", false);
        let generation = app.snapshots_generation;
        let ctx = egui::Context::default();

        app.refresh_snapshots_on_restore_entry(&ctx);
        assert_eq!(app.snapshots_generation, generation);
        assert!(app.pending_snapshots_load.is_none());

        app.worker_tx
            .send(WorkerMessage::SnapshotsLoaded {
                generation,
                result: Ok(Vec::new()),
                announce: true,
                clears_busy: true,
            })
            .unwrap();
        app.poll_worker_results(Some(&ctx));

        assert!(!app.snapshots_loading);
        assert!(!app.is_busy);
        assert!(app.snapshots.as_ref().is_some_and(Vec::is_empty));
        assert!(app.status_message.contains("Snapshot timeline refreshed"));
    }

    #[test]
    fn test_snapshot_restore_complete_updates_status_and_clears_checks() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.is_busy = true;
        app.snapshot_checked_keys.insert("timerres".to_string());

        let _ = app.worker_tx.send(WorkerMessage::SnapshotRestoreComplete {
            snapshot_filename: "snapshot_20261210_184210.json".to_string(),
            requested_keys: vec!["timerres".to_string()],
            result: Ok(RevertReport::default()),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(!app.status_is_error);
        assert!(app.snapshot_checked_keys.is_empty());
        assert!(app.snapshots.is_none());
        assert!(app
            .status_message
            .contains("Successfully restored 1 selected tweak(s)"));

        // Overlap dependency error is surfaced clearly
        app.is_busy = true;
        let _ = app.worker_tx.send(WorkerMessage::SnapshotRestoreComplete {
            snapshot_filename: "snapshot_20261209_120000.json".to_string(),
            requested_keys: Vec::new(),
            result: Err(
                "Restore newer dependent options first: snapshot_20261210_184210.json (Registry)."
                    .to_string(),
            ),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app
            .status_message
            .contains("Restore newer dependent options first"));
    }

    #[test]
    fn test_batch_results_modal_opens_on_failure_and_renders_en_and_ar() {
        use std::path::PathBuf;
        use win_tweak_core::operations::BatchResultItem;

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.is_admin = true;
        app.is_busy = true;

        let failed_batch = BatchResult {
            partial_rollback_key: None,
            verified_count: 1,
            blocked_count: 0,
            success: false,
            results: vec![
                BatchResultItem {
                    key: "safe".to_string(),
                    status: BatchItemStatus::Applied,
                    success: true,
                    message: "Applied".to_string(),
                    reversible: true,
                    verified: true,
                    block_cause: None,
                },
                BatchResultItem {
                    key: "telemetry".to_string(),
                    status: BatchItemStatus::Failed,
                    success: false,
                    message: "Access denied writing HKLM\\SYSTEM\\DeviceGuard".to_string(),
                    reversible: true,
                    verified: false,
                    block_cause: None,
                },
                BatchResultItem {
                    key: "copilot".to_string(),
                    status: BatchItemStatus::Skipped,
                    success: false,
                    message: "Skipped after earlier failure".to_string(),
                    reversible: true,
                    verified: false,
                    block_cause: None,
                },
            ],
            snapshot_path: Some(PathBuf::from("C:\\Snapshots\\snapshot_20261211_103012.json")),
            message: "Applied 1, Failed 1, Skipped 1.\ntelemetry: Access denied writing HKLM\\SYSTEM\\DeviceGuard".to_string(),
            title: "Apply".to_string(),
            icon: "Error".to_string(),
        };

        let _ = app.worker_tx.send(WorkerMessage::ApplyComplete {
            result: Ok(failed_batch),
            error_ar: None,
            enable_auto_booster: false,
            enable_auto_ram: false,
            restore_point_notice: None,
            restore_daemon_on_failure: None,
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app.show_batch_results_modal);
        assert!(app.last_batch_result.is_some());
        assert!(app.status_message.contains("1 applied, 1 failed"));

        let ctx = egui::Context::default();
        load_windows_fonts(&ctx);
        let size = egui::vec2(1280.0, 800.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        // Warmup frame so TopBottomPanel::bottom caches its PanelState height and the centered
        // modal caches its AreaState rect before asserting positions and clicking.
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        // Render in English
        let out_en = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out_en.shapes, "Batch Execution Results").is_some());
        assert!(find_text_center(&out_en.shapes, "1 Applied").is_some());
        assert!(find_text_center(&out_en.shapes, "1 Failed").is_some());
        assert!(find_text_center(&out_en.shapes, "1 Skipped").is_some());
        assert!(find_text_center(
            &out_en.shapes,
            "Snapshot saved: snapshot_20261211_103012.json"
        )
        .is_some());
        assert!(find_text_center(
            &out_en.shapes,
            "Access denied writing HKLM\\SYSTEM\\DeviceGuard"
        )
        .is_some());
        assert!(find_text_center(&out_en.shapes, "Undo Changes (1)").is_some());
        assert!(find_text_center(&out_en.shapes, "Retry Remaining (2)").is_some());
        assert!(find_text_center(&out_en.shapes, "View Batch Results").is_some());

        // Click Copy Diagnostic Report and verify clipboard text
        let copy_pos = find_text_center(&out_en.shapes, "Copy Diagnostic Report")
            .expect("Copy Diagnostic Report button must be rendered");
        let copy_out = click_at(&ctx, &mut app, size, copy_pos);
        assert!(copy_out
            .platform_output
            .copied_text
            .contains("Summary: 1 Applied | 1 Failed | 1 Skipped"));
        assert!(copy_out
            .platform_output
            .copied_text
            .contains("Access denied writing HKLM\\SYSTEM\\DeviceGuard"));

        // Switch to Arabic and verify Arabic modal title and status message
        app.set_lang(AppLang::Arabic);
        assert!(app.status_message.contains("توقف تطبيق الدفعة"));
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let out_ar = ctx.run(input, |ctx| app.render_ui(ctx));
        let shaped_ar_title = bidi::shape_arabic("نتائج تنفيذ الدفعة");
        assert!(find_text_center(&out_ar.shapes, &shaped_ar_title).is_some());
    }

    #[test]
    fn test_display_batch_result_cannot_trigger_recovery() {
        use win_tweak_core::operations::BatchResultItem;

        let missing_snapshot = std::env::temp_dir()
            .join(format!("win-tweak-missing-fixture-{}", std::process::id()))
            .join("snapshot_fixture_missing.json");
        let mut app = TweakToolApp::new_without_background_workers();
        app.is_admin = true;
        let result = BatchResult {
            partial_rollback_key: None,
            verified_count: 1,
            blocked_count: 0,
            success: false,
            results: vec![
                BatchResultItem {
                    key: "fixture_not_a_real_tweak".to_string(),
                    status: BatchItemStatus::Applied,
                    success: true,
                    message: "Applied".to_string(),
                    reversible: true,
                    verified: true,
                    block_cause: None,
                },
                BatchResultItem {
                    key: "fixture_not_a_real_remaining_tweak".to_string(),
                    status: BatchItemStatus::Failed,
                    success: false,
                    message: "Denied".to_string(),
                    reversible: true,
                    verified: false,
                    block_cause: None,
                },
            ],
            snapshot_path: Some(missing_snapshot),
            message: "Applied 1, Failed 1, Skipped 0.\ntelemetry: Denied".to_string(),
            title: "Apply".to_string(),
            icon: "Error".to_string(),
        };
        app.last_batch_result_is_worker_produced = true;
        app.open_batch_results_modal(result);
        assert!(!app.last_batch_result_is_worker_produced);

        let ctx = egui::Context::default();
        app.retry_remaining_batch(&ctx);
        assert!(!app.is_busy);
        app.rollback_applied_batch(&ctx);
        assert!(!app.is_busy);
    }

    #[test]
    fn test_batch_results_modal_recovery_guards_when_non_reversible_or_busy() {
        use win_tweak_core::operations::BatchResultItem;

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.is_admin = true;
        app.is_busy = false;

        // Only a non-reversible tweak succeeded before failure
        app.last_batch_result = Some(BatchResult {
            partial_rollback_key: None,
            verified_count: 1,
            blocked_count: 0,
            success: false,
            results: vec![
                BatchResultItem {
                    key: "cleanup".to_string(),
                    status: BatchItemStatus::Applied,
                    success: true,
                    message: "Applied".to_string(),
                    reversible: false,
                    verified: true,
                    block_cause: None,
                },
                BatchResultItem {
                    key: "telemetry".to_string(),
                    status: BatchItemStatus::Failed,
                    success: false,
                    message: "Denied".to_string(),
                    reversible: true,
                    verified: false,
                    block_cause: None,
                },
            ],
            snapshot_path: None,
            message: "Applied 1, Failed 1, Skipped 0.\ntelemetry: Denied".to_string(),
            title: "Apply".to_string(),
            icon: "Error".to_string(),
        });
        app.last_batch_result_is_worker_produced = true;
        app.show_batch_results_modal = true;

        let ctx = egui::Context::default();
        // Rollback must be a no-op because zero reversible tweaks were applied
        app.rollback_applied_batch(&ctx);
        assert!(!app.is_busy);

        // When busy, retry must also be a no-op
        app.is_busy = true;
        app.set_status("مشغول", "Busy", false);
        app.retry_remaining_batch(&ctx);
        assert_eq!(app.status_message, "Busy");
    }

    #[test]
    fn test_profile_export_import_diff_roundtrip_and_gui_only_keys() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.selected_keys.clear();
        app.select_key("autoRamClean");
        app.select_key("autoBooster");
        app.select_key("gamemode");
        app.select_key("telemetry");

        let ordered = app.ordered_selected_keys();
        assert_eq!(ordered.len(), 4);
        // Must follow catalog order rather than HashSet iteration order
        let catalog_positions: Vec<usize> = ordered
            .iter()
            .map(|k| {
                catalog_slice()
                    .iter()
                    .position(|t| t.key == k)
                    .expect("key must exist in catalog")
            })
            .collect();
        assert!(
            catalog_positions.windows(2).all(|w| w[0] < w[1]),
            "Exported keys must be in catalog order: {:?}",
            ordered
        );

        let unique = format!(
            "win_tweak_gui_profile_roundtrip_{}.json",
            std::process::id()
        );
        let path = std::env::temp_dir().join(unique);
        let _ = std::fs::remove_file(&path);

        let (written_path, count) =
            export_profile_to_path(&path, &ordered).expect("v2 profile export must succeed");
        assert_eq!(written_path, path);
        assert_eq!(count, 4);

        // Must be readable by core import_profile_with_info (same path used by CLI --profile)
        let info = import_profile_with_info(&path).expect("exported v2 profile must verify");
        assert_eq!(info.version, 2);
        assert_eq!(info.checksum_verified, Some(true));
        assert_eq!(info.keys, ordered);

        // GUI diff loader must accept GUI-only tweaks (autoBooster, autoRamClean) without headless error
        let payload = load_and_diff_profile_for_gui(&path)
            .expect("GUI profile diff must accept autoBooster and autoRamClean");
        assert_eq!(payload.profile_version, 2);
        assert_eq!(payload.report.checksum_verified, Some(true));
        assert_eq!(payload.report.total_options, 4);
        assert_eq!(
            payload.report.changes_count + payload.report.unchanged_count,
            payload.report.items.len()
        );
        assert!(payload
            .report
            .uncovered_operations
            .iter()
            .any(|op| op.starts_with("autoBooster:")));
        assert!(payload
            .report
            .uncovered_operations
            .iter()
            .any(|op| op.starts_with("autoRamClean:")));

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_profile_legacy_v1_tampered_malformed_and_empty_handling() {
        let pid = std::process::id();
        let legacy_path = std::env::temp_dir().join(format!("win_tweak_legacy_v1_{}.json", pid));
        let tampered_path =
            std::env::temp_dir().join(format!("win_tweak_tampered_v2_{}.json", pid));
        let malformed_path = std::env::temp_dir().join(format!("win_tweak_malformed_{}.json", pid));

        // 1. Legacy unsigned v1 profile loads with checksum_verified == None
        std::fs::write(&legacy_path, r#"["telemetry", "gamemode"]"#).unwrap();
        let legacy =
            load_and_diff_profile_for_gui(&legacy_path).expect("legacy v1 profile must load");
        assert_eq!(legacy.profile_version, 1);
        assert_eq!(legacy.report.checksum_verified, None);
        assert_eq!(legacy.validated_keys, vec!["telemetry", "gamemode"]);

        // 2. Tampered v2 checksum fails cleanly
        std::fs::write(
            &tampered_path,
            r#"{"version":2,"keys":["telemetry"],"checksum":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}"#,
        )
        .unwrap();
        let err = load_and_diff_profile_for_gui(&tampered_path)
            .expect_err("tampered v2 profile must be rejected");
        assert!(
            err.to_ascii_lowercase().contains("checksum"),
            "Expected checksum mismatch error, got: {}",
            err
        );

        // 3. Malformed JSON fails cleanly
        std::fs::write(&malformed_path, "{ not valid json").unwrap();
        let err = load_and_diff_profile_for_gui(&malformed_path)
            .expect_err("malformed JSON must be rejected");
        assert!(
            err.to_ascii_lowercase().contains("invalid profile"),
            "Expected invalid profile error, got: {}",
            err
        );

        // 4. Empty selection is rejected synchronously without spawning a worker
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.selected_keys.clear();
        let ctx = egui::Context::default();
        app.start_profile_export(&ctx);
        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app
            .status_message
            .contains("Cannot export an empty profile"));

        let _ = std::fs::remove_file(&legacy_path);
        let _ = std::fs::remove_file(&tampered_path);
        let _ = std::fs::remove_file(&malformed_path);
    }

    #[test]
    fn test_profile_diff_modal_retired_keys_filter_load_close_and_a11y() {
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("win_tweak_retired_v1_{}.json", pid));
        std::fs::write(
            &path,
            r#"["telemetry", "msimode", "large_system_cache", "autoBooster"]"#,
        )
        .unwrap();
        let payload = load_and_diff_profile_for_gui(&path)
            .expect("profile with retired keys and GUI-only key must diff cleanly");
        let _ = std::fs::remove_file(&path);

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.is_busy = true;
        let _ = app
            .worker_tx
            .send(WorkerMessage::ProfileDiffLoaded(Some(Ok(payload))));
        app.poll_worker_results(None);
        assert!(!app.is_busy);
        assert!(app.profile_diff_modal.is_some());

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        load_windows_fonts(&ctx);

        // Verify Arabic & English rendering across wide and narrow viewports with zero AccessKit Presentation Forms leaks
        for (w, h) in [(1280.0, 800.0), (1040.0, 720.0), (800.0, 520.0)] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(w, h),
                )),
                ..Default::default()
            };
            for lang in [AppLang::English, AppLang::Arabic] {
                app.set_lang(lang);
                let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
                let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));

                if lang == AppLang::English {
                    if !is_compact_viewport(egui::vec2(w, h)) {
                        assert!(find_text_center(&out.shapes, "Import Profile").is_some());
                        assert!(find_text_center(&out.shapes, "Export Profile").is_some());
                        assert!(find_text_center(&out.shapes, "Diff Profile").is_some());
                    }
                    assert!(find_text_center(&out.shapes, "Profile Diff Preview").is_some());
                    assert!(find_text_center(&out.shapes, "Unsigned Legacy Profile").is_some());
                    assert!(find_text_center(&out.shapes, "Changes Only").is_some());
                    assert!(find_text_center(&out.shapes, "Load Into Selection").is_some());
                } else {
                    let update = out
                        .platform_output
                        .accesskit_update
                        .expect("AccessKit update expected");
                    for (_, node) in &update.nodes {
                        if let Some(name) = node.name() {
                            assert!(
                                !contains_presentation_forms(name),
                                "Profile Diff modal leaked Presentation Forms in AccessKit at {}x{}: {:?}",
                                w,
                                h,
                                name
                            );
                        }
                    }
                }
            }
        }

        // Click "Changes Only" toggle and verify state updates
        app.set_lang(AppLang::English);
        let size = egui::vec2(1280.0, 800.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        // Warmup frames so egui::Window anchored at CENTER_CENTER stabilizes after
        // resizing from 800x520 (Arabic) back to 1280x800 (English).
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let changes_only_pos =
            find_text_center(&out.shapes, "Changes Only").expect("Changes Only toggle visible");
        let _ = click_at(&ctx, &mut app, size, changes_only_pos);
        assert!(app.profile_diff_modal.as_ref().unwrap().changes_only);

        // Click "Load Into Selection" -> replaces selected_keys, skips retired keys, reports skipped count
        // Warmup frame so egui::Window / ScrollArea height stabilizes after filtering.
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(input, |ctx| app.render_ui(ctx));
        let load_pos = find_text_center(&out.shapes, "Load Into Selection")
            .expect("Load Into Selection button visible");
        let _ = click_at(&ctx, &mut app, size, load_pos);
        assert!(app.profile_diff_modal.is_none());
        assert!(app.selected_keys.contains("telemetry"));
        assert!(app.selected_keys.contains("autoBooster"));
        assert!(!app.selected_keys.contains("msimode"));
        assert!(!app.selected_keys.contains("large_system_cache"));
        assert!(!app.status_is_error);
        assert!(app.status_message.contains("skipped 2 retired option(s)"));

        // Verify ProfileExported worker messages (success, error, cancel)
        app.is_busy = true;
        let _ = app.worker_tx.send(WorkerMessage::ProfileExported(Some(Ok((
            std::path::PathBuf::from("C:\\Temp\\my-profile.json"),
            2,
        )))));
        app.poll_worker_results(None);
        assert!(!app.is_busy);
        assert!(!app.status_is_error);
        assert!(app.status_message.contains("my-profile.json"));

        app.is_busy = true;
        let _ = app.worker_tx.send(WorkerMessage::ProfileExported(Some(Err(
            "reparse point blocked".to_string(),
        ))));
        app.poll_worker_results(None);
        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app.status_message.contains("reparse point blocked"));

        app.is_busy = true;
        let _ = app.worker_tx.send(WorkerMessage::ProfileExported(None));
        app.poll_worker_results(None);
        assert!(!app.is_busy);
        assert!(!app.status_is_error);
        assert!(app.status_message.contains("cancelled"));
    }

    fn viewport_raw_input(
        time: f64,
        minimized: Option<bool>,
        focused: Option<bool>,
    ) -> egui::RawInput {
        let mut input = egui::RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1040.0, 720.0),
            )),
            ..Default::default()
        };
        if let Some(vp) = input.viewports.get_mut(&egui::ViewportId::ROOT) {
            vp.minimized = minimized;
            vp.focused = focused;
        }
        input
    }

    fn settle_idle_app_for_repaint_test(app: &mut TweakToolApp) {
        // Disconnect startup init worker threads (`win-tweak-init-anticheat` and
        // `win-tweak-init-live-state`) spawned by `TweakToolApp::default()` so their
        // asynchronous completion cannot overwrite the synthetic idle state mid-test
        // and trigger a `split_header_row` / `egui` `0ns` repaint.
        let (worker_tx, worker_rx) = mpsc::channel();
        app.worker_tx = worker_tx;
        app.worker_rx = worker_rx;

        // Ensure no startup probes or spinners are active so we test repaint gating deterministically.
        app.is_busy = false;
        app.daemon_stopping = false;
        app.winget_probing = false;
        app.startup_loading = false;
        app.anticheat_probing = false;
        app.anticheat_report = Some(AntiCheatComplianceReport {
            is_safe_to_play: true,
            is_fully_compliant: true,
            compliance_score: 100,
            supported_anticheats: Vec::new(),
            checks: Vec::new(),
            summary_ar: String::new(),
            summary_en: String::new(),
            disclaimer_en: String::new(),
            disclaimer_ar: String::new(),
        });
        app.live_state_probing = false;
        app.pending_live_state_probe = None;
        app.live_states.clear();
        app.live_states.insert(
            "telemetry".to_string(),
            TweakLiveState {
                key: "telemetry".to_string(),
                status: TweakLiveStatus::Active,
                scope: win_tweak_core::TweakScope::Hklm,
                total_checks: 1,
                matched_checks: 1,
                mismatched_checks: 0,
                block_cause: None,
                detail: None,
                entries: Vec::new(),
            },
        );
        app.snapshots_loading = false;
        app.pending_snapshots_load = None;
        app.snapshots = Some(Vec::new());
        app.active_modal = None;
        app.active_tab = ActiveTab::Security;
        app.last_telemetry_refresh = std::time::Instant::now();
    }

    fn sample_settled_viewport(
        ctx: &egui::Context,
        app: &mut TweakToolApp,
        time: f64,
        minimized: bool,
        focused: bool,
    ) -> egui::FullOutput {
        let mut out = ctx.run(
            viewport_raw_input(time, Some(minimized), Some(focused)),
            |ctx| {
                app.render_ui(ctx);
            },
        );
        // egui may owe an immediate pass after input or an animation. Do not
        // mistake it for a periodic timer; fail the caller if it never settles.
        for step in 1..=5 {
            if out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                != std::time::Duration::ZERO
            {
                break;
            }
            out = ctx.run(
                viewport_raw_input(
                    time + 0.01 * f64::from(step),
                    Some(minimized),
                    Some(focused),
                ),
                |ctx| app.render_ui(ctx),
            );
        }
        out
    }

    #[test]
    fn test_periodic_repaint_policy_is_independent_of_egui_carry_over() {
        let delay = TweakToolApp::periodic_repaint_delay;
        for focused in [false, true] {
            for spinner in [false, true] {
                assert_eq!(delay(true, focused, spinner), None);
            }
        }
        assert_eq!(delay(false, false, false), None);
        assert_eq!(
            delay(false, false, true),
            Some(std::time::Duration::from_millis(50))
        );
        assert_eq!(
            delay(false, true, false),
            Some(std::time::Duration::from_secs(3))
        );
    }

    #[test]
    fn test_render_ui_gates_telemetry_and_repaints_by_viewport_visibility() {
        let ctx = egui::Context::default();
        let mut app = TweakToolApp::default();
        settle_idle_app_for_repaint_test(&mut app);

        // Warmup frames so egui layout and initial animations settle
        for step in 0..4 {
            let _ = ctx.run(
                viewport_raw_input(step as f64, Some(false), Some(true)),
                |ctx| {
                    app.render_ui(ctx);
                },
            );
        }

        // 1. Focused & visible: schedules 3s periodic repaint
        let out_focused = sample_settled_viewport(&ctx, &mut app, 10.0, false, true);
        let delay_focused = out_focused
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .expect("root viewport output")
            .repaint_delay;
        assert!(
            delay_focused >= std::time::Duration::from_secs(2)
                && delay_focused <= std::time::Duration::from_secs(3),
            "focused idle window should schedule ~3s repaint, got {:?} (causes: {:?})",
            delay_focused,
            ctx.repaint_causes()
        );

        // 2. Minimized: skips telemetry refresh even if >3s elapsed, schedules zero timers
        let stale_ts = std::time::Instant::now() - std::time::Duration::from_secs(10);
        app.last_telemetry_refresh = stale_ts;
        app.timer_info = None;
        let _ = ctx.run(viewport_raw_input(11.0, Some(true), Some(false)), |ctx| {
            app.render_ui(ctx);
        });
        assert_eq!(app.last_telemetry_refresh, stale_ts);
        let out_min = sample_settled_viewport(&ctx, &mut app, 11.1, true, false);
        let delay_min = out_min
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .expect("root viewport output")
            .repaint_delay;
        assert_eq!(
            delay_min,
            std::time::Duration::MAX,
            "minimized window must schedule zero periodic timers (causes: {:?})",
            ctx.repaint_causes()
        );
        assert_eq!(
            app.last_telemetry_refresh, stale_ts,
            "minimized window must skip telemetry refreshes"
        );
        assert!(app.timer_info.is_none());

        // 3. Restored (even before focus returns): immediately refreshes telemetry & timer resolution
        let _ = ctx.run(viewport_raw_input(12.0, Some(false), Some(false)), |ctx| {
            app.render_ui(ctx);
        });
        assert!(
            app.last_telemetry_refresh > stale_ts,
            "restoring window must immediately refresh telemetry"
        );
        assert!(
            app.timer_info.is_some(),
            "restoring window must refresh timer resolution"
        );

        // 4. Unfocused & visible: pauses periodic 3s timer
        let stale_unfocused = std::time::Instant::now() - std::time::Duration::from_secs(10);
        app.last_telemetry_refresh = stale_unfocused;
        let _ = ctx.run(viewport_raw_input(13.0, Some(false), Some(false)), |ctx| {
            app.render_ui(ctx);
        });
        assert_eq!(app.last_telemetry_refresh, stale_unfocused);
        let out_unfocused = sample_settled_viewport(&ctx, &mut app, 13.1, false, false);
        let delay_unfocused = out_unfocused
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .expect("root viewport output")
            .repaint_delay;
        assert_eq!(
            delay_unfocused,
            std::time::Duration::MAX,
            "unfocused window without spinner must pause periodic telemetry timer (causes: {:?})",
            ctx.repaint_causes()
        );
        assert_eq!(app.last_telemetry_refresh, stale_unfocused);

        // 5. Regaining focus: immediately refreshes telemetry and resumes 3s timer
        app.timer_info = None;
        let _ = ctx.run(viewport_raw_input(14.0, Some(false), Some(true)), |ctx| {
            app.render_ui(ctx);
        });
        assert!(app.last_telemetry_refresh > stale_unfocused);
        assert!(app.timer_info.is_some());
        let out_refocused = sample_settled_viewport(&ctx, &mut app, 14.1, false, true);
        let delay_refocused = out_refocused
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .expect("root viewport output")
            .repaint_delay;
        assert!(app.last_telemetry_refresh > stale_unfocused);
        assert!(app.timer_info.is_some());
        assert!(
            delay_refocused >= std::time::Duration::from_secs(2)
                && delay_refocused <= std::time::Duration::from_secs(3),
            "refocused window should resume ~3s repaint, got {:?}",
            delay_refocused
        );
    }

    #[test]
    fn test_has_visible_spinner_and_repaint_gating() {
        let ctx = egui::Context::default();
        let mut app = TweakToolApp::default();
        settle_idle_app_for_repaint_test(&mut app);

        // Warmup frames so layout measurement and animations settle
        for step in 0..4 {
            let _ = ctx.run(
                viewport_raw_input(step as f64, Some(false), Some(true)),
                |ctx| {
                    app.render_ui(ctx);
                },
            );
        }

        // Idle: no visible spinner
        assert!(!app.has_visible_spinner());

        // Non-spinner background flags must NOT trigger 50ms polling
        app.winget_probing = true;
        app.startup_loading = true;
        app.daemon_stopping = true;
        assert!(!app.has_visible_spinner());
        let out_non_spinner = sample_settled_viewport(&ctx, &mut app, 10.0, false, true);
        let delay_non_spinner = out_non_spinner
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .unwrap()
            .repaint_delay;
        assert!(
            delay_non_spinner >= std::time::Duration::from_secs(2)
                && delay_non_spinner <= std::time::Duration::from_secs(3),
            "winget_probing / startup_loading / daemon_stopping must not trigger 50ms polling, got {:?} (causes: {:?})",
            delay_non_spinner,
            ctx.repaint_causes()
        );
        app.winget_probing = false;
        app.startup_loading = false;
        app.daemon_stopping = false;

        // Cached refreshes (data already present) must NOT trigger 50ms polling
        app.live_state_probing = true; // live_states is non-empty
        app.anticheat_probing = true; // anticheat_report is Some(...)
        app.active_tab = ActiveTab::Restore;
        app.snapshots_loading = true; // snapshots is Some(...)
        assert!(!app.has_visible_spinner());
        app.live_state_probing = false;
        app.anticheat_probing = false;
        app.snapshots_loading = false;

        // Spinner 1: status bar busy spinner
        app.is_busy = true;
        assert!(app.has_visible_spinner());
        app.is_busy = false;

        // Spinner 2: Plan Review loading modal
        app.active_modal = Some(ActiveModal::PlanReview(Box::new(
            PlanReviewModalState::loading(1, false, vec!["telemetry".to_string()]),
        )));
        assert!(app.has_visible_spinner());
        app.active_modal = None;

        // Spinner 3: initial live-state scan (empty live_states, non-Restore tab)
        app.active_tab = ActiveTab::Security;
        app.live_states.clear();
        app.live_state_probing = true;
        assert!(app.has_visible_spinner());
        app.active_tab = ActiveTab::Restore;
        assert!(!app.has_visible_spinner());
        app.live_state_probing = false;

        // Spinner 4: initial anti-cheat audit (Security or Gaming, not searching)
        app.anticheat_report = None;
        app.anticheat_probing = true;
        app.active_tab = ActiveTab::Security;
        assert!(app.has_visible_spinner());
        app.active_tab = ActiveTab::Gaming;
        assert!(app.has_visible_spinner());
        app.active_tab = ActiveTab::Network;
        assert!(!app.has_visible_spinner());
        app.active_tab = ActiveTab::Security;
        app.search_query = "telemetry".to_string();
        assert!(!app.has_visible_spinner());
        app.search_query.clear();
        app.anticheat_probing = false;

        // Spinner 5: initial snapshots load (Restore tab, not searching)
        app.snapshots = None;
        app.snapshots_loading = true;
        app.active_tab = ActiveTab::Restore;
        assert!(app.has_visible_spinner());
        app.search_query = "test".to_string();
        assert!(!app.has_visible_spinner());
        app.search_query.clear();
        app.active_tab = ActiveTab::Gaming;
        assert!(!app.has_visible_spinner());
    }

    #[test]
    fn test_startup_init_threads_request_repaint_when_ctx_provided() {
        use std::sync::atomic::AtomicUsize;

        let ctx = egui::Context::default();
        let repaints = Arc::new(AtomicUsize::new(0));
        let repaints_cb = Arc::clone(&repaints);
        ctx.set_request_repaint_callback(move |_info| {
            repaints_cb.fetch_add(1, Ordering::SeqCst);
        });

        let mut app = TweakToolApp::new(Some(ctx));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while (app.anticheat_probing || app.live_state_probing)
            && std::time::Instant::now() < deadline
        {
            app.poll_worker_results(None);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        assert!(
            !app.anticheat_probing && !app.live_state_probing,
            "startup init threads should complete"
        );
        // egui::Context coalesces concurrent request_repaint() calls before a frame is rendered,
        // so >= 1 confirms the startup init threads woke the GUI context.
        assert!(
            repaints.load(Ordering::SeqCst) >= 1,
            "startup init threads should call request_repaint() on completion"
        );
    }

    #[test]
    fn test_arabic_unvocalized_search_matches_catalog_and_toolbar_parity() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));

        for (query, expected_key) in [
            ("يسرع", "safe"),
            ("يفعل وضع الالعاب", "gamemode"),
            ("تلقائيا", "autoBooster"),
            ("حاليا", "msimode"),
            ("المساعدة عن بعد", "harden_remote"),
            ("المسرعة بالعتاد", "hags_boost"),
        ] {
            app.search_query = query.to_string();
            app.risk_filter = RiskFilter::All;
            app.live_state_filter = LiveStateFilter::All;

            let matches = app.search_matches();
            let toolbar_matches = app.search_matches_before_live_filter();
            assert_eq!(
                matches.iter().map(|t| t.key).collect::<Vec<_>>(),
                toolbar_matches.iter().map(|t| t.key).collect::<Vec<_>>(),
                "Search results and live-state toolbar must share identical match sets for {:?}",
                query
            );
            assert!(
                matches.iter().any(|t| t.key == expected_key),
                "Unvocalized Arabic query {:?} must match catalog key {:?}",
                query,
                expected_key
            );
        }

        // English case-insensitive parity check
        app.search_query = "GAME MODE".to_string();
        let en_matches = app.search_matches();
        let en_toolbar = app.search_matches_before_live_filter();
        assert_eq!(
            en_matches.iter().map(|t| t.key).collect::<Vec<_>>(),
            en_toolbar.iter().map(|t| t.key).collect::<Vec<_>>()
        );
        assert!(en_matches.iter().any(|t| t.key == "gamemode"));
    }

    #[test]
    fn test_diff_filters_match_normalized_arabic_and_english_tweak_names() {
        let diff_report = win_tweak_core::ProfileDiffReport {
            profile_path: None,
            total_options: 2,
            checksum_verified: None,
            expected_checksum: None,
            calculated_checksum: None,
            items: vec![
                win_tweak_core::RegistryDiffItem {
                    tweak_key: "gamemode".to_string(),
                    path: "HKCU:\\Software\\Microsoft\\GameBar".to_string(),
                    name: "AutoGameModeEnabled".to_string(),
                    kind: "DWord".to_string(),
                    current_value: Some(serde_json::json!(0)),
                    proposed_value: serde_json::json!(1),
                    will_change: true,
                },
                win_tweak_core::RegistryDiffItem {
                    tweak_key: "harden_remote".to_string(),
                    path: "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Remote Assistance"
                        .to_string(),
                    name: "fAllowToGetHelp".to_string(),
                    kind: "DWord".to_string(),
                    current_value: Some(serde_json::json!(1)),
                    proposed_value: serde_json::json!(0),
                    will_change: true,
                },
            ],
            changes_count: 2,
            unchanged_count: 0,
            uncovered_operations: Vec::new(),
        };

        // Unvocalized Arabic tweak title matches
        let ar_game = review_modal::filter_diff_items(&diff_report, false, "وضع الالعاب");
        assert_eq!(ar_game.len(), 1);
        assert_eq!(ar_game[0].tweak_key, "gamemode");

        let ar_remote = review_modal::filter_diff_items(&diff_report, false, "الوصول الاداري");
        assert_eq!(ar_remote.len(), 1);
        assert_eq!(ar_remote[0].tweak_key, "harden_remote");

        // English tweak title matches
        let en_game = review_modal::filter_diff_items(&diff_report, false, "enable game mode");
        assert_eq!(en_game.len(), 1);
        assert_eq!(en_game[0].tweak_key, "gamemode");

        // Registry path and ASCII key still match
        let by_path = review_modal::filter_diff_items(&diff_report, false, "GameBar");
        assert_eq!(by_path.len(), 1);
        assert_eq!(by_path[0].tweak_key, "gamemode");
    }

    #[test]
    fn test_restore_tab_shows_live_state_toolbar_and_match_badge_during_search() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Restore;
        app.search_query = "gamemode".to_string();

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };

        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(raw_input, |ctx| app.render_ui(ctx));

        // Risk filter bar, live-state toolbar, and match count badge must all be visible
        assert!(
            find_text_center(&out.shapes, "Risk Filter:").is_some(),
            "Risk filter bar must remain visible on Restore tab during search"
        );
        let update = out
            .platform_output
            .accesskit_update
            .expect("AccessKit update expected");
        assert!(
            update
                .nodes
                .iter()
                .any(|(_, n)| n.name() == Some("Live System State & Filter Toolbar")),
            "Live-state toolbar must remain visible on Restore tab during search"
        );
        assert!(
            find_text_center(&out.shapes, "match of").is_some()
                || find_text_center(&out.shapes, "matches of").is_some(),
            "Search match count badge must be rendered while searching"
        );
    }

    #[test]
    fn test_action_confirm_modal_gates_snapshots_apps_and_repair_and_dismisses_cleanly() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.is_admin = true;
        app.winget_available = Some(true);

        let ctx = egui::Context::default();
        load_windows_fonts(&ctx);
        ctx.enable_accesskit();
        let size = egui::vec2(1280.0, 1400.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        // 1. Snapshots tab: Restore Selected Tweaks & Restore Full Snapshot open ActionConfirm
        let snap_path = std::path::PathBuf::from("C:\\Backup\\snapshot_test_01.json");
        app.snapshots = Some(vec![SnapshotSummary {
            path: snap_path.clone(),
            filename: "snapshot_test_01.json".to_string(),
            version: Some(3),
            created_at: Some("2026-12-17T00:00:00Z".to_string()),
            status: "Active".to_string(),
            options: vec!["telemetry".to_string()],
            pending_keys: vec!["telemetry".to_string()],
            restored_keys: Vec::new(),
            has_pending_ownerless: false,
            error: None,
        }]);
        app.selected_snapshot_path = Some(snap_path.clone());
        app.snapshot_checked_keys.insert("telemetry".to_string());
        app.active_tab = ActiveTab::Restore;

        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let sel_pos = find_text_center(&out.shapes, "Restore Selected Tweaks (1)")
            .expect("Restore Selected Tweaks button must render");
        let _ = click_at(&ctx, &mut app, size, sel_pos);
        assert!(
            !app.is_busy,
            "Clicking Restore Selected must not start worker before confirm"
        );
        assert!(matches!(
            app.active_modal,
            Some(ActiveModal::ActionConfirm(ref st))
                if matches!(st.action, PendingConfirmAction::RestoreSnapshotSelected { .. })
        ));

        // The results dialog overlays maintenance confirmation without consuming it.
        app.open_batch_results_modal(BatchResult {
            partial_rollback_key: None,
            verified_count: 0,
            blocked_count: 0,
            success: true,
            results: Vec::new(),
            snapshot_path: None,
            message: "No changes".to_string(),
            title: "Apply".to_string(),
            icon: String::new(),
        });
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        assert_eq!(app.active_modal_kind(), Some(ModalKind::BatchResults));

        // The first Escape only dismisses the top dialog, and does not start work.
        let esc_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(esc_input, |ctx| app.render_ui(ctx));
        assert_eq!(app.active_modal_kind(), Some(ModalKind::ActionConfirm));
        assert!(!app.is_busy);

        // Explicit Cancel closes the now-top confirmation, without queuing restore.
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let cancel = find_text_center(&out.shapes, "Cancel")
            .expect("Maintenance confirmation Cancel button must render");
        let _ = click_at(&ctx, &mut app, size, cancel);
        assert!(app.active_modal.is_none());
        assert!(!app.is_busy);

        // Restore Full Snapshot opens ActionConfirm
        let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let full_pos = find_text_center(&out.shapes, "Restore Full Snapshot")
            .expect("Restore Full Snapshot button must render");
        let _ = click_at(&ctx, &mut app, size, full_pos);
        assert!(!app.is_busy);
        assert!(matches!(
            app.active_modal,
            Some(ActiveModal::ActionConfirm(ref st))
                if matches!(st.action, PendingConfirmAction::RestoreSnapshotFull { .. })
        ));
        app.active_modal = None;

        // 2. Apps tab: Upgrade All Installed Apps opens ActionConfirm
        app.active_tab = ActiveTab::Apps;
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let upgrade_pos = find_text_center(&out.shapes, "Upgrade All Installed Apps")
            .expect("Upgrade All Installed Apps button must render");
        let _ = click_at(&ctx, &mut app, size, upgrade_pos);
        assert!(!app.is_busy);
        assert!(matches!(
            app.active_modal,
            Some(ActiveModal::ActionConfirm(ref st))
                if st.action == PendingConfirmAction::UpgradeAllApps
        ));
        app.active_modal = None;

        // 3. Repair tab: all 5 repair tools open ActionConfirm
        app.active_tab = ActiveTab::Repair;
        let repair_cases = [
            ("Repair Microsoft Store", RepairTaskKind::MicrosoftStore),
            ("Repair Windows Update", RepairTaskKind::WindowsUpdate),
            ("Repair Audio & Network", RepairTaskKind::AudioAndNetwork),
            ("Repair Print Spooler", RepairTaskKind::PrintSpooler),
            (
                "Repair System Files (SFC & DISM)",
                RepairTaskKind::SystemFiles,
            ),
        ];
        for (label, expected_kind) in repair_cases {
            let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
            let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
            let pos = find_text_center(&out.shapes, label)
                .unwrap_or_else(|| panic!("Repair button '{}' must render", label));
            let _ = click_at(&ctx, &mut app, size, pos);
            assert!(!app.is_busy);
            assert!(matches!(
                app.active_modal,
                Some(ActiveModal::ActionConfirm(ref st))
                    if st.action == PendingConfirmAction::Repair(expected_kind)
            ));

            // Render modal in Arabic and verify Role::Dialog + clean AccessKit names
            app.set_lang(AppLang::Arabic);
            let ar_out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
            let update = ar_out
                .platform_output
                .accesskit_update
                .expect("AccessKit update expected for ActionConfirm modal");
            let has_dialog = update
                .nodes
                .iter()
                .any(|(_, node)| node.role() == egui::accesskit::Role::Dialog);
            assert!(has_dialog, "ActionConfirm modal must expose Role::Dialog");
            for (_, node) in &update.nodes {
                if let Some(name) = node.name() {
                    assert!(!contains_presentation_forms(name));
                    assert!(!name.contains('✖') && !name.contains('✕'));
                }
            }

            // Dismiss via Cancel and restore English for next repair button
            app.set_lang(AppLang::English);
            let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
            let en_out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
            let cancel_pos = find_text_center(&en_out.shapes, "Cancel")
                .expect("Cancel button must render in ActionConfirm modal");
            let _ = click_at(&ctx, &mut app, size, cancel_pos);
            assert!(app.active_modal.is_none());
            assert!(!app.is_busy);
        }
    }

    #[test]
    fn test_empty_search_and_category_states_reset_filters_and_report_cross_tab_matches() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Security;

        let ctx = egui::Context::default();
        let size = egui::vec2(1280.0, 800.0);
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        // 1. Search empty state: reset button clears query, risk filter, and live-state filter
        app.search_query = "zzz_nonexistent_tweak_query".to_string();
        app.risk_filter = RiskFilter::Advanced;
        app.live_state_filter = LiveStateFilter::Active;

        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let reset_pos = find_text_center(&out.shapes, "Reset All Filters")
            .expect("Search empty state must render Reset All Filters button");
        let _ = click_at(&ctx, &mut app, size, reset_pos);
        assert!(app.search_query.is_empty());
        assert_eq!(app.risk_filter, RiskFilter::All);
        assert_eq!(app.live_state_filter, LiveStateFilter::All);

        // 2. Category empty state: reports cross-tab matches and resets filters on click
        app.active_tab = ActiveTab::Apps; // Apps has only Safe/Caution tweaks, no Advanced tweaks
        app.risk_filter = RiskFilter::Advanced;
        app.live_state_filter = LiveStateFilter::All;
        assert!(
            app.count_matching_tweaks_in_other_tabs() > 0,
            "Other tabs must contain Advanced tweaks"
        );

        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(raw_input, |ctx| app.render_ui(ctx));
        assert!(
            find_text_center(&out.shapes, "in other tabs.").is_some(),
            "Category empty state must report cross-tab match count"
        );
        let reset_pos = find_text_center(&out.shapes, "Reset All Filters")
            .expect("Category empty state must render Reset All Filters button");
        let _ = click_at(&ctx, &mut app, size, reset_pos);
        assert_eq!(app.risk_filter, RiskFilter::All);
        assert_eq!(app.live_state_filter, LiveStateFilter::All);
    }

    #[test]
    fn test_window_size_constants_and_compact_thresholds() {
        assert_eq!(DEFAULT_WINDOW_INNER_SIZE, [1200.0, 720.0]);
        assert_eq!(MIN_WINDOW_INNER_SIZE, [480.0, 320.0]);
        assert!(is_compact_viewport(egui::vec2(512.0, 384.0)));
        assert!(is_compact_viewport(egui::vec2(640.0, 360.0)));
        assert!(is_compact_viewport(egui::vec2(683.0, 384.0)));
        assert!(is_compact_viewport(egui::vec2(800.0, 520.0)));
        assert!(is_compact_viewport(egui::vec2(759.0, 720.0)));
        assert!(!is_compact_viewport(egui::vec2(760.0, 540.0)));
        assert!(!is_compact_viewport(egui::vec2(1040.0, 720.0)));
    }

    #[test]
    fn test_compact_viewports_keep_chrome_in_bounds_and_tweak_list_at_least_40_percent() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.is_admin = true;
        app.selected_keys.insert("gamemode".to_string());
        app.selected_keys.insert("telemetry".to_string());

        let ctx = egui::Context::default();
        load_windows_fonts(&ctx);

        let compact_cases = [
            (1024.0_f32, 768.0_f32, 2.0_f32), // 512x384
            (1280.0_f32, 720.0_f32, 2.0_f32), // 640x360
            (1366.0_f32, 768.0_f32, 2.0_f32), // 683x384
        ];
        let themes = [
            AppTheme::DarkObsidian,
            AppTheme::MidnightOled,
            AppTheme::CyberNeon,
        ];

        let mut issues = Vec::new();
        for (phys_w, phys_h, scale) in compact_cases {
            let logical_w = phys_w / scale;
            let logical_h = phys_h / scale;
            let screen_rect =
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(logical_w, logical_h));
            ctx.set_pixels_per_point(scale);
            let raw_input = raw_input_for_dpi(phys_w, phys_h, scale);

            for theme in themes {
                app.set_theme(theme);
                for lang in [AppLang::English, AppLang::Arabic] {
                    app.set_lang(lang);
                    app.active_tab = ActiveTab::Gaming;
                    app.compact_tools_open = false;
                    app.compact_more_actions_open = false;

                    // Warmup frames so TopBottomPanel::bottom caches its height deterministically
                    let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    let out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));

                    assert!(
                        !app.is_sidebar_open(),
                        "Sidebar must auto-collapse on {}x{} ({:?}, {:?})",
                        logical_w,
                        logical_h,
                        theme,
                        lang
                    );

                    let scroll_rect = ctx
                        .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("tweak_list_scroll_rect")))
                        .expect("tweak_list_scroll_rect must be recorded");
                    assert!(
                        scroll_rect.min.x >= screen_rect.min.x - 1.0
                            && scroll_rect.max.x <= screen_rect.max.x + 1.0
                            && scroll_rect.min.y >= screen_rect.min.y - 1.0
                            && scroll_rect.max.y <= screen_rect.max.y + 1.0,
                        "Tweak list scroll rect {:?} must stay within screen bounds {:?} ({:?}, {:?})",
                        scroll_rect,
                        screen_rect,
                        theme,
                        lang
                    );

                    let height_ratio = scroll_rect.height() / logical_h;
                    assert!(
                        height_ratio >= 0.40,
                        "Tweak list height {:.1}px ({:.1}%) must be >= 40% of {:.0}x{:.0} ({:?}, {:?})",
                        scroll_rect.height(),
                        height_ratio * 100.0,
                        logical_w,
                        logical_h,
                        theme,
                        lang
                    );

                    let label = format!(
                        "compact {:.0}x{:.0} {:?} {:?}",
                        logical_w, logical_h, theme, lang
                    );
                    collect_layout_issues(&label, lang, &out.shapes, &mut issues);
                }
            }
        }

        assert!(
            issues.is_empty(),
            "Compact viewport layout issues found:\n{}",
            issues.join("\n")
        );
    }

    #[test]
    fn test_compact_mode_sidebar_toggle_by_mouse_and_keyboard() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        let ctx = egui::Context::default();
        load_windows_fonts(&ctx);

        let scale = 2.0_f32;
        ctx.set_pixels_per_point(scale);
        let raw_input = raw_input_for_dpi(1024.0, 768.0, scale);
        let click_at_dpi = |app: &mut TweakToolApp, pos: egui::Pos2| {
            let mut press = raw_input.clone();
            press.events.push(egui::Event::PointerMoved(pos));
            press.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            });
            let _ = ctx.run(press, |ctx| app.render_ui(ctx));

            let mut release = raw_input.clone();
            release.events.push(egui::Event::PointerMoved(pos));
            release.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            });
            ctx.run(release, |ctx| app.render_ui(ctx))
        };

        for lang in [AppLang::English, AppLang::Arabic] {
            app.set_lang(lang);
            app.active_tab = ActiveTab::Security;
            // Warmup frames so compact auto-collapse triggers and button position settles
            let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
            let out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
            assert!(
                !app.is_sidebar_open(),
                "Sidebar should start collapsed in compact mode ({:?})",
                lang
            );

            // 1. Toggle open and closed by mouse click
            let btn_needle = if lang == AppLang::Arabic {
                shape_arabic("☰ الفئات")
            } else {
                "☰ Categories".to_string()
            };
            let btn_pos = find_text_center(&out.shapes, &btn_needle)
                .expect("Header category toggle button must be visible");
            let _ = click_at_dpi(&mut app, btn_pos);
            assert!(
                app.is_sidebar_open(),
                "Clicking category toggle must open sidebar ({:?})",
                lang
            );

            let out_open = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
            let btn_pos_open = find_text_center(&out_open.shapes, &btn_needle)
                .expect("Header category toggle button must remain visible when open");
            let _ = click_at_dpi(&mut app, btn_pos_open);
            assert!(
                !app.is_sidebar_open(),
                "Clicking category toggle again must close sidebar ({:?})",
                lang
            );

            // 2. Toggle open and closed by keyboard (Enter and Space)
            let toggle_id = ctx
                .data(|d| d.get_temp::<egui::Id>(egui::Id::new("sidebar_toggle_btn_id")))
                .expect("sidebar_toggle_btn_id must be recorded");
            ctx.memory_mut(|m| m.request_focus(toggle_id));
            let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));

            let mut enter_input = raw_input.clone();
            enter_input.events.push(egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            let _ = ctx.run(enter_input, |ctx| app.render_ui(ctx));
            assert!(
                app.is_sidebar_open(),
                "Pressing Enter on focused sidebar toggle must open sidebar ({:?})",
                lang
            );

            ctx.memory_mut(|m| m.request_focus(toggle_id));
            let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
            let mut space_input = raw_input.clone();
            space_input.events.push(egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            let _ = ctx.run(space_input, |ctx| app.render_ui(ctx));
            assert!(
                !app.is_sidebar_open(),
                "Pressing Space on focused sidebar toggle must close sidebar ({:?})",
                lang
            );
        }
    }

    #[test]
    fn test_in_card_loading_states_for_startup_apps_repair_dpc_and_dns() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.is_admin = true;
        let ctx = egui::Context::default();
        load_windows_fonts(&ctx);
        // Tall viewport so Gaming tab's DPC card (below Anti-Cheat & Auto-Boost cards) is visible.
        let size = egui::vec2(1280.0, 1600.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        // 1. Startup initial loading & toggle loading
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Startup;
        app.startup_programs = None;
        app.startup_loading = true;
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out.shapes, "Loading startup programs...").is_some());

        app.startup_programs = Some(Vec::new());
        app.startup_loading = false;
        app.is_busy = true;
        app.active_bg_task = Some(ActiveBackgroundTask::StartupToggle);
        let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out.shapes, "Updating startup program state...").is_some());

        // 2. Apps WinGet probe + AppsAction loading
        app.active_tab = ActiveTab::Apps;
        app.winget_available = None;
        app.winget_probing = true;
        app.active_bg_task = Some(ActiveBackgroundTask::AppsAction);
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        assert!(
            find_text_center(&out.shapes, "WinGet Status: Checking in background...").is_some()
        );
        assert!(find_text_center(
            &out.shapes,
            "Running application package operation in background..."
        )
        .is_some());

        // 3. Repair loading
        app.active_tab = ActiveTab::Repair;
        app.active_bg_task = Some(ActiveBackgroundTask::RepairAction);
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        assert!(
            find_text_center(&out.shapes, "Running system repair tool in background...").is_some()
        );

        // 4. DPC loading on Gaming tab
        app.active_tab = ActiveTab::Gaming;
        app.active_bg_task = Some(ActiveBackgroundTask::DpcTest);
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(
            &out.shapes,
            "Measuring system responsiveness and DPC latency..."
        )
        .is_some());

        // 5. DNS loading on Network tab
        app.active_tab = ActiveTab::Network;
        app.active_bg_task = Some(ActiveBackgroundTask::DnsBenchmark);
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(input, |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out.shapes, "Benchmarking DNS servers...").is_some());
    }

    #[test]
    fn test_inline_disabled_notices_in_apps_and_repair_tabs() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.is_admin = false;
        app.winget_available = Some(false);

        let ctx = egui::Context::default();
        let size = egui::vec2(1280.0, 820.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        // English Apps tab notices
        app.set_lang(AppLang::English);
        app.active_tab = ActiveTab::Apps;
        let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(
            &out.shapes,
            "Installing or upgrading packages requires Administrator privileges."
        )
        .is_some());
        assert!(find_text_center(
            &out.shapes,
            "WinGet actions are disabled because WinGet was not found in PATH."
        )
        .is_some());

        // English Repair tab notice
        app.active_tab = ActiveTab::Repair;
        let out = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(
            &out.shapes,
            "System repair tools require Administrator privileges."
        )
        .is_some());

        // Arabic Repair tab notice
        app.set_lang(AppLang::Arabic);
        let out_ar = ctx.run(input, |ctx| app.render_ui(ctx));
        let expected_ar = bidi::shape_arabic("أدوات إصلاح النظام تتطلب تشغيل الأداة كمسؤول.");
        assert!(find_text_center(&out_ar.shapes, &expected_ar).is_some());
    }

    #[test]
    fn test_dpc_and_dns_results_are_localized_in_arabic_and_english() {
        assert_eq!(
            latency_rating_text(AppLang::Arabic, &LatencyRating::Optimal),
            "ممتاز"
        );
        assert_eq!(
            latency_rating_text(AppLang::Arabic, &LatencyRating::Good),
            "جيد"
        );
        assert_eq!(
            latency_rating_text(AppLang::Arabic, &LatencyRating::Acceptable),
            "مقبول"
        );
        assert_eq!(
            latency_rating_text(AppLang::Arabic, &LatencyRating::HighLatency),
            "تأخير مرتفع"
        );
        assert_eq!(
            latency_rating_text(AppLang::English, &LatencyRating::HighLatency),
            "High Latency"
        );

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.dpc_report = Some(DpcLatencyReport {
            responsiveness_score: 52,
            rating: LatencyRating::HighLatency,
            max_latency_us: 1450.5,
            avg_latency_us: 312.4,
            elapsed_ms: 1000,
            samples_count: 100,
            message_en: "Elevated DPC latency detected.".to_string(),
            message_ar: "تم رصد تأخير مرتفع في النواة.".to_string(),
        });
        app.dns_benchmarks = Some(vec![
            DnsBenchmarkResult {
                id: "cloudflare".to_string(),
                name: "Cloudflare".to_string(),
                primary_ip: "1.1.1.1".to_string(),
                ping_ms: Some(12.3),
                reachable: true,
                supports_doh: true,
            },
            DnsBenchmarkResult {
                id: "quad9".to_string(),
                name: "Quad9".to_string(),
                primary_ip: "9.9.9.9".to_string(),
                ping_ms: None,
                reachable: false,
                supports_doh: true,
            },
        ]);

        let ctx = egui::Context::default();
        load_windows_fonts(&ctx);
        // Tall viewport so Gaming tab's DPC card (below Anti-Cheat & Auto-Boost cards) is visible.
        let size = egui::vec2(1280.0, 1600.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        // Arabic DPC + DNS rendering (no raw Debug format or hardcoded English)
        app.set_lang(AppLang::Arabic);
        app.active_tab = ActiveTab::Gaming;
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let dpc_ar = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&dpc_ar.shapes, "HighLatency").is_none());
        assert!(find_text_center(&dpc_ar.shapes, "Max Spike").is_none());
        assert!(find_text_center(&dpc_ar.shapes, "Avg:").is_none());
        let expected_score_ar = bidi::shape_arabic("التقييم: 52/100 (تأخير مرتفع)");
        assert!(find_text_center(&dpc_ar.shapes, &expected_score_ar).is_some());
        let expected_max_ar = bidi::shape_arabic("أقصى ارتفاع: 1450.5 µs");
        assert!(find_text_center(&dpc_ar.shapes, &expected_max_ar).is_some());
        let expected_avg_ar = bidi::shape_arabic("المتوسط: 312.4 µs");
        assert!(find_text_center(&dpc_ar.shapes, &expected_avg_ar).is_some());

        app.active_tab = ActiveTab::Network;
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let dns_ar = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&dns_ar.shapes, "Offline").is_none());
        let expected_offline_ar = bidi::shape_arabic("Quad9: غير متصل");
        assert!(find_text_center(&dns_ar.shapes, &expected_offline_ar).is_some());

        // English DPC + DNS rendering
        app.set_lang(AppLang::English);
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let dns_en = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&dns_en.shapes, "Quad9: Offline").is_some());

        app.active_tab = ActiveTab::Gaming;
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let dpc_en = ctx.run(input, |ctx| app.render_ui(ctx));
        assert!(find_text_center(&dpc_en.shapes, "Score: 52/100 (High Latency)").is_some());
        assert!(find_text_center(&dpc_en.shapes, "Max Spike: 1450.5 µs").is_some());
        assert!(find_text_center(&dpc_en.shapes, "Avg: 312.4 µs").is_some());
    }

    #[test]
    fn test_active_tab_titles_and_close_buttons_have_no_raw_emojis() {
        let is_raw_emoji = |c: char| -> bool {
            matches!(
                c as u32,
                0x1F300..=0x1FAFF | 0x2600..=0x27BF | 0x23E9..=0x23FA | 0x231A..=0x231B
            )
        };

        for tab in ActiveTab::ALL {
            let _ = tab.icon();
            for lang in [AppLang::Arabic, AppLang::English] {
                let title = tab.title(lang);
                assert!(
                    !title.chars().any(is_raw_emoji),
                    "Tab {:?} ({:?}) title still contains raw emoji: {:?}",
                    tab,
                    lang,
                    title
                );
            }
        }
    }

    #[test]
    fn test_all_four_modals_fit_within_viewport_at_high_dpi_scales() {
        use std::path::PathBuf;
        use win_tweak_core::operations::BatchResultItem;

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.is_admin = true;
        app.last_snapshot = Some("C:\\Backup\\snapshot_20261210_184210.json".to_string());
        app.selected_keys = ["gamemode", "hags_boost", "telemetry", "harden_ransomware"]
            .into_iter()
            .map(str::to_owned)
            .collect();

        // Prepare profile diff payload once
        let pid = std::process::id();
        let profile_path =
            std::env::temp_dir().join(format!("win_tweak_modal_dpi_test_{}.json", pid));
        std::fs::write(&profile_path, r#"["telemetry", "gamemode", "autoBooster"]"#).unwrap();
        let profile_payload = load_and_diff_profile_for_gui(&profile_path)
            .expect("profile payload must load for modal DPI test");
        let _ = std::fs::remove_file(&profile_path);

        // Prepare batch result payload
        let batch_result = BatchResult {
            partial_rollback_key: None,
            verified_count: 1,
            blocked_count: 0,
            success: false,
            results: vec![
                BatchResultItem {
                    key: "gamemode".to_string(),
                    status: BatchItemStatus::Applied,
                    success: true,
                    message: "Applied".to_string(),
                    reversible: true,
                    verified: true,
                    block_cause: None,
                },
                BatchResultItem {
                    key: "telemetry".to_string(),
                    status: BatchItemStatus::Failed,
                    success: false,
                    message: "Access denied writing HKLM\\SOFTWARE\\Policies".to_string(),
                    reversible: true,
                    verified: false,
                    block_cause: None,
                },
            ],
            snapshot_path: Some(PathBuf::from("C:\\Backup\\snapshot_20261210_184210.json")),
            message: "Applied 1, Failed 1, Skipped 0.".to_string(),
            title: "Apply".to_string(),
            icon: "Error".to_string(),
        };

        // Prepare plan preview payload
        let ordered = app.ordered_selected_keys();
        let catalog_keys: Vec<&str> = catalog_slice().iter().map(|t| t.key).collect();
        let plan = get_tweak_plan(&ordered, &catalog_keys, true);
        let diff = diff_keys(&ordered, true).map_err(|e| e.to_string());

        let ctx = egui::Context::default();
        load_windows_fonts(&ctx);

        let dpi_cases = [
            // 150% scaling
            (1024.0_f32, 768.0_f32, 1.5_f32),
            (1280.0_f32, 720.0_f32, 1.5_f32),
            (1366.0_f32, 768.0_f32, 1.5_f32),
            // 200% scaling
            (1024.0_f32, 768.0_f32, 2.0_f32),
            (1280.0_f32, 720.0_f32, 2.0_f32),
            (1366.0_f32, 768.0_f32, 2.0_f32),
        ];
        let themes = AppTheme::ALL;

        let mut issues = Vec::new();
        for (phys_w, phys_h, scale) in dpi_cases {
            let logical_w = phys_w / scale;
            let logical_h = phys_h / scale;
            let screen_rect =
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(logical_w, logical_h));
            let raw_input = raw_input_for_dpi(phys_w, phys_h, scale);
            let _ = ctx.run(raw_input.clone(), |ctx| {
                assert!((ctx.pixels_per_point() - scale).abs() < f32::EPSILON);
                assert_eq!(ctx.screen_rect(), screen_rect);
                app.render_ui(ctx);
            });
            let assert_dialog_bounds = |id: &str| {
                let bounds = ctx
                    .memory(|memory| memory.area_rect(egui::Id::new(id)))
                    .expect("the rendered dialog must register its bounds");
                assert!(
                    screen_rect.expand(1.0 / scale).contains_rect(bounds),
                    "{id} escaped the viewport at {phys_w}x{phys_h} at scale {scale}: {bounds:?}"
                );
            };

            for theme in themes {
                app.set_theme(theme);
                for lang in [AppLang::English, AppLang::Arabic] {
                    app.set_lang(lang);
                    let cancel_needle = if lang == AppLang::Arabic {
                        shape_arabic("إلغاء")
                    } else {
                        "Cancel".to_string()
                    };
                    let close_needle = if lang == AppLang::Arabic {
                        shape_arabic("إغلاق")
                    } else {
                        "Close".to_string()
                    };

                    // 1. PlanReviewModal
                    app.show_batch_results_modal = false;
                    app.profile_diff_modal = None;
                    let plan_state = PlanReviewModalState::ready(
                        1,
                        true,
                        ordered.clone(),
                        plan.clone(),
                        diff.clone(),
                    );
                    app.active_modal = Some(ActiveModal::PlanReview(Box::new(plan_state)));

                    let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    let out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    assert_dialog_bounds("plan_review_modal_window");
                    let cancel_pos = find_text_center(&out.shapes, &cancel_needle)
                        .expect("PlanReviewModal Cancel footer button must be rendered");
                    assert!(
                        screen_rect.contains(cancel_pos),
                        "PlanReviewModal Cancel button {:?} outside {:?} at {}x{}@{}% ({:?}, {:?})",
                        cancel_pos,
                        screen_rect,
                        phys_w,
                        phys_h,
                        (scale * 100.0) as u32,
                        theme,
                        lang
                    );
                    collect_layout_issues(
                        &format!(
                            "PlanReview {}x{}@{}% {:?} {:?}",
                            phys_w as u32,
                            phys_h as u32,
                            (scale * 100.0) as u32,
                            theme,
                            lang
                        ),
                        lang,
                        &out.shapes,
                        &mut issues,
                    );

                    // 2. ActionConfirmModal (RestoreAllDefaults)
                    app.active_modal = Some(ActiveModal::ActionConfirm(ActionConfirmModalState {
                        action: PendingConfirmAction::RestoreAllDefaults,
                        last_snapshot: app.last_snapshot.clone(),
                        daemon_running: true,
                        winget_available: true,
                    }));
                    let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    let out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    assert_dialog_bounds("action_confirm_modal_window");
                    let cancel_pos = find_text_center(&out.shapes, &cancel_needle)
                        .expect("ActionConfirmModal Cancel footer button must be rendered");
                    assert!(
                        screen_rect.contains(cancel_pos),
                        "ActionConfirmModal Cancel button {:?} outside {:?} at {}x{}@{}% ({:?}, {:?})",
                        cancel_pos,
                        screen_rect,
                        phys_w,
                        phys_h,
                        (scale * 100.0) as u32,
                        theme,
                        lang
                    );
                    collect_layout_issues(
                        &format!(
                            "ActionConfirm {}x{}@{}% {:?} {:?}",
                            phys_w as u32,
                            phys_h as u32,
                            (scale * 100.0) as u32,
                            theme,
                            lang
                        ),
                        lang,
                        &out.shapes,
                        &mut issues,
                    );

                    // 3. BatchResultsModal
                    app.active_modal = None;
                    app.last_batch_result = Some(batch_result.clone());
                    app.show_batch_results_modal = true;
                    let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    let out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    assert_dialog_bounds("batch_execution_results_modal");
                    let copy_needle = if lang == AppLang::Arabic {
                        shape_arabic("نسخ تقرير التشخيص")
                    } else {
                        "Copy Diagnostic Report".to_string()
                    };
                    let copy_pos = find_text_center(&out.shapes, &copy_needle).expect(
                        "BatchResultsModal Copy Diagnostic Report footer button must be rendered",
                    );
                    assert!(
                        screen_rect.contains(copy_pos),
                        "BatchResultsModal Copy button {:?} outside {:?} at {}x{}@{}% ({:?}, {:?})",
                        copy_pos,
                        screen_rect,
                        phys_w,
                        phys_h,
                        (scale * 100.0) as u32,
                        theme,
                        lang
                    );
                    collect_layout_issues(
                        &format!(
                            "BatchResults {}x{}@{}% {:?} {:?}",
                            phys_w as u32,
                            phys_h as u32,
                            (scale * 100.0) as u32,
                            theme,
                            lang
                        ),
                        lang,
                        &out.shapes,
                        &mut issues,
                    );

                    // 4. ProfileDiffModal
                    app.show_batch_results_modal = false;
                    app.profile_diff_modal = Some(ProfileDiffModalState {
                        payload: profile_payload.clone(),
                        changes_only: false,
                        filter_query: String::new(),
                    });
                    let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    let out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    assert_dialog_bounds("profile_diff_preview_modal");
                    let close_pos = find_text_center(&out.shapes, &close_needle)
                        .expect("ProfileDiffModal Close footer button must be rendered");
                    assert!(
                        screen_rect.contains(close_pos),
                        "ProfileDiffModal Close button {:?} outside {:?} at {}x{}@{}% ({:?}, {:?})",
                        close_pos,
                        screen_rect,
                        phys_w,
                        phys_h,
                        (scale * 100.0) as u32,
                        theme,
                        lang
                    );
                    collect_layout_issues(
                        &format!(
                            "ProfileDiff {}x{}@{}% {:?} {:?}",
                            phys_w as u32,
                            phys_h as u32,
                            (scale * 100.0) as u32,
                            theme,
                            lang
                        ),
                        lang,
                        &out.shapes,
                        &mut issues,
                    );
                }
            }
        }

        if !issues.is_empty() {
            for iss in issues.iter().take(40) {
                eprintln!("{}", iss);
            }
            panic!(
                "Found {} modal layout/BiDi issue(s) at 150%/200% scaling",
                issues.len()
            );
        }
    }

    #[test]
    fn test_mutations_blocked_while_daemon_stopping_and_stop_blocked_while_busy() {
        use std::path::PathBuf;
        use win_tweak_core::operations::BatchResultItem;

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        app.is_admin = true;
        app.is_busy = false;
        app.daemon_stopping = true;
        app.set_status("إيقاف", "Stopping daemon...", false);

        app.last_batch_result = Some(BatchResult {
            partial_rollback_key: None,
            verified_count: 1,
            blocked_count: 0,
            success: false,
            results: vec![
                BatchResultItem {
                    key: "gamemode".to_string(),
                    status: BatchItemStatus::Applied,
                    success: true,
                    message: "Applied".to_string(),
                    reversible: true,
                    verified: true,
                    block_cause: None,
                },
                BatchResultItem {
                    key: "telemetry".to_string(),
                    status: BatchItemStatus::Failed,
                    success: false,
                    message: "Denied".to_string(),
                    reversible: true,
                    verified: false,
                    block_cause: None,
                },
            ],
            snapshot_path: Some(PathBuf::from("C:\\Snapshots\\snapshot_guard_test.json")),
            message: "Partial failure".to_string(),
            title: "Apply".to_string(),
            icon: "Error".to_string(),
        });
        app.last_batch_result_is_worker_produced = true;

        let ctx = egui::Context::default();

        app.apply_selected_keys(&ctx, vec!["gamemode".to_string()], false);
        assert!(!app.is_busy);
        assert_eq!(app.status_message, "Stopping daemon...");

        app.rollback_applied_batch(&ctx);
        assert!(!app.is_busy);
        assert_eq!(app.status_message, "Stopping daemon...");

        app.retry_remaining_batch(&ctx);
        assert!(!app.is_busy);
        assert_eq!(app.status_message, "Stopping daemon...");

        app.start_snapshot_restore(
            &ctx,
            PathBuf::from("C:\\Snapshots\\snapshot_guard_test.json"),
            "snapshot_guard_test.json".to_string(),
            vec!["gamemode".to_string()],
        );
        assert!(!app.is_busy);
        assert_eq!(app.status_message, "Stopping daemon...");

        app.restore_defaults(&ctx);
        assert!(!app.is_busy);
        assert_eq!(app.status_message, "Stopping daemon...");

        // Verify stop_daemon_async does not start while a mutation worker is busy
        app.daemon_stopping = false;
        app.is_busy = true;
        app.set_status("مشغول", "Mutation in progress...", false);
        app.stop_daemon_async(&ctx);
        assert!(!app.daemon_stopping);
        assert_eq!(app.status_message, "Mutation in progress...");
    }

    #[test]
    fn test_daemon_stopped_preserves_busy_and_error_status() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        let initial_timer = TimerResolutionInfo {
            min_resolution_ms: 0.5,
            max_resolution_ms: 15.625,
            current_resolution_ms: 1.0,
            is_high_resolution: true,
        };
        let stopped_timer = TimerResolutionInfo {
            min_resolution_ms: 0.5,
            max_resolution_ms: 15.625,
            current_resolution_ms: 15.625,
            is_high_resolution: false,
        };

        // Case 1: Active busy status must not be overwritten
        app.is_busy = true;
        app.daemon_stopping = true;
        app.timer_info = Some(initial_timer.clone());
        app.set_status("جارٍ التطبيق", "Applying tweaks...", false);
        let _ = app.worker_tx.send(WorkerMessage::DaemonStopped {
            timer: stopped_timer.clone(),
        });
        app.poll_worker_results(None);
        assert!(!app.daemon_stopping);
        assert_eq!(app.status_message, "Applying tweaks...");
        assert_eq!(app.timer_info.as_ref().unwrap().current_resolution_ms, 1.0);

        // Case 2: Active error status must not be overwritten
        app.is_busy = false;
        app.daemon_stopping = true;
        app.timer_info = Some(initial_timer.clone());
        app.set_status("خطأ", "Apply failed with error", true);
        let _ = app.worker_tx.send(WorkerMessage::DaemonStopped {
            timer: stopped_timer.clone(),
        });
        app.poll_worker_results(None);
        assert!(!app.daemon_stopping);
        assert!(app.status_is_error);
        assert_eq!(app.status_message, "Apply failed with error");
        assert_eq!(app.timer_info.as_ref().unwrap().current_resolution_ms, 1.0);

        // Case 3: Idle non-error state updates timer_info and status_message
        app.is_busy = false;
        app.daemon_stopping = true;
        app.timer_info = Some(initial_timer);
        app.set_status("جارٍ الإيقاف", "Stopping...", false);
        let _ = app.worker_tx.send(WorkerMessage::DaemonStopped {
            timer: stopped_timer,
        });
        app.poll_worker_results(None);
        assert!(!app.daemon_stopping);
        assert!(!app.status_is_error);
        assert!(app.status_message.contains("Auto-Boost daemon stopped"));
        assert_eq!(
            app.timer_info.as_ref().unwrap().current_resolution_ms,
            15.625
        );
    }

    #[test]
    fn test_daemon_controller_gates_repaints_by_gaming_panel_visibility() {
        use std::sync::atomic::AtomicUsize;

        let ctx = egui::Context::default();
        let repaints = Arc::new(AtomicUsize::new(0));
        let repaints_cb = Arc::clone(&repaints);
        ctx.set_request_repaint_callback(move |_info| {
            repaints_cb.fetch_add(1, Ordering::SeqCst);
        });

        let mut daemon = DaemonController::default();
        daemon.config = DaemonConfig {
            known_games: vec!["__nonexistent_test_game_12345.exe".to_string()],
            boost_priority: false,
            trim_working_sets: false,
            lock_timer_resolution: false,
            poll_interval_ms: 500,
            ..DaemonConfig::default()
        };

        // Start with Gaming panel hidden (off Gaming tab or minimized)
        daemon.set_gaming_panel_visible(false);
        daemon
            .start(Some(ctx.clone()))
            .expect("daemon should start");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while daemon.snapshot().cycles_completed == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(
            daemon.snapshot().cycles_completed >= 1,
            "daemon should still update cycles_completed while hidden"
        );
        daemon.stop();
        assert_eq!(
            repaints.load(Ordering::SeqCst),
            0,
            "daemon must not call request_repaint() while Gaming panel is hidden (including stop)"
        );

        // Now mark Gaming panel visible, start again, verify idle cycle stays silent, then stop repaints
        daemon.set_gaming_panel_visible(true);
        daemon
            .start(Some(ctx.clone()))
            .expect("daemon should restart");
        let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while daemon.snapshot().cycles_completed == 0 && std::time::Instant::now() < deadline2 {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(
            daemon.snapshot().cycles_completed >= 1,
            "daemon should complete at least one cycle while visible"
        );
        assert_eq!(
            repaints.load(Ordering::SeqCst),
            0,
            "idle CycleCompleted should not request a repaint even when Gaming panel is visible"
        );

        daemon.stop();
        assert!(
            repaints.load(Ordering::SeqCst) >= 1,
            "daemon should call request_repaint() on state change/stop when Gaming panel is visible"
        );
    }

    #[test]
    fn test_apply_complete_restores_daemon_on_failed_batch_and_error() {
        use win_tweak_core::operations::BatchResultItem;

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        let prior_config = DaemonConfig {
            poll_interval_ms: 500,
            known_games: vec!["example_game.exe".to_string()],
            boost_priority: true,
            trim_working_sets: false,
            lock_timer_resolution: false,
            timer_resolution_ms: 0.5,
        };

        // Mutate current config to verify restore overwrites it with prior_config
        app.daemon.config.boost_priority = false;
        app.daemon.config.trim_working_sets = true;
        assert!(!app.daemon.is_running());

        // Case 1: Ok(failed_batch) restores prior_config and restarts daemon
        let failed_batch = BatchResult {
            partial_rollback_key: None,
            verified_count: 0,
            blocked_count: 0,
            success: false,
            results: vec![BatchResultItem {
                key: "telemetry".to_string(),
                status: BatchItemStatus::Failed,
                success: false,
                message: "Access denied".to_string(),
                reversible: true,
                verified: false,
                block_cause: None,
            }],
            snapshot_path: None,
            message: "Failed".to_string(),
            title: "Apply".to_string(),
            icon: "Error".to_string(),
        };
        app.is_busy = true;
        app.daemon_stopping = true;
        let _ = app.worker_tx.send(WorkerMessage::ApplyComplete {
            result: Ok(failed_batch),
            error_ar: None,
            enable_auto_booster: false,
            enable_auto_ram: true,
            restore_point_notice: None,
            restore_daemon_on_failure: Some(prior_config.clone()),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(!app.daemon_stopping);
        assert!(app.status_is_error);
        assert!(app.status_message.contains("Batch execution halted"));
        assert!(app.daemon.is_running());
        assert!(app.daemon.config.boost_priority);
        assert!(!app.daemon.config.trim_working_sets);
        assert_eq!(app.daemon.config.known_games, prior_config.known_games);

        // Stop daemon cleanly before Case 2
        app.daemon.stop();
        assert!(!app.daemon.is_running());

        // Case 2: Ok(blocked_batch) restores prior_config and restarts daemon
        app.daemon.config.boost_priority = false;
        app.daemon.config.trim_working_sets = true;
        let blocked_batch = BatchResult {
            partial_rollback_key: None,
            verified_count: 0,
            blocked_count: 1,
            success: false,
            results: vec![BatchResultItem {
                key: "telemetry".to_string(),
                status: BatchItemStatus::Failed,
                success: false,
                message: "Blocked by policy".to_string(),
                reversible: true,
                verified: false,
                block_cause: None,
            }],
            snapshot_path: None,
            message: "Blocked by policy".to_string(),
            title: "Apply".to_string(),
            icon: "Error".to_string(),
        };
        app.is_busy = true;
        app.daemon_stopping = true;
        let _ = app.worker_tx.send(WorkerMessage::ApplyComplete {
            result: Ok(blocked_batch),
            error_ar: None,
            enable_auto_booster: false,
            enable_auto_ram: true,
            restore_point_notice: None,
            restore_daemon_on_failure: Some(prior_config.clone()),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(!app.daemon_stopping);
        assert!(app.status_is_error);
        assert!(app.status_message.contains("1 blocked"));
        assert!(app.daemon.is_running());
        assert!(app.daemon.config.boost_priority);
        assert!(!app.daemon.config.trim_working_sets);
        assert_eq!(app.daemon.config.known_games, prior_config.known_games);

        // Stop daemon cleanly before Case 3
        app.daemon.stop();
        assert!(!app.daemon.is_running());

        // Case 3: Err(...) restores prior_config and restarts daemon
        app.daemon.config.boost_priority = false;
        app.daemon.config.trim_working_sets = true;
        app.is_busy = true;
        app.daemon_stopping = true;
        let _ = app.worker_tx.send(WorkerMessage::ApplyComplete {
            result: Err("Restore point creation failed".to_string()),
            error_ar: Some("فشل إنشاء نقطة الاستعادة".to_string()),
            enable_auto_booster: false,
            enable_auto_ram: true,
            restore_point_notice: None,
            restore_daemon_on_failure: Some(prior_config.clone()),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(!app.daemon_stopping);
        assert!(app.status_is_error);
        assert!(app.status_message.contains("Restore point creation failed"));
        assert!(app.daemon.is_running());
        assert!(app.daemon.config.boost_priority);
        assert!(!app.daemon.config.trim_working_sets);
        assert_eq!(app.daemon.config.known_games, prior_config.known_games);

        // Clean shutdown of daemon thread
        app.daemon.stop();
    }

    #[test]
    fn test_extract_panic_payload_preserves_details() {
        let static_msg: Box<dyn std::any::Any + Send> = Box::new("disk probe exploded");
        assert_eq!(
            extract_panic_payload(static_msg.as_ref()),
            "disk probe exploded"
        );

        let owned_msg: Box<dyn std::any::Any + Send> =
            Box::new(String::from("registry query failed: 42"));
        assert_eq!(
            extract_panic_payload(owned_msg.as_ref()),
            "registry query failed: 42"
        );

        let empty_msg: Box<dyn std::any::Any + Send> = Box::new("");
        assert_eq!(
            extract_panic_payload(empty_msg.as_ref()),
            "unknown panic payload"
        );

        let non_string: Box<dyn std::any::Any + Send> = Box::new(12345_u32);
        assert_eq!(
            extract_panic_payload(non_string.as_ref()),
            "unknown panic payload"
        );
    }

    #[test]
    fn test_moved_backup_notice_keeps_the_result_and_shows_the_path() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        let path = std::path::Path::new(r"C:\ProgramData\WindowsTweakTool.untrusted-x");
        for lang in [AppLang::English, AppLang::Arabic] {
            app.set_lang(lang);
            app.set_status("تم", "Done", false);
            app.append_moved_backup_notice(path);
            let result = raw_text(lang, "تم", "Done");
            assert!(app.status_message.starts_with(result));
            assert!(app.status_message.contains("WindowsTweakTool.untrusted-x"));
            assert!(!app.status_is_error);
        }
    }

    #[test]
    fn test_worker_panic_recovery_clears_busy_and_exits_wait_for_worker_idle() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        app.is_busy = true;
        app.daemon_stopping = true;
        assert!(app.spawn_worker(
            None,
            WorkerSpec::busy_with_daemon("test-busy-worker", true),
            |_tx| {
                panic!("simulated busy worker crash");
            },
        ));

        let start = std::time::Instant::now();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(
            start.elapsed() < std::time::Duration::from_secs(60),
            "wait_for_worker_idle should exit promptly after worker panic"
        );
        assert!(!app.is_busy);
        assert!(!app.daemon_stopping);
        assert!(app.status_is_error);
        assert!(app.status_message.contains("test-busy-worker"));
        assert!(app.status_message.contains("simulated busy worker crash"));

        // Switching to Arabic preserves the panic details in bilingual status
        app.set_lang(AppLang::Arabic);
        assert!(app.status_message.contains("test-busy-worker"));
        assert!(app.status_message.contains("simulated busy worker crash"));
    }

    #[test]
    fn test_worker_panic_recovery_clears_tab_loading_flags_and_restores_idle_repaint() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        // AntiCheat (background, clears_busy = false)
        app.anticheat_probing = true;
        app.is_busy = false;
        assert!(app.spawn_worker(
            None,
            WorkerSpec::new("test-anticheat-panic", WorkerKind::AntiCheat, false),
            |_tx| panic!("anticheat boom"),
        ));
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.anticheat_probing);
        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app.status_message.contains("anticheat boom"));

        // LiveState (announced, clears_busy = true, also clears queued pending refresh)
        app.live_state_probing = true;
        app.pending_live_state_probe = Some(false);
        app.is_busy = true;
        assert!(app.spawn_worker(
            None,
            WorkerSpec::new("test-livestate-panic", WorkerKind::LiveState, true),
            |_tx| panic!("live state boom"),
        ));
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.live_state_probing);
        assert!(app.pending_live_state_probe.is_none());
        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app.status_message.contains("live state boom"));

        // Winget (populates fallback Some(false) to prevent infinite auto-reprobe)
        app.winget_available = None;
        app.winget_probing = true;
        assert!(app.spawn_worker(
            None,
            WorkerSpec::new("test-winget-panic", WorkerKind::Winget, false),
            |_tx| panic!("winget boom"),
        ));
        let start = std::time::Instant::now();
        while app.winget_probing && start.elapsed() < std::time::Duration::from_secs(60) {
            app.poll_worker_results(None);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!app.winget_probing);
        assert_eq!(app.winget_available, Some(false));
        assert!(app.status_is_error);
        assert!(app.status_message.contains("winget boom"));

        // StartupLoad (clears startup_loading & is_busy, sets empty Vec fallback)
        app.startup_programs = None;
        app.startup_loading = true;
        app.is_busy = true;
        assert!(app.spawn_worker(
            None,
            WorkerSpec::new("test-startup-load-panic", WorkerKind::StartupLoad, true),
            |_tx| panic!("startup load boom"),
        ));
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.startup_loading);
        assert!(!app.is_busy);
        assert!(app.startup_programs.is_some());
        assert!(app.status_is_error);
        assert!(app.status_message.contains("startup load boom"));

        // StartupToggle (clears startup_loading & is_busy)
        app.startup_loading = true;
        app.is_busy = true;
        assert!(app.spawn_worker(
            None,
            WorkerSpec::new("test-startup-toggle-panic", WorkerKind::StartupToggle, true),
            |_tx| panic!("startup toggle boom"),
        ));
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.startup_loading);
        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app.status_message.contains("startup toggle boom"));

        // Snapshots (clears snapshots_loading, pending_snapshots_load & is_busy, sets empty Vec fallback)
        app.snapshots = None;
        app.snapshots_loading = true;
        app.pending_snapshots_load = Some(false);
        app.is_busy = true;
        assert!(app.spawn_worker(
            None,
            WorkerSpec::new("test-snapshots-panic", WorkerKind::Snapshots, true),
            |_tx| panic!("snapshots boom"),
        ));
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.snapshots_loading);
        assert!(app.pending_snapshots_load.is_none());
        assert!(!app.is_busy);
        assert!(app.snapshots.is_some());
        assert!(app.status_is_error);
        assert!(app.status_message.contains("snapshots boom"));

        // DaemonStop (clears daemon_stopping)
        app.daemon_stopping = true;
        assert!(app.spawn_worker(
            None,
            WorkerSpec::new("test-daemon-stop-panic", WorkerKind::DaemonStop, false),
            |_tx| panic!("daemon stop boom"),
        ));
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.daemon_stopping);
        assert!(app.status_is_error);
        assert!(app.status_message.contains("daemon stop boom"));

        // Verify render_ui settles to its ~3-second idle repaint cadence after recovery,
        // including when a panicking worker wakes the UI via `Some(&ctx)`.
        let ctx = egui::Context::default();
        load_windows_fonts(&ctx);
        let run_frame = |app: &mut TweakToolApp, frame_idx: usize| -> std::time::Duration {
            let input = egui::RawInput {
                time: Some(frame_idx as f64 * 0.25),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| app.render_ui(ctx));
            out.viewport_output
                .get(&egui::ViewportId::ROOT)
                .expect("root viewport output expected")
                .repaint_delay
        };

        // Run warmup frames so initial theme, split_header_row, ScrollArea layout, and
        // egui's 2-frame `outstanding` repaint settling complete. Note that egui subtracts
        // `predicted_dt` (~16.7ms at 60Hz) from `request_repaint_after(3s)`, yielding ~2.983s.
        let mut frame_idx = 1usize;
        let mut root_repaint = std::time::Duration::ZERO;
        for _ in 0..8 {
            root_repaint = run_frame(&mut app, frame_idx);
            frame_idx += 1;
            if root_repaint >= std::time::Duration::from_millis(2900) {
                break;
            }
        }
        assert!(
            root_repaint >= std::time::Duration::from_millis(2900)
                && root_repaint <= std::time::Duration::from_secs(3),
            "Expected ~3s idle repaint cadence after tab panic recovery, got {:?} (causes: {:?})",
            root_repaint,
            ctx.repaint_causes()
        );

        // Also verify end-to-end recovery when a worker spawned with `Some(&ctx)` panics:
        // while active, render_ui uses the 50ms busy cadence; after panic recovery settles,
        // render_ui returns to the ~3s idle cadence instead of staying stuck at 50ms or 0ns.
        let (tx_gate, rx_gate) = mpsc::channel::<()>();
        app.is_busy = true;
        assert!(
            app.spawn_worker(Some(&ctx), WorkerSpec::busy("test-ctx-panic"), move |_tx| {
                let _ = rx_gate.recv();
                panic!("ctx worker boom");
            },)
        );
        let busy_repaint = run_frame(&mut app, frame_idx);
        frame_idx += 1;
        assert!(
            busy_repaint <= std::time::Duration::from_millis(50),
            "Expected <=50ms busy repaint cadence while worker is running, got {:?}",
            busy_repaint
        );

        let _ = tx_gate.send(());
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app.status_message.contains("ctx worker boom"));

        let mut recovered_repaint = std::time::Duration::ZERO;
        for _ in 0..8 {
            recovered_repaint = run_frame(&mut app, frame_idx);
            frame_idx += 1;
            if recovered_repaint >= std::time::Duration::from_millis(2900) {
                break;
            }
        }
        assert!(
            recovered_repaint >= std::time::Duration::from_millis(2900)
                && recovered_repaint <= std::time::Duration::from_secs(3),
            "Expected ~3s idle repaint cadence after ctx-linked worker panic recovery, got {:?} (causes: {:?})",
            recovered_repaint,
            ctx.repaint_causes()
        );
    }

    #[test]
    fn test_worker_panic_recovery_clears_matching_plan_review_modal() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        app.active_modal = Some(ActiveModal::PlanReview(Box::new(
            PlanReviewModalState::loading(42, true, vec!["telemetry".to_string()]),
        )));
        assert!(app.is_plan_review_loading());

        // Mismatched request_id panic must not clear the active loading modal
        assert!(app.spawn_worker(
            None,
            WorkerSpec::new(
                "test-plan-preview-stale",
                WorkerKind::PlanReview { request_id: 99 },
                false,
            ),
            |_tx| panic!("stale plan panic"),
        ));
        let start = std::time::Instant::now();
        while !app.status_is_error && start.elapsed() < std::time::Duration::from_secs(60) {
            app.poll_worker_results(None);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(app.is_plan_review_loading());
        assert!(app.is_plan_modal_open());
        assert!(app.status_is_error);
        assert!(app.status_message.contains("stale plan panic"));

        // Matching request_id panic clears the loading modal and reports error status
        app.set_status("جاهز", "Ready", false);
        assert!(app.spawn_worker(
            None,
            WorkerSpec::new(
                "test-plan-preview-match",
                WorkerKind::PlanReview { request_id: 42 },
                false,
            ),
            |_tx| panic!("plan preview boom"),
        ));
        let start = std::time::Instant::now();
        while app.is_plan_review_loading() && start.elapsed() < std::time::Duration::from_secs(60) {
            app.poll_worker_results(None);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!app.is_plan_review_loading());
        assert!(!app.is_plan_modal_open());
        assert!(app.status_is_error);
        assert!(app.status_message.contains("plan preview boom"));
    }

    #[test]
    fn test_stale_live_state_probed_after_apply_complete_is_ignored_and_reruns() {
        use win_tweak_core::models::TweakScope;
        use win_tweak_core::operations::BatchResultItem;

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        // Simulate an in-flight pre-apply live-state probe (e.g. startup probe)
        app.live_state_probing = true;
        app.is_busy = true;
        let stale_gen = app.live_state_generation;

        let batch = BatchResult {
            partial_rollback_key: None,
            verified_count: 1,
            blocked_count: 0,
            success: true,
            results: vec![BatchResultItem {
                key: "telemetry".to_string(),
                status: BatchItemStatus::Applied,
                success: true,
                message: "Applied".to_string(),
                reversible: true,
                verified: true,
                block_cause: None,
            }],
            snapshot_path: None,
            message: "Applied".to_string(),
            title: "Done".to_string(),
            icon: "Information".to_string(),
        };

        let _ = app.worker_tx.send(WorkerMessage::ApplyComplete {
            result: Ok(batch),
            error_ar: None,
            enable_auto_booster: false,
            enable_auto_ram: false,
            restore_point_notice: None,
            restore_daemon_on_failure: None,
        });
        app.poll_worker_results(None);

        // ApplyComplete must advance generation and queue a silent follow-up probe without spawning a duplicate
        let queued_gen = app.live_state_generation;
        assert!(queued_gen > stale_gen);
        assert!(app.live_state_probing);
        assert_eq!(app.pending_live_state_probe, Some(false));
        let post_apply_status = app.status_message.clone();

        // Now deliver the stale in-flight LiveStateProbed with the pre-apply generation
        let mut stale_report = LiveStateReport {
            inactive_count: 1,
            ..Default::default()
        };
        stale_report.states.insert(
            "__stale_pre_apply_tweak__".to_string(),
            TweakLiveState {
                key: "__stale_pre_apply_tweak__".to_string(),
                status: TweakLiveStatus::Inactive,
                scope: TweakScope::System,
                total_checks: 1,
                matched_checks: 0,
                mismatched_checks: 1,
                block_cause: None,
                detail: None,
                entries: Vec::new(),
            },
        );
        let _ = app.worker_tx.send(WorkerMessage::LiveStateProbed {
            generation: stale_gen,
            report: stale_report,
            announce: true,
            clears_busy: false,
        });
        app.poll_worker_results(None);

        // Stale payload must be ignored, status preserved, and exactly one follow-up probe launched
        assert!(!app.live_states.contains_key("__stale_pre_apply_tweak__"));
        assert_eq!(app.status_message, post_apply_status);
        assert!(app.pending_live_state_probe.is_none());
        assert_eq!(app.live_state_generation, queued_gen.wrapping_add(1));

        // Wait for the follow-up probe to finish and verify fresh state without stale data
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.live_state_probing);
        assert!(app.pending_live_state_probe.is_none());
        assert!(!app.live_states.contains_key("__stale_pre_apply_tweak__"));
        assert!(!app.live_states.is_empty());
    }

    #[test]
    fn test_stale_snapshots_loaded_after_restore_and_snapshot_restore_is_ignored_and_reruns() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        let ctx = egui::Context::default();

        let stale_snap = SnapshotSummary {
            filename: "__stale_snapshot_should_be_ignored__.json".to_string(),
            path: std::path::PathBuf::from("C:\\Backup\\__stale_snapshot_should_be_ignored__.json"),
            created_at: Some("2026-12-01T00:00:00Z".to_string()),
            version: Some(3),
            status: "Applied".to_string(),
            options: vec!["telemetry".to_string()],
            restored_keys: Vec::new(),
            pending_keys: vec!["telemetry".to_string()],
            has_pending_ownerless: false,
            error: None,
        };

        // 1. RestoreComplete while a snapshot load is already in flight
        app.snapshots = None;
        app.snapshots_loading = true;
        app.is_busy = true;
        let stale_gen = app.snapshots_generation;

        let _ = app.worker_tx.send(WorkerMessage::RestoreComplete {
            result: Ok(RevertReport {
                restored_count: 2,
                manual_appx_pending: false,
            }),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(Some(&ctx));

        let queued_gen = app.snapshots_generation;
        assert!(queued_gen > stale_gen);
        assert!(app.snapshots_loading);
        assert_eq!(app.pending_snapshots_load, Some(false));
        let restore_status = app.status_message.clone();

        let _ = app.worker_tx.send(WorkerMessage::SnapshotsLoaded {
            generation: stale_gen,
            result: Ok(vec![stale_snap.clone()]),
            announce: true,
            clears_busy: false,
        });
        app.poll_worker_results(Some(&ctx));

        assert!(app.pending_snapshots_load.is_none());
        assert_eq!(app.snapshots_generation, queued_gen.wrapping_add(1));
        assert_eq!(app.status_message, restore_status);
        assert!(app
            .snapshots
            .as_ref()
            .is_none_or(|list| !list.iter().any(|s| s.filename == stale_snap.filename)));

        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.snapshots_loading);
        assert!(app.snapshots.is_some());
        assert!(!app
            .snapshots
            .as_ref()
            .unwrap()
            .iter()
            .any(|s| s.filename == stale_snap.filename));

        // 2. SnapshotRestoreComplete while a snapshot load is already in flight
        app.snapshots_loading = true;
        app.is_busy = true;
        let stale_gen_2 = app.snapshots_generation;

        let _ = app.worker_tx.send(WorkerMessage::SnapshotRestoreComplete {
            snapshot_filename: "snapshot_20261210_184210.json".to_string(),
            requested_keys: vec!["timerres".to_string()],
            result: Ok(RevertReport::default()),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(Some(&ctx));

        let queued_gen_2 = app.snapshots_generation;
        assert!(queued_gen_2 > stale_gen_2);
        assert!(app.snapshots_loading);
        assert_eq!(app.pending_snapshots_load, Some(false));
        let snap_restore_status = app.status_message.clone();

        let _ = app.worker_tx.send(WorkerMessage::SnapshotsLoaded {
            generation: stale_gen_2,
            result: Ok(vec![stale_snap.clone()]),
            announce: true,
            clears_busy: false,
        });
        app.poll_worker_results(Some(&ctx));

        assert!(app.pending_snapshots_load.is_none());
        assert_eq!(app.snapshots_generation, queued_gen_2.wrapping_add(1));
        assert_eq!(app.status_message, snap_restore_status);

        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.snapshots_loading);
        assert!(app.snapshots.is_some());
        assert!(!app
            .snapshots
            .as_ref()
            .unwrap()
            .iter()
            .any(|s| s.filename == stale_snap.filename));
    }

    #[test]
    fn test_overlapping_refreshes_coalesce_and_preserve_busy_guard() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        let ctx = egui::Context::default();

        // 1. Multiple overlapping live-state probe requests coalesce into one follow-up with OR-merged announce
        app.live_state_probing = true;
        let live_gen_0 = app.live_state_generation;
        app.start_live_state_probe(None, false);
        assert_eq!(app.pending_live_state_probe, Some(false));
        app.start_live_state_probe(None, true);
        assert_eq!(app.pending_live_state_probe, Some(true));
        app.start_live_state_probe(None, false);
        assert_eq!(app.pending_live_state_probe, Some(true));
        assert!(!app.is_busy);
        let live_gen_after_queues = app.live_state_generation;
        assert_eq!(live_gen_after_queues, live_gen_0.wrapping_add(3));

        let _ = app.worker_tx.send(WorkerMessage::LiveStateProbed {
            generation: live_gen_0,
            report: LiveStateReport::default(),
            announce: false,
            clears_busy: false,
        });
        app.poll_worker_results(None);
        assert!(app.pending_live_state_probe.is_none());
        assert_eq!(
            app.live_state_generation,
            live_gen_after_queues.wrapping_add(1)
        );

        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.live_state_probing);
        assert!(!app.is_busy);
        assert!(app.status_message.contains("System state refreshed:"));

        // 2. Multiple overlapping snapshot load requests coalesce into one follow-up with OR-merged announce
        app.snapshots_loading = true;
        let snap_gen_0 = app.snapshots_generation;
        app.start_snapshots_load(&ctx, false);
        assert_eq!(app.pending_snapshots_load, Some(false));
        app.start_snapshots_load(&ctx, true);
        assert_eq!(app.pending_snapshots_load, Some(true));
        app.start_snapshots_load(&ctx, false);
        assert_eq!(app.pending_snapshots_load, Some(true));
        assert!(!app.is_busy);
        let snap_gen_after_queues = app.snapshots_generation;
        assert_eq!(snap_gen_after_queues, snap_gen_0.wrapping_add(3));

        let _ = app.worker_tx.send(WorkerMessage::SnapshotsLoaded {
            generation: snap_gen_0,
            result: Ok(Vec::new()),
            announce: false,
            clears_busy: false,
        });
        app.poll_worker_results(Some(&ctx));
        assert!(app.pending_snapshots_load.is_none());
        assert_eq!(
            app.snapshots_generation,
            snap_gen_after_queues.wrapping_add(1)
        );

        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        assert!(!app.snapshots_loading);
        assert!(!app.is_busy);
        assert!(app.status_message.contains("Snapshot timeline refreshed"));

        // 3. Preserve announce && is_busy guard for manual clicks while allowing silent invalidations
        app.is_busy = true;
        app.live_state_probing = true;
        app.snapshots_loading = true;
        app.pending_live_state_probe = None;
        app.pending_snapshots_load = None;
        let busy_live_gen = app.live_state_generation;
        let busy_snap_gen = app.snapshots_generation;

        app.start_live_state_probe(Some(&ctx), true);
        app.start_snapshots_load(&ctx, true);
        assert_eq!(app.live_state_generation, busy_live_gen);
        assert_eq!(app.snapshots_generation, busy_snap_gen);
        assert!(app.pending_live_state_probe.is_none());
        assert!(app.pending_snapshots_load.is_none());

        app.start_live_state_probe(Some(&ctx), false);
        app.start_snapshots_load(&ctx, false);
        assert_eq!(app.live_state_generation, busy_live_gen.wrapping_add(1));
        assert_eq!(app.snapshots_generation, busy_snap_gen.wrapping_add(1));
        assert_eq!(app.pending_live_state_probe, Some(false));
        assert_eq!(app.pending_snapshots_load, Some(false));
    }

    fn make_live_state(key: &str, status: TweakLiveStatus) -> TweakLiveState {
        TweakLiveState {
            key: key.to_string(),
            status,
            scope: win_tweak_core::models::TweakScope::Hklm,
            total_checks: 1,
            matched_checks: usize::from(status == TweakLiveStatus::Active),
            mismatched_checks: usize::from(status != TweakLiveStatus::Active),
            block_cause: (status == TweakLiveStatus::Blocked)
                .then_some(WriteBlockCause::GroupPolicy),
            detail: None,
            entries: Vec::new(),
        }
    }

    #[test]
    fn test_live_state_probed_status_counts_do_not_double_count_apply_blocks() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(90));
        app.set_lang(AppLang::English);

        let catalog = catalog_slice();
        assert!(
            catalog.len() >= 9,
            "catalog must have at least 9 tweaks for overlapping status test"
        );

        // Assign deterministic probed statuses across the entire catalog so we also
        // verify totals never exceed catalog.len().
        // Indices 0..=8 cover every status both with and without last_apply_blocks overlap:
        //   0: Active   + in last_apply_blocks  -> effective Blocked
        //   1: Active   (untouched)             -> effective Active
        //   2: Partial  + in last_apply_blocks  -> effective Blocked
        //   3: Partial  (untouched)             -> effective Partial
        //   4: Inactive + in last_apply_blocks  -> effective Blocked
        //   5: Inactive (untouched)             -> effective Inactive
        //   6: Blocked  + in last_apply_blocks  -> effective Blocked (must NOT double-count)
        //   7: Blocked  (untouched)             -> effective Blocked
        //   8: ActionOnly (untouched)           -> not in 4 buckets
        //   9..: Inactive (untouched)           -> effective Inactive
        let mut report = LiveStateReport::default();
        for (idx, def) in catalog.iter().enumerate() {
            let status = match idx {
                0 | 1 => TweakLiveStatus::Active,
                2 | 3 => TweakLiveStatus::Partial,
                4 | 5 => TweakLiveStatus::Inactive,
                6 | 7 => TweakLiveStatus::Blocked,
                8 => TweakLiveStatus::ActionOnly,
                _ => TweakLiveStatus::Inactive,
            };
            match status {
                TweakLiveStatus::Active => report.active_count += 1,
                TweakLiveStatus::Partial => report.partial_count += 1,
                TweakLiveStatus::Inactive => report.inactive_count += 1,
                TweakLiveStatus::ActionOnly => report.action_only_count += 1,
                TweakLiveStatus::Blocked => report.blocked_count += 1,
                TweakLiveStatus::Error => report.error_count += 1,
            }
            report
                .states
                .insert(def.key.to_string(), make_live_state(def.key, status));
        }

        // Pre-populate last_apply_blocks with entries overlapping Active, Partial, Inactive,
        // and already-Blocked tweaks (plus a non-catalog key that must not inflate totals).
        app.last_apply_blocks.clear();
        for &idx in &[0usize, 2, 4, 6] {
            app.last_apply_blocks.insert(
                catalog[idx].key.to_string(),
                (
                    WriteBlockCause::GroupPolicy,
                    "Blocked by Group Policy".to_string(),
                ),
            );
        }
        app.last_apply_blocks.insert(
            "nonexistent_retired_key".to_string(),
            (
                WriteBlockCause::RevertedByOs,
                "Stale non-catalog entry".to_string(),
            ),
        );

        app.live_state_probing = true;
        app.is_busy = true;
        let _ = app.worker_tx.send(WorkerMessage::LiveStateProbed {
            generation: app.live_state_generation,
            report,
            announce: true,
            clears_busy: true,
        });
        app.poll_worker_results(None);

        assert!(!app.live_state_probing);
        assert!(!app.is_busy);

        let expected_active = 1; // idx 1
        let expected_partial = 1; // idx 3
        let expected_inactive = 1 + (catalog.len() - 9); // idx 5 + idx 9..
        let expected_blocked = 5; // idx 0, 2, 4, 6 (overlapped), 7 (probed Blocked)

        assert_eq!(
            app.effective_live_state_counts(),
            (
                expected_active,
                expected_partial,
                expected_inactive,
                expected_blocked,
            )
        );
        // Every catalog tweak is counted in at most one bucket (idx 8 is ActionOnly).
        assert_eq!(
            expected_active + expected_partial + expected_inactive + expected_blocked,
            catalog.len() - 1
        );
        assert!(
            expected_active + expected_partial + expected_inactive + expected_blocked
                <= catalog.len()
        );

        let expected_en = format!(
            "System state refreshed: {} active, {} partial, {} inactive, {} blocked.",
            expected_active, expected_partial, expected_inactive, expected_blocked
        );
        let expected_ar = format!(
            "تم تحديث حالة النظام: {} نشط، {} جزئي، {} غير نشط، {} محظور.",
            expected_active, expected_partial, expected_inactive, expected_blocked
        );
        assert_eq!(app.status_message, expected_en);
        assert_eq!(
            app.status_bilingual.as_ref(),
            Some(&(expected_ar, expected_en))
        );
    }

    #[test]
    fn test_live_state_probed_all_blocked_overlap_never_exceeds_catalog_size() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(90));
        app.set_lang(AppLang::English);

        let catalog = catalog_slice();
        let mut report = LiveStateReport::default();
        app.last_apply_blocks.clear();

        // Mark every catalog tweak as both probed Blocked and present in last_apply_blocks.
        for def in catalog {
            report.blocked_count += 1;
            report.states.insert(
                def.key.to_string(),
                make_live_state(def.key, TweakLiveStatus::Blocked),
            );
            app.last_apply_blocks.insert(
                def.key.to_string(),
                (
                    WriteBlockCause::DefenderTamperProtection,
                    "Tamper Protection".to_string(),
                ),
            );
        }

        let _ = app.worker_tx.send(WorkerMessage::LiveStateProbed {
            generation: app.live_state_generation,
            report,
            announce: true,
            clears_busy: false,
        });
        app.poll_worker_results(None);

        let (active, partial, inactive, blocked) = app.effective_live_state_counts();
        assert_eq!(
            (active, partial, inactive, blocked),
            (0, 0, 0, catalog.len())
        );
        assert_eq!(
            app.status_message,
            format!(
                "System state refreshed: 0 active, 0 partial, 0 inactive, {} blocked.",
                catalog.len()
            )
        );
    }

    struct TempFontsDir {
        path: std::path::PathBuf,
    }

    impl TempFontsDir {
        fn new(tag: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "win_tweak_fonts_{}_{}_{}",
                tag,
                std::process::id(),
                id
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create temp fonts dir");
            Self { path }
        }

        fn write_font(&self, file_name: &str, bytes: &[u8]) {
            std::fs::write(self.path.join(file_name), bytes).expect("write dummy font file");
        }
    }

    impl Drop for TempFontsDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn primary_font_fallback_chain_prefers_segoe_then_arial_then_tahoma() {
        // Case 1: All candidates present -> picks segoeui.ttf only
        let dir_all = TempFontsDir::new("primary_all");
        dir_all.write_font("segoeui.ttf", b"segoe");
        dir_all.write_font("arial.ttf", b"arial");
        dir_all.write_font("tahoma.ttf", b"tahoma");
        let fonts = load_primary_windows_fonts(&dir_all.path);
        assert_eq!(fonts.font_data.len(), 1);
        assert!(fonts.font_data.contains_key("segoe_ui"));
        assert_eq!(
            fonts.families.get(&egui::FontFamily::Proportional),
            Some(&vec!["segoe_ui".to_owned()])
        );
        assert_eq!(
            fonts.families.get(&egui::FontFamily::Monospace),
            Some(&vec!["segoe_ui".to_owned()])
        );

        // Case 2: segoeui.ttf missing -> falls back to arial.ttf
        let dir_arial = TempFontsDir::new("primary_arial");
        dir_arial.write_font("arial.ttf", b"arial");
        dir_arial.write_font("tahoma.ttf", b"tahoma");
        let fonts = load_primary_windows_fonts(&dir_arial.path);
        assert_eq!(fonts.font_data.len(), 1);
        assert!(fonts.font_data.contains_key("arial"));
        assert_eq!(
            fonts.families.get(&egui::FontFamily::Proportional),
            Some(&vec!["arial".to_owned()])
        );
        assert_eq!(
            fonts.families.get(&egui::FontFamily::Monospace),
            Some(&vec!["arial".to_owned()])
        );

        // Case 3: segoeui.ttf and arial.ttf missing -> falls back to tahoma.ttf
        let dir_tahoma = TempFontsDir::new("primary_tahoma");
        dir_tahoma.write_font("tahoma.ttf", b"tahoma");
        let fonts = load_primary_windows_fonts(&dir_tahoma.path);
        assert_eq!(fonts.font_data.len(), 1);
        assert!(fonts.font_data.contains_key("tahoma"));
        assert_eq!(
            fonts.families.get(&egui::FontFamily::Proportional),
            Some(&vec!["tahoma".to_owned()])
        );
        assert_eq!(
            fonts.families.get(&egui::FontFamily::Monospace),
            Some(&vec!["tahoma".to_owned()])
        );
    }

    #[test]
    fn secondary_font_merge_preserves_primary_and_monospace_fallback_order() {
        // Full set with consola.ttf
        let dir_full = TempFontsDir::new("secondary_full");
        dir_full.write_font("segoeui.ttf", b"segoe");
        dir_full.write_font("seguisym.ttf", b"symbol");
        dir_full.write_font("seguiemj.ttf", b"emoji");
        dir_full.write_font("consola.ttf", b"consolas");
        dir_full.write_font("lucon.ttf", b"lucon");
        dir_full.write_font("cour.ttf", b"cour");

        let mut fonts = load_primary_windows_fonts(&dir_full.path);
        assert_eq!(fonts.font_data.len(), 1);
        assert!(merge_secondary_windows_fonts(&mut fonts, &dir_full.path));
        assert_eq!(fonts.font_data.len(), 4);
        assert!(!fonts.font_data.contains_key("Ubuntu-Light"));
        assert!(!fonts.font_data.contains_key("Hack"));
        assert_eq!(
            fonts.families.get(&egui::FontFamily::Proportional),
            Some(&vec![
                "segoe_ui".to_owned(),
                "segoe_symbol".to_owned(),
                "segoe_emoji".to_owned(),
            ])
        );
        assert_eq!(
            fonts.families.get(&egui::FontFamily::Monospace),
            Some(&vec!["consolas".to_owned(), "segoe_ui".to_owned()])
        );

        // consola.ttf missing -> falls back to lucon.ttf
        let dir_lucon = TempFontsDir::new("secondary_lucon");
        dir_lucon.write_font("arial.ttf", b"arial");
        dir_lucon.write_font("lucon.ttf", b"lucon");
        dir_lucon.write_font("cour.ttf", b"cour");
        let mut fonts = load_primary_windows_fonts(&dir_lucon.path);
        assert!(merge_secondary_windows_fonts(&mut fonts, &dir_lucon.path));
        assert_eq!(
            fonts.families.get(&egui::FontFamily::Monospace),
            Some(&vec!["lucida_console".to_owned(), "arial".to_owned()])
        );
        assert!(!fonts.font_data.contains_key("courier_new"));

        // consola.ttf and lucon.ttf missing -> falls back to cour.ttf
        let dir_cour = TempFontsDir::new("secondary_cour");
        dir_cour.write_font("tahoma.ttf", b"tahoma");
        dir_cour.write_font("cour.ttf", b"cour");
        let mut fonts = load_primary_windows_fonts(&dir_cour.path);
        assert!(merge_secondary_windows_fonts(&mut fonts, &dir_cour.path));
        assert_eq!(
            fonts.families.get(&egui::FontFamily::Monospace),
            Some(&vec!["courier_new".to_owned(), "tahoma".to_owned()])
        );
    }

    #[test]
    fn font_loading_uses_bundled_fonts_when_windows_fonts_are_missing() {
        let empty_dir = TempFontsDir::new("empty");
        let bundled = egui::FontDefinitions::default();
        assert!(!bundled.font_data.is_empty());
        for dir in [
            empty_dir.path.clone(),
            empty_dir.path.join("does_not_exist"),
        ] {
            let mut fonts = load_primary_windows_fonts(&dir);
            assert!(!merge_secondary_windows_fonts(&mut fonts, &dir));
            assert_eq!(fonts.families, bundled.families);
            assert!(fonts.font_data.keys().eq(bundled.font_data.keys()));
        }
    }

    #[test]
    fn test_worker_panicked_clears_active_bg_task_only_when_clears_busy() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        // Non-busy background panic must not disturb an unrelated active busy task.
        app.is_busy = true;
        app.active_bg_task = Some(ActiveBackgroundTask::DpcTest);
        app.anticheat_probing = true;

        let _ = app.worker_tx.send(WorkerMessage::WorkerPanicked {
            kind: WorkerKind::AntiCheat,
            worker_name: "win-tweak-anticheat-audit",
            clears_busy: false,
            clears_daemon_stopping: false,
            details: "simulated non-busy panic".to_string(),
        });
        app.poll_worker_results(None);

        assert!(!app.anticheat_probing);
        assert!(app.is_busy);
        assert_eq!(app.active_bg_task, Some(ActiveBackgroundTask::DpcTest));

        // Panicking busy worker clears both is_busy and active_bg_task.
        let _ = app.worker_tx.send(WorkerMessage::WorkerPanicked {
            kind: WorkerKind::Busy,
            worker_name: "win-tweak-dpc-test",
            clears_busy: true,
            clears_daemon_stopping: false,
            details: "simulated busy panic".to_string(),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert_eq!(app.active_bg_task, None);
        assert!(app.status_is_error);
    }

    #[test]
    fn test_restore_complete_clears_stale_batch_and_restart_state_on_ok_only() {
        use std::path::PathBuf;

        let make_batch = |filename: &str| BatchResult {
            partial_rollback_key: None,
            verified_count: 1,
            blocked_count: 0,
            success: true,
            results: Vec::new(),
            snapshot_path: Some(PathBuf::from(format!("C:\\Snapshots\\{}", filename))),
            message: "Applied 1".to_string(),
            title: "Apply".to_string(),
            icon: "Info".to_string(),
        };

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        // Err(_) preserves last_batch_result, modal flag, and pending_restart_keys.
        app.is_busy = true;
        app.last_batch_result = Some(make_batch("snapshot_20261211_103012.json"));
        app.last_batch_result_is_worker_produced = true;
        app.show_batch_results_modal = true;
        app.pending_restart_keys = vec!["fast_startup".to_string(), "timerres".to_string()];

        let _ = app.worker_tx.send(WorkerMessage::RestoreComplete {
            result: Err("simulated restore failure".to_string()),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app.last_batch_result.is_some());
        assert!(app.last_batch_result_is_worker_produced);
        assert!(app.show_batch_results_modal);
        assert_eq!(
            app.pending_restart_keys,
            vec!["fast_startup".to_string(), "timerres".to_string()]
        );

        // Ok(_) clears last_batch_result, worker-produced flag, modal, and pending_restart_keys.
        app.is_busy = true;
        let _ = app.worker_tx.send(WorkerMessage::RestoreComplete {
            result: Ok(RevertReport {
                restored_count: 2,
                manual_appx_pending: false,
            }),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(!app.status_is_error);
        assert!(app.last_batch_result.is_none());
        assert!(!app.last_batch_result_is_worker_produced);
        assert!(!app.show_batch_results_modal);
        assert!(app.pending_restart_keys.is_empty());
    }

    #[test]
    fn test_full_restore_notifies_when_provisioned_apps_need_manual_review() {
        let mut app = TweakToolApp::new_without_background_workers();
        app.set_lang(AppLang::English);
        app.is_busy = true;
        let _ = app.worker_tx.send(WorkerMessage::RestoreComplete {
            result: Ok(RevertReport {
                restored_count: 2,
                manual_appx_pending: true,
            }),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        let message = app.status_message.as_str();
        assert!(message.contains("Partial restore"));
        assert!(message.contains("manual review"));
    }

    #[test]
    fn test_named_restore_notifies_when_provisioned_apps_need_manual_review() {
        let mut app = TweakToolApp::new_without_background_workers();
        app.set_lang(AppLang::English);
        app.is_busy = true;
        let _ = app.worker_tx.send(WorkerMessage::SnapshotRestoreComplete {
            snapshot_filename: "snapshot_fixture.json".to_string(),
            requested_keys: Vec::new(),
            result: Ok(RevertReport {
                restored_count: 2,
                manual_appx_pending: true,
            }),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app.status_message.contains("Partial restore"));
        assert!(app.status_message.contains("manual review"));
    }

    #[test]
    fn test_snapshot_restore_complete_full_clears_stale_batch_and_restart_state() {
        use std::path::PathBuf;

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        let batch = BatchResult {
            partial_rollback_key: None,
            verified_count: 1,
            blocked_count: 0,
            success: true,
            results: Vec::new(),
            snapshot_path: Some(PathBuf::from(
                "C:\\Snapshots\\snapshot_20261211_103012.json",
            )),
            message: "Applied 1".to_string(),
            title: "Apply".to_string(),
            icon: "Info".to_string(),
        };

        // Err(_) preserves batch result and pending_restart_keys.
        app.is_busy = true;
        app.last_batch_result = Some(batch.clone());
        app.last_batch_result_is_worker_produced = true;
        app.show_batch_results_modal = true;
        app.pending_restart_keys = vec!["fast_startup".to_string()];

        let _ = app.worker_tx.send(WorkerMessage::SnapshotRestoreComplete {
            snapshot_filename: "snapshot_20261211_103012.json".to_string(),
            requested_keys: Vec::new(),
            result: Err("simulated snapshot restore error".to_string()),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app.last_batch_result.is_some());
        assert!(app.last_batch_result_is_worker_produced);
        assert!(app.show_batch_results_modal);
        assert_eq!(app.pending_restart_keys, vec!["fast_startup".to_string()]);

        // Full restore Ok(()) clears batch result, modal, and pending_restart_keys.
        app.is_busy = true;
        let _ = app.worker_tx.send(WorkerMessage::SnapshotRestoreComplete {
            snapshot_filename: "snapshot_20261211_103012.json".to_string(),
            requested_keys: Vec::new(),
            result: Ok(RevertReport::default()),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(!app.status_is_error);
        assert!(app.last_batch_result.is_none());
        assert!(!app.last_batch_result_is_worker_produced);
        assert!(!app.show_batch_results_modal);
        assert!(app.pending_restart_keys.is_empty());
    }

    #[test]
    fn test_snapshot_restore_complete_selective_prunes_restart_keys_and_matching_batch_result() {
        use std::path::PathBuf;

        let make_batch = |filename: &str| BatchResult {
            partial_rollback_key: None,
            verified_count: 1,
            blocked_count: 0,
            success: true,
            results: Vec::new(),
            snapshot_path: Some(PathBuf::from(format!("C:\\Snapshots\\{}", filename))),
            message: "Applied 1".to_string(),
            title: "Apply".to_string(),
            icon: "Info".to_string(),
        };

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);

        // 1. Selective restore of an unrelated snapshot removes only restored keys and keeps last_batch_result.
        app.is_busy = true;
        app.last_batch_result = Some(make_batch("snapshot_20261212_090000.json"));
        app.last_batch_result_is_worker_produced = true;
        app.show_batch_results_modal = true;
        app.pending_restart_keys = vec!["fast_startup".to_string(), "timerres".to_string()];

        let _ = app.worker_tx.send(WorkerMessage::SnapshotRestoreComplete {
            snapshot_filename: "snapshot_20261210_184210.json".to_string(),
            requested_keys: vec!["timerres".to_string()],
            result: Ok(RevertReport::default()),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(!app.status_is_error);
        assert_eq!(app.pending_restart_keys, vec!["fast_startup".to_string()]);
        assert!(app.last_batch_result.is_some());
        assert!(app.last_batch_result_is_worker_produced);
        assert!(app.show_batch_results_modal);

        // 2. Selective restore matching last_batch_result's snapshot clears last_batch_result and modal too.
        app.is_busy = true;
        let _ = app.worker_tx.send(WorkerMessage::SnapshotRestoreComplete {
            snapshot_filename: "snapshot_20261212_090000.json".to_string(),
            requested_keys: vec!["fast_startup".to_string()],
            result: Ok(RevertReport::default()),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(None);

        assert!(!app.is_busy);
        assert!(!app.status_is_error);
        assert!(app.pending_restart_keys.is_empty());
        assert!(app.last_batch_result.is_none());
        assert!(!app.last_batch_result_is_worker_produced);
        assert!(!app.show_batch_results_modal);
    }

    #[test]
    fn test_snapshot_restore_complete_err_refreshes_snapshots_probes_live_state_and_prunes_checks()
    {
        use std::path::PathBuf;

        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        let ctx = egui::Context::default();

        let snap_path = PathBuf::from("C:\\Snapshots\\snapshot_20261218_100000.json");
        let initial_snap = SnapshotSummary {
            filename: "snapshot_20261218_100000.json".to_string(),
            path: snap_path.clone(),
            created_at: Some("2026-12-18T10:00:00Z".to_string()),
            version: Some(3),
            status: "Completed".to_string(),
            options: vec!["gamemode".to_string(), "timerres".to_string()],
            restored_keys: Vec::new(),
            pending_keys: vec!["gamemode".to_string(), "timerres".to_string()],
            has_pending_ownerless: false,
            error: None,
        };
        app.snapshots = Some(vec![initial_snap]);
        app.selected_snapshot_path = Some(snap_path.clone());
        app.snapshot_checked_keys.insert("gamemode".to_string());
        app.snapshot_checked_keys.insert("timerres".to_string());
        app.last_apply_blocks.insert(
            "gamemode".to_string(),
            (
                WriteBlockCause::InsufficientPrivileges,
                "blocked".to_string(),
            ),
        );
        app.last_apply_blocks.insert(
            "timerres".to_string(),
            (
                WriteBlockCause::InsufficientPrivileges,
                "blocked".to_string(),
            ),
        );
        app.is_busy = true;
        // Simulate in-flight snapshot/live-state workers so we can deterministically observe
        // the queued refresh/probe without relying on host disk snapshots.
        app.snapshots_loading = true;
        app.live_state_probing = true;
        let prev_snap_gen = app.snapshots_generation;
        let prev_live_gen = app.live_state_generation;

        let _ = app.worker_tx.send(WorkerMessage::SnapshotRestoreComplete {
            snapshot_filename: "snapshot_20261218_100000.json".to_string(),
            requested_keys: vec!["gamemode".to_string(), "timerres".to_string()],
            result: Err("partial restore failure on timerres".to_string()),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(Some(&ctx));

        // Error banner preserved, snapshot refresh & live probe scheduled, checks kept until reload.
        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app
            .status_message
            .contains("partial restore failure on timerres"));
        assert!(app.snapshots_generation > prev_snap_gen);
        assert_eq!(app.pending_snapshots_load, Some(false));
        assert!(app.live_state_generation > prev_live_gen);
        assert_eq!(app.pending_live_state_probe, Some(false));
        assert!(app.snapshot_checked_keys.contains("gamemode"));
        assert!(app.snapshot_checked_keys.contains("timerres"));

        // When SnapshotsLoaded arrives with the partially restored snapshot, restored keys are
        // pruned from snapshot_checked_keys and last_apply_blocks while failed pending keys stay.
        app.pending_snapshots_load = None;
        let partially_restored = SnapshotSummary {
            filename: "snapshot_20261218_100000.json".to_string(),
            path: snap_path,
            created_at: Some("2026-12-18T10:00:00Z".to_string()),
            version: Some(3),
            status: "PartiallyRestored".to_string(),
            options: vec!["gamemode".to_string(), "timerres".to_string()],
            restored_keys: vec!["gamemode".to_string()],
            pending_keys: vec!["timerres".to_string()],
            has_pending_ownerless: false,
            error: None,
        };
        let _ = app.worker_tx.send(WorkerMessage::SnapshotsLoaded {
            generation: app.snapshots_generation,
            result: Ok(vec![partially_restored]),
            announce: false,
            clears_busy: false,
        });
        app.poll_worker_results(Some(&ctx));

        assert!(!app.snapshots_loading);
        assert!(app.status_is_error);
        assert!(app
            .status_message
            .contains("partial restore failure on timerres"));
        assert!(!app.snapshot_checked_keys.contains("gamemode"));
        assert!(app.snapshot_checked_keys.contains("timerres"));
        assert!(!app.last_apply_blocks.contains_key("gamemode"));
        assert!(app.last_apply_blocks.contains_key("timerres"));
    }

    #[test]
    fn test_restore_complete_err_schedules_live_state_probe_and_preserves_error_banner() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(60));
        app.set_lang(AppLang::English);
        let ctx = egui::Context::default();

        app.is_busy = true;
        app.snapshots_loading = true;
        app.live_state_probing = true;
        let prev_snap_gen = app.snapshots_generation;
        let prev_live_gen = app.live_state_generation;

        let _ = app.worker_tx.send(WorkerMessage::RestoreComplete {
            result: Err("partial batch rollback failure".to_string()),
            timer: query_timer_resolution(),
        });
        app.poll_worker_results(Some(&ctx));

        assert!(!app.is_busy);
        assert!(app.status_is_error);
        assert!(app
            .status_message
            .contains("partial batch rollback failure"));
        assert!(app.snapshots_generation > prev_snap_gen);
        assert_eq!(app.pending_snapshots_load, Some(false));
        assert!(app.live_state_generation > prev_live_gen);
        assert_eq!(app.pending_live_state_probe, Some(false));
    }

    #[test]
    fn test_snapshots_loading_gates_snapshot_and_batch_rollback_retries() {
        use std::path::PathBuf;
        use win_tweak_core::operations::BatchResultItem;

        let mut app = TweakToolApp::new_without_background_workers();
        app.set_lang(AppLang::English);
        app.is_admin = true;
        app.active_tab = ActiveTab::Restore;

        let snap_path = PathBuf::from("C:\\Snapshots\\snapshot_20261218_110000.json");
        app.snapshots = Some(vec![SnapshotSummary {
            filename: "snapshot_20261218_110000.json".to_string(),
            path: snap_path.clone(),
            created_at: Some("2026-12-18T11:00:00Z".to_string()),
            version: Some(3),
            status: "PartiallyRestored".to_string(),
            options: vec!["gamemode".to_string(), "timerres".to_string()],
            restored_keys: vec!["gamemode".to_string()],
            pending_keys: vec!["timerres".to_string()],
            has_pending_ownerless: false,
            error: None,
        }]);
        app.selected_snapshot_path = Some(snap_path.clone());
        app.snapshot_checked_keys.insert("timerres".to_string());
        app.last_batch_result = Some(BatchResult {
            partial_rollback_key: None,
            verified_count: 2,
            blocked_count: 0,
            success: false,
            results: vec![
                BatchResultItem {
                    key: "gamemode".to_string(),
                    status: BatchItemStatus::Applied,
                    success: true,
                    message: "Applied".to_string(),
                    reversible: true,
                    verified: true,
                    block_cause: None,
                },
                BatchResultItem {
                    key: "timerres".to_string(),
                    status: BatchItemStatus::Applied,
                    success: true,
                    message: "Applied".to_string(),
                    reversible: true,
                    verified: true,
                    block_cause: None,
                },
            ],
            snapshot_path: Some(snap_path.clone()),
            message: "Partial".to_string(),
            title: "Batch".to_string(),
            icon: "Warning".to_string(),
        });
        app.last_batch_result_is_worker_produced = true;
        app.show_batch_results_modal = true;
        app.snapshots_loading = true;

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        // Direct invocations must be gated while snapshots_loading is true.
        app.start_snapshot_restore(
            &ctx,
            snap_path.clone(),
            "snapshot_20261218_110000.json".to_string(),
            vec!["timerres".to_string()],
        );
        assert!(!app.is_busy);

        app.rollback_applied_batch(&ctx);
        assert!(!app.is_busy);

        // Rendered modal must disable batch rollback button while loading.
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 820.0),
            )),
            ..Default::default()
        };
        let out_loading = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out_loading.shapes, "Undo Changes (1)").is_some());
        let upd_loading = out_loading
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit update should be present when enabled");
        let undo_btn = upd_loading
            .nodes
            .iter()
            .map(|(_, n)| n)
            .find(|n| n.role() == Role::Button && n.name() == Some("Undo Changes (1)"));
        assert!(undo_btn.is_some_and(|n| n.is_disabled()));

        // Once snapshots_loading clears, the batch rollback button becomes enabled.
        app.snapshots_loading = false;
        let out_ready = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let upd_ready = out_ready
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit update should be present when enabled");
        let undo_btn = upd_ready
            .nodes
            .iter()
            .map(|(_, n)| n)
            .find(|n| n.role() == Role::Button && n.name() == Some("Undo Changes (1)"));
        assert!(undo_btn.is_some_and(|n| !n.is_disabled()));

        // Snapshot view restore buttons must also be disabled while snapshots_loading is true.
        app.show_batch_results_modal = false;
        app.snapshots_loading = true;
        let out_snap_loading = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let upd_snap_loading = out_snap_loading
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit update should be present when enabled");
        let sel_btn =
            upd_snap_loading.nodes.iter().map(|(_, n)| n).find(|n| {
                n.role() == Role::Button && n.name() == Some("Restore Selected Tweaks (1)")
            });
        let full_btn = upd_snap_loading
            .nodes
            .iter()
            .map(|(_, n)| n)
            .find(|n| n.role() == Role::Button && n.name() == Some("Restore Full Snapshot"));
        assert!(sel_btn.is_some_and(|n| n.is_disabled()));
        assert!(full_btn.is_some_and(|n| n.is_disabled()));

        // Once snapshots_loading clears, snapshot view restore buttons become enabled.
        app.snapshots_loading = false;
        let out_snap_ready = ctx.run(raw_input, |ctx| app.render_ui(ctx));
        let upd_snap_ready = out_snap_ready
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit update should be present when enabled");
        let sel_btn =
            upd_snap_ready.nodes.iter().map(|(_, n)| n).find(|n| {
                n.role() == Role::Button && n.name() == Some("Restore Selected Tweaks (1)")
            });
        let full_btn = upd_snap_ready
            .nodes
            .iter()
            .map(|(_, n)| n)
            .find(|n| n.role() == Role::Button && n.name() == Some("Restore Full Snapshot"));
        assert!(sel_btn.is_some_and(|n| !n.is_disabled()));
        assert!(full_btn.is_some_and(|n| !n.is_disabled()));
    }

    #[test]
    fn test_batch_rollback_filters_pending_keys_in_modal_and_on_disk() {
        use std::path::PathBuf;
        use win_tweak_core::models::RegistrySnapshotEntry;
        use win_tweak_core::operations::BatchResultItem;

        let mut app = TweakToolApp::new_without_background_workers();
        let snap_path = PathBuf::from("C:\\Snapshots\\snapshot_20261218_120000.json");
        let batch = BatchResult {
            partial_rollback_key: None,
            verified_count: 2,
            blocked_count: 0,
            success: false,
            results: vec![
                BatchResultItem {
                    key: "gamemode".to_string(),
                    status: BatchItemStatus::Applied,
                    success: true,
                    message: "Applied".to_string(),
                    reversible: true,
                    verified: true,
                    block_cause: None,
                },
                BatchResultItem {
                    key: "timerres".to_string(),
                    status: BatchItemStatus::Applied,
                    success: true,
                    message: "Applied".to_string(),
                    reversible: true,
                    verified: true,
                    block_cause: None,
                },
            ],
            snapshot_path: Some(snap_path.clone()),
            message: "Partial".to_string(),
            title: "Batch".to_string(),
            icon: "Warning".to_string(),
        };

        // Intersect with loaded SnapshotSummary.pending_keys
        app.snapshots = Some(vec![SnapshotSummary {
            filename: "snapshot_20261218_120000.json".to_string(),
            path: snap_path,
            created_at: Some("2026-12-18T12:00:00Z".to_string()),
            version: Some(3),
            status: "PartiallyRestored".to_string(),
            options: vec!["gamemode".to_string(), "timerres".to_string()],
            restored_keys: vec!["gamemode".to_string()],
            pending_keys: vec!["timerres".to_string()],
            has_pending_ownerless: false,
            error: None,
        }]);
        assert_eq!(
            app.pending_batch_rollback_keys(&batch),
            vec!["timerres".to_string()]
        );

        // Disk-level filter retains only pending keys with captured entries
        let mut snap = Snapshot {
            version: 3,
            created_at: "2026-12-18T12:00:00Z".to_string(),
            status: "PartiallyRestored".to_string(),
            options: vec!["gamemode".to_string(), "timerres".to_string()],
            restored_keys: vec!["gamemode".to_string()],
            ..Snapshot::default()
        };
        snap.registry.insert(
            "hkcu\\software\\test|val".to_string(),
            RegistrySnapshotEntry {
                path: "HKCU:\\Software\\Test".to_string(),
                name: "Val".to_string(),
                key_existed: true,
                exists: false,
                kind: None,
                value: None,
                owners: vec!["timerres".to_string()],
            },
        );
        assert_eq!(
            TweakToolApp::filter_pending_snapshot_keys(
                &snap,
                &["gamemode".to_string(), "timerres".to_string()],
            ),
            vec!["timerres".to_string()]
        );

        // Re-verifying against a fully restored snapshot on disk returns Ok(0) instead of failing.
        // Initialize via Journal::new before writing the snapshot file so elevated Windows runs
        // create the directory with the protected Admin/SYSTEM DACL required by Journal::new.
        let temp_dir = std::env::temp_dir().join(format!(
            "win_tweak_gui_batch_retry_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        let journal = Journal::new(Some(temp_dir.clone())).unwrap();
        let disk_snap_path = temp_dir.join("snapshot_20261218_120000.json");
        let restored_snap = Snapshot {
            version: 3,
            created_at: "2026-12-18T12:00:00Z".to_string(),
            status: "Restored".to_string(),
            options: vec!["gamemode".to_string(), "timerres".to_string()],
            restored_keys: vec!["gamemode".to_string(), "timerres".to_string()],
            ..Snapshot::default()
        };
        std::fs::write(
            &disk_snap_path,
            serde_json::to_string_pretty(&restored_snap).unwrap(),
        )
        .unwrap();

        let res = TweakToolApp::restore_pending_batch_keys_from_snapshot(
            &journal,
            &disk_snap_path,
            &["gamemode".to_string(), "timerres".to_string()],
        );
        let _ = std::fs::remove_dir_all(&temp_dir);
        assert_eq!(res, Ok(0));
    }
}
