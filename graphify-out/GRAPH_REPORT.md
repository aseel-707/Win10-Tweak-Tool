# Graph Report - Win10-Tweak-Tool  (2026-12-01)

## Corpus Check
- 48 files · ~77,881 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 12 file(s) not represented in the graph (top: (none) 6, .ico 2, .toml 1)

## Summary
- 1070 nodes · 2701 edges · 56 communities (40 shown, 16 thin omitted)
- Extraction: 86% EXTRACTED · 14% INFERRED · 0% AMBIGUOUS · INFERRED: 391 edges (avg confidence: 0.84)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `9ab6d9e6`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- win-tweak-gui/src/lib.rs
- RestoreFlagGuard<'a>
- TweakError
- coverage_and_regression_tests.rs
- win-tweak-tool/src/main.rs
- RegistryDiffItem
- debloat.rs
- hardware.rs
- bidi.rs
- anticheat.rs
- daemon.rs
- phase2_phase3_suite_tests.rs
- get_tweak_plan
- win-tweak-core
- security_tests.rs
- services.rs
- restore_point.rs
- crypto.rs
- cleaner.rs
- catalog_slice
- AppTheme
- win-tweak-cli/src/lib.rs
- perf_benchmarks.rs
- win-tweak-core/src/lib.rs
- coverage_and_regression_tests.rs
- security_comprehensive_tests.rs
- presets.rs
- Journal
- ActiveTab
- clear_directory_contents_internal
- .restore_snapshot_unlocked
- network.rs
- repair_spooler_with_controller
- .render_content
- maintenance.rs
- is_reparse_point
- WorkerMessage
- journal.rs
- AppLang
- install_selected_winget_apps
- .render_ui
- DaemonConfig
- DaemonEvent
- ComplianceStatus
- test_journal_dry_run_values_equivalent_edge_matrix
- MockSpoolerServiceControl
- .preview_plan
- is_scoped_temp_path
- EnvGuard
- console_ctrl_handler

## God Nodes (most connected - your core abstractions)
1. `Journal` - 76 edges
2. `TweakToolApp` - 62 edges
3. `TweakError` - 38 edges
4. `reg_set_raw()` - 37 edges
5. `Snapshot` - 35 edges
6. `reg_remove_value()` - 34 edges
7. `reg_get_raw()` - 33 edges
8. `shape_arabic()` - 26 edges
9. `reg_remove_key_if_empty()` - 24 edges
10. `get_tweak_plan()` - 23 edges

## Surprising Connections (you probably didn't know these)
- `test_validate_safe_cleanup_path_rejections()` --calls--> `validate_safe_cleanup_path()`  [INFERRED]
  crates/win-tweak-core/tests/security_tests.rs → crates/win-tweak-core/src/cleaner.rs
- `test_debloat_safety_and_protected_package_filtering()` --calls--> `is_safe_to_remove()`  [INFERRED]
  crates/win-tweak-core/tests/hardware_and_advanced_engine_tests.rs → crates/win-tweak-core/src/debloat.rs
- `run_cli_with_args()` --calls--> `catalog_slice()`  [INFERRED]
  crates/win-tweak-cli/src/lib.rs → crates/win-tweak-core/src/catalog.rs
- `run_cli_with_args()` --calls--> `is_elevated()`  [INFERRED]
  crates/win-tweak-cli/src/lib.rs → crates/win-tweak-core/src/lib.rs
- `run_cli_with_args()` --calls--> `invoke_tweak_batch()`  [INFERRED]
  crates/win-tweak-cli/src/lib.rs → crates/win-tweak-core/src/operations.rs

## Import Cycles
- 1-file cycle: `crates/win-tweak-core/src/services.rs -> crates/win-tweak-core/src/services.rs`
- 1-file cycle: `crates/win-tweak-core/src/daemon.rs -> crates/win-tweak-core/src/daemon.rs`
- 1-file cycle: `crates/win-tweak-tool/src/main.rs -> crates/win-tweak-tool/src/main.rs`
- 2-file cycle: `crates/win-tweak-core/src/lib.rs -> crates/win-tweak-core/src/restore_point.rs -> crates/win-tweak-core/src/lib.rs`

## Communities (56 total, 16 thin omitted)

### Community 0 - "win-tweak-gui/src/lib.rs"
Cohesion: 0.10
Nodes (21): click_at(), collect_shape_rec(), contains_presentation_forms(), DaemonController, DaemonUiSnapshot, dirs_or_desktop(), find_text_center(), format_cpu_banner() (+13 more)

### Community 2 - "TweakError"
Cohesion: 0.05
Nodes (42): delete_bcd_value(), CATALOG_INDEX, Result, TweakError, AccessDenied, Bcd, Catalog, Debloat (+34 more)

### Community 3 - "coverage_and_regression_tests.rs"
Cohesion: 0.11
Nodes (16): AppxSnapshotEntry, BcdSnapshotEntry, deserialize_power_opt(), DnsSnapshotEntry, DohSnapshotEntry, FileMoveSnapshotEntry, PowerSettingEntry, PowerSnapshot (+8 more)

### Community 4 - "win-tweak-tool/src/main.rs"
Cohesion: 0.47
Nodes (7): args(), cli_arguments_route_to_cli(), empty_or_binary_only_launches_gui(), explicit_gui_flags_launch_gui(), help_and_version_override_gui_flags(), main(), should_launch_gui()

### Community 6 - "debloat.rs"
Cohesion: 0.16
Nodes (19): format_cmd_failure(), installed_packages_checked(), is_safe_to_remove(), list_installed_uwp_packages(), list_provisioned_packages(), PROTECTED_APPX_PATTERNS, PROTECTED_APPX_PATTERNS_LOWER, provisioned_packages_checked() (+11 more)

### Community 9 - "hardware.rs"
Cohesion: 0.06
Nodes (52): build_type17_record(), CpuArchitectureInfo, CpuVendor, Amd, Intel, Other, detect_cpu_architecture(), detect_hardware_profile() (+44 more)

### Community 10 - "bidi.rs"
Cohesion: 0.05
Nodes (37): dyn WrappedKeyRef + '_, get_cache(), get_reshaper(), get_wrapped_cache(), is_combining_or_modifier(), MAX_SHAPE_CACHE_ENTRIES, MAX_WRAPPED_CACHE_ENTRIES, mirror_bidi_char() (+29 more)

### Community 11 - "anticheat.rs"
Cohesion: 0.13
Nodes (15): ACTIVE_TIMER_LOCKS, active_timer_locks(), CODEINTEGRITY_OPTION_DEBUGMODE_ENABLED, CODEINTEGRITY_OPTION_ENABLED, CODEINTEGRITY_OPTION_HVCI_KMCI_ENABLED, CODEINTEGRITY_OPTION_TESTSIGN, NEXT_TIMER_LOCK_ID, NtQueryTimerResolution() (+7 more)

### Community 12 - "daemon.rs"
Cohesion: 0.10
Nodes (11): AutoHandle, BoostedProcessInfo, CRITICAL_SYSTEM_PROCESSES, DaemonState, DEFAULT_KNOWN_GAMES, enumerate_process_ids(), get_process_creation_time(), get_process_name() (+3 more)

### Community 13 - "phase2_phase3_suite_tests.rs"
Cohesion: 0.14
Nodes (13): audit_anticheat_compliance(), lock_timer_resolution(), NtQuerySystemInformation(), parse_system_start_options(), query_kernel_code_integrity_options(), query_kernel_dma_guard_enabled(), get_current_process_memory_mb(), trim_current_process_working_set() (+5 more)

### Community 14 - "get_tweak_plan"
Cohesion: 0.20
Nodes (21): get_catalog(), build_plan(), get_catalog_readiness(), get_tweak_plan(), PlanItem, TweakPlan, get_presets(), validate_keys() (+13 more)

### Community 15 - "win-tweak-core"
Cohesion: 0.83
Nodes (4): win-tweak-cli, win-tweak-core, win-tweak-gui, win-tweak-tool

### Community 16 - "security_tests.rs"
Cohesion: 0.13
Nodes (13): clear_safe_directory(), clear_safe_directory_with_stats(), test_benchmark_cleaner_500_file_nested_tree(), test_cleaner_partial_failure_accounting_with_locked_file(), create_junction(), test_ancestor_directory_replaced_with_junction_during_traversal(), test_cleaner_blocks_ancestor_junction_before_canonicalization(), test_cleaner_blocks_reparse_point_as_target() (+5 more)

### Community 17 - "services.rs"
Cohesion: 0.19
Nodes (10): is_win32_error_code(), open_service(), query_service_status(), ScHandle, ServiceManager, start_service(), stop_service(), test_is_win32_error_code_matches_raw_and_hresult() (+2 more)

### Community 18 - "restore_point.rs"
Cohesion: 0.13
Nodes (17): is_elevated(), create_system_restore_point(), create_with_backend(), MockBackend, RestorePointBackend, RestorePointResult, Created, Failed (+9 more)

### Community 19 - "crypto.rs"
Cohesion: 0.14
Nodes (17): CachedAlgHandle, compute_sha256(), constant_time_hex_eq(), get_sha256_alg_handle(), SHA256_ALG_HANDLE, test_sha256_standard_vectors(), verify_digest_matches(), verify_sha256() (+9 more)

### Community 21 - "cleaner.rs"
Cohesion: 0.08
Nodes (18): CleanupStats, clear_spool_queue_with_stats(), clear_spool_queue_with_stats_with_root(), FILE_ATTRIBUTE_REPARSE_POINT_MASK, get_protected_paths_cache(), local_app_data(), normalize_path_key(), program_data() (+10 more)

### Community 22 - "catalog_slice"
Cohesion: 0.19
Nodes (13): CATALOG, catalog_slice(), find_tweak(), TweakDefinition, BatchResult, BatchResultItem, invoke_tweak_batch(), test_catalog_all_non_gui_tweaks_dry_run_cleanly() (+5 more)

### Community 23 - "AppTheme"
Cohesion: 0.50
Nodes (4): AppTheme, CyberNeon, DarkObsidian, MidnightOled

### Community 24 - "win-tweak-cli/src/lib.rs"
Cohesion: 0.32
Nodes (3): CliArgs, run_cli(), run_cli_with_args()

### Community 25 - "perf_benchmarks.rs"
Cohesion: 0.07
Nodes (51): apply_service_startup_batch(), canonical_registry_id(), encode_reg_value(), encode_wide_nul_bytes(), parse_registry_path(), reg_enum_values(), reg_get_raw(), reg_get_raw_with_key_status() (+43 more)

### Community 26 - "win-tweak-core/src/lib.rs"
Cohesion: 0.12
Nodes (6): empty_recycle_bin(), HardwareDiagnostics, PresetRecommendation, GetSystemDirectoryW(), resolve_system32_dir(), repair_system_files()

### Community 27 - "coverage_and_regression_tests.rs"
Cohesion: 0.16
Nodes (8): get_hardware_diagnostics(), export_html_benchmark_report(), export_system_report(), validate_and_prepare_report_dir(), write_report_file_no_overwrite(), ENV_MUTEX, test_hardware_diagnostics_and_recommendation_edge_cases(), test_maintenance_report_exports_create_dir_and_format_content()

### Community 28 - "security_comprehensive_tests.rs"
Cohesion: 0.10
Nodes (11): is_same_or_descendant_norm(), validate_safe_cleanup_path(), create_junction(), ENV_MUTEX, EnvGuard, test_cleaner_protects_current_exe_dir_and_backup_dir_and_ancestors(), test_cleaner_rejects_case_and_forward_slash_protected_paths(), test_cleaner_rejects_malformed_relative_unc_and_device_paths() (+3 more)

### Community 29 - "presets.rs"
Cohesion: 0.20
Nodes (11): ProfileDiffReport, build_presets(), diff_keys(), diff_profile(), ImportedProfileInfo, MAX_PROFILE_BYTES, MAX_PROFILE_KEYS, PresetInfo (+3 more)

### Community 31 - "ActiveTab"
Cohesion: 0.15
Nodes (13): ActiveTab, Apps, Cleanup, CpuTune, Debloat, Gaming, Hardening, Network (+5 more)

### Community 32 - "clear_directory_contents_internal"
Cohesion: 0.18
Nodes (16): clear_directory_contents_internal(), clear_explorer_caches(), lock_directory_chain(), lock_local_directory(), open_verified_dir_handle(), path_to_wide_checked(), removes_only_named_explorer_cache_databases(), safe_delete_dir_via_handle() (+8 more)

### Community 36 - "network.rs"
Cohesion: 0.11
Nodes (34): active_interfaces(), adapter_guid(), apply_dns_provider(), apply_gaming_nic_tuning(), apply_network_latency_tuning(), apply_tcp_latency_engine(), benchmark_dns_providers(), configured_ipv4_servers() (+26 more)

### Community 37 - "repair_spooler_with_controller"
Cohesion: 0.16
Nodes (7): repair_spooler(), repair_spooler_with_controller(), SpoolerServiceController, SystemSpoolerController, service_was_running(), test_maintenance_repair_spooler_edge_cases(), test_repair_spooler_simulated_partial_and_complete_failures_and_service_restoration()

### Community 38 - ".render_content"
Cohesion: 0.26
Nodes (4): tr_text(), tr_text_lazy(), tr_text_wrapped(), TweakToolApp

### Community 39 - "maintenance.rs"
Cohesion: 0.19
Nodes (16): check_output(), cleanup_and_restart_errors_are_both_reported(), disk_health_requires_valid_nonempty_records(), DiskHealthInfo, get_winget_exe(), parse_disk_health(), repair_audio_and_network(), repair_microsoft_store() (+8 more)

### Community 40 - "is_reparse_point"
Cohesion: 0.27
Nodes (11): is_reparse_point(), ALLOWED_RUN_KEYS, apply_startup_program_state(), get_startup_programs(), get_user_startup_dir(), move_file_no_overwrite(), resolve_allowed_run_key(), RunKeySpec (+3 more)

### Community 41 - "WorkerMessage"
Cohesion: 0.14
Nodes (12): TimerResolutionInfo, WorkerMessage, ActionStatus, AntiCheatAudit, ApplyComplete, DaemonStopped, DiskHealthChecked, DnsBenchmarked (+4 more)

### Community 42 - "journal.rs"
Cohesion: 0.16
Nodes (3): JournalLock, MAX_SNAPSHOT_BYTES, RestoreFlagGuard

### Community 43 - "AppLang"
Cohesion: 0.21
Nodes (10): AppLang, Arabic, English, lang_pref_parses_saved_codes_only(), lang_pref_path(), load_lang_pref(), parse_lang_pref(), run_gui() (+2 more)

### Community 44 - "install_selected_winget_apps"
Cohesion: 0.27
Nodes (8): html_escape(), install_directx_runtimes(), install_selected_winget_apps(), install_visual_cpp_all_in_one(), is_valid_winget_app_id(), test_maintenance_install_selected_winget_apps_empty_rejected(), test_winget_injection_html_escaping_profile_limits_and_crypto_ct(), WingetProbed

### Community 46 - "DaemonConfig"
Cohesion: 0.22
Nodes (5): CTRL_C_STOP_FLAG, DaemonConfig, defaults_avoid_background_trimming_and_timer_lock(), install_ctrl_c_handler(), run_auto_boost_daemon()

### Community 47 - "DaemonEvent"
Cohesion: 0.22
Nodes (9): DaemonEvent, CycleCompleted, GameDetectedAndBoosted, GameExited, PriorityRestored, PriorityRestoreFailed, TimerResolutionLocked, TimerResolutionRestored (+1 more)

### Community 48 - "ComplianceStatus"
Cohesion: 0.29
Nodes (7): AntiCheatCheckItem, AntiCheatComplianceReport, ComplianceStatus, Compliant, NonCompliant, Unknown, Warning

### Community 53 - "is_scoped_temp_path"
Cohesion: 0.67
Nodes (3): is_scoped_temp_path(), test_is_scoped_temp_path_boundaries(), test_scoped_temp_path_validation()

## Knowledge Gaps
- **65 isolated node(s):** `Compliant`, `Warning`, `NonCompliant`, `Unknown`, `GameDetectedAndBoosted` (+60 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 304 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **16 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `Journal` connect `Journal` to `win-tweak-gui/src/lib.rs`, `TweakError`, `coverage_and_regression_tests.rs`, `RegistryDiffItem`, `debloat.rs`, `hardware.rs`, `phase2_phase3_suite_tests.rs`, `security_tests.rs`, `catalog_slice`, `win-tweak-cli/src/lib.rs`, `perf_benchmarks.rs`, `win-tweak-core/src/lib.rs`, `coverage_and_regression_tests.rs`, `security_comprehensive_tests.rs`, `.restore_snapshot_unlocked`, `snapshot_edge_cases_tests.rs`, `network.rs`, `.render_content`, `is_reparse_point`, `journal.rs`?**
  _High betweenness centrality (0.201) - this node is a cross-community bridge._
- **Are the 24 inferred relationships involving `reg_set_raw()` (e.g. with `.restore_snapshot_unlocked()` and `.set_reg()`) actually correct?**
  _`reg_set_raw()` has 24 INFERRED edges - model-reasoned connections that need verification._
- **What connects `Compliant`, `Warning`, `NonCompliant` to the rest of the system?**
  _65 weakly-connected nodes found - possible missing edges._
- **Should `win-tweak-gui/src/lib.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.09523809523809523 - nodes in this community are weakly interconnected._
- **Why does `TweakError` connect `TweakError` to `debloat.rs`, `phase2_phase3_suite_tests.rs`, `get_tweak_plan`, `security_tests.rs`, `services.rs`, `restore_point.rs`, `crypto.rs`, `cleaner.rs`, `catalog_slice`, `perf_benchmarks.rs`, `win-tweak-core/src/lib.rs`, `coverage_and_regression_tests.rs`, `security_comprehensive_tests.rs`, `presets.rs`, `snapshot_edge_cases_tests.rs`, `network.rs`, `maintenance.rs`, `is_reparse_point`, `journal.rs`?**
  _High betweenness centrality (0.116) - this node is a cross-community bridge._
- **Should `TweakError` be split into smaller, more focused modules?**
  _Cohesion score 0.05450733752620545 - nodes in this community are weakly interconnected._
- **Why does `TweakToolApp` connect `.render_content` to `win-tweak-gui/src/lib.rs`, `network.rs`, `is_reparse_point`, `WorkerMessage`, `hardware.rs`, `AppLang`, `install_selected_winget_apps`, `.render_ui`, `bidi.rs`, `ComplianceStatus`, `.preview_plan`, `AppTheme`, `win-tweak-core/src/lib.rs`, `Journal`, `ActiveTab`?**
  _High betweenness centrality (0.100) - this node is a cross-community bridge._