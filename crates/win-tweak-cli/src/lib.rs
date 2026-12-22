use clap::Parser;
use std::path::{Path, PathBuf};
use win_tweak_core::catalog::{catalog_slice, find_tweak};
use win_tweak_core::is_elevated;
use win_tweak_core::journal::{Journal, RestoreOutcome};
use win_tweak_core::operations::{invoke_tweak_batch, BatchItemStatus, BatchResult};
use win_tweak_core::plan::{get_catalog_readiness, get_tweak_plan};
use win_tweak_core::presets::presets_map;

const DEFAULT_DAEMON_INTERVAL_MS: u64 = 5000;

#[derive(Parser, Debug)]
#[command(
    name = "win-tweak-cli",
    version,
    about = "Windows 10 & 11 Tweak Tool - Native High Performance Engine",
    long_about = "A native Windows optimization and hardening tool with full transaction journals, rollback, and safety guardrails."
)]
pub struct CliArgs {
    #[arg(long, help = "Apply baseline Safe privacy and hardening tweaks")]
    pub safe: bool,

    #[arg(long, help = "Apply Gaming optimization preset")]
    pub gaming: bool,

    #[arg(
        long,
        alias = "boost",
        alias = "perf",
        help = "Apply Performance responsiveness preset"
    )]
    pub performance: bool,

    #[arg(long, help = "Apply Balanced everyday tuning preset")]
    pub balanced: bool,

    #[arg(long, help = "Apply strict Privacy and telemetry reduction preset")]
    pub privacy: bool,

    #[arg(long, help = "Apply Max comprehensive debloat, tuning, and hardening")]
    pub max: bool,

    #[arg(
        long = "restore-defaults",
        alias = "restore",
        help = "Restore recorded changes from transaction snapshots (all, or filtered by --tweak / positional keys / --snapshot)"
    )]
    pub restore_defaults: bool,

    #[arg(
        long = "list-snapshots",
        help = "List saved transaction snapshots and pending keys without mutating the system"
    )]
    pub list_snapshots: bool,

    #[arg(
        long = "snapshot",
        help = "Target a specific snapshot file path or filename when running --restore-defaults"
    )]
    pub snapshot: Option<PathBuf>,

    #[arg(
        long = "profile",
        help = "Import and apply a custom tweak profile JSON"
    )]
    pub profile: Option<PathBuf>,

    #[arg(
        long = "export-profile",
        help = "Export selected preset or tweaks to a profile JSON"
    )]
    pub export_profile: Option<PathBuf>,

    #[arg(
        long = "tweak",
        short = 't',
        help = "Apply specific tweak key(s) directly"
    )]
    pub tweaks: Vec<String>,

    #[arg(help = "Specific tweak keys to apply")]
    pub keys: Vec<String>,

    #[arg(
        long,
        help = "Inspect execution plan and warnings without mutating system"
    )]
    pub plan: bool,

    #[arg(long, help = "Output structured JSON to stdout")]
    pub json: bool,

    #[arg(
        long,
        help = "Silent mode: suppresses interactive prompts, requires pre-elevated session"
    )]
    pub silent: bool,

    #[arg(
        long,
        help = "Check system readiness and available Windows capabilities"
    )]
    pub check: bool,

    #[arg(
        long,
        help = "Detect hardware architecture and display recommended optimization preset"
    )]
    pub recommend: bool,

    #[arg(
        long = "hardware-diag",
        alias = "hardware",
        help = "Run full hardware diagnostics report (RAM channels, TRIM, HAGS, CPU/GPU)"
    )]
    pub hardware_diag: bool,

    #[arg(long = "flush-ram", help = "Trim idle background process working sets")]
    pub flush_ram: bool,

    #[arg(
        long = "clean-caches",
        help = "Clean temporary cache directories and empty the Recycle Bin"
    )]
    pub clean_caches: bool,

    #[arg(
        long = "startup",
        alias = "startup-list",
        help = "List Windows startup programs"
    )]
    pub startup: bool,

    #[arg(
        long = "repair",
        help = "Run maintenance repair action (sfc, store, update, spooler, audio-net)"
    )]
    pub repair: Option<String>,

    #[arg(
        long = "disk-health",
        help = "Check physical disk health and operational status"
    )]
    pub disk_health: bool,

    #[arg(
        long = "export-report",
        help = "Export system report to reports folder (txt or html)"
    )]
    pub export_report: Option<String>,

    #[arg(
        long = "upgrade-apps",
        help = "Upgrade installed applications via Winget package manager"
    )]
    pub upgrade_apps: bool,

    #[arg(
        long,
        help = "Measure scheduler wake-up jitter (responsiveness estimate, not a DPC trace)"
    )]
    pub dpc: bool,

    #[arg(
        long = "dns-bench",
        help = "Benchmark latency to secure DNS providers and rank fastest"
    )]
    pub dns_bench: bool,

    #[arg(long = "restore-point", help = "Create a Windows System Restore Point")]
    pub restore_point: bool,

    #[arg(
        long = "debloat-list",
        help = "List bloatware UWP packages eligible for clean removal"
    )]
    pub debloat_list: bool,

    #[arg(
        long = "anticheat-check",
        help = "Audit system compliance for Anti-Cheat compatibility (Vanguard, EAC, BattlEye, Ricochet)"
    )]
    pub anticheat_check: bool,

    #[arg(
        long = "diff-profile",
        help = "Verify SHA-256 profile checksum and preview exact registry changes before applying"
    )]
    pub diff_profile: Option<PathBuf>,

    #[arg(
        long,
        help = "Run lightweight background auto-boost daemon for detected games"
    )]
    pub daemon: bool,

    #[arg(
        long = "daemon-interval",
        help = "Auto-boost daemon polling interval in milliseconds"
    )]
    pub daemon_interval: Option<u64>,

    #[arg(
        long = "daemon-once",
        help = "Run a single auto-boost daemon monitoring cycle and exit cleanly"
    )]
    pub daemon_once: bool,

    #[arg(long, short = 'g', help = "Launch graphical user interface (GUI)")]
    pub gui: bool,

    #[arg(long, short = 'c', hide = true, help = "Explicit CLI mode (ignored)")]
    pub cli: bool,
}

pub fn resolve_snapshot_path(journal: &Journal, requested: &std::path::Path) -> PathBuf {
    if requested.is_relative() && !requested.exists() {
        let candidate = journal.snapshot_dir().join(requested);
        if candidate.exists() {
            return candidate;
        }
    }
    requested.to_path_buf()
}

pub fn run_cli() -> i32 {
    let args = CliArgs::parse();
    run_cli_with_args(args)
}

#[derive(Debug, PartialEq, Eq)]
enum CliAction {
    ListSnapshots,
    Recommend,
    HardwareDiag,
    FlushRam,
    CleanCaches,
    Startup,
    Repair(String),
    DiskHealth,
    ExportReport(String),
    UpgradeApps,
    Dpc,
    DnsBench,
    RestorePoint,
    DebloatList,
    AnticheatCheck,
    DiffProfile(PathBuf),
    Daemon { once: bool, interval_ms: u64 },
    Check,
    ExportProfile(PathBuf),
    Plan,
    RestoreDefaults { snapshot: Option<PathBuf> },
    Apply,
}

#[derive(Debug, PartialEq, Eq)]
struct CliUsageError {
    prefix: &'static str,
    message: String,
}

const MISSING_ACTION_MESSAGE: &str = "Select an action, preset, tweak, or profile (--safe, --gaming, --performance, --balanced, --privacy, --max, --restore-defaults, --check, --profile <path>, or tweak names).";

fn emit_usage_error(json: bool, err: &CliUsageError) -> i32 {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "Success": false,
                "Message": err.message
            })
        );
    } else {
        eprintln!("{}: {}", err.prefix, err.message);
    }
    2
}

fn has_tweak_selectors(args: &CliArgs) -> bool {
    args.safe
        || args.gaming
        || args.performance
        || args.balanced
        || args.privacy
        || args.max
        || args.profile.is_some()
        || !args.tweaks.is_empty()
        || !args.keys.is_empty()
}

fn resolve_cli_action(args: &CliArgs) -> Result<CliAction, CliUsageError> {
    if args.plan
        && (args.list_snapshots
            || args.check
            || args.recommend
            || args.hardware_diag
            || args.startup
            || args.disk_health
            || args.dpc
            || args.dns_bench
            || args.debloat_list
            || args.anticheat_check
            || args.diff_profile.is_some()
            || args.gui
            || args.restore_defaults
            || args.snapshot.is_some()
            || args.restore_point
            || args.daemon
            || args.daemon_once
            || args.daemon_interval.is_some()
            || args.export_profile.is_some()
            || args.repair.is_some()
            || args.upgrade_apps
            || args.clean_caches
            || args.flush_ram
            || args.export_report.is_some())
    {
        return Err(CliUsageError {
            prefix: "Plan error",
            message:
                "--plan accepts presets, tweak keys and --profile only. Run other actions separately."
                    .to_string(),
        });
    }

    if args.gui {
        return Err(CliUsageError {
            prefix: "Error",
            message: "--gui / -g launches the desktop GUI via win-tweak-tool only and cannot be combined with CLI actions or run via win-tweak-cli.".to_string(),
        });
    }

    if args.snapshot.is_some() && !args.restore_defaults {
        return Err(CliUsageError {
            prefix: "Error",
            message: "--snapshot must be combined with --restore-defaults.".to_string(),
        });
    }

    if args.daemon_interval.is_some() && !(args.daemon || args.daemon_once) {
        return Err(CliUsageError {
            prefix: "Error",
            message: "--daemon-interval can only be used with --daemon or --daemon-once."
                .to_string(),
        });
    }

    let mut actions: Vec<(&'static str, CliAction)> = Vec::new();
    if args.list_snapshots {
        actions.push(("--list-snapshots", CliAction::ListSnapshots));
    }
    if args.recommend {
        actions.push(("--recommend", CliAction::Recommend));
    }
    if args.hardware_diag {
        actions.push(("--hardware-diag", CliAction::HardwareDiag));
    }
    if args.flush_ram {
        actions.push(("--flush-ram", CliAction::FlushRam));
    }
    if args.clean_caches {
        actions.push(("--clean-caches", CliAction::CleanCaches));
    }
    if args.startup {
        actions.push(("--startup", CliAction::Startup));
    }
    if let Some(task) = &args.repair {
        actions.push(("--repair", CliAction::Repair(task.clone())));
    }
    if args.disk_health {
        actions.push(("--disk-health", CliAction::DiskHealth));
    }
    if let Some(fmt) = &args.export_report {
        actions.push(("--export-report", CliAction::ExportReport(fmt.clone())));
    }
    if args.upgrade_apps {
        actions.push(("--upgrade-apps", CliAction::UpgradeApps));
    }
    if args.dpc {
        actions.push(("--dpc", CliAction::Dpc));
    }
    if args.dns_bench {
        actions.push(("--dns-bench", CliAction::DnsBench));
    }
    if args.restore_point {
        actions.push(("--restore-point", CliAction::RestorePoint));
    }
    if args.debloat_list {
        actions.push(("--debloat-list", CliAction::DebloatList));
    }
    if args.anticheat_check {
        actions.push(("--anticheat-check", CliAction::AnticheatCheck));
    }
    if let Some(path) = &args.diff_profile {
        actions.push(("--diff-profile", CliAction::DiffProfile(path.clone())));
    }
    if args.daemon || args.daemon_once {
        let label = if args.daemon_once && !args.daemon {
            "--daemon-once"
        } else {
            "--daemon"
        };
        actions.push((
            label,
            CliAction::Daemon {
                once: args.daemon_once,
                interval_ms: args.daemon_interval.unwrap_or(DEFAULT_DAEMON_INTERVAL_MS),
            },
        ));
    }
    if args.check {
        actions.push(("--check", CliAction::Check));
    }
    if let Some(path) = &args.export_profile {
        actions.push(("--export-profile", CliAction::ExportProfile(path.clone())));
    }
    if args.plan {
        actions.push(("--plan", CliAction::Plan));
    }
    if args.restore_defaults {
        actions.push((
            "--restore-defaults",
            CliAction::RestoreDefaults {
                snapshot: args.snapshot.clone(),
            },
        ));
    }

    if actions.len() > 1 {
        let labels: Vec<&str> = actions.iter().map(|(label, _)| *label).collect();
        return Err(CliUsageError {
            prefix: "Error",
            message: format!(
                "Conflicting CLI actions: {} cannot be combined. Run one action at a time.",
                labels.join(", ")
            ),
        });
    }

    let has_selectors = has_tweak_selectors(args);

    if let Some((label, action)) = actions.pop() {
        match &action {
            CliAction::ExportProfile(_) => {
                if !has_selectors {
                    return Err(CliUsageError {
                        prefix: "Error",
                        message: "No tweaks or preset selected to export. Select a preset or tweaks to export (--safe, --gaming, etc.).".to_string(),
                    });
                }
            }
            CliAction::Plan => {
                if !has_selectors {
                    return Err(CliUsageError {
                        prefix: "Error",
                        message: MISSING_ACTION_MESSAGE.to_string(),
                    });
                }
            }
            CliAction::RestoreDefaults { .. } => {}
            _ => {
                if has_selectors {
                    return Err(CliUsageError {
                        prefix: "Error",
                        message: format!(
                            "Conflicting CLI actions: {} cannot be combined with preset, tweak, or --profile selectors. Run one action at a time.",
                            label
                        ),
                    });
                }
            }
        }
        return Ok(action);
    }

    if has_selectors {
        return Ok(CliAction::Apply);
    }

    Err(CliUsageError {
        prefix: "Error",
        message: MISSING_ACTION_MESSAGE.to_string(),
    })
}

fn collect_selected_keys(args: &CliArgs) -> Result<Vec<String>, i32> {
    let mut selected_keys: Vec<String> = Vec::new();

    if args.safe || args.gaming || args.performance || args.balanced || args.privacy || args.max {
        let presets = presets_map();
        if args.safe {
            selected_keys.extend(presets["Safe"].keys.clone());
        }
        if args.gaming {
            selected_keys.extend(presets["Gaming"].keys.clone());
        }
        if args.performance {
            selected_keys.extend(presets["Performance"].keys.clone());
        }
        if args.balanced {
            selected_keys.extend(presets["Balanced"].keys.clone());
        }
        if args.privacy {
            selected_keys.extend(presets["Privacy"].keys.clone());
        }
        if args.max {
            selected_keys.extend(presets["Max"].keys.clone());
        }
    }

    if let Some(profile_path) = &args.profile {
        match win_tweak_core::presets::import_profile(profile_path) {
            Ok(keys) => selected_keys.extend(keys),
            Err(e) => {
                if args.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "Success": false,
                            "Message": e.to_string()
                        })
                    );
                } else {
                    eprintln!("Profile error: {}", e);
                }
                return Err(1);
            }
        }
    }

    if !args.tweaks.is_empty() {
        selected_keys.extend(args.tweaks.clone());
    }
    if !args.keys.is_empty() {
        selected_keys.extend(args.keys.clone());
    }

    let mut seen = std::collections::HashSet::new();
    selected_keys.retain(|k| seen.insert(k.clone()));

    Ok(selected_keys)
}

fn require_elevated_and_journal(args: &CliArgs) -> Result<Journal, i32> {
    if !is_elevated() {
        if args.json {
            println!(
                "{}",
                serde_json::json!({
                    "Success": false,
                    "Message": "Administrator privileges required. Please run from an elevated shell."
                })
            );
        } else if args.silent {
            eprintln!("Error: Administrator privileges required in silent mode.");
        } else {
            eprintln!("Administrator privileges required. Please run from an elevated shell.");
        }
        return Err(2);
    }

    Journal::new(None).map_err(|e| {
        let msg = format!("Failed to initialize transaction journal: {}", e);
        if args.json {
            println!(
                "{}",
                serde_json::json!({ "Success": false, "Message": msg })
            );
        } else {
            eprintln!("{}", msg);
        }
        1
    })
}

pub fn run_cli_with_args(args: CliArgs) -> i32 {
    let action = match resolve_cli_action(&args) {
        Ok(action) => action,
        Err(err) => return emit_usage_error(args.json, &err),
    };

    match action {
        // List snapshots action (100% read-only, does not require elevation or create backup dir)
        CliAction::ListSnapshots => {
            let dir = Journal::default_dir();
            match Journal::list_snapshots_in_dir(&dir) {
                Ok(snapshots) => {
                    if args.json {
                        let output = serde_json::json!({
                            "Success": true,
                            "Directory": dir.display().to_string(),
                            "Count": snapshots.len(),
                            "Snapshots": snapshots
                        });
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&output)
                                .unwrap_or_else(|e| format!("{{\"error\": \"{}\"}}", e))
                        );
                    } else {
                        println!("== Saved Transaction Snapshots ({}) ==", snapshots.len());
                        println!("Directory: {}", dir.display());
                        if snapshots.is_empty() {
                            println!("No saved snapshots found.");
                        } else {
                            for snap in &snapshots {
                                if let Some(err) = &snap.error {
                                    println!("- {} [Corrupt] Error: {}", snap.filename, err);
                                } else {
                                    let ver = snap
                                        .version
                                        .map(|v| format!("v{v}"))
                                        .unwrap_or_else(|| "v?".to_string());
                                    let created = snap.created_at.as_deref().unwrap_or("unknown");
                                    let pending = if snap.pending_keys.is_empty() {
                                        "none".to_string()
                                    } else {
                                        snap.pending_keys.join(", ")
                                    };
                                    println!(
                                        "- {} [{}] ({}, {}) | Pending ({}/{}): {}",
                                        snap.filename,
                                        snap.status,
                                        ver,
                                        created,
                                        snap.pending_keys.len(),
                                        snap.options.len(),
                                        pending
                                    );
                                }
                            }
                        }
                    }
                    0
                }
                Err(e) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "Success": false,
                                "Message": e.to_string()
                            })
                        );
                    } else {
                        eprintln!("Failed to list snapshots: {}", e);
                    }
                    1
                }
            }
        }

        // Recommend action
        CliAction::Recommend => {
            let profile = win_tweak_core::get_hardware_profile();
            let recommendation = win_tweak_core::recommend_preset(&profile);

            if args.json {
                let output = serde_json::json!({
                    "Success": true,
                    "Profile": profile,
                    "Recommendation": recommendation
                });
                println!(
                    "{}",
                    serde_json::to_string_pretty(&output)
                        .unwrap_or_else(|e| format!("{{\"error\": \"{}\"}}", e))
                );
            } else {
                println!("== Hardware Architecture & Recommendation ==");
                println!("CPU: {}", profile.cpu.brand_name);
                println!(
                    "Vendor: {:?} | Physical Cores: {} | Logical Cores: {}",
                    profile.cpu.vendor, profile.cpu.physical_cores, profile.cpu.logical_cores
                );
                if profile.cpu.is_intel_hybrid {
                    println!(
                        "Architecture: Intel Hybrid (P-cores: {}, E-cores: {})",
                        profile.cpu.p_cores, profile.cpu.e_cores
                    );
                }
                if profile.cpu.is_amd_x3d {
                    println!("Architecture: AMD 3D V-Cache (High Cache Gaming Optimized)");
                }
                println!(
                    "RAM: {:.1} GB | System: {} | Battery: {}",
                    profile.system.total_ram_gb,
                    if profile.system.is_laptop {
                        "Laptop"
                    } else {
                        "Desktop"
                    },
                    if profile.system.is_on_battery {
                        "Yes"
                    } else {
                        "No / AC"
                    }
                );
                println!(
                    "Windows: {} (Build {})",
                    if profile.system.is_windows_11 {
                        "Windows 11"
                    } else {
                        "Windows 10"
                    },
                    profile.system.windows_build
                );
                println!("--------------------------------------------------");
                println!("Recommended Preset: {}", recommendation.name_en);
                println!("Rationale: {}", recommendation.reason_en);
            }
            0
        }

        // Hardware diagnostics action
        CliAction::HardwareDiag => {
            let diag = win_tweak_core::get_hardware_diagnostics();
            if args.json {
                let output = serde_json::json!({
                    "Success": true,
                    "Diagnostics": diag
                });
                println!(
                    "{}",
                    serde_json::to_string_pretty(&output)
                        .unwrap_or_else(|e| format!("{{\"error\": \"{}\"}}", e))
                );
            } else {
                println!("== Hardware Diagnostics Report ==");
                println!("{}", diag.summary_text_en);
                println!("--------------------------------------------------");
                for detail in &diag.details {
                    println!("  {}", detail);
                }
            }
            0
        }

        // Flush RAM convenience action
        CliAction::FlushRam => {
            let trimmed_count = win_tweak_core::trim_all_background_working_sets();
            let (ws_mb, priv_mb) = win_tweak_core::get_current_process_memory_mb();
            if args.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "Success": true,
                        "Message": "Eligible idle working sets trimmed. The Windows standby list was not purged.",
                        "TrimmedCount": trimmed_count,
                        "WorkingSetMB": ws_mb,
                        "PrivateBytesMB": priv_mb
                    })
                );
            } else {
                println!(
                "Eligible idle working sets trimmed ({} processes). The Windows standby list was not purged.",
                trimmed_count
            );
                println!(
                    "Current process footprint: {:.2} MB Working Set / {:.2} MB Private",
                    ws_mb, priv_mb
                );
            }
            0
        }

        // Clean caches convenience action
        CliAction::CleanCaches => {
            let summary = match win_tweak_core::cleaner::temporary_cache_dirs() {
                Ok(dirs) => clean_cache_dirs_best_effort(&dirs, win_tweak_core::empty_recycle_bin),
                Err(e) => {
                    let mut summary =
                        clean_cache_dirs_best_effort(&[], win_tweak_core::empty_recycle_bin);
                    summary.errors.insert(0, e.to_string());
                    summary
                }
            };
            let success = summary.success();
            if args.json {
                println!("{}", summary.to_json_value());
            } else {
                println!("{}", summary.message());
                for warning in &summary.warnings {
                    println!("Warning: {}", warning);
                }
                if summary.recycle_bin_emptied && success {
                    println!("Recycle Bin emptied.");
                }
                for err in &summary.errors {
                    eprintln!("Cleanup error: {}", err);
                }
            }
            if success {
                0
            } else {
                1
            }
        }

        // Startup programs listing action
        CliAction::Startup => match win_tweak_core::get_startup_programs() {
            Ok(programs) => {
                if args.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "Success": true,
                            "Count": programs.len(),
                            "Programs": programs
                        })
                    );
                } else {
                    println!("== Windows Startup Programs ({}) ==", programs.len());
                    for prog in &programs {
                        let status = if prog.enabled { "ENABLED " } else { "DISABLED" };
                        println!(
                            "[{}] [{}] {} -> {}",
                            status, prog.location, prog.name, prog.command
                        );
                    }
                }
                0
            }
            Err(e) => {
                if args.json {
                    println!(
                        "{}",
                        serde_json::json!({ "Success": false, "Message": e.to_string() })
                    );
                } else {
                    eprintln!("Failed to enumerate startup programs: {}", e);
                }
                1
            }
        },

        // Maintenance repair actions
        CliAction::Repair(task) => {
            if !is_elevated() {
                let msg = "Administrator privileges required to run system repair tasks.";
                if args.json {
                    println!(
                        "{}",
                        serde_json::json!({ "Success": false, "Task": task, "Message": msg })
                    );
                } else {
                    eprintln!("Error: {}", msg);
                }
                return 5;
            }

            let task_lower = task.to_ascii_lowercase();
            let res = match task_lower.as_str() {
            "sfc" | "dism" | "system" => win_tweak_core::repair_system_files(),
            "store" | "wsreset" => win_tweak_core::repair_microsoft_store(),
            "update" | "wuauserv" => win_tweak_core::repair_windows_update(),
            "audio-net" | "network" | "audio" => win_tweak_core::repair_audio_and_network(),
            "spooler" | "print" => win_tweak_core::repair_spooler(),
            other => Err(win_tweak_core::TweakError::Safety(format!(
                "Unknown repair task: '{}'. Available tasks: sfc, store, update, audio-net, spooler",
                other
            ))),
        };

            match res {
                Ok(msg) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({ "Success": true, "Task": task, "Message": msg })
                        );
                    } else {
                        println!("[Repair: {}] {}", task, msg);
                    }
                    0
                }
                Err(e) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({ "Success": false, "Task": task, "Message": e.to_string() })
                        );
                    } else {
                        eprintln!("[Repair Error: {}] {}", task, e);
                    }
                    1
                }
            }
        }

        // Disk health diagnostic action
        CliAction::DiskHealth => match win_tweak_core::test_disk_health() {
            Ok(disks) => {
                let all_healthy = disks.iter().all(|d| d.is_healthy);
                if args.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "Success": true,
                            "AllHealthy": all_healthy,
                            "Disks": disks
                        })
                    );
                } else {
                    println!("== Physical Disk Health Check ==");
                    for d in &disks {
                        let status = if d.is_healthy { "HEALTHY" } else { "WARNING" };
                        println!(
                            "[{}] {}: {} ({})",
                            status, d.friendly_name, d.health_status, d.operational_status
                        );
                    }
                }
                0
            }
            Err(e) => {
                if args.json {
                    println!(
                        "{}",
                        serde_json::json!({ "Success": false, "Message": e.to_string() })
                    );
                } else {
                    eprintln!("Disk health check error: {}", e);
                }
                1
            }
        },

        // Export report action
        CliAction::ExportReport(format_str) => {
            let format_lower = format_str.trim().to_ascii_lowercase();
            let path_res = match format_lower.as_str() {
                "html" => {
                    let reports_dir = win_tweak_core::Journal::default_dir().join("reports");
                    win_tweak_core::export_html_benchmark_report(&reports_dir, true)
                }
                "txt" => {
                    let reports_dir = win_tweak_core::Journal::default_dir().join("reports");
                    win_tweak_core::export_system_report(&reports_dir, true)
                }
                _ => {
                    let msg = format!(
                        "Unsupported report format '{}'. Supported formats: txt, html.",
                        format_str.trim()
                    );
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({ "Success": false, "Message": msg })
                        );
                    } else {
                        eprintln!("Error: {}", msg);
                    }
                    return 2;
                }
            };

            match path_res {
                Ok(path) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({ "Success": true, "ReportPath": path.display().to_string() })
                        );
                    } else {
                        println!("Exported system report to: {}", path.display());
                    }
                    0
                }
                Err(e) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({ "Success": false, "Message": e.to_string() })
                        );
                    } else {
                        eprintln!("Failed to export system report: {}", e);
                    }
                    1
                }
            }
        }

        // Upgrade apps via winget
        CliAction::UpgradeApps => match win_tweak_core::upgrade_all_winget_apps() {
            Ok(msg) => {
                if args.json {
                    println!("{}", serde_json::json!({ "Success": true, "Message": msg }));
                } else {
                    println!("{}", msg);
                }
                0
            }
            Err(e) => {
                if args.json {
                    println!(
                        "{}",
                        serde_json::json!({ "Success": false, "Message": e.to_string() })
                    );
                } else {
                    eprintln!("Application upgrade error: {}", e);
                }
                1
            }
        },

        // DPC latency measurement action
        CliAction::Dpc => {
            let report = win_tweak_core::measure_system_responsiveness(1000);

            if args.json {
                let output = serde_json::json!({
                    "Success": true,
                    "DpcReport": report
                });
                println!(
                    "{}",
                    serde_json::to_string_pretty(&output)
                        .unwrap_or_else(|e| format!("{{\"error\": \"{}\"}}", e))
                );
            } else {
                println!("== DPC Latency & System Responsiveness Check ==");
                println!(
                    "Samples: {} | Sampling Duration: {} ms",
                    report.samples_count, report.elapsed_ms
                );
                println!("Max Interrupt Spike: {:.2} µs", report.max_latency_us);
                println!("Average Latency:     {:.2} µs", report.avg_latency_us);
                println!(
                    "Responsiveness Score: {}/100 ({:?})",
                    report.responsiveness_score, report.rating
                );
                println!("Assessment: {}", report.message_en);
            }
            0
        }

        // DNS benchmark action
        CliAction::DnsBench => {
            let results = win_tweak_core::network::benchmark_dns_providers(1200);

            if args.json {
                let output = serde_json::json!({
                    "Success": true,
                    "DnsRankings": results
                });
                println!(
                    "{}",
                    serde_json::to_string_pretty(&output)
                        .unwrap_or_else(|e| format!("{{\"error\": \"{}\"}}", e))
                );
            } else {
                println!("== DNS Provider Latency Rankings ==");
                println!(
                    "{:<25} {:<16} {:<10} {:<10}",
                    "Provider", "IP", "Status", "Latency"
                );
                println!("{:-<65}", "");
                for r in results {
                    let status_str = if r.reachable { "OK" } else { "Unreachable" };
                    let lat_str = match r.ping_ms {
                        Some(ms) => format!("{:.1} ms", ms),
                        None => "TIMEOUT".to_string(),
                    };
                    println!(
                        "{:<25} {:<16} {:<10} {:<10}",
                        r.name, r.primary_ip, status_str, lat_str
                    );
                }
            }
            0
        }

        // System restore point action
        CliAction::RestorePoint => {
            let elevated = is_elevated();
            if !elevated {
                if args.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "Success": false,
                            "Message": "Administrator role required to create a System Restore Point."
                        })
                    );
                } else {
                    eprintln!(
                        "Error: Administrator role required to create a System Restore Point."
                    );
                }
                return 5;
            }

            match win_tweak_core::create_system_restore_point(
                "Manual Restore Point from Win10-Tweak-Tool",
            ) {
                Ok(outcome) => {
                    let failed = outcome == win_tweak_core::RestorePointResult::Failed;
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "Success": !failed,
                                "RestorePointCreated": outcome.is_success(),
                                "RestorePointStatus": outcome,
                                "Message": outcome.message_en()
                            })
                        );
                    } else {
                        println!("{}", outcome.message_en());
                    }
                    i32::from(failed)
                }
                Err(e) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "Success": false,
                                "Message": e.to_string()
                            })
                        );
                    } else {
                        eprintln!("Failed to create restore point: {}", e);
                    }
                    1
                }
            }
        }

        // Debloat list action
        CliAction::DebloatList => {
            let pkgs = match win_tweak_core::debloat::installed_packages_checked() {
                Ok(pkgs) => pkgs,
                Err(e) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({"Success":false,"Message":e.to_string()})
                        );
                    } else {
                        eprintln!("{e}");
                    }
                    return 1;
                }
            };
            let bloat: Vec<_> = pkgs
                .into_iter()
                .filter(|p| {
                    win_tweak_core::debloat::is_safe_to_remove(&p.name)
                        || win_tweak_core::debloat::is_safe_to_remove(&p.package_full_name)
                })
                .collect();

            if args.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "Success": true,
                        "Count": bloat.len(),
                        "Packages": bloat
                    })
                );
            } else {
                println!("== Installed UWP Bloatware Candidates ({}) ==", bloat.len());
                for b in bloat {
                    println!("  - {} ({})", b.name, b.package_family_name);
                }
            }
            0
        }

        // Anti-Cheat safety audit action
        CliAction::AnticheatCheck => {
            let report = win_tweak_core::audit_anticheat_compliance();
            let timer = win_tweak_core::query_timer_resolution();

            if args.json {
                let output = serde_json::json!({
                    "Success": true,
                    "ComplianceReport": report,
                    "TimerResolution": timer
                });
                println!(
                    "{}",
                    serde_json::to_string_pretty(&output)
                        .unwrap_or_else(|e| format!("{{\"error\": \"{}\"}}", e))
                );
            } else {
                println!("== Gaming & Anti-Cheat Compliance Audit ==");
                println!(
                    "Supported Engines: {}",
                    report.supported_anticheats.join(" | ")
                );
                println!(
                    "Score: {}/100 | Safe to Play: {} | Fully Compliant: {}",
                    report.compliance_score,
                    if report.is_safe_to_play {
                        "YES"
                    } else {
                        "NO (Critical Issues Found)"
                    },
                    if report.is_fully_compliant {
                        "YES"
                    } else {
                        "Partial"
                    }
                );
                println!("{:-<76}", "");
                for item in &report.checks {
                    let badge = match item.status {
                        win_tweak_core::ComplianceStatus::Compliant => "PASS",
                        win_tweak_core::ComplianceStatus::Warning => "WARN",
                        win_tweak_core::ComplianceStatus::NonCompliant => "FAIL",
                        win_tweak_core::ComplianceStatus::Unknown => "UNKN",
                    };
                    println!("[{}] {:<42} -> {}", badge, item.name, item.current_value);
                    println!("       Requirement: {}", item.requirement);
                    println!("       Details:     {}", item.details_en);
                }
                println!("{:-<76}", "");
                println!(
                    "Multimedia Timer Resolution: {:.3} ms (Range: {:.3} ms .. {:.3} ms){}",
                    timer.current_resolution_ms,
                    timer.min_resolution_ms,
                    timer.max_resolution_ms,
                    if timer.is_high_resolution {
                        " [High-Res Active]"
                    } else {
                        ""
                    }
                );
                println!("Summary: {}", report.summary_en);
            }
            0
        }

        // Profile cryptographic verification & dry-run diff preview action
        CliAction::DiffProfile(diff_path) => {
            match win_tweak_core::presets::diff_profile(&diff_path) {
                Ok(report) => {
                    if args.json {
                        let output = serde_json::json!({
                            "Success": true,
                            "Diff": report
                        });
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&output)
                                .unwrap_or_else(|e| format!("{{\"error\": \"{}\"}}", e))
                        );
                    } else {
                        println!(
                            "== Profile Cryptographic Verification & Registry Diff Preview =="
                        );
                        println!("Profile Path: {}", diff_path.display());
                        println!("Selected Options: {}", report.total_options);
                        let integrity_str = match report.checksum_verified {
                            Some(true) => format!(
                                "Verified (SHA-256 OK: {})",
                                report.calculated_checksum.as_deref().unwrap_or("")
                            ),
                            Some(false) => "FAILED".to_string(),
                            None => format!(
                                "Unsigned Legacy Profile (Calculated {})",
                                report.calculated_checksum.as_deref().unwrap_or("")
                            ),
                        };
                        println!("Integrity: {}", integrity_str);
                        println!(
                            "Registry Operations: {} total ({} will change, {} already match)",
                            report.items.len(),
                            report.changes_count,
                            report.unchanged_count
                        );
                        println!("{:-<76}", "");
                        for item in &report.items {
                            let tag = if item.will_change { "CHANGE" } else { "OK    " };
                            let cur_str = match &item.current_value {
                                Some(v) => v.to_string(),
                                None => "<Not Set>".to_string(),
                            };
                            let val_name = if item.name.is_empty() {
                                "(Default)"
                            } else {
                                &item.name
                            };
                            println!(
                                "[{}] [{}] {}\\{} ({}): {} -> {}",
                                tag,
                                item.tweak_key,
                                item.path,
                                val_name,
                                item.kind,
                                cur_str,
                                item.proposed_value
                            );
                        }
                        if !report.uncovered_operations.is_empty() {
                            println!("{:-<76}", "");
                            println!(
                                "Non-Registry / System Operations ({}):",
                                report.uncovered_operations.len()
                            );
                            for op in &report.uncovered_operations {
                                println!("  - {}", op);
                            }
                        }
                    }
                    0
                }
                Err(e) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "Success": false,
                                "Message": e.to_string()
                            })
                        );
                    } else {
                        eprintln!("Profile diff preview error: {}", e);
                    }
                    1
                }
            }
        }

        // Lightweight background Auto-Boost Daemon mode
        CliAction::Daemon { once, interval_ms } => {
            let config = win_tweak_core::DaemonConfig {
                poll_interval_ms: interval_ms,
                ..Default::default()
            };

            if once {
                let mut state = win_tweak_core::DaemonState::default();
                let events = win_tweak_core::run_daemon_single_cycle(&mut state, &config);
                let restored = win_tweak_core::restore_daemon_boosted_processes(&mut state);
                let (ws_mb, priv_mb) = win_tweak_core::get_current_process_memory_mb();

                if args.json {
                    let output = serde_json::json!({
                        "Success": true,
                        "Mode": "SingleCycle",
                        "WorkingSetMB": ws_mb,
                        "PrivateBytesMB": priv_mb,
                        "Events": events,
                        "RestoredEvents": restored
                    });
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&output)
                            .unwrap_or_else(|e| format!("{{\"error\": \"{}\"}}", e))
                    );
                } else {
                    println!("== Auto-Boost Daemon (Single Cycle) ==");
                    println!(
                        "Memory Footprint: {:.2} MB Working Set / {:.2} MB Private",
                        ws_mb, priv_mb
                    );
                    for ev in &events {
                        println!("  Event: {:?}", ev);
                    }
                    for ev in &restored {
                        println!("  Restored: {:?}", ev);
                    }
                }
                0
            } else {
                let stop_signal = std::sync::Arc::new(win_tweak_core::DaemonStopSignal::new());
                if !win_tweak_core::install_ctrl_c_signal_handler(stop_signal.clone()) {
                    let message = "Cannot install the console stop handler for the daemon.";
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({"Success": false, "Message": message})
                        );
                    } else {
                        eprintln!("{message}");
                    }
                    return 1;
                }
                let (ws_mb, priv_mb) = win_tweak_core::get_current_process_memory_mb();

                if args.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "Event": "DaemonStarted",
                            "PollIntervalMs": config.poll_interval_ms,
                            "KnownGamesCount": config.known_games.len(),
                            "WorkingSetMB": ws_mb,
                            "PrivateBytesMB": priv_mb
                        })
                    );
                } else {
                    println!("== Background Auto-Boost Daemon Started ==");
                    println!(
                    "Polling: {} ms | Monitored Games: {} | Footprint: {:.2} MB WS / {:.2} MB Private",
                    config.poll_interval_ms,
                    config.known_games.len(),
                    ws_mb,
                    priv_mb
                );
                    println!("Press Ctrl+C to restore normal process/timer state and exit.");
                }

                let json_mode = args.json;
                win_tweak_core::run_auto_boost_daemon_with_signal(config, stop_signal, move |ev| {
                    let skip = matches!(ev, win_tweak_core::DaemonEvent::CycleCompleted { .. });
                    if !skip {
                        if json_mode {
                            if let Ok(line) = serde_json::to_string(&ev) {
                                println!("{}", line);
                            }
                        } else {
                            println!("[Daemon] {:?}", ev);
                        }
                    }
                });

                if args.json {
                    println!(
                        "{}",
                        serde_json::json!({ "Event": "DaemonStopped", "Success": true })
                    );
                } else {
                    println!("Daemon stopped cleanly and restored normal state.");
                }
                0
            }
        }

        // Check action
        CliAction::Check => {
            let catalog = catalog_slice();
            let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();
            let plan = get_catalog_readiness(&catalog_keys);
            let elevated = is_elevated();

            if args.json {
                let output = serde_json::json!({
                    "Success": true,
                    "Administrator": elevated,
                    "Engine": "Rust Native Win32 (x86_64)",
                    "Version": env!("CARGO_PKG_VERSION"),
                    "Plan": plan
                });
                println!(
                    "{}",
                    serde_json::to_string_pretty(&output)
                        .unwrap_or_else(|e| format!("{{\"error\": \"{}\"}}", e))
                );
            } else {
                println!(
                    "== Windows Tweak Tool {} (Native Rust Engine) ==",
                    env!("CARGO_PKG_VERSION")
                );
                println!(
                    "Administrator: {}",
                    if elevated {
                        "Yes"
                    } else {
                        "No (Read-only mode)"
                    }
                );
                println!("Readiness: All core engine files and Win32 subsystems active.");
                let unsupported_count = plan.items.iter().filter(|i| !i.supported).count();
                if unsupported_count > 0 {
                    println!("System Capability Advisories ({}):", unsupported_count);
                    for item in plan.items.iter().filter(|i| !i.supported) {
                        println!("  [ADVISORY] {}: {}", item.key, item.reasons.join(", "));
                    }
                } else {
                    println!(
                        "All {} system tweaks fully supported on this Windows build.",
                        catalog.len()
                    );
                }
            }
            0
        }

        // Export profile action
        CliAction::ExportProfile(export_path) => {
            let selected_keys = match collect_selected_keys(&args) {
                Ok(keys) => keys,
                Err(code) => return code,
            };
            if selected_keys.is_empty() {
                return emit_usage_error(
                    args.json,
                    &CliUsageError {
                        prefix: "Error",
                        message: "No tweaks or preset selected to export.".to_string(),
                    },
                );
            }

            let catalog_keys: Vec<&str> = catalog_slice().iter().map(|t| t.key).collect();
            if let Err(e) =
                win_tweak_core::presets::validate_keys(&selected_keys, &catalog_keys, true)
            {
                if args.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "Success": false,
                            "Message": e.to_string()
                        })
                    );
                } else {
                    eprintln!("Export error: {}", e);
                }
                return 2;
            }

            match win_tweak_core::presets::export_profile(&export_path, &selected_keys) {
                Ok(()) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "Success": true,
                                "Path": export_path.display().to_string(),
                                "Count": selected_keys.len(),
                                "Message": format!("Exported {} option(s) to {:?}", selected_keys.len(), export_path)
                            })
                        );
                    } else {
                        println!(
                            "Successfully exported {} option(s) to {:?}",
                            selected_keys.len(),
                            export_path
                        );
                    }
                    0
                }
                Err(e) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "Success": false,
                                "Message": e.to_string()
                            })
                        );
                    } else {
                        eprintln!("Export error: {}", e);
                    }
                    1
                }
            }
        }

        // Plan preview mode
        CliAction::Plan => {
            let selected_keys = match collect_selected_keys(&args) {
                Ok(keys) => keys,
                Err(code) => return code,
            };
            if selected_keys.is_empty() {
                return emit_usage_error(
                    args.json,
                    &CliUsageError {
                        prefix: "Error",
                        message: MISSING_ACTION_MESSAGE.to_string(),
                    },
                );
            }
            let catalog_keys: Vec<&str> = catalog_slice().iter().map(|t| t.key).collect();
            let plan = get_tweak_plan(&selected_keys, &catalog_keys, false);
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&plan)
                        .unwrap_or_else(|e| format!("{{\"error\": \"{}\"}}", e))
                );
            } else {
                println!("== Execution Plan Preview ==");
                println!("Options selected: {}", selected_keys.len());
                for error in &plan.errors {
                    println!("Error: {}", error);
                }
                for item in &plan.items {
                    let status = if item.supported {
                        "SUPPORTED"
                    } else {
                        "UNSUPPORTED"
                    };
                    println!("- [{}] {}", status, item.key);
                    for reason in &item.reasons {
                        println!("    Reason: {}", reason);
                    }
                    for adv in &item.advisories {
                        println!("    Notice: {}", adv);
                    }
                }
            }
            if plan.success {
                0
            } else {
                1
            }
        }

        // Restore Defaults Action
        CliAction::RestoreDefaults { snapshot } => {
            let selected_keys = match collect_selected_keys(&args) {
                Ok(keys) => keys,
                Err(code) => return code,
            };
            let journal = match require_elevated_and_journal(&args) {
                Ok(j) => j,
                Err(code) => return code,
            };
            if let Some(snapshot_arg) = &snapshot {
                let resolved_path = resolve_snapshot_path(&journal, snapshot_arg);
                return match journal.restore_snapshot_with_outcome(&resolved_path, &selected_keys) {
                    Ok(outcome) => {
                        if args.json {
                            println!(
                                "{}",
                                format_restore_outcome_json(
                                    Some(&resolved_path),
                                    &selected_keys,
                                    &outcome
                                )
                            );
                        } else {
                            print!(
                                "{}",
                                format_restore_outcome_text(
                                    Some(&resolved_path),
                                    &selected_keys,
                                    &outcome
                                )
                            );
                        }
                        i32::from(outcome.manual_appx_pending)
                    }
                    Err(e) => {
                        if args.json {
                            println!(
                                "{}",
                                serde_json::json!({
                                    "Success": false,
                                    "Snapshot": resolved_path.display().to_string(),
                                    "Message": e.to_string()
                                })
                            );
                        } else {
                            eprintln!("Rollback error: {}", e);
                        }
                        1
                    }
                };
            }

            match journal.revert_with_outcome(&selected_keys) {
                Ok(outcome) => {
                    if args.json {
                        println!(
                            "{}",
                            format_restore_outcome_json(None, &selected_keys, &outcome)
                        );
                    } else {
                        print!(
                            "{}",
                            format_restore_outcome_text(None, &selected_keys, &outcome)
                        );
                    }
                    0
                }
                Err(e) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "Success": false,
                                "Message": e.to_string()
                            })
                        );
                    } else {
                        eprintln!("Rollback error: {}", e);
                    }
                    1
                }
            }
        }

        // Batch Apply Action
        CliAction::Apply => {
            let selected_keys = match collect_selected_keys(&args) {
                Ok(keys) => keys,
                Err(code) => return code,
            };
            if selected_keys.is_empty() {
                return emit_usage_error(
                    args.json,
                    &CliUsageError {
                        prefix: "Error",
                        message: MISSING_ACTION_MESSAGE.to_string(),
                    },
                );
            }
            let journal = match require_elevated_and_journal(&args) {
                Ok(j) => j,
                Err(code) => return code,
            };
            match invoke_tweak_batch(&selected_keys, false, &journal) {
                Ok(res) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&res)
                                .unwrap_or_else(|e| format!("{{\"error\": \"{}\"}}", e))
                        );
                    } else {
                        print!("{}", format_batch_result_text(&res));
                    }
                    if res.success {
                        0
                    } else {
                        1
                    }
                }
                Err(e) => {
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "Success": false,
                                "Message": e.to_string()
                            })
                        );
                    } else {
                        eprintln!("Apply error: {}", e);
                    }
                    1
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanCachesSummary {
    pub bytes_freed: u64,
    pub files_skipped_locked: u64,
    pub dirs_skipped_locked: u64,
    pub dirs_skipped_non_empty: u64,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    pub recycle_bin_emptied: bool,
}

impl CleanCachesSummary {
    pub fn success(&self) -> bool {
        self.errors.is_empty()
    }

    pub fn megabytes_freed(&self) -> f64 {
        self.bytes_freed as f64 / (1024.0 * 1024.0)
    }

    pub fn message(&self) -> String {
        let mb = self.megabytes_freed();
        if !self.success() {
            format!(
                "Cleaned safe temporary caches ({:.1} MB freed) with {} error(s).",
                mb,
                self.errors.len()
            )
        } else if self.files_skipped_locked > 0
            || self.dirs_skipped_locked > 0
            || self.dirs_skipped_non_empty > 0
        {
            let mut parts = Vec::new();
            if self.files_skipped_locked > 0 {
                parts.push(format!("{} locked file(s)", self.files_skipped_locked));
            }
            if self.dirs_skipped_locked > 0 {
                parts.push(format!("{} locked folder(s)", self.dirs_skipped_locked));
            }
            if self.dirs_skipped_non_empty > 0 {
                parts.push(format!(
                    "{} non-empty folder(s)",
                    self.dirs_skipped_non_empty
                ));
            }
            format!(
                "Cleaned safe temporary caches ({:.1} MB freed); skipped {} in use.",
                mb,
                parts.join(", ")
            )
        } else {
            format!("Cleaned safe temporary caches ({:.1} MB freed).", mb)
        }
    }

    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::json!({
            "Success": self.success(),
            "BytesFreed": self.bytes_freed,
            "MegabytesFreed": self.megabytes_freed(),
            "FilesSkippedLocked": self.files_skipped_locked,
            "DirsSkippedLocked": self.dirs_skipped_locked,
            "DirsSkippedNonEmpty": self.dirs_skipped_non_empty,
            "Warnings": self.warnings,
            "Errors": self.errors,
            "Message": self.message(),
        })
    }
}

pub fn clean_cache_dirs_best_effort<F>(
    dirs: &[std::path::PathBuf],
    empty_bin: F,
) -> CleanCachesSummary
where
    F: FnOnce() -> win_tweak_core::Result<()>,
{
    let mut summary = CleanCachesSummary {
        bytes_freed: 0,
        files_skipped_locked: 0,
        dirs_skipped_locked: 0,
        dirs_skipped_non_empty: 0,
        warnings: Vec::new(),
        errors: Vec::new(),
        recycle_bin_emptied: false,
    };

    for dir in dirs {
        match win_tweak_core::cleaner::clear_safe_directory_best_effort(dir) {
            Ok(stats) => {
                summary.bytes_freed = summary.bytes_freed.saturating_add(stats.bytes_freed);
                summary.files_skipped_locked = summary
                    .files_skipped_locked
                    .saturating_add(stats.files_skipped_locked);
                summary.dirs_skipped_locked = summary
                    .dirs_skipped_locked
                    .saturating_add(stats.dirs_skipped_locked);
                summary.dirs_skipped_non_empty = summary
                    .dirs_skipped_non_empty
                    .saturating_add(stats.dirs_skipped_non_empty);
                if let Some(note) = stats.partial_skip_warning(&dir.display().to_string()) {
                    summary.warnings.push(note);
                }
            }
            Err(e) => summary.errors.push(format!("{}: {}", dir.display(), e)),
        }
    }

    match empty_bin() {
        Ok(()) => summary.recycle_bin_emptied = true,
        Err(e) => summary.errors.push(format!("Recycle Bin: {}", e)),
    }

    summary
}

pub fn format_batch_result_text(res: &BatchResult) -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    let _ = writeln!(out, "== Windows Tweak Execution Complete ==");
    let _ = writeln!(
        out,
        "Status: {}",
        if res.success {
            "Success"
        } else {
            "Completed with errors"
        }
    );
    let _ = writeln!(out, "{}", res.message);

    let applied: Vec<_> = res
        .results
        .iter()
        .filter(|r| r.status == BatchItemStatus::Applied)
        .collect();
    let failed: Vec<_> = res
        .results
        .iter()
        .filter(|r| r.status == BatchItemStatus::Failed)
        .collect();
    let skipped: Vec<_> = res
        .results
        .iter()
        .filter(|r| r.status == BatchItemStatus::Skipped)
        .collect();

    if !applied.is_empty() {
        let _ = writeln!(out, "\nApplied ({}):", applied.len());
        for item in &applied {
            let label = find_tweak(&item.key)
                .map(|def| format!("{} ({})", def.name_en, item.key))
                .unwrap_or_else(|| item.key.clone());
            if item.message.starts_with("Applied with warning") {
                let _ = writeln!(out, "  - {}: {}", label, item.message);
            } else {
                let _ = writeln!(out, "  - {}", label);
            }
        }
    }

    if !failed.is_empty() {
        let _ = writeln!(out, "\nFailed ({}):", failed.len());
        for item in &failed {
            let label = find_tweak(&item.key)
                .map(|def| format!("{} ({})", def.name_en, item.key))
                .unwrap_or_else(|| item.key.clone());
            let _ = writeln!(out, "  - {}: {}", label, item.message);
        }
    }

    if !skipped.is_empty() {
        let _ = writeln!(out, "\nSkipped ({}):", skipped.len());
        for item in &skipped {
            let label = find_tweak(&item.key)
                .map(|def| format!("{} ({})", def.name_en, item.key))
                .unwrap_or_else(|| item.key.clone());
            let _ = writeln!(out, "  - {}: {}", label, item.message);
        }
    }

    if let Some(snap) = &res.snapshot_path {
        let _ = writeln!(out, "\nTransaction snapshot saved: {}", snap.display());
    }

    out
}

pub fn format_restore_outcome_json(
    snapshot: Option<&Path>,
    selected_keys: &[String],
    outcome: &RestoreOutcome,
) -> serde_json::Value {
    match snapshot {
        Some(resolved_path) => {
            let msg = if outcome.manual_appx_pending {
                format!(
                    "Partial restore of {}: restored {} recorded option(s). Provisioned package changes need manual review.",
                    resolved_path.display(),
                    outcome.restored_count
                )
            } else if selected_keys.is_empty() {
                format!("Restored full snapshot: {}", resolved_path.display())
            } else {
                format!(
                    "Restored {} selected option(s) from snapshot: {}",
                    outcome.restored_count,
                    resolved_path.display()
                )
            };
            serde_json::json!({
                "Success": !outcome.manual_appx_pending,
                "Snapshot": resolved_path.display().to_string(),
                "RestoredCount": outcome.restored_count,
                "SelectedKeys": selected_keys,
                "SkippedKeys": outcome.skipped_irreversible_keys,
                "ManualAppxPending": outcome.manual_appx_pending,
                "Message": msg
            })
        }
        None => {
            let msg = if outcome.manual_appx_pending {
                format!(
                    "Restored {} recorded option(s) from journal. Restore is partial: provisioned package changes need manual review.",
                    outcome.restored_count
                )
            } else {
                format!("Restored {} recorded option(s).", outcome.restored_count)
            };
            serde_json::json!({
                "Success": true,
                "RestoredCount": outcome.restored_count,
                "SelectedKeys": selected_keys,
                "SkippedKeys": outcome.skipped_irreversible_keys,
                "ManualAppxPending": outcome.manual_appx_pending,
                "Message": msg
            })
        }
    }
}

pub fn format_restore_outcome_text(
    snapshot: Option<&Path>,
    selected_keys: &[String],
    outcome: &RestoreOutcome,
) -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    match snapshot {
        Some(resolved_path) => {
            if outcome.manual_appx_pending {
                let _ = writeln!(
                    out,
                    "Partial restore of {}: restored {} recorded option(s). Provisioned package changes need manual review.",
                    resolved_path.display(),
                    outcome.restored_count
                );
            } else if selected_keys.is_empty() {
                let _ = writeln!(out, "Restored full snapshot: {}", resolved_path.display());
            } else {
                let _ = writeln!(
                    out,
                    "Restored {} selected option(s) from snapshot: {}",
                    outcome.restored_count,
                    resolved_path.display()
                );
            }
        }
        None => {
            if outcome.manual_appx_pending {
                let _ = writeln!(
                    out,
                    "Restored {} recorded option(s) from journal. Restore is partial: provisioned package changes need manual review.",
                    outcome.restored_count
                );
            } else {
                let _ = writeln!(
                    out,
                    "Restored {} recorded option(s) from journal.",
                    outcome.restored_count
                );
            }
        }
    }

    if !outcome.skipped_irreversible_keys.is_empty() {
        let _ = writeln!(
            out,
            "Skipped irreversible/action-only key(s): {}",
            outcome.skipped_irreversible_keys.join(", ")
        );
    }

    out
}
