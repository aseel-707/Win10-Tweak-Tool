//! Win-Tweak-GUI: Native Windows 10 & 11 Tweak Tool GUI (egui/eframe)
//! 100% Rust implementation with Arabic typography shaping and BiDi support.

pub mod a11y;
pub mod bidi;

use bidi::{shape_arabic, shape_arabic_wrapped};
use eframe::egui;
use eframe::egui::accesskit::Role;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use sysinfo::System;
use win_tweak_core::catalog::{catalog_slice, find_tweak};
use win_tweak_core::get_hardware_profile;
use win_tweak_core::is_elevated;
use win_tweak_core::journal::Journal;
use win_tweak_core::maintenance::{
    export_html_benchmark_report, export_system_report, install_directx_runtimes,
    install_selected_winget_apps, install_visual_cpp_all_in_one, repair_audio_and_network,
    repair_microsoft_store, repair_spooler, repair_system_files, repair_windows_update,
    test_disk_health, test_winget_available, upgrade_all_winget_apps, DiskHealthInfo,
};
use win_tweak_core::measure_system_responsiveness;
use win_tweak_core::network::benchmark_dns_providers;
use win_tweak_core::network::DnsBenchmarkResult;
use win_tweak_core::operations::{invoke_tweak_batch, BatchResult};
use win_tweak_core::plan::get_tweak_plan;
use win_tweak_core::presets::presets_map;
use win_tweak_core::recommend_preset;
use win_tweak_core::{
    audit_anticheat_compliance, get_current_process_memory_mb, get_startup_programs,
    query_timer_resolution, restore_daemon_boosted_processes, run_daemon_single_cycle,
    set_startup_program_state, trim_all_background_working_sets, AntiCheatComplianceReport,
    ComplianceStatus, DaemonConfig, DaemonEvent, DaemonState, DpcLatencyReport, HardwareProfile,
    PresetRecommendation, StartupProgram, TimerResolutionInfo,
};
use win_tweak_core::{create_system_restore_point, RestorePointResult};

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum AppTheme {
    DarkObsidian,
    MidnightOled,
    CyberNeon,
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum AppLang {
    Arabic,
    English,
}

#[derive(PartialEq, Clone, Copy, Debug)]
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
            (ActiveTab::Security, AppLang::Arabic) => "🛡️ الأمان والخصوصية",
            (ActiveTab::Security, AppLang::English) => "🛡️ Security & Privacy",
            (ActiveTab::Gaming, AppLang::Arabic) => "🎮 الألعاب والأداء",
            (ActiveTab::Gaming, AppLang::English) => "🎮 Gaming & Boost",
            (ActiveTab::CpuTune, AppLang::Arabic) => "⚡ توجيه المعالج",
            (ActiveTab::CpuTune, AppLang::English) => "⚡ CPU Tuning",
            (ActiveTab::Cleanup, AppLang::Arabic) => "🧹 تنظيف النظام",
            (ActiveTab::Cleanup, AppLang::English) => "🧹 Disk & Cache",
            (ActiveTab::Network, AppLang::Arabic) => "🌐 الشبكة والـ DNS",
            (ActiveTab::Network, AppLang::English) => "🌐 Network & DNS",
            (ActiveTab::Win11Ui, AppLang::Arabic) => "🎨 واجهة ويندوز 11",
            (ActiveTab::Win11Ui, AppLang::English) => "🎨 Windows 11 UI",
            (ActiveTab::Debloat, AppLang::Arabic) => "🗑️ إزالة المخلفات",
            (ActiveTab::Debloat, AppLang::English) => "🗑️ Deep Debloat",
            (ActiveTab::Apps, AppLang::Arabic) => "📦 إدارة التطبيقات",
            (ActiveTab::Apps, AppLang::English) => "📦 App Manager",
            (ActiveTab::Startup, AppLang::Arabic) => "🚀 بدء التشغيل والخدمات",
            (ActiveTab::Startup, AppLang::English) => "🚀 Startup & Services",
            (ActiveTab::Repair, AppLang::Arabic) => "🔧 الصيانة والإصلاح",
            (ActiveTab::Repair, AppLang::English) => "🔧 System Repair",
            (ActiveTab::Hardening, AppLang::Arabic) => "🔒 التصليد الأمني (ASR)",
            (ActiveTab::Hardening, AppLang::English) => "🔒 Hardening & ASR",
            (ActiveTab::Restore, AppLang::Arabic) => "💾 اللقطات والاسترجاع",
            (ActiveTab::Restore, AppLang::English) => "💾 Snapshots & Rollback",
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

pub struct DaemonController {
    stop_flag: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    snapshot: Arc<Mutex<DaemonUiSnapshot>>,
    pub config: DaemonConfig,
}

impl Default for DaemonController {
    fn default() -> Self {
        Self {
            stop_flag: Arc::new(AtomicBool::new(false)),
            thread: None,
            snapshot: Arc::new(Mutex::new(DaemonUiSnapshot::default())),
            config: DaemonConfig::default(),
        }
    }
}

impl DaemonController {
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

        self.stop_flag.store(false, Ordering::SeqCst);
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

        let stop_flag = Arc::clone(&self.stop_flag);
        let snapshot = Arc::clone(&self.snapshot);
        let config = self.config.clone();

        let handle = std::thread::Builder::new()
            .name("win-tweak-autoboost-daemon".to_string())
            .spawn(move || {
                let mut state = DaemonState::default();
                let interval =
                    std::time::Duration::from_millis(config.poll_interval_ms.clamp(500, 10000));

                while !stop_flag.load(Ordering::Relaxed) {
                    let events = run_daemon_single_cycle(&mut state, &config);
                    let mut should_repaint = false;

                    {
                        let mut snap = snapshot.lock().unwrap_or_else(|p| p.into_inner());
                        let mut games: Vec<String> = state
                            .active_boosted
                            .values()
                            .map(|p| format!("{} ({})", p.name, p.pid))
                            .collect();
                        games.sort();
                        snap.active_games = games;
                        snap.timer_locked = state.timer_lock.is_some();

                        for ev in events {
                            match ev {
                                DaemonEvent::GameDetectedAndBoosted { name, pid, .. } => {
                                    snap.last_event_ar =
                                        Some(format!("تم تعزيز اللعبة: {} (PID {})", name, pid));
                                    snap.last_event_en =
                                        Some(format!("Boosted game: {} (PID {})", name, pid));
                                    should_repaint = true;
                                }
                                DaemonEvent::GameExited { name, pid } => {
                                    snap.last_event_ar =
                                        Some(format!("انتهت اللعبة: {} (PID {})", name, pid));
                                    snap.last_event_en =
                                        Some(format!("Game exited: {} (PID {})", name, pid));
                                    should_repaint = true;
                                }
                                DaemonEvent::TimerResolutionLocked { period_ms } => {
                                    snap.timer_locked = true;
                                    snap.last_event_ar = Some(format!(
                                        "تم تثبيت المؤقت على {:.2} مللي ثانية",
                                        period_ms
                                    ));
                                    snap.last_event_en =
                                        Some(format!("Timer locked at {:.2} ms", period_ms));
                                    should_repaint = true;
                                }
                                DaemonEvent::TimerResolutionRestored => {
                                    snap.timer_locked = false;
                                    should_repaint = true;
                                }
                                DaemonEvent::WorkingSetsTrimmed { trimmed_count } => {
                                    snap.total_trimmed += trimmed_count;
                                    snap.last_event_ar = Some(format!(
                                        "تم تحرير ذاكرة {} عملية خلفية",
                                        trimmed_count
                                    ));
                                    snap.last_event_en = Some(format!(
                                        "Trimmed RAM for {} background processes",
                                        trimmed_count
                                    ));
                                    should_repaint = true;
                                }
                                DaemonEvent::CycleCompleted { .. } => {
                                    snap.cycles_completed += 1;
                                    should_repaint = true;
                                }
                                DaemonEvent::PriorityRestored { .. } => {}
                                DaemonEvent::PriorityRestoreFailed { name, reason, .. } => {
                                    snap.last_event_ar =
                                        Some(format!("تعذر استعادة أولوية {}: {}", name, reason));
                                    snap.last_event_en = Some(format!(
                                        "Failed to restore priority for {}: {}",
                                        name, reason
                                    ));
                                    should_repaint = true;
                                }
                            }
                        }
                    }

                    if should_repaint {
                        if let Some(ref c) = ctx {
                            c.request_repaint();
                        }
                    }

                    let mut waited = std::time::Duration::ZERO;
                    while waited < interval && !stop_flag.load(Ordering::Relaxed) {
                        let step = std::time::Duration::from_millis(250).min(interval - waited);
                        std::thread::sleep(step);
                        waited += step;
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
                if let Some(ref c) = ctx {
                    c.request_repaint();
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
        self.stop_flag.store(true, Ordering::SeqCst);
        self.thread.take()
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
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

enum WorkerMessage {
    WingetProbed(bool),
    AntiCheatAudit {
        report: AntiCheatComplianceReport,
        timer: TimerResolutionInfo,
        announce: bool,
        clears_busy: bool,
    },
    ApplyComplete {
        result: std::result::Result<BatchResult, String>,
        enable_auto_booster: bool,
        enable_auto_ram: bool,
    },
    RestoreComplete {
        result: std::result::Result<usize, String>,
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
}

fn tr_text(lang: AppLang, ar: &str, en: &str) -> String {
    if lang == AppLang::Arabic {
        shape_arabic(ar)
    } else {
        en.to_string()
    }
}

fn tr_text_wrapped(lang: AppLang, ar: &str, en: &str, max_chars: usize) -> String {
    if lang == AppLang::Arabic {
        shape_arabic_wrapped(ar, max_chars)
    } else {
        en.to_string()
    }
}

fn raw_text<'a>(lang: AppLang, ar: &'a str, en: &'a str) -> &'a str {
    if lang == AppLang::Arabic {
        ar
    } else {
        en
    }
}

fn tr_pair<'a>(lang: AppLang, ar: &'a str, en: &'a str) -> (String, &'a str) {
    if lang == AppLang::Arabic {
        (shape_arabic(ar), ar)
    } else {
        (en.to_string(), en)
    }
}

fn tr_pair_lazy(
    lang: AppLang,
    ar: impl FnOnce() -> String,
    en: impl FnOnce() -> String,
) -> (String, String) {
    if lang == AppLang::Arabic {
        let raw = ar();
        let shaped = shape_arabic(&raw);
        (shaped, raw)
    } else {
        let raw = en();
        (raw.clone(), raw)
    }
}

fn tr_pair_wrapped<'a>(
    lang: AppLang,
    ar: &'a str,
    en: &'a str,
    max_chars: usize,
) -> (String, &'a str) {
    if lang == AppLang::Arabic {
        (shape_arabic_wrapped(ar, max_chars), ar)
    } else {
        (en.to_string(), en)
    }
}

fn is_hklm_startup(prog: &StartupProgram) -> bool {
    prog.reg_path.to_ascii_uppercase().starts_with("HKLM:")
        || prog.location.to_ascii_uppercase().contains("HKLM")
}

pub struct TweakToolApp {
    journal: Arc<Journal>,
    is_admin: bool,
    theme: AppTheme,
    applied_theme: Option<AppTheme>,
    lang: AppLang,
    active_tab: ActiveTab,
    selected_keys: HashSet<String>,
    search_query: String,
    system: System,
    status_message: String,
    status_bilingual: Option<(String, String)>,
    status_is_error: bool,
    status_a11y: a11y::StatusLiveState,
    last_snapshot: Option<String>,
    last_telemetry_refresh: std::time::Instant,
    cpu_banner: String,
    recommendation: PresetRecommendation,
    dpc_report: Option<DpcLatencyReport>,
    dns_benchmarks: Option<Vec<DnsBenchmarkResult>>,
    anticheat_report: Option<AntiCheatComplianceReport>,
    anticheat_probing: bool,
    timer_info: Option<TimerResolutionInfo>,
    daemon: DaemonController,
    daemon_stopping: bool,
    process_memory_mb: (f64, f64),
    is_busy: bool,
    winget_available: Option<bool>,
    winget_probing: bool,
    startup_programs: Option<Vec<StartupProgram>>,
    startup_selected_idx: Option<usize>,
    apps_selected: HashSet<String>,
    worker_tx: mpsc::Sender<WorkerMessage>,
    worker_rx: mpsc::Receiver<WorkerMessage>,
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

fn save_lang_pref(lang: AppLang) {
    // Best-effort: a failed write only means the default language is used next launch.
    if let Some(path) = lang_pref_path() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let code = match lang {
            AppLang::English => "en",
            AppLang::Arabic => "ar",
        };
        let _ = std::fs::write(path, code);
    }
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

fn format_cpu_banner(hw: &HardwareProfile) -> String {
    if hw.cpu.is_intel_hybrid {
        format!(
            "Intel Hybrid (P: {}, E: {})",
            hw.cpu.p_cores, hw.cpu.e_cores
        )
    } else if hw.cpu.is_amd_x3d {
        "AMD 3D V-Cache (Gaming)".to_string()
    } else if !hw.cpu.brand_name.is_empty() {
        hw.cpu.brand_name.clone()
    } else {
        format!("{:?} ({} Cores)", hw.cpu.vendor, hw.cpu.logical_cores)
    }
}

impl Default for TweakToolApp {
    fn default() -> Self {
        let is_admin = is_elevated();
        let journal = Arc::new(Journal::default());
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        sys.refresh_memory();

        let hardware_profile = get_hardware_profile();
        let cpu_banner = format_cpu_banner(&hardware_profile);
        let recommendation = recommend_preset(&hardware_profile);
        let timer_info = Some(query_timer_resolution());
        let process_memory_mb = get_current_process_memory_mb();

        // Default to Safe preset
        let presets = presets_map();
        let default_keys: HashSet<String> = presets["Safe"].keys.iter().cloned().collect();

        let default_ar = "جاهز لتطبيق أو استرجاع التعديلات بأمان تام.".to_string();
        let default_en = "Ready to apply or rollback tweaks safely.".to_string();

        let (worker_tx, worker_rx) = mpsc::channel();
        let init_tx = worker_tx.clone();
        let anticheat_probing = std::thread::Builder::new()
            .name("win-tweak-init-anticheat".to_string())
            .spawn(move || {
                let report = audit_anticheat_compliance();
                let timer = query_timer_resolution();
                let _ = init_tx.send(WorkerMessage::AntiCheatAudit {
                    report,
                    timer,
                    announce: false,
                    clears_busy: false,
                });
            })
            .is_ok();

        Self {
            journal,
            is_admin,
            theme: AppTheme::DarkObsidian,
            applied_theme: None,
            lang: AppLang::Arabic,
            active_tab: ActiveTab::Security,
            selected_keys: default_keys,
            search_query: String::new(),
            system: sys,
            status_message: default_ar.clone(),
            status_bilingual: Some((default_ar.clone(), default_en)),
            status_is_error: false,
            status_a11y: a11y::StatusLiveState::new(default_ar, false),
            last_snapshot: None,
            last_telemetry_refresh: std::time::Instant::now(),
            cpu_banner,
            recommendation,
            dpc_report: None,
            dns_benchmarks: None,
            anticheat_report: None,
            anticheat_probing,
            timer_info,
            daemon: DaemonController::default(),
            daemon_stopping: false,
            process_memory_mb,
            is_busy: false,
            winget_available: None,
            winget_probing: false,
            startup_programs: None,
            startup_selected_idx: None,
            apps_selected: HashSet::new(),
            worker_tx,
            worker_rx,
        }
    }
}

impl Drop for TweakToolApp {
    fn drop(&mut self) {
        self.daemon.stop();
    }
}

impl TweakToolApp {
    /// Formats and shapes Arabic text for correct visual RTL rendering in egui
    pub fn tr(&self, text: &str) -> String {
        shape_arabic(text)
    }

    /// Selects and shapes text based on active language (skips Arabic shaping in English mode)
    pub fn tr_fmt(&self, ar: &str, en: &str) -> String {
        tr_text(self.lang, ar, en)
    }

    /// Selects, wraps raw Arabic at word boundaries before shaping, or returns English for native wrapping
    pub fn tr_wrapped(&self, ar: &str, en: &str, max_chars: usize) -> String {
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

    /// Sets the search query filter text.
    pub fn set_search_query(&mut self, query: impl Into<String>) {
        self.search_query = query.into();
    }

    /// Sets whether a background worker operation is currently marked busy.
    pub fn set_is_busy(&mut self, busy: bool) {
        self.is_busy = busy;
    }

    pub fn refresh_anticheat_audit(&mut self) {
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
                    report,
                    timer,
                    announce,
                    clears_busy,
                } => {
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
                WorkerMessage::ApplyComplete {
                    result,
                    enable_auto_booster,
                    enable_auto_ram,
                } => {
                    self.is_busy = false;
                    self.daemon_stopping = false;
                    match result {
                        Ok(res) => {
                            if let Some(p) = res.snapshot_path {
                                self.last_snapshot = Some(p.display().to_string());
                            }
                            if res.success {
                                if enable_auto_booster || enable_auto_ram {
                                    if enable_auto_booster {
                                        self.daemon.config.boost_priority = true;
                                    }
                                    if enable_auto_ram {
                                        self.daemon.config.trim_working_sets = true;
                                    }
                                    if let Err(e) = self.daemon.start(ctx.cloned()) {
                                        self.set_status(format!("حُفظت لقطة الاسترجاع، وتعذّر تشغيل المراقب:\n{e}"), format!("Rollback snapshot saved, but the daemon failed to start:\n{e}"), true);
                                        continue;
                                    }
                                }
                                let count = res.results.len();
                                self.set_status(
                                    format!("تم تطبيق {} خياراً بنجاح وحفظ لقطة الاسترجاع.", count),
                                    format!(
                                        "Applied {} tweak(s) successfully and saved rollback snapshot.",
                                        count
                                    ),
                                    false,
                                );
                            } else {
                                self.set_status(
                                    format!("تعذر إتمام التطبيق:\n{}", res.message),
                                    res.message,
                                    true,
                                );
                            }
                        }
                        Err(e) => {
                            self.set_status(
                                format!("خطأ أثناء التطبيق:\n{}", e),
                                format!("Error while applying:\n{}", e),
                                true,
                            );
                        }
                    }
                }
                WorkerMessage::RestoreComplete { result, timer } => {
                    self.is_busy = false;
                    self.daemon_stopping = false;
                    self.timer_info = Some(timer);
                    match result {
                        Ok(count) => {
                            self.set_status(
                                format!(
                                    "تم استرجاع {} خياراً مسجلاً بنجاح إلى حالتها الأصلية.",
                                    count
                                ),
                                format!(
                                    "Successfully restored {} recorded setting(s) to original state.",
                                    count
                                ),
                                false,
                            );
                        }
                        Err(e) => {
                            self.set_status(
                                format!("فشل الاسترجاع:\n{}", e),
                                format!("Restore failed:\n{}", e),
                                true,
                            );
                        }
                    }
                }
                WorkerMessage::DpcMeasured(report) => {
                    self.is_busy = false;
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
                    self.set_status(ar, en, is_error);
                }
                WorkerMessage::DaemonStopped { timer } => {
                    self.daemon_stopping = false;
                    self.timer_info = Some(timer);
                    self.set_status(
                        "تم إيقاف المحسّن التلقائي واستعادة أولوية العمليات والمؤقت.",
                        "Auto-Boost daemon stopped and process/timer state restored.",
                        false,
                    );
                }
            }
        }
    }

    fn start_winget_probe(&mut self, ctx: &egui::Context) {
        if self.winget_available.is_some() || self.winget_probing {
            return;
        }
        self.winget_probing = true;
        let tx = self.worker_tx.clone();
        let ctx_clone = ctx.clone();
        if std::thread::Builder::new()
            .name("win-tweak-winget-probe".to_string())
            .spawn(move || {
                let ok = test_winget_available();
                let _ = tx.send(WorkerMessage::WingetProbed(ok));
                ctx_clone.request_repaint();
            })
            .is_err()
        {
            self.winget_probing = false;
            self.winget_available = Some(false);
        }
    }

    fn start_anticheat_audit(&mut self, ctx: &egui::Context, announce: bool) {
        if self.anticheat_probing || (announce && self.is_busy) {
            return;
        }
        self.anticheat_probing = true;
        if announce {
            self.is_busy = true;
            self.set_status(
                "جارٍ فحص توافق مكافحة الغش...",
                "Running Anti-Cheat compliance audit...",
                false,
            );
        }
        let tx = self.worker_tx.clone();
        let ctx_clone = ctx.clone();
        if std::thread::Builder::new()
            .name("win-tweak-anticheat-audit".to_string())
            .spawn(move || {
                let report = audit_anticheat_compliance();
                let timer = query_timer_resolution();
                let _ = tx.send(WorkerMessage::AntiCheatAudit {
                    report,
                    timer,
                    announce,
                    clears_busy: announce,
                });
                ctx_clone.request_repaint();
            })
            .is_err()
        {
            self.anticheat_probing = false;
            if announce {
                self.is_busy = false;
            }
        }
    }

    fn stop_daemon_async(&mut self, ctx: &egui::Context) {
        if self.daemon_stopping {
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
        let tx = self.worker_tx.clone();
        let ctx_clone = ctx.clone();
        if std::thread::Builder::new()
            .name("win-tweak-daemon-stop".to_string())
            .spawn(move || {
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
                ctx_clone.request_repaint();
            })
            .is_err()
        {
            self.daemon_stopping = false;
        }
    }

    fn start_dpc_test(&mut self, ctx: &egui::Context) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.set_status(
            "جارٍ قياس استجابة النظام وتأخير النواة (DPC)...",
            "Measuring system responsiveness and DPC latency...",
            false,
        );
        let tx = self.worker_tx.clone();
        let ctx_clone = ctx.clone();
        if std::thread::Builder::new()
            .name("win-tweak-dpc-bench".to_string())
            .spawn(move || {
                let report = measure_system_responsiveness(1000);
                let _ = tx.send(WorkerMessage::DpcMeasured(report));
                ctx_clone.request_repaint();
            })
            .is_err()
        {
            self.is_busy = false;
        }
    }

    fn start_dns_benchmark(&mut self, ctx: &egui::Context) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.set_status(
            "جارٍ اختبار سرعة استجابة سيرفرات DNS...",
            "Benchmarking DNS provider latencies...",
            false,
        );
        let tx = self.worker_tx.clone();
        let ctx_clone = ctx.clone();
        if std::thread::Builder::new()
            .name("win-tweak-dns-bench".to_string())
            .spawn(move || {
                let results = benchmark_dns_providers(1200);
                let _ = tx.send(WorkerMessage::DnsBenchmarked(results));
                ctx_clone.request_repaint();
            })
            .is_err()
        {
            self.is_busy = false;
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
        let tx = self.worker_tx.clone();
        let ctx_clone = ctx.clone();
        if std::thread::Builder::new()
            .name("win-tweak-disk-health".to_string())
            .spawn(move || {
                let res = test_disk_health().map_err(|e| e.to_string());
                let _ = tx.send(WorkerMessage::DiskHealthChecked(res));
                ctx_clone.request_repaint();
            })
            .is_err()
        {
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
        let tx = self.worker_tx.clone();
        let ctx_clone = ctx.clone();
        if std::thread::Builder::new()
            .name("win-tweak-restore-point".to_string())
            .spawn(move || {
                let res = create_system_restore_point("Manual Restore Point from Win10-Tweak-Tool")
                    .map_err(|e| e.to_string());
                let _ = tx.send(WorkerMessage::RestorePointCreated(res));
                ctx_clone.request_repaint();
            })
            .is_err()
        {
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
        let tx = self.worker_tx.clone();
        let ctx_clone = ctx.clone();
        if std::thread::Builder::new()
            .name("win-tweak-report-export".to_string())
            .spawn(move || {
                let result = if is_html {
                    export_html_benchmark_report(&out_dir, english)
                } else {
                    export_system_report(&out_dir, english)
                }
                .map_err(|e| e.to_string());
                let _ = tx.send(WorkerMessage::ReportExported { is_html, result });
                ctx_clone.request_repaint();
            })
            .is_err()
        {
            self.is_busy = false;
        }
    }

    fn start_background_action(
        &mut self,
        ctx: &egui::Context,
        busy_ar: &str,
        busy_en: &str,
        work: impl FnOnce() -> (String, String, bool) + Send + 'static,
    ) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.set_status(busy_ar, busy_en, false);
        let tx = self.worker_tx.clone();
        let ctx_clone = ctx.clone();
        if std::thread::Builder::new()
            .name("win-tweak-bg-action".to_string())
            .spawn(move || {
                let (ar, en, is_error) = work();
                let _ = tx.send(WorkerMessage::ActionStatus { ar, en, is_error });
                ctx_clone.request_repaint();
            })
            .is_err()
        {
            self.is_busy = false;
        }
    }

    pub fn theme_visuals(theme: AppTheme) -> egui::Visuals {
        let mut visuals = egui::Visuals::dark();
        let focus_stroke = match theme {
            AppTheme::DarkObsidian => {
                visuals.panel_fill = egui::Color32::from_rgb(13, 17, 23);
                visuals.window_fill = egui::Color32::from_rgb(22, 27, 34);
                visuals.extreme_bg_color = egui::Color32::from_rgb(22, 27, 34);
                visuals.override_text_color = Some(egui::Color32::from_rgb(240, 246, 252));
                visuals.widgets.active.bg_fill = egui::Color32::from_rgb(16, 185, 129);
                visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(33, 38, 45);
                visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(22, 27, 34);
                egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(125, 211, 252))
            }
            AppTheme::MidnightOled => {
                visuals.panel_fill = egui::Color32::from_rgb(0, 0, 0);
                visuals.window_fill = egui::Color32::from_rgb(8, 8, 8);
                visuals.extreme_bg_color = egui::Color32::from_rgb(0, 0, 0);
                visuals.override_text_color = Some(egui::Color32::from_rgb(255, 255, 255));
                visuals.widgets.active.bg_fill = egui::Color32::from_rgb(0, 255, 136);
                visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(20, 20, 20);
                visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(10, 10, 10);
                egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(0, 255, 136))
            }
            AppTheme::CyberNeon => {
                visuals.panel_fill = egui::Color32::from_rgb(10, 14, 23);
                visuals.window_fill = egui::Color32::from_rgb(18, 24, 38);
                visuals.extreme_bg_color = egui::Color32::from_rgb(15, 23, 42);
                visuals.override_text_color = Some(egui::Color32::from_rgb(0, 240, 255));
                visuals.widgets.active.bg_fill = egui::Color32::from_rgb(168, 85, 247);
                visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(30, 41, 59);
                visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(18, 24, 38);
                egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(0, 240, 255))
            }
        };
        visuals.selection.stroke = focus_stroke;
        visuals.widgets.active.bg_stroke = focus_stroke;
        visuals
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        if self.applied_theme == Some(self.theme) {
            return;
        }
        ctx.set_visuals(Self::theme_visuals(self.theme));
        self.applied_theme = Some(self.theme);
    }

    fn relaunch_as_admin(&mut self) {
        if win_tweak_core::relaunch_as_admin() {
            self.daemon.stop();
            std::process::exit(0);
        } else {
            self.set_status(
                "تم إلغاء أو فشل طلب الترقية لمسؤول (UAC).",
                "UAC elevation was cancelled or failed.",
                true,
            );
        }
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

    fn apply_selected(&mut self, ctx: &egui::Context) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;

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

        let enable_auto_booster = ordered_keys.iter().any(|k| k == "autoBooster");
        let enable_auto_ram = ordered_keys.iter().any(|k| k == "autoRamClean");

        let needs_restart = (enable_auto_booster || enable_auto_ram)
            && self.daemon.is_running()
            && ((enable_auto_booster && !self.daemon.config.boost_priority)
                || (enable_auto_ram && !self.daemon.config.trim_working_sets));
        let old_daemon_handle = if needs_restart {
            self.daemon_stopping = true;
            self.daemon.begin_stop()
        } else {
            None
        };
        let daemon_snap = Arc::clone(&self.daemon.snapshot);

        self.set_status(
            "جارٍ تطبيق التعديلات المختارة وحفظ لقطة الاسترجاع...",
            "Applying selected tweaks and saving rollback snapshot...",
            false,
        );

        let journal = Arc::clone(&self.journal);
        let tx = self.worker_tx.clone();
        let ctx_clone = ctx.clone();

        if std::thread::Builder::new()
            .name("win-tweak-apply-batch".to_string())
            .spawn(move || {
                if let Some(h) = old_daemon_handle {
                    let _ = h.join();
                    let mut s = daemon_snap.lock().unwrap_or_else(|p| p.into_inner());
                    s.running = false;
                    s.active_games.clear();
                    s.timer_locked = false;
                }
                let result =
                    invoke_tweak_batch(&ordered_keys, true, &journal).map_err(|e| e.to_string());
                let _ = tx.send(WorkerMessage::ApplyComplete {
                    result,
                    enable_auto_booster,
                    enable_auto_ram,
                });
                ctx_clone.request_repaint();
            })
            .is_err()
        {
            self.is_busy = false;
            self.daemon_stopping = false;
        }
    }

    fn preview_plan(&mut self) {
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
        let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();
        let plan = get_tweak_plan(&ordered_keys, &catalog_keys, true);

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
                plan.message,
                true,
            );
        }
    }

    fn restore_defaults(&mut self, ctx: &egui::Context) {
        if self.is_busy {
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
        self.set_status(
            "جارٍ استرجاع الإعدادات المحفوظة...",
            "Restoring recorded settings...",
            false,
        );

        let journal = Arc::clone(&self.journal);
        let tx = self.worker_tx.clone();
        let ctx_clone = ctx.clone();
        if std::thread::Builder::new()
            .name("win-tweak-restore".to_string())
            .spawn(move || {
                if let Some(h) = daemon_handle {
                    let _ = h.join();
                    let mut s = daemon_snap.lock().unwrap_or_else(|p| p.into_inner());
                    s.running = false;
                    s.active_games.clear();
                    s.timer_locked = false;
                }
                let result = journal.revert(&[]).map_err(|e| e.to_string());
                let timer = query_timer_resolution();
                let _ = tx.send(WorkerMessage::RestoreComplete { result, timer });
                ctx_clone.request_repaint();
            })
            .is_err()
        {
            self.is_busy = false;
            self.daemon_stopping = false;
        }
    }

    pub fn render_ui(&mut self, ctx: &egui::Context) {
        self.poll_worker_results(Some(ctx));
        self.apply_theme(ctx);
        if self.last_telemetry_refresh.elapsed() >= std::time::Duration::from_secs(3) {
            self.system.refresh_cpu_usage();
            self.system.refresh_memory();
            self.process_memory_mb = get_current_process_memory_mb();
            if self.active_tab == ActiveTab::Security || self.active_tab == ActiveTab::Gaming {
                self.timer_info = Some(query_timer_resolution());
            }
            self.last_telemetry_refresh = std::time::Instant::now();
        }
        if self.is_busy || self.anticheat_probing || self.winget_probing || self.daemon_stopping {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs(3));
        }

        // ---------------- TOP PANEL: Header, Controls & Telemetry ----------------
        egui::TopBottomPanel::top("top_header").show(ctx, |ui| {
            let banner_name = raw_text(
                self.lang,
                "رأس التطبيق وأدوات التحكم والقياس",
                "Application Header, Controls & Telemetry",
            );
            a11y::landmark_region(ui, "a11y_landmark_banner", Role::Banner, banner_name, |ui| {
                ui.add_space(6.0);
                let (header_title, header_title_raw) = tr_pair(
                    self.lang,
                    "🚀 أداة تحسين ويندوز 10 و 11 (نسخة Rust الأصلية)",
                    "🚀 Windows 10 & 11 Tweak Tool (Native Rust Edition)",
                );
                let render_header_controls = |ui: &mut egui::Ui, this: &mut Self| {
                    // Language Toggle
                    let (lang_btn_label, lang_btn_raw) = if this.lang == AppLang::Arabic {
                        ("English", "التبديل إلى اللغة الإنجليزية (English)")
                    } else {
                        ("العربية", "Switch to Arabic (العربية)")
                    };
                    if a11y::accessible_button(ui, lang_btn_label, lang_btn_raw).clicked() {
                        let next = match this.lang {
                            AppLang::Arabic => AppLang::English,
                            AppLang::English => AppLang::Arabic,
                        };
                        this.set_lang(next);
                        save_lang_pref(next);
                    }

                    // Theme selector
                    let theme_name = raw_text(this.lang, "سمة التطبيق", "Application Theme");
                    let theme_resp = egui::ComboBox::from_id_salt("theme_selector")
                        .selected_text(match this.theme {
                            AppTheme::DarkObsidian => "Dark Obsidian",
                            AppTheme::MidnightOled => "Midnight OLED",
                            AppTheme::CyberNeon => "Cyber Neon",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut this.theme,
                                AppTheme::DarkObsidian,
                                "Dark Obsidian",
                            );
                            ui.selectable_value(
                                &mut this.theme,
                                AppTheme::MidnightOled,
                                "Midnight OLED",
                            );
                            ui.selectable_value(&mut this.theme, AppTheme::CyberNeon, "Cyber Neon");
                        });
                    a11y::set_accessible_name(ui.ctx(), theme_resp.response.id, theme_name);

                    // Admin / Privilege Indicator
                    if this.is_admin {
                        let (badge, badge_raw) = tr_pair(
                            this.lang,
                            "🛡️ كامل الصلاحيات (مسؤول)",
                            "🛡️ Administrator",
                        );
                        a11y::accessible_colored_label(
                            ui,
                            egui::Color32::from_rgb(16, 185, 129),
                            badge,
                            badge_raw,
                        );
                    } else {
                        let (badge, badge_raw) =
                            tr_pair(this.lang, "⚠️ قراءة فقط", "⚠️ Read Only");
                        a11y::accessible_colored_label(
                            ui,
                            egui::Color32::from_rgb(239, 68, 68),
                            badge,
                            badge_raw,
                        );

                        let (elevate_btn, elevate_btn_raw) =
                            tr_pair(this.lang, "🛡️ الترقية لمسؤول", "🛡️ Run as Admin");
                        if a11y::accessible_button(
                            ui,
                            egui::RichText::new(elevate_btn)
                                .color(egui::Color32::from_rgb(245, 158, 11)),
                            elevate_btn_raw,
                        )
                        .clicked()
                        {
                            this.relaunch_as_admin();
                        }
                    }
                };

                if ui.available_width() < 920.0 {
                    a11y::accessible_heading(ui, header_title, header_title_raw);
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        render_header_controls(ui, self);
                    });
                } else {
                    split_header_row(
                        ui,
                        "top_header_row",
                        |ui| {
                            a11y::accessible_heading(ui, header_title, header_title_raw);
                        },
                        |ui| {
                            render_header_controls(ui, self);
                        },
                    );
                }

                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);

                // Telemetry & Quick Presets Bar
                let total_ram_gb = self.system.total_memory() as f32 / (1024.0 * 1024.0 * 1024.0);
                let used_ram_gb = self.system.used_memory() as f32 / (1024.0 * 1024.0 * 1024.0);
                let ram_percent = if total_ram_gb > 0.0 {
                    (used_ram_gb / total_ram_gb) * 100.0
                } else {
                    0.0
                };
                let cpu_usage = self.system.global_cpu_usage();

                let (ram_str, ram_raw) = tr_pair_lazy(
                    self.lang,
                    || {
                        format!(
                            "🧠 الذاكرة: {:.1} / {:.1} جيجابايت ({:.0}%)",
                            used_ram_gb, total_ram_gb, ram_percent
                        )
                    },
                    || {
                        format!(
                            "🧠 RAM: {:.1} / {:.1} GB ({:.0}%)",
                            used_ram_gb, total_ram_gb, ram_percent
                        )
                    },
                );
                let (cpu_str, cpu_raw) = tr_pair_lazy(
                    self.lang,
                    || format!("⚡ المعالج: {:.1}%", cpu_usage),
                    || format!("⚡ CPU: {:.1}%", cpu_usage),
                );
                let count = self.selected_keys.len();
                let (count_str, count_raw) = tr_pair_lazy(
                    self.lang,
                    || format!("📦 المحدد: {} خيار", count),
                    || format!("📦 Selected: {} tweaks", count),
                );

                let render_telemetry = |ui: &mut egui::Ui| {
                    a11y::accessible_label(ui, &ram_str, &ram_raw);
                    ui.label(" | ");
                    a11y::accessible_label(ui, &cpu_str, &cpu_raw);
                    ui.label(" | ");
                    a11y::accessible_label(ui, &count_str, &count_raw);
                };

                let render_presets = |ui: &mut egui::Ui, this: &mut Self| {
                    let presets = presets_map();
                    for name in [
                        "Max",
                        "Privacy",
                        "Performance",
                        "Gaming",
                        "Balanced",
                        "Safe",
                    ] {
                        if let Some(p) = presets.get(name) {
                            let (label, label_raw) = if this.lang == AppLang::Arabic {
                                (shape_arabic(&p.name_ar), p.name_ar.as_str())
                            } else {
                                (p.name_en.clone(), p.name_en.as_str())
                            };
                            if a11y::accessible_button(ui, &label, label_raw).clicked() {
                                this.selected_keys = p.keys.iter().cloned().collect();
                                this.set_status(
                                    format!("تم اختيار تجهيز: {}", p.name_ar),
                                    format!("Selected preset: {}", p.name_en),
                                    false,
                                );
                            }
                        }
                    }
                };

                if ui.available_width() < 860.0 {
                    ui.horizontal_wrapped(render_telemetry);
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| render_presets(ui, self));
                } else {
                    split_header_row(
                        ui,
                        "telemetry_presets_row",
                        render_telemetry,
                        |ui| render_presets(ui, self),
                    );
                }

                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);

                // Hardware Architecture & Auto-Tuning Banner
                ui.horizontal_wrapped(|ui| {
                    let (hw_label, hw_raw) = tr_pair_lazy(
                        self.lang,
                        || format!("🖥️ العتاد: {}", self.cpu_banner),
                        || format!("🖥️ CPU: {}", self.cpu_banner),
                    );
                    a11y::accessible_colored_label(
                        ui,
                        egui::Color32::from_rgb(56, 189, 248),
                        hw_label,
                        hw_raw,
                    );

                    ui.label(" | ");

                    // One-click Auto-Tune Preset Recommendation
                    let (rec_btn_text, rec_btn_raw) = tr_pair_lazy(
                        self.lang,
                        || {
                            format!(
                                "⚡ التجهيز الموصى به: {} (تطبيق سريع)",
                                self.recommendation.name_ar
                            )
                        },
                        || {
                            format!(
                                "⚡ Recommended Preset: {} (Auto-Select)",
                                self.recommendation.name_en
                            )
                        },
                    );

                    if a11y::accessible_button(
                        ui,
                        egui::RichText::new(rec_btn_text)
                            .color(egui::Color32::from_rgb(16, 185, 129))
                            .strong(),
                        rec_btn_raw,
                    )
                    .clicked()
                    {
                        let presets = presets_map();
                        if let Some(p) = presets.get(&self.recommendation.preset_id) {
                            self.selected_keys = p.keys.iter().cloned().collect();
                            self.set_status(
                                format!("تم اختيار التجهيز الموصى به: {}", p.name_ar),
                                format!("Selected recommended preset: {}", p.name_en),
                                false,
                            );
                        }
                    }
                });
                ui.add_space(6.0);
            });
        });

        // ---------------- BOTTOM PANEL: Action Bar & Live Status ----------------
        egui::TopBottomPanel::bottom("bottom_actions").show(ctx, |ui| {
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
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        // Apply Button
                        let sel_len = self.selected_keys.len();
                        let (apply_label, apply_raw) = tr_pair_lazy(
                            self.lang,
                            || format!("🚀 تطبيق التعديلات المختارة ({})", sel_len),
                            || format!("🚀 Apply Selected ({})", sel_len),
                        );
                        let can_apply =
                            self.is_admin && !self.selected_keys.is_empty() && !self.is_busy;
                        let apply_btn =
                            a11y::accessible_enabled_button(ui, can_apply, apply_label, apply_raw);
                        if apply_btn.clicked() {
                            self.apply_selected(ctx);
                        }

                        // If not admin, show prominent Run as Admin button right next to Apply
                        if !self.is_admin {
                            let (elevate_label, elevate_raw) = tr_pair(
                                self.lang,
                                "🛡️ تشغيل كمسؤول لتطبيق التعديلات",
                                "🛡️ Run as Admin to Apply",
                            );
                            if a11y::accessible_button(
                                ui,
                                egui::RichText::new(elevate_label)
                                    .color(egui::Color32::from_rgb(245, 158, 11)),
                                elevate_raw,
                            )
                            .clicked()
                            {
                                self.relaunch_as_admin();
                            }
                        }

                        // Plan Preview Button
                        let (plan_label, plan_raw) =
                            tr_pair(self.lang, "📋 معاينة الخطة", "📋 Preview Plan");
                        if a11y::accessible_button(ui, plan_label, plan_raw).clicked() {
                            self.preview_plan();
                        }

                        // Rollback / Restore Button
                        let (rollback_label, rollback_raw) = tr_pair(
                            self.lang,
                            "⏮️ استرجاع الإعدادات (Rollback)",
                            "⏮️ Restore Defaults (Rollback)",
                        );
                        let restore_btn = a11y::accessible_enabled_button(
                            ui,
                            self.is_admin && !self.is_busy,
                            rollback_label,
                            rollback_raw,
                        );
                        if restore_btn.clicked() {
                            self.restore_defaults(ctx);
                        }

                        // Quick Flush RAM
                        let (flush_label, flush_raw) =
                            tr_pair(self.lang, "🧹 تفريغ الرام (Flush RAM)", "🧹 Flush RAM");
                        if a11y::accessible_enabled_button(
                            ui,
                            !self.is_busy,
                            flush_label,
                            flush_raw,
                        )
                        .clicked()
                        {
                            let trimmed = trim_all_background_working_sets();
                            let (ws, _priv_b) = get_current_process_memory_mb();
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

                        // Quick Disk Health
                        let (disk_label, disk_raw) =
                            tr_pair(self.lang, "💾 صحة القرص (Disk Health)", "💾 Disk Health");
                        if a11y::accessible_enabled_button(ui, !self.is_busy, disk_label, disk_raw)
                            .clicked()
                        {
                            self.start_disk_health_check(ctx);
                        }

                        // Quick HTML Report
                        let (html_label, html_raw) =
                            tr_pair(self.lang, "📊 تقرير HTML", "📊 HTML Report");
                        if a11y::accessible_enabled_button(ui, !self.is_busy, html_label, html_raw)
                            .clicked()
                        {
                            self.start_report_export(ctx, true);
                        }

                        // Quick Text Report
                        let (txt_label, txt_raw) =
                            tr_pair(self.lang, "📄 تقرير نصي", "📄 Text Report");
                        if a11y::accessible_enabled_button(ui, !self.is_busy, txt_label, txt_raw)
                            .clicked()
                        {
                            self.start_report_export(ctx, false);
                        }
                    });

                    ui.add_space(4.0);

                    // Dedicated full-width Status Message Strip — shaped ONCE here from raw unshaped `status_message`
                    let color = if self.status_is_error {
                        egui::Color32::from_rgb(239, 68, 68)
                    } else {
                        egui::Color32::from_rgb(16, 185, 129)
                    };
                    let status_max_chars = ((ui.available_width() - 16.0) / 8.0).max(32.0) as usize;
                    let shaped_status =
                        shape_arabic_wrapped(&self.status_message, status_max_chars);
                    a11y::accessible_status_region(
                        ui,
                        "a11y_status_region",
                        &mut self.status_a11y,
                        &self.status_message,
                        shaped_status,
                        self.status_is_error,
                        self.is_busy,
                        color,
                    );
                    ui.add_space(6.0);
                },
            );
        });

        // ---------------- LEFT SIDEBAR: 12 Category Tabs ----------------
        egui::SidePanel::left("tabs_panel")
            .resizable(true)
            .default_width(235.0)
            .width_range(180.0..=360.0)
            .show(ctx, |ui| {
                let nav_name = raw_text(self.lang, "التنقل بين الفئات", "Category Navigation");
                let tablist_name = raw_text(self.lang, "قائمة فئات التعديلات", "Tweak Categories");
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

                                egui::ScrollArea::vertical()
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        let mut tab_ids = [egui::Id::NULL; ActiveTab::ALL.len()];
                                        let mut tab_rects =
                                            [egui::Rect::NOTHING; ActiveTab::ALL.len()];
                                        let mut focused_tab_idx: Option<usize> = None;

                                        for (idx, tab) in ActiveTab::ALL.iter().copied().enumerate()
                                        {
                                            let is_active = self.active_tab == tab;
                                            let raw_title = tab.title(self.lang);

                                            // Show selected count badge for category
                                            let tab_keys = tab.keys();
                                            let selected_in_tab = tab_keys
                                                .iter()
                                                .filter(|k| self.selected_keys.contains(**k))
                                                .count();

                                            let logical_label =
                                                if !tab_keys.is_empty() && selected_in_tab > 0 {
                                                    format!("{} ({})", raw_title, selected_in_tab)
                                                } else {
                                                    raw_title.to_string()
                                                };
                                            let visual_label = if self.lang == AppLang::Arabic {
                                                shape_arabic(&logical_label)
                                            } else {
                                                logical_label.clone()
                                            };

                                            let resp = a11y::accessible_tab(
                                                ui,
                                                is_active,
                                                visual_label,
                                                logical_label,
                                            );
                                            tab_ids[idx] = resp.id;
                                            tab_rects[idx] = resp.rect;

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
                                                self.active_tab = tab;
                                                self.search_query.clear();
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
                                                    input.consume_key(egui::Modifiers::NONE, key)
                                                })
                                            });

                                            if let Some(next_idx) = nav_key.and_then(|key| {
                                                ActiveTab::navigate_index(focused_idx, key)
                                            }) {
                                                self.active_tab = ActiveTab::ALL[next_idx];
                                                self.search_query.clear();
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

        // ---------------- CENTRAL PANEL: Search & Tweak Cards ----------------
        egui::CentralPanel::default().show(ctx, |ui| {
            let main_name = raw_text(self.lang, "المحتوى الرئيسي والتعديلات", "Main Tweak Content");
            a11y::landmark_region(ui, "a11y_landmark_main", Role::Main, main_name, |ui| {
                // Top Toolbar: Search Bar + Select All / Deselect All
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let (search_hint, search_hint_raw) =
                        tr_pair(self.lang, "🔍 ابحث في التعديلات...", "🔍 Search tweaks...");
                    let search_resp = ui.add(
                        egui::TextEdit::singleline(&mut self.search_query)
                            .hint_text(search_hint)
                            .desired_width(220.0),
                    );
                    a11y::set_accessible_name(ui.ctx(), search_resp.id, search_hint_raw);

                    if !self.search_query.is_empty() {
                        let clear_name = raw_text(self.lang, "مسح البحث", "Clear search");
                        if a11y::accessible_button(ui, "✖", clear_name).clicked() {
                            self.search_query.clear();
                        }
                    }

                    if self.active_tab != ActiveTab::Restore && self.search_query.is_empty() {
                        let tab_keys = self.active_tab.keys();

                        let (sel_all_text, sel_all_raw) =
                            tr_pair(self.lang, "تحديد الكل", "Select All");
                        if a11y::accessible_button(ui, sel_all_text, sel_all_raw).clicked() {
                            self.select_all_in_tab(self.active_tab);
                        }

                        let (desel_all_text, desel_all_raw) =
                            tr_pair(self.lang, "إلغاء التحديد", "Deselect All");
                        if a11y::accessible_button(ui, desel_all_text, desel_all_raw).clicked() {
                            for k in tab_keys {
                                self.selected_keys.remove(*k);
                            }
                        }

                        let selected_in_tab = tab_keys
                            .iter()
                            .filter(|k| self.selected_keys.contains(**k))
                            .count();
                        let tab_len = tab_keys.len();
                        let (stats_badge, stats_raw) = tr_pair_lazy(
                            self.lang,
                            || format!("({} من {} خيار)", selected_in_tab, tab_len),
                            || format!("({} of {} tweaks)", selected_in_tab, tab_len),
                        );
                        a11y::accessible_colored_label(
                            ui,
                            egui::Color32::from_rgb(148, 163, 184),
                            stats_badge,
                            stats_raw,
                        );
                    }
                });

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);

                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.render_content(ui);
                });
            });
        });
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
    fn render_content(&mut self, ui: &mut egui::Ui) {
        let catalog = catalog_slice();

        // 1. Search Mode: display matching tweaks across all categories
        if !self.search_query.trim().is_empty() {
            let query = self.search_query.trim().to_lowercase();
            let matches: Vec<_> = catalog
                .iter()
                .filter(|t| {
                    t.key.to_lowercase().contains(&query)
                        || t.name_en.to_lowercase().contains(&query)
                        || t.name_ar.contains(&query)
                })
                .collect();

            if matches.is_empty() {
                let (no_results, no_results_raw) = tr_pair(
                    self.lang,
                    "لم يتم العثور على أي تعديل يطابق بحثك.",
                    "No tweaks matching your search.",
                );
                a11y::accessible_label(ui, no_results, no_results_raw);
                return;
            }

            for def in matches {
                self.render_tweak_card(ui, def);
            }
            return;
        }

        // 2. Snapshots & Rollback Tab
        if self.active_tab == ActiveTab::Restore {
            self.render_snapshots_view(ui);
            return;
        }

        // 3. Category interactive widgets
        match self.active_tab {
            ActiveTab::Security => {
                self.render_anticheat_widget(ui);
            }
            ActiveTab::Gaming => {
                self.render_anticheat_widget(ui);
                self.render_auto_boost_daemon_widget(ui);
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

        // 4. Normal Category Tab Mode
        let target_keys = self.active_tab.keys();
        for key in target_keys {
            if let Some(def) = find_tweak(key) {
                self.render_tweak_card(ui, def);
            }
        }
    }

    fn render_anticheat_widget(&mut self, ui: &mut egui::Ui) {
        if self.anticheat_report.is_none() && !self.anticheat_probing {
            self.start_anticheat_audit(ui.ctx(), false);
        }
        let lang = self.lang;
        let can_audit = !self.is_busy && !self.anticheat_probing;
        let mut refresh_clicked = false;

        let Some(report) = self.anticheat_report.as_ref() else {
            egui::Frame::group(ui.style())
                .rounding(egui::Rounding::same(8.0))
                .fill(egui::Color32::from_rgb(18, 24, 38))
                .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                .show(ui, |ui| {
                    let (title, title_raw) = tr_pair(
                        lang,
                        "🛡️ فحص توافق مكافحة الغش (Anti-Cheat Compliance)",
                        "🛡️ Anti-Cheat Compliance Audit",
                    );
                    a11y::accessible_strong(ui, title, title_raw);
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        let (loading, loading_raw) = tr_pair(
                            lang,
                            "جارٍ فحص حالة الإقلاع الآمن ومكافحة الغش في الخلفية...",
                            "Scanning SecureBoot and Anti-Cheat compliance in background...",
                        );
                        a11y::accessible_colored_label(
                            ui,
                            egui::Color32::from_rgb(148, 163, 184),
                            loading,
                            loading_raw,
                        );
                    });
                });
            ui.add_space(8.0);
            return;
        };
        let timer = self.timer_info.as_ref();

        egui::Frame::group(ui.style())
            .rounding(egui::Rounding::same(8.0))
            .fill(egui::Color32::from_rgb(18, 24, 38))
            .inner_margin(egui::Margin::symmetric(12.0, 10.0))
            .show(ui, |ui| {
                let outer_max_chars = ((ui.available_width() - 12.0) / 8.0).max(32.0) as usize;
                let (title, title_raw) = tr_pair(
                    lang,
                    "🛡️ فحص توافق مكافحة الغش (Anti-Cheat Compliance)",
                    "🛡️ Anti-Cheat Compliance Audit",
                );
                let score_color = if report.is_fully_compliant {
                    egui::Color32::from_rgb(16, 185, 129)
                } else if report.is_safe_to_play {
                    egui::Color32::from_rgb(245, 158, 11)
                } else {
                    egui::Color32::from_rgb(239, 68, 68)
                };
                let (status_badge, status_badge_raw) = if report.is_fully_compliant {
                    tr_pair(lang, "[PASS - آمن للعب]", "[PASS - SAFE]")
                } else if report.is_safe_to_play {
                    tr_pair(lang, "[WARN - آمن مع توصيات]", "[WARN - SAFE]")
                } else {
                    tr_pair(lang, "[FAIL - تعارض حرج]", "[FAIL - CRITICAL]")
                };
                let score = report.compliance_score;
                let (score_label, score_raw) = tr_pair_lazy(
                    lang,
                    || format!("النتيجة: {}/100", score),
                    || format!("Score: {}/100", score),
                );
                let (btn_text, btn_raw) =
                    tr_pair(lang, "🔄 فحص التوافق الآن", "🔄 Run Audit");

                if ui.available_width() < 640.0 {
                    a11y::accessible_strong(ui, title, title_raw);
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        a11y::accessible_colored_label(
                            ui,
                            score_color,
                            egui::RichText::new(&score_label).strong(),
                            &score_raw,
                        );
                        a11y::accessible_colored_label(
                            ui,
                            score_color,
                            egui::RichText::new(&status_badge).strong(),
                            status_badge_raw,
                        );
                        if a11y::accessible_enabled_button(
                            ui,
                            can_audit,
                            egui::RichText::new(&btn_text)
                                .color(egui::Color32::from_rgb(56, 189, 248)),
                            btn_raw,
                        )
                        .clicked()
                        {
                            refresh_clicked = true;
                        }
                    });
                } else {
                    split_header_row(
                        ui,
                        "anticheat_header_row",
                        |ui| {
                            a11y::accessible_strong(ui, title, title_raw);
                        },
                        |ui| {
                            a11y::accessible_colored_label(
                                ui,
                                score_color,
                                egui::RichText::new(&score_label).strong(),
                                &score_raw,
                            );
                            a11y::accessible_colored_label(
                                ui,
                                score_color,
                                egui::RichText::new(&status_badge).strong(),
                                status_badge_raw,
                            );
                            if a11y::accessible_enabled_button(
                                ui,
                                can_audit,
                                egui::RichText::new(&btn_text)
                                    .color(egui::Color32::from_rgb(56, 189, 248)),
                                btn_raw,
                            )
                            .clicked()
                            {
                                refresh_clicked = true;
                            }
                        },
                    );
                }

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if let Some(t) = timer {
                        let timer_color = if t.is_high_resolution {
                            egui::Color32::from_rgb(16, 185, 129)
                        } else {
                            egui::Color32::from_rgb(148, 163, 184)
                        };
                        let (timer_str, timer_raw) = tr_pair_lazy(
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
                        a11y::accessible_colored_label(
                            ui,
                            timer_color,
                            egui::RichText::new(timer_str).small(),
                            timer_raw,
                        );
                        ui.label(" | ");
                    }

                    let (engines_str, engines_raw) = tr_pair(
                        lang,
                        "الأنظمة المدعومة: Vanguard • EAC • BattlEye • Ricochet",
                        "Targets: Vanguard • EAC • BattlEye • Ricochet",
                    );
                    a11y::accessible_label(
                        ui,
                        egui::RichText::new(engines_str)
                            .small()
                            .color(egui::Color32::from_rgb(148, 163, 184)),
                        engines_raw,
                    );
                });

                ui.add_space(6.0);
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(13, 17, 23))
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                    .show(ui, |ui| {
                        let inner_max_chars =
                            ((ui.available_width() - 12.0) / 8.0).max(30.0) as usize;
                        for (idx, item) in report.checks.iter().enumerate() {
                            if idx > 0 {
                                ui.add_space(4.0);
                                ui.separator();
                                ui.add_space(4.0);
                            }

                            let (badge_str, badge_color) = match item.status {
                                ComplianceStatus::Compliant => {
                                    ("[PASS]", egui::Color32::from_rgb(16, 185, 129))
                                }
                                ComplianceStatus::Warning => {
                                    ("[WARN]", egui::Color32::from_rgb(245, 158, 11))
                                }
                                ComplianceStatus::NonCompliant => {
                                    ("[FAIL]", egui::Color32::from_rgb(239, 68, 68))
                                }
                                ComplianceStatus::Unknown => {
                                    ("[UNKN]", egui::Color32::from_rgb(156, 163, 175))
                                }
                            };

                            let (check_title, check_title_raw) = match item.id.as_str() {
                                "secure_boot" => {
                                    tr_pair(lang, "الإقلاع الآمن (SecureBoot)", "UEFI SecureBoot")
                                }
                                "testsigning" => tr_pair(
                                    lang,
                                    "وضع توقيع الاختبار (Testsigning)",
                                    "Testsigning Mode",
                                ),
                                "dse_integrity" => tr_pair(
                                    lang,
                                    "فرض توقيع التعريفات (DSE)",
                                    "Driver Signature Enforcement (DSE)",
                                ),
                                "kernel_dma" => tr_pair(
                                    lang,
                                    "حماية الذاكرة المباشرة (Kernel DMA)",
                                    "Kernel DMA Protection",
                                ),
                                "core_isolation_hvci" => tr_pair(
                                    lang,
                                    "عزل النواة (HVCI / VBS)",
                                    "Hypervisor-Protected Code Integrity (HVCI)",
                                ),
                                _ => (shape_arabic(&item.name), item.name.as_str()),
                            };

                            if ui.available_width() < 580.0 {
                                ui.horizontal_wrapped(|ui| {
                                    ui.colored_label(
                                        badge_color,
                                        egui::RichText::new(badge_str).monospace().strong(),
                                    );
                                    a11y::accessible_strong(ui, check_title, check_title_raw)
                                        .on_hover_text(&item.requirement);
                                });
                                ui.colored_label(
                                    badge_color,
                                    egui::RichText::new(&item.current_value).small().monospace(),
                                );
                            } else {
                                ui.horizontal(|ui| {
                                    ui.colored_label(
                                        badge_color,
                                        egui::RichText::new(badge_str).monospace().strong(),
                                    );
                                    a11y::accessible_strong(ui, check_title, check_title_raw)
                                        .on_hover_text(&item.requirement);

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.colored_label(
                                                badge_color,
                                                egui::RichText::new(&item.current_value)
                                                    .small()
                                                    .monospace(),
                                            );
                                        },
                                    );
                                });
                            }

                            let (details, details_raw) = tr_pair_wrapped(
                                lang,
                                &item.details_ar,
                                &item.details_en,
                                inner_max_chars,
                            );
                            a11y::accessible_wrapped_label(
                                ui,
                                egui::RichText::new(details)
                                    .small()
                                    .color(egui::Color32::from_rgb(148, 163, 184)),
                                details_raw,
                            );
                        }
                    });

                ui.add_space(6.0);
                let summary_color = if report.is_fully_compliant {
                    egui::Color32::from_rgb(16, 185, 129)
                } else if report.is_safe_to_play {
                    egui::Color32::from_rgb(245, 158, 11)
                } else {
                    egui::Color32::from_rgb(239, 68, 68)
                };
                let (summary, summary_raw) = tr_pair_wrapped(
                    lang,
                    &report.summary_ar,
                    &report.summary_en,
                    outer_max_chars,
                );
                a11y::accessible_wrapped_label(
                    ui,
                    egui::RichText::new(summary).small().color(summary_color),
                    summary_raw,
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
        let mut toggle_clicked = false;

        egui::Frame::group(ui.style())
            .rounding(egui::Rounding::same(8.0))
            .fill(egui::Color32::from_rgb(18, 24, 38))
            .inner_margin(egui::Margin::symmetric(12.0, 10.0))
            .show(ui, |ui| {
                let outer_max_chars = ((ui.available_width() - 12.0) / 8.0).max(32.0) as usize;
                let (title, title_raw) = tr_pair(
                    self.lang,
                    "⚡ محسن الألعاب التلقائي بالخلفية (Auto-Boost Daemon)",
                    "⚡ Auto-Boost Background Optimizer",
                );
                let ((btn_label, btn_raw), btn_color) = if is_stopping {
                    (
                        tr_pair(self.lang, "⏳ جارٍ الإيقاف...", "⏳ Stopping..."),
                        egui::Color32::from_rgb(245, 158, 11),
                    )
                } else if is_running {
                    (
                        tr_pair(self.lang, "⏹ إيقاف واستعادة الحالة", "⏹ Stop & Restore"),
                        egui::Color32::from_rgb(239, 68, 68),
                    )
                } else {
                    (
                        tr_pair(self.lang, "▶ تشغيل المحسّن التلقائي", "▶ Start Auto-Boost"),
                        egui::Color32::from_rgb(16, 185, 129),
                    )
                };
                let ((state_badge, state_raw), state_color) = if is_running {
                    (
                        tr_pair(self.lang, "[RUNNING - نشط]", "[RUNNING]"),
                        egui::Color32::from_rgb(16, 185, 129),
                    )
                } else {
                    (
                        tr_pair(self.lang, "[STOPPED - متوقف]", "[STOPPED]"),
                        egui::Color32::from_rgb(148, 163, 184),
                    )
                };

                if ui.available_width() < 640.0 {
                    a11y::accessible_strong(ui, title, title_raw);
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        a11y::accessible_colored_label(
                            ui,
                            state_color,
                            egui::RichText::new(&state_badge).monospace().strong(),
                            state_raw,
                        );
                        if a11y::accessible_enabled_button(
                            ui,
                            !is_stopping,
                            egui::RichText::new(&btn_label).color(btn_color).strong(),
                            btn_raw,
                        )
                        .clicked()
                        {
                            toggle_clicked = true;
                        }
                    });
                } else {
                    split_header_row(
                        ui,
                        "auto_boost_header_row",
                        |ui| {
                            a11y::accessible_strong(ui, title, title_raw);
                        },
                        |ui| {
                            a11y::accessible_colored_label(
                                ui,
                                state_color,
                                egui::RichText::new(&state_badge).monospace().strong(),
                                state_raw,
                            );
                            if a11y::accessible_enabled_button(
                                ui,
                                !is_stopping,
                                egui::RichText::new(&btn_label).color(btn_color).strong(),
                                btn_raw,
                            )
                            .clicked()
                            {
                                toggle_clicked = true;
                            }
                        },
                    );
                }

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let (ram_text, ram_raw) = tr_pair_lazy(
                        self.lang,
                        || format!("🧠 الذاكرة: {:.1} MB WS | {:.1} MB Private", ws_mb, priv_mb),
                        || {
                            format!(
                                "🧠 RAM Footprint: {:.1} MB WS | {:.1} MB Private",
                                ws_mb, priv_mb
                            )
                        },
                    );
                    a11y::accessible_label(ui, egui::RichText::new(ram_text).small(), ram_raw);
                    ui.label(" | ");

                    let (games_text, games_raw) = tr_pair_lazy(
                        self.lang,
                        || format!("🎮 ألعاب مراقبة: {}", monitored_count),
                        || format!("🎮 Monitored: {} titles", monitored_count),
                    );
                    a11y::accessible_label(ui, egui::RichText::new(games_text).small(), games_raw);
                    ui.label(" | ");

                    let timer_res_ms = self.daemon.config.timer_resolution_ms;
                    let ((timer_text, timer_raw), timer_color) = if snap.timer_locked {
                        (
                            tr_pair_lazy(
                                self.lang,
                                || format!("⏱️ المؤقت: {:.2}ms (مثبت)", timer_res_ms),
                                || format!("⏱️ Timer: {:.2}ms (LOCKED)", timer_res_ms),
                            ),
                            egui::Color32::from_rgb(16, 185, 129),
                        )
                    } else {
                        let (vis, raw) =
                            tr_pair(self.lang, "⏱️ المؤقت: افتراضي", "⏱️ Timer: Default");
                        ((vis, raw.to_string()), egui::Color32::from_rgb(148, 163, 184))
                    };
                    a11y::accessible_colored_label(
                        ui,
                        timer_color,
                        egui::RichText::new(timer_text).small(),
                        timer_raw,
                    );
                    ui.label(" | ");

                    let cycles = snap.cycles_completed;
                    let (cycles_text, cycles_raw) = tr_pair_lazy(
                        self.lang,
                        || format!("🔄 الدورات: {}", cycles),
                        || format!("🔄 Cycles: {}", cycles),
                    );
                    a11y::accessible_label(
                        ui,
                        egui::RichText::new(cycles_text)
                            .small()
                            .color(egui::Color32::from_rgb(148, 163, 184)),
                        cycles_raw,
                    );
                });

                ui.add_space(4.0);
                ui.add_enabled_ui(!is_running && !is_stopping, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let (prio_label, prio_raw) = tr_pair(
                            self.lang,
                            "رفع أولوية اللعبة (High)",
                            "Boost Game Priority (High)",
                        );
                        a11y::accessible_checkbox(
                            ui,
                            &mut self.daemon.config.boost_priority,
                            true,
                            prio_label,
                            prio_raw,
                            None,
                        );

                        let (trim_label, trim_raw) =
                            tr_pair(self.lang, "تحرير ذاكرة الخلفية", "Trim Background RAM");
                        a11y::accessible_checkbox(
                            ui,
                            &mut self.daemon.config.trim_working_sets,
                            true,
                            trim_label,
                            trim_raw,
                            None,
                        );

                        let (timer_label, timer_raw) =
                            tr_pair(self.lang, "تثبيت المؤقت (0.5ms)", "Lock 0.5ms Timer");
                        a11y::accessible_checkbox(
                            ui,
                            &mut self.daemon.config.lock_timer_resolution,
                            true,
                            timer_label,
                            timer_raw,
                            None,
                        );
                    });
                });

                if !snap.active_games.is_empty() {
                    ui.add_space(4.0);
                    let active_list = snap.active_games.join(", ");
                    ui.horizontal_wrapped(|ui| {
                        let (prefix, prefix_raw) = tr_pair(
                            self.lang,
                            "🚀 ألعاب معززة حالياً:",
                            "🚀 Active Boosted Games:",
                        );
                        a11y::accessible_colored_label(
                            ui,
                            egui::Color32::from_rgb(16, 185, 129),
                            egui::RichText::new(prefix).small().strong(),
                            prefix_raw,
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(active_list)
                                    .small()
                                    .monospace()
                                    .color(egui::Color32::from_rgb(16, 185, 129)),
                            )
                            .wrap(),
                        );
                    });
                }

                if let (Some(ar_ev), Some(en_ev)) = (&snap.last_event_ar, &snap.last_event_en) {
                    ui.add_space(4.0);
                    let (ev_text, ev_raw) =
                        tr_pair_wrapped(self.lang, ar_ev, en_ev, outer_max_chars);
                    a11y::accessible_wrapped_label(
                        ui,
                        egui::RichText::new(ev_text)
                            .small()
                            .color(egui::Color32::from_rgb(148, 163, 184)),
                        ev_raw,
                    );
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
        let lang = self.lang;

        egui::Frame::group(ui.style())
            .rounding(egui::Rounding::same(8.0))
            .fill(egui::Color32::from_rgb(18, 24, 38))
            .inner_margin(egui::Margin::symmetric(12.0, 10.0))
            .show(ui, |ui| {
                let outer_max_chars = ((ui.available_width() - 12.0) / 8.0).max(32.0) as usize;
                let (title, title_raw) = tr_pair(
                    lang,
                    "⚡ فحص استجابة النظام وتأخير النواة (DPC Latency Monitor)",
                    "⚡ System Responsiveness & DPC Latency Monitor",
                );
                let (btn_text, btn_raw) = tr_pair(lang, "⚡ بدء القياس الآن", "⚡ Run Test Now");

                if ui.available_width() < 600.0 {
                    a11y::accessible_strong(ui, title, title_raw);
                    ui.add_space(4.0);
                    if a11y::accessible_enabled_button(
                        ui,
                        can_run,
                        egui::RichText::new(btn_text)
                            .color(egui::Color32::from_rgb(56, 189, 248)),
                        btn_raw,
                    )
                    .clicked()
                    {
                        run_clicked = true;
                    }
                } else {
                    split_header_row(
                        ui,
                        "dpc_latency_header_row",
                        |ui| {
                            a11y::accessible_strong(ui, title, title_raw);
                        },
                        |ui| {
                            if a11y::accessible_enabled_button(
                                ui,
                                can_run,
                                egui::RichText::new(btn_text)
                                    .color(egui::Color32::from_rgb(56, 189, 248)),
                                btn_raw,
                            )
                            .clicked()
                            {
                                run_clicked = true;
                            }
                        },
                    );
                }

                if let Some(report) = &self.dpc_report {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let score_color = if report.responsiveness_score >= 85 {
                            egui::Color32::from_rgb(16, 185, 129)
                        } else if report.responsiveness_score >= 65 {
                            egui::Color32::from_rgb(245, 158, 11)
                        } else {
                            egui::Color32::from_rgb(239, 68, 68)
                        };

                        let (score_text, score_raw) = tr_pair_lazy(
                            lang,
                            || {
                                format!(
                                    "التقييم: {}/100 ({:?})",
                                    report.responsiveness_score, report.rating
                                )
                            },
                            || {
                                format!(
                                    "Score: {}/100 ({:?})",
                                    report.responsiveness_score, report.rating
                                )
                            },
                        );
                        a11y::accessible_colored_label(ui, score_color, score_text, score_raw);

                        ui.label(" | ");

                        let max_text = format!("Max Spike: {:.1} µs", report.max_latency_us);
                        ui.label(max_text);

                        ui.label(" | ");

                        let avg_text = format!("Avg: {:.1} µs", report.avg_latency_us);
                        ui.label(avg_text);
                    });

                    let (msg, msg_raw) = tr_pair_wrapped(
                        lang,
                        &report.message_ar,
                        &report.message_en,
                        outer_max_chars,
                    );
                    a11y::accessible_wrapped_label(
                        ui,
                        egui::RichText::new(msg)
                            .small()
                            .color(egui::Color32::from_rgb(148, 163, 184)),
                        msg_raw,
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
        let lang = self.lang;

        egui::Frame::group(ui.style())
            .rounding(egui::Rounding::same(8.0))
            .fill(egui::Color32::from_rgb(18, 24, 38))
            .inner_margin(egui::Margin::symmetric(12.0, 10.0))
            .show(ui, |ui| {
                let (title, title_raw) = tr_pair(
                    lang,
                    "🌐 اختبار سرعة استجابة سيرفرات DNS (DNS Latency Benchmark)",
                    "🌐 DNS Latency & Ping Benchmark",
                );
                let (btn_text, btn_raw) =
                    tr_pair(lang, "🌐 فحص واختيار الأسرع", "🌐 Benchmark All DNS");

                if ui.available_width() < 620.0 {
                    a11y::accessible_strong(ui, title, title_raw);
                    ui.add_space(4.0);
                    if a11y::accessible_enabled_button(
                        ui,
                        can_bench,
                        egui::RichText::new(btn_text)
                            .color(egui::Color32::from_rgb(56, 189, 248)),
                        btn_raw,
                    )
                    .clicked()
                    {
                        bench_clicked = true;
                    }
                } else {
                    split_header_row(
                        ui,
                        "dns_bench_header_row",
                        |ui| {
                            a11y::accessible_strong(ui, title, title_raw);
                        },
                        |ui| {
                            if a11y::accessible_enabled_button(
                                ui,
                                can_bench,
                                egui::RichText::new(btn_text)
                                    .color(egui::Color32::from_rgb(56, 189, 248)),
                                btn_raw,
                            )
                            .clicked()
                            {
                                bench_clicked = true;
                            }
                        },
                    );
                }

                if let Some(bench) = &self.dns_benchmarks {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for (i, r) in bench.iter().enumerate() {
                            let is_fastest = i == 0 && r.reachable;
                            let ping_str = match r.ping_ms {
                                Some(ms) => format!("{:.1} ms", ms),
                                None => "Offline".to_string(),
                            };
                            let badge_color = if is_fastest {
                                egui::Color32::from_rgb(16, 185, 129)
                            } else if r.reachable {
                                egui::Color32::from_rgb(56, 189, 248)
                            } else {
                                egui::Color32::from_rgb(239, 68, 68)
                            };

                            let label = format!("{}: {}", r.name, ping_str);
                            ui.colored_label(badge_color, label);
                            ui.label("  ");
                        }
                    });
                }
            });
        ui.add_space(8.0);

        if bench_clicked {
            self.start_dns_benchmark(ui.ctx());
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

        let raw_title = raw_text(self.lang, def.name_ar, def.name_en);
        let mut badge_parts: Vec<&str> = Vec::with_capacity(3);
        let (unsupp_vis, unsupp_raw) = tr_pair(self.lang, "[غير متاح]", "[Unsupported]");
        let (rev_vis, rev_raw) = if !def.reversible {
            tr_pair(self.lang, "[غير قابل للتراجع]", "[Irreversible]")
        } else {
            tr_pair(self.lang, "[قابل للتراجع]", "[Reversible]")
        };
        let (gui_vis, gui_raw) = tr_pair(self.lang, "[واجهة فقط]", "[GUI Only]");

        if is_unsupported {
            badge_parts.push(unsupp_raw);
        }
        badge_parts.push(rev_raw);
        if def.gui_only {
            badge_parts.push(gui_raw);
        }
        let badge_description = badge_parts.join(" ");

        a11y::tweak_card_group(ui, ("a11y_tweak_card", def.key), raw_title, |ui| {
            let badge_reserve = if is_unsupported { 110.0 } else { 0.0 }
                + if !def.reversible { 125.0 } else { 95.0 }
                + if def.gui_only { 85.0 } else { 0.0 }
                + 36.0;
            let max_chars = ((ui.available_width() - badge_reserve) / 8.0).max(26.0) as usize;
            let title = if self.lang == AppLang::Arabic {
                shape_arabic_wrapped(def.name_ar, max_chars)
            } else {
                wrap_plain_words(def.name_en, max_chars)
            };

            ui.horizontal(|ui| {
                if is_unsupported {
                    let tooltip = self.tr_fmt(
                        "غير متاح حالياً لحماية استقرار برامج تشغيل العتاد وبطاقة الشاشة.",
                        "Currently unavailable to protect hardware and graphics driver stability.",
                    );
                    a11y::accessible_checkbox(
                        ui,
                        &mut checked,
                        false,
                        title,
                        raw_title,
                        Some(&badge_description),
                    )
                    .on_hover_text(tooltip);
                } else if a11y::accessible_checkbox(
                    ui,
                    &mut checked,
                    true,
                    title,
                    raw_title,
                    Some(&badge_description),
                )
                .changed()
                {
                    if checked {
                        self.select_key(def.key);
                    } else {
                        self.selected_keys.remove(def.key);
                    }
                }

                // Metadata Badges on the right
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if is_unsupported {
                        a11y::accessible_colored_label(
                            ui,
                            egui::Color32::from_rgb(239, 68, 68),
                            unsupp_vis,
                            unsupp_raw,
                        );
                    }

                    let rev_color = if !def.reversible {
                        egui::Color32::from_rgb(245, 158, 11)
                    } else {
                        egui::Color32::from_rgb(16, 185, 129)
                    };
                    a11y::accessible_colored_label(ui, rev_color, rev_vis, rev_raw);

                    if def.gui_only {
                        a11y::accessible_colored_label(
                            ui,
                            egui::Color32::from_rgb(56, 189, 248),
                            gui_vis,
                            gui_raw,
                        );
                    }
                });
            });
        });

        ui.add_space(4.0);
    }

    fn render_snapshots_view(&mut self, ui: &mut egui::Ui) {
        let max_chars = ((ui.available_width() - 16.0) / 8.5).max(32.0) as usize;
        let (heading, heading_raw) = tr_pair(
            self.lang,
            "💾 نظام اللقطات والاسترجاع الآمن (Snapshots & Rollback)",
            "💾 Safe Snapshots & System Rollback",
        );
        a11y::accessible_heading(ui, heading, heading_raw);
        ui.add_space(8.0);

        let (desc, desc_raw) = tr_pair_wrapped(
            self.lang,
            "تقوم الأداة بإنشاء لقطة احتياطية تلقائياً لكل مفتاح سجل أو خدمة قبل تعديلها،\nمما يضمن إمكانية استرجاع النظام بالكامل إلى حالته السابقة بنقرة زر واحدة وبدون فقدان أي بيانات.",
            "The tool automatically takes a backup snapshot of every registry key and service state before mutating it,\nallowing 100% reversible rollbacks without any data loss.",
            max_chars,
        );
        a11y::accessible_wrapped_label(ui, desc, desc_raw);

        ui.add_space(12.0);

        if let Some(snap) = self.last_snapshot.as_deref() {
            let (prefix, prefix_raw) = tr_pair(
                self.lang,
                "📁 آخر لقطة تم حفظها:",
                "📁 Last Saved Snapshot:",
            );
            ui.horizontal_wrapped(|ui| {
                a11y::accessible_colored_label(
                    ui,
                    egui::Color32::from_rgb(56, 189, 248),
                    prefix,
                    prefix_raw,
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(snap)
                            .monospace()
                            .color(egui::Color32::from_rgb(56, 189, 248)),
                    )
                    .wrap(),
                );
            });
        } else {
            let (ready_label, ready_raw) = tr_pair_wrapped(
                self.lang,
                "لم يتم تطبيق تعديلات في هذه الجلسة بعد. النظام في حالته المستقرة.",
                "No mutations have been applied in this session yet. System is in baseline state.",
                max_chars,
            );
            a11y::accessible_wrapped_label(
                ui,
                egui::RichText::new(ready_label).color(egui::Color32::from_rgb(148, 163, 184)),
                ready_raw,
            );
        }

        ui.add_space(12.0);

        let can_mutate = self.is_admin && !self.is_busy;
        let mut restore_clicked = false;
        let mut rp_clicked = false;

        ui.horizontal_wrapped(|ui| {
            let (restore_btn_text, restore_btn_raw) = tr_pair(
                self.lang,
                "⏮️ استرجاع جميع التعديلات المحفوظة الآن",
                "⏮️ Restore All Recorded Settings Now",
            );
            if a11y::accessible_enabled_button(ui, can_mutate, restore_btn_text, restore_btn_raw)
                .clicked()
            {
                restore_clicked = true;
            }

            ui.add_space(10.0);

            let (rp_btn_text, rp_btn_raw) = tr_pair(
                self.lang,
                "🛡️ إنشاء نقطة استعادة ويندوز (Restore Point)",
                "🛡️ Create System Restore Point",
            );
            if a11y::accessible_enabled_button(ui, can_mutate, rp_btn_text, rp_btn_raw).clicked() {
                rp_clicked = true;
            }
        });

        if restore_clicked {
            self.restore_defaults(ui.ctx());
        } else if rp_clicked {
            self.start_restore_point(ui.ctx());
        }
    }

    fn render_startup_tab(&mut self, ui: &mut egui::Ui) {
        if self.startup_programs.is_none() {
            match get_startup_programs() {
                Ok(progs) => self.startup_programs = Some(progs),
                Err(e) => {
                    self.set_status(
                        format!("فشل قراءة برامج بدء التشغيل: {}", e),
                        format!("Failed to query startup programs: {}", e),
                        true,
                    );
                    self.startup_programs = Some(Vec::new());
                }
            }
        }

        let lang = self.lang;
        let is_admin = self.is_admin;
        let is_busy = self.is_busy;
        let mut selected_idx = self.startup_selected_idx;
        let mut reload = false;
        let mut toggle_target: Option<(StartupProgram, bool)> = None;

        {
            let progs = self.startup_programs.as_deref().unwrap_or(&[]);
            let total = progs.len();
            let enabled_count = progs.iter().filter(|p| p.enabled).count();
            let disabled_count = total.saturating_sub(enabled_count);

            egui::Frame::group(ui.style())
                .rounding(egui::Rounding::same(8.0))
                .fill(egui::Color32::from_rgb(18, 24, 38))
                .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                .show(ui, |ui| {
                    let (title, title_raw) = tr_pair(
                        lang,
                        "🚀 إدارة برامج بدء التشغيل (Startup Programs)",
                        "🚀 Startup Programs & Auto-Run Management",
                    );
                    a11y::accessible_strong(ui, egui::RichText::new(title).size(16.0), title_raw);
                    ui.add_space(4.0);

                    let (summary, summary_raw) = tr_pair_lazy(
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
                    a11y::accessible_colored_label(
                        ui,
                        egui::Color32::from_rgb(148, 163, 184),
                        summary,
                        summary_raw,
                    );
                    ui.add_space(6.0);

                    ui.horizontal_wrapped(|ui| {
                        let (refresh_btn, refresh_raw) =
                            tr_pair(lang, "🔄 تحديث القائمة", "🔄 Refresh List");
                        if a11y::accessible_enabled_button(
                            ui,
                            !is_busy,
                            egui::RichText::new(refresh_btn)
                                .color(egui::Color32::from_rgb(56, 189, 248)),
                            refresh_raw,
                        )
                        .clicked()
                        {
                            reload = true;
                        }

                        if let Some(idx) = selected_idx {
                            if let Some(selected) = progs.get(idx) {
                                let requires_admin = is_hklm_startup(selected);
                                let can_toggle = !is_busy && (!requires_admin || is_admin);
                                let disabled_tip = tr_text(
                                    lang,
                                    "تعديل برامج HKLM يتطلب تشغيل الأداة كمسؤول.",
                                    "Modifying HKLM startup entries requires Administrator privileges.",
                                );
                                if selected.enabled {
                                    let (disable_btn, disable_raw) =
                                        tr_pair(lang, "🛑 تعطيل المحدد", "🛑 Disable Selected");
                                    let resp = a11y::accessible_enabled_button(
                                        ui,
                                        can_toggle,
                                        egui::RichText::new(disable_btn)
                                            .color(egui::Color32::from_rgb(239, 68, 68)),
                                        disable_raw,
                                    );
                                    if resp.clicked() {
                                        toggle_target = Some((selected.clone(), false));
                                    } else if requires_admin && !is_admin {
                                        resp.on_disabled_hover_text(disabled_tip);
                                    }
                                } else {
                                    let (enable_btn, enable_raw) =
                                        tr_pair(lang, "✅ تفعيل المحدد", "✅ Enable Selected");
                                    let resp = a11y::accessible_enabled_button(
                                        ui,
                                        can_toggle,
                                        egui::RichText::new(enable_btn)
                                            .color(egui::Color32::from_rgb(16, 185, 129)),
                                        enable_raw,
                                    );
                                    if resp.clicked() {
                                        toggle_target = Some((selected.clone(), true));
                                    } else if requires_admin && !is_admin {
                                        resp.on_disabled_hover_text(disabled_tip);
                                    }
                                }
                            }
                        }
                    });

                    ui.add_space(8.0);

                    if progs.is_empty() {
                        let (empty_text, empty_raw) = tr_pair(
                            lang,
                            "لا توجد برامج مسجلة في بدء التشغيل.",
                            "No startup programs found.",
                        );
                        a11y::accessible_label(ui, empty_text, empty_raw);
                    } else {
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
                                    let row_text = format!(
                                        "{}  {} ({})",
                                        status_badge, prog.name, prog.location
                                    );
                                    let shaped_row = if lang == AppLang::Arabic {
                                        shape_arabic(&row_text)
                                    } else {
                                        row_text.clone()
                                    };

                                    if a11y::accessible_selectable_label(
                                        ui,
                                        is_selected,
                                        shaped_row,
                                        row_text,
                                    )
                                    .clicked()
                                    {
                                        selected_idx = if is_selected { None } else { Some(idx) };
                                    }
                                    if is_selected {
                                        ui.indent("details", |ui| {
                                            let (cmd_label, cmd_raw) = tr_pair_lazy(
                                                lang,
                                                || format!("المسار: {}", prog.command),
                                                || format!("Command: {}", prog.command),
                                            );
                                            a11y::accessible_colored_label(
                                                ui,
                                                egui::Color32::from_rgb(148, 163, 184),
                                                cmd_label,
                                                cmd_raw,
                                            );
                                        });
                                    }
                                }
                            });
                    }
                });
        }

        self.startup_selected_idx = selected_idx;

        if reload {
            match get_startup_programs() {
                Ok(p) => {
                    self.startup_programs = Some(p);
                    self.startup_selected_idx = None;
                    self.set_status(
                        "تم تحديث قائمة برامج بدء التشغيل بنجاح.",
                        "Startup programs list refreshed successfully.",
                        false,
                    );
                }
                Err(e) => {
                    self.set_status(
                        format!("فشل تحديث القائمة: {}", e),
                        format!("Failed to refresh: {}", e),
                        true,
                    );
                }
            }
        }

        if let Some((target, enable)) = toggle_target {
            if is_hklm_startup(&target) && !self.is_admin {
                self.set_status(
                    "تعديل برامج HKLM يتطلب صلاحيات المسؤول.",
                    "Administrator privileges are required to modify HKLM startup entries.",
                    true,
                );
            } else {
                match set_startup_program_state(&target, enable, &self.journal) {
                    Ok(()) => {
                        let (ar, en) = if enable {
                            (
                                format!("تم تفعيل برنامج بدء التشغيل: {}", target.name),
                                format!("Enabled startup program: {}", target.name),
                            )
                        } else {
                            (
                                format!("تم تعطيل برنامج بدء التشغيل: {}", target.name),
                                format!("Disabled startup program: {}", target.name),
                            )
                        };
                        self.set_status(ar, en, false);
                        if let Ok(p) = get_startup_programs() {
                            self.startup_programs = Some(p);
                        }
                    }
                    Err(e) => {
                        self.set_status(
                            format!("فشل تغيير حالة البرنامج: {}", e),
                            format!("Failed to toggle program state: {}", e),
                            true,
                        );
                    }
                }
            }
        }

        ui.add_space(10.0);
    }

    fn render_apps_tab(&mut self, ui: &mut egui::Ui) {
        if self.winget_available.is_none() && !self.winget_probing {
            self.start_winget_probe(ui.ctx());
        }
        let winget_ok = self.winget_available.unwrap_or(false);
        let can_admin_action = self.is_admin && !self.is_busy;

        enum AppAction {
            InstallVcRedist,
            InstallDirectX,
            InstallSelected(Vec<String>),
            UpgradeAll,
        }
        let mut pending_action: Option<AppAction> = None;

        egui::Frame::group(ui.style())
            .rounding(egui::Rounding::same(8.0))
            .fill(egui::Color32::from_rgb(18, 24, 38))
            .inner_margin(egui::Margin::symmetric(12.0, 10.0))
            .show(ui, |ui| {
                let (title, title_raw) = tr_pair(
                    self.lang,
                    "📦 إدارة وتثبيت حزم التطبيقات والمكتبات البرمجية",
                    "📦 Application & Runtime Management",
                );
                a11y::accessible_strong(ui, egui::RichText::new(title).size(16.0), title_raw);
                ui.add_space(4.0);

                let ((winget_status, winget_raw), winget_color) = match self.winget_available {
                    Some(true) => (
                        tr_pair(
                            self.lang,
                            "حالة WinGet: متوفر وجاهز للاستخدام",
                            "WinGet Status: Available & Ready",
                        ),
                        egui::Color32::from_rgb(16, 185, 129),
                    ),
                    Some(false) => (
                        tr_pair(
                            self.lang,
                            "حالة WinGet: غير متوفر في المسار الافتراضي",
                            "WinGet Status: Not Found",
                        ),
                        egui::Color32::from_rgb(239, 68, 68),
                    ),
                    None => (
                        tr_pair(
                            self.lang,
                            "حالة WinGet: جارٍ التحقق في الخلفية...",
                            "WinGet Status: Checking in background...",
                        ),
                        egui::Color32::from_rgb(148, 163, 184),
                    ),
                };
                a11y::accessible_colored_label(
                    ui,
                    winget_color,
                    egui::RichText::new(winget_status).small(),
                    winget_raw,
                );
                ui.add_space(8.0);

                // Section 1: Runtimes
                let (runtimes_header, runtimes_raw) = tr_pair(
                    self.lang,
                    "🧱 حزم التشغيل الأساسية (Essential Runtimes):",
                    "🧱 Essential Runtimes:",
                );
                a11y::accessible_heading(
                    ui,
                    egui::RichText::new(runtimes_header).size(14.0),
                    runtimes_raw,
                );
                ui.add_space(4.0);

                ui.horizontal_wrapped(|ui| {
                    let (vcredist_btn, vcredist_raw) = tr_pair(
                        self.lang,
                        "📦 تثبيت حزم Visual C++ All-in-One",
                        "📦 Install Visual C++ All-in-One",
                    );
                    if a11y::accessible_enabled_button(
                        ui,
                        can_admin_action,
                        vcredist_btn,
                        vcredist_raw,
                    )
                    .clicked()
                    {
                        pending_action = Some(AppAction::InstallVcRedist);
                    }

                    let (directx_btn, directx_raw) = tr_pair(
                        self.lang,
                        "🎮 تثبيت حزم DirectX End-User Runtime",
                        "🎮 Install DirectX End-User Runtimes",
                    );
                    if a11y::accessible_enabled_button(
                        ui,
                        can_admin_action,
                        directx_btn,
                        directx_raw,
                    )
                    .clicked()
                    {
                        pending_action = Some(AppAction::InstallDirectX);
                    }
                });

                ui.add_space(12.0);

                // Section 2: Popular WinGet Apps Checklist
                let (apps_header, apps_raw) = tr_pair(
                    self.lang,
                    "📥 حزم وتطبيقات ويندوز الشائعة (WinGet):",
                    "📥 Popular Applications (WinGet):",
                );
                a11y::accessible_heading(ui, egui::RichText::new(apps_header).size(14.0), apps_raw);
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

                for (app_id, desc_ar, desc_en) in &available_apps {
                    let mut selected = self.apps_selected.contains(*app_id);
                    let (label, label_raw) = tr_pair_lazy(
                        self.lang,
                        || format!("{} - {}", app_id, desc_ar),
                        || format!("{} - {}", app_id, desc_en),
                    );
                    if a11y::accessible_checkbox(ui, &mut selected, true, label, label_raw, None)
                        .changed()
                    {
                        if selected {
                            self.apps_selected.insert((*app_id).to_string());
                        } else {
                            self.apps_selected.remove(*app_id);
                        }
                    }
                }

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let sel_count = self.apps_selected.len();
                    let (install_sel_text, install_sel_raw) = tr_pair_lazy(
                        self.lang,
                        || format!("📥 تثبيت التطبيقات المحددة ({})", sel_count),
                        || format!("📥 Install Selected ({})", sel_count),
                    );
                    let can_install =
                        can_admin_action && winget_ok && !self.apps_selected.is_empty();
                    if a11y::accessible_enabled_button(
                        ui,
                        can_install,
                        install_sel_text,
                        install_sel_raw,
                    )
                    .clicked()
                    {
                        let ids: Vec<String> = self.apps_selected.iter().cloned().collect();
                        pending_action = Some(AppAction::InstallSelected(ids));
                    }

                    let (upgrade_all_text, upgrade_all_raw) = tr_pair(
                        self.lang,
                        "🔄 ترقية جميع البرامج المثبتة (Upgrade All)",
                        "🔄 Upgrade All Installed Apps",
                    );
                    if a11y::accessible_enabled_button(
                        ui,
                        can_admin_action && winget_ok,
                        upgrade_all_text,
                        upgrade_all_raw,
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
                        "جارٍ تثبيت التطبيقات المختارة عبر WinGet...",
                        "Installing selected applications via WinGet...",
                        move || match install_selected_winget_apps(&ids) {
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
                    self.start_background_action(
                        ui.ctx(),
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
            }
        }
    }

    fn render_repair_tab(&mut self, ui: &mut egui::Ui) {
        let can_repair = self.is_admin && !self.is_busy;
        let mut clicked_action: Option<u8> = None;

        egui::Frame::group(ui.style())
            .rounding(egui::Rounding::same(8.0))
            .fill(egui::Color32::from_rgb(18, 24, 38))
            .inner_margin(egui::Margin::symmetric(12.0, 10.0))
            .show(ui, |ui| {
                let (title, title_raw) = tr_pair(
                    self.lang,
                    "🔧 أدوات الصيانة وإصلاح مشاكل النظام (System Repair)",
                    "🔧 System Repair & Maintenance Tools",
                );
                a11y::accessible_strong(ui, egui::RichText::new(title).size(16.0), title_raw);
                ui.add_space(4.0);

                let outer_max_chars = ((ui.available_width() - 16.0) / 8.5).max(30.0) as usize;
                let (desc, desc_raw) = tr_pair_wrapped(
                    self.lang,
                    "أدوات إصلاح سريعة وشاملة للمكونات الحيوية في ويندوز مع التحقق الدقيق واستعادة الخدمات عند أي تعثر.",
                    "Quick and safe repair operations for vital Windows subsystems with service state preservation.",
                    outer_max_chars,
                );
                a11y::accessible_wrapped_label(
                    ui,
                    egui::RichText::new(desc).color(egui::Color32::from_rgb(148, 163, 184)),
                    desc_raw,
                );
                ui.add_space(10.0);

                let repair_actions = [
                    (
                        "🛒 إصلاح متجر مايكروسوفت",
                        "🛒 Repair Microsoft Store",
                        "إعادة تسجيل حزم متجر التطبيقات وإعادة ضبط الكاش (wsreset)",
                        "Re-registers AppX manifests and resets Store cache (wsreset)",
                        1u8,
                    ),
                    (
                        "🔄 إصلاح تحديثات ويندوز",
                        "🔄 Repair Windows Update",
                        "إيقاف الخدمات بأمان، تفريغ مجلد SoftwareDistribution، واستعادة الخدمات",
                        "Safely stops WU services, cleans SoftwareDistribution cache, and restores services",
                        2u8,
                    ),
                    (
                        "🌐 إصلاح الصوت والشبكة",
                        "🌐 Repair Audio & Network",
                        "إعادة تشغيل محرك الصوت وإعادة ضبط Winsock ومكدس بروتوكول TCP/IP",
                        "Restarts Audiosrv/EndpointBuilder and resets Winsock & TCP/IP stack",
                        3u8,
                    ),
                    (
                        "🖨️ إصلاح قائمة انتظار الطباعة",
                        "🖨️ Repair Print Spooler",
                        "إيقاف خدمة Spooler، مسح الملفات العالقة في الطابعة، واستعادة الخدمة",
                        "Stops spooler service, purges stuck PRINTERS queue, and restores service",
                        4u8,
                    ),
                    (
                        "🛡️ فحص وإصلاح ملفات النظام",
                        "🛡️ Repair System Files (SFC & DISM)",
                        "تشغيل فحص SFC وفحص صحة صورة النظام DISM عبر مسارات موثوقة",
                        "Runs SFC scan and DISM health restore using trusted system binaries",
                        5u8,
                    ),
                ];

                for (btn_ar, btn_en, desc_ar, desc_en, action_id) in repair_actions {
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(13, 17, 23))
                        .rounding(egui::Rounding::same(6.0))
                        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                        .show(ui, |ui| {
                            let (btn_label, btn_raw) = tr_pair(self.lang, btn_ar, btn_en);
                            if a11y::accessible_enabled_button(
                                ui,
                                can_repair,
                                egui::RichText::new(btn_label)
                                    .color(egui::Color32::from_rgb(56, 189, 248)),
                                btn_raw,
                            )
                            .clicked()
                            {
                                clicked_action = Some(action_id);
                            }
                            ui.add_space(2.0);
                            let inner_max_chars =
                                ((ui.available_width() - 12.0) / 8.5).max(28.0) as usize;
                            let (desc_text, desc_raw) =
                                tr_pair_wrapped(self.lang, desc_ar, desc_en, inner_max_chars);
                            a11y::accessible_wrapped_label(
                                ui,
                                egui::RichText::new(desc_text)
                                    .small()
                                    .color(egui::Color32::from_rgb(148, 163, 184)),
                                desc_raw,
                            );
                        });
                    ui.add_space(4.0);
                }
            });
        ui.add_space(10.0);

        if let Some(action_id) = clicked_action {
            match action_id {
                1 => self.start_background_action(
                    ui.ctx(),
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
                2 => self.start_background_action(
                    ui.ctx(),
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
                3 => self.start_background_action(
                    ui.ctx(),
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
                4 => self.start_background_action(
                    ui.ctx(),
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
                5 => self.start_background_action(
                    ui.ctx(),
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
                _ => {}
            }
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

pub fn run_gui() -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1040.0, 720.0])
            .with_min_inner_size([800.0, 520.0])
            .with_title("Windows 10 & 11 Tweak Tool (Rust Native)"),
        ..Default::default()
    };

    eframe::run_native(
        "Windows 10 & 11 Tweak Tool",
        native_options,
        Box::new(|cc| {
            let mut fonts = egui::FontDefinitions::default();

            let sys_root =
                std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
            let fonts_dir = std::path::PathBuf::from(sys_root).join("Fonts");

            // Load Segoe UI as primary font for native Windows look & Arabic glyphs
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
            }

            // Load Consolas for Monospace
            if let Ok(font_bytes) = std::fs::read(fonts_dir.join("consola.ttf")) {
                fonts.font_data.insert(
                    "consolas".to_owned(),
                    egui::FontData::from_owned(font_bytes),
                );
                fonts
                    .families
                    .entry(egui::FontFamily::Monospace)
                    .or_default()
                    .insert(0, "consolas".to_owned());
            }

            cc.egui_ctx.set_fonts(fonts);
            let mut app = TweakToolApp::default();
            app.set_lang(load_lang_pref());
            Ok(Box::new(app))
        }),
    )
}

/// Aligns left content and right-side interactive controls on a single row while
/// submitting all widgets strictly left-to-right (WCAG 2.2 SC 2.4.3 / Technique G59).
fn split_header_row(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    add_left: impl FnOnce(&mut egui::Ui),
    add_right: impl FnOnce(&mut egui::Ui),
) {
    let width_id = ui
        .make_persistent_id(id_salt)
        .with("split_header_row_right_w");
    let prev_right_width: Option<f32> = ui.ctx().data(|d| d.get_temp(width_id));

    ui.horizontal(|ui| {
        add_left(ui);

        if let Some(right_w) = prev_right_width {
            let gap = (ui.available_width() - right_w).max(0.0);
            if gap > 0.0 {
                ui.add_space(gap);
            }
        }

        let right_resp = ui.horizontal(|ui| {
            add_right(ui);
        });
        let measured_w = right_resp.response.rect.width();
        let changed = prev_right_width.is_none_or(|prev| (prev - measured_w).abs() > 0.5);
        if changed {
            ui.ctx().data_mut(|d| d.insert_temp(width_id, measured_w));
            ui.ctx().request_repaint();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::App;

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
        while (app.is_busy || app.anticheat_probing || app.daemon_stopping)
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
        assert_eq!(
            app.tr(&app.status_message),
            shape_arabic(&app.status_message)
        );

        // Setting status in Arabic mode stores raw Arabic; calling tr() shapes it exactly once
        let ar_msg = "تم إنشاء نقطة استعادة ويندوز بنجاح.";
        let en_msg = "Windows System Restore Point created successfully.";
        app.set_status(ar_msg, en_msg, false);
        assert_eq!(app.status_message, ar_msg);
        assert!(!contains_presentation_forms(&app.status_message));
        assert_eq!(app.tr(&app.status_message), shape_arabic(ar_msg));
        assert!(contains_presentation_forms(&app.tr(&app.status_message)));

        // Switching to English updates status_message to raw English
        app.lang = AppLang::English;
        app.set_status(ar_msg, en_msg, true);
        assert_eq!(app.status_message, en_msg);
        assert!(app.status_is_error);
        assert_eq!(app.tr(&app.status_message), en_msg);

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
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(5));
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

    #[test]
    fn test_probe_gui_layout_with_segoe_ui() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(5));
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

        let mut issues = Vec::new();
        for (w, h) in [(800.0, 520.0), (1040.0, 720.0), (800.0, 2600.0)] {
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(w, h),
                )),
                ..Default::default()
            };

            for lang in [AppLang::Arabic, AppLang::English] {
                app.lang = lang;
                if let Some((ref ar, ref en)) = app.status_bilingual {
                    app.status_message = match app.lang {
                        AppLang::Arabic => ar.clone(),
                        AppLang::English => en.clone(),
                    };
                }
                for tab in all_tabs {
                    app.active_tab = tab;
                    let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    let out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));

                    let mut texts = Vec::new();
                    for clipped in &out.shapes {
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
                                "[WRAPPED_RTL] {}x{} {:?} {:?}: rows={} > lines={} text={:?}",
                                w, h, lang, tab, actual_rows, expected_lines, txt
                            ));
                        }

                        let bounds = ts.visual_bounding_rect();
                        if bounds.max.x > clip.max.x + 2.0 || bounds.min.x < clip.min.x - 2.0 {
                            issues.push(format!(
                                "[CLIPPED_X] {}x{} {:?} {:?}: text_bounds={:?} clip={:?} text={:?}",
                                w, h, lang, tab, bounds, clip, txt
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
                                    "[OVERLAP] {}x{} {:?} {:?}: {:?} ({:?}) vs {:?} ({:?})",
                                    w,
                                    h,
                                    lang,
                                    tab,
                                    ts_i.galley.text(),
                                    ri,
                                    ts_j.galley.text(),
                                    rj
                                ));
                            }
                        }
                    }
                }
            }
        }

        if !issues.is_empty() {
            for iss in &issues {
                eprintln!("{}", iss);
            }
            panic!("Found {} GUI layout/BiDi rendering issue(s)", issues.len());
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
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(5));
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
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(5));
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
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(5));
        assert!(!app.daemon.is_running());
        assert!(app.status_message.contains("Auto-Boost daemon stopped"));
    }

    #[test]
    fn test_tabs_startup_apps_repair_and_bottom_actions() {
        let mut app = TweakToolApp::default();
        app.lang = AppLang::English;
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(5));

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
        let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
        assert!(find_text_center(&out.shapes, "Startup Programs & Auto-Run Management").is_some());
        let refresh_pos = find_text_center(&out.shapes, "Refresh List")
            .expect("Refresh List button must be present in Startup tab");
        let _ = click_at(&ctx, &mut app, size, refresh_pos);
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
        assert!(app.status_message.contains("Standby list was not purged"));

        let disk_pos = find_text_center(&out.shapes, "Disk Health")
            .expect("Disk Health button must be present in bottom panel");
        let _ = click_at(&ctx, &mut app, size, disk_pos);
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(10));
        assert!(
            app.status_message.contains("Disk Health")
                || app.status_message.contains("No physical disks")
                || app.status_message.contains("Failed to query disk health")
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
        while app.winget_available.is_none() && start.elapsed() < std::time::Duration::from_secs(5)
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
            "Privacy",
            "Max",
        ];
        let dry_journal = Journal::new_dry_run();

        for name in preset_names {
            let out = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));
            let pos = find_text_center(&out.shapes, name)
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
            assert!(
                !app.status_is_error,
                "Preset '{}' failed Preview Plan: {}",
                name, app.status_message
            );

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
            assert!(
                !app.status_is_error,
                "Select All on {:?} caused plan conflict: {}",
                tab, app.status_message
            );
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

    fn srgb_channel_to_linear(channel: u8) -> f64 {
        let c = f64::from(channel) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn relative_luminance(color: egui::Color32) -> f64 {
        let r = srgb_channel_to_linear(color.r());
        let g = srgb_channel_to_linear(color.g());
        let b = srgb_channel_to_linear(color.b());
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    fn wcag_contrast_ratio(a: egui::Color32, b: egui::Color32) -> f64 {
        let l1 = relative_luminance(a);
        let l2 = relative_luminance(b);
        let (lighter, darker) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (lighter + 0.05) / (darker + 0.05)
    }

    #[test]
    fn test_active_tab_index_stepping_and_navigation() {
        assert_eq!(ActiveTab::ALL.len(), 12);
        assert_eq!(ActiveTab::ALL[0], ActiveTab::Security);
        assert_eq!(ActiveTab::ALL[11], ActiveTab::Restore);

        for (idx, tab) in ActiveTab::ALL.iter().copied().enumerate() {
            assert_eq!(tab.index(), idx);
        }

        // Clamped stepping at boundaries and interior
        assert_eq!(ActiveTab::step_index(0, -1), 0);
        assert_eq!(ActiveTab::step_index(0, 1), 1);
        assert_eq!(ActiveTab::step_index(5, -1), 4);
        assert_eq!(ActiveTab::step_index(5, 1), 6);
        assert_eq!(ActiveTab::step_index(11, 1), 11);
        assert_eq!(ActiveTab::step_index(11, -1), 10);

        // Key-driven navigation
        assert_eq!(
            ActiveTab::navigate_index(0, egui::Key::ArrowDown),
            Some(1)
        );
        assert_eq!(
            ActiveTab::navigate_index(0, egui::Key::ArrowUp),
            Some(0)
        );
        assert_eq!(
            ActiveTab::navigate_index(6, egui::Key::Home),
            Some(0)
        );
        assert_eq!(
            ActiveTab::navigate_index(2, egui::Key::End),
            Some(11)
        );
        assert_eq!(ActiveTab::navigate_index(3, egui::Key::Tab), None);
    }

    #[test]
    fn test_theme_focus_stroke_width_and_wcag_contrast() {
        for theme in [
            AppTheme::DarkObsidian,
            AppTheme::MidnightOled,
            AppTheme::CyberNeon,
        ] {
            let visuals = TweakToolApp::theme_visuals(theme);
            assert!(
                (visuals.selection.stroke.width - 2.0).abs() < f32::EPSILON,
                "{:?} selection.stroke must be 2.0px",
                theme
            );
            assert_eq!(
                visuals.widgets.active.bg_stroke, visuals.selection.stroke,
                "{:?} active widget bg_stroke must match selection.stroke",
                theme
            );

            let stroke_color = visuals.selection.stroke.color;
            let adjacent_fills = [
                ("panel_fill", visuals.panel_fill),
                ("window_fill", visuals.window_fill),
                ("extreme_bg_color", visuals.extreme_bg_color),
                ("inactive_bg_fill", visuals.widgets.inactive.bg_fill),
                ("hovered_bg_fill", visuals.widgets.hovered.bg_fill),
                ("selection_bg_fill", visuals.selection.bg_fill),
            ];

            for (name, bg) in adjacent_fills {
                let ratio = wcag_contrast_ratio(stroke_color, bg);
                assert!(
                    ratio >= 3.0,
                    "{:?} focus stroke contrast vs {} is {:.2}:1 (expected >= 3.0:1)",
                    theme,
                    name,
                    ratio
                );
            }
        }
    }

    #[test]
    fn test_split_header_row_preserves_ltr_focus_order_across_viewports() {
        for width in [620.0_f32, 860.0, 920.0, 1280.0] {
            let ctx = egui::Context::default();
            let base_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 400.0),
                )),
                ..Default::default()
            };

            let mut ids = [egui::Id::NULL; 3];
            let mut rects = [egui::Rect::NOTHING; 3];

            // Run 2 frames so split_header_row settles its measured width
            for _ in 0..2 {
                let _ = ctx.run(base_input.clone(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        split_header_row(
                            ui,
                            "test_header_row",
                            |ui| {
                                ui.heading("Left Title");
                            },
                            |ui| {
                                let r0 = ui.button("First");
                                let r1 = ui.button("Second");
                                let r2 = ui.button("Third");
                                ids = [r0.id, r1.id, r2.id];
                                rects = [r0.rect, r1.rect, r2.rect];
                            },
                        );
                    });
                });
            }

            assert!(
                rects[0].left() < rects[1].left() && rects[1].left() < rects[2].left(),
                "Viewport {}px: controls must be laid out strictly left-to-right: {:?}",
                width,
                rects
            );

            // Step focus with Tab three times and verify strict LTR focus order
            let mut focused_order = Vec::new();
            for _ in 0..3 {
                let mut tab_input = base_input.clone();
                tab_input.events.push(egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
                let _ = ctx.run(tab_input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        split_header_row(
                            ui,
                            "test_header_row",
                            |ui| {
                                ui.heading("Left Title");
                            },
                            |ui| {
                                let _ = ui.button("First");
                                let _ = ui.button("Second");
                                let _ = ui.button("Third");
                            },
                        );
                    });
                });
                focused_order.push(ctx.memory(|m| m.focused()));
            }

            assert_eq!(
                focused_order,
                vec![Some(ids[0]), Some(ids[1]), Some(ids[2])],
                "Viewport {}px: Tab order must be strictly left-to-right",
                width
            );
        }
    }

    #[test]
    fn test_sidebar_arrow_home_end_navigation_moves_focus_and_clears_search() {
        let mut app = TweakToolApp::default();
        wait_for_worker_idle(&mut app, std::time::Duration::from_secs(5));
        app.lang = AppLang::English;
        app.active_tab = ActiveTab::Security;

        let ctx = egui::Context::default();
        let base_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };

        // Initial render to discover sidebar tab widget IDs via Tab traversal
        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));

        // Tab through top controls until focus lands on a sidebar tab; Home deterministically jumps to Security
        let mut on_sidebar = false;
        for _ in 0..30 {
            let mut tab_input = base_input.clone();
            tab_input.events.push(egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            let _ = ctx.run(tab_input, |ctx| app.render_ui(ctx));
            // Settle frame so set_focus_lock_filter activates if on a tab
            let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));

            // Probe with End (only handled by sidebar tabs, not egui cardinal focus)
            app.search_query = "probe".to_string();
            let mut end_input = base_input.clone();
            end_input.events.push(egui::Event::Key {
                key: egui::Key::End,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            let _ = ctx.run(end_input, |ctx| app.render_ui(ctx));
            if app.active_tab == ActiveTab::Restore {
                assert!(
                    app.search_query.is_empty(),
                    "End on sidebar tab must clear search_query"
                );
                on_sidebar = true;
                break;
            }
        }

        assert!(
            on_sidebar,
            "Expected Tab traversal to reach sidebar tabs and respond to End"
        );

        // Settle frame so newly focused Restore tab activates its vertical_arrows lock filter
        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));

        // ArrowUp steps to ActiveTab::Hardening and clears search_query
        app.search_query = "asr".to_string();
        let mut up_input = base_input.clone();
        up_input.events.push(egui::Event::Key {
            key: egui::Key::ArrowUp,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let _ = ctx.run(up_input, |ctx| app.render_ui(ctx));
        assert_eq!(app.active_tab, ActiveTab::Hardening);
        assert!(app.search_query.is_empty());

        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));

        // Home jumps back to ActiveTab::Security and clears search_query
        app.search_query = "telemetry".to_string();
        let mut home_input = base_input.clone();
        home_input.events.push(egui::Event::Key {
            key: egui::Key::Home,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let _ = ctx.run(home_input, |ctx| app.render_ui(ctx));
        assert_eq!(app.active_tab, ActiveTab::Security);
        assert!(app.search_query.is_empty());

        let _ = ctx.run(base_input.clone(), |ctx| app.render_ui(ctx));

        // ArrowDown steps from ActiveTab::Security to ActiveTab::Gaming and clears search_query
        app.search_query = "gpu".to_string();
        let mut down_input = base_input.clone();
        down_input.events.push(egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let _ = ctx.run(down_input, |ctx| app.render_ui(ctx));
        assert_eq!(app.active_tab, ActiveTab::Gaming);
        assert!(app.search_query.is_empty());
    }
}
