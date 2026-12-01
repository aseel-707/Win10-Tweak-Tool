# Graph Report - Win10-Tweak-Tool  (2026-12-01)

## Corpus Check
- 48 files · ~76,226 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 12 file(s) not represented in the graph (top: (none) 6, .ico 2, .toml 1)

## Summary
- 1062 nodes · 2678 edges · 42 communities (35 shown, 7 thin omitted)
- Extraction: 85% EXTRACTED · 15% INFERRED · 0% AMBIGUOUS · INFERRED: 390 edges (avg confidence: 0.84)
- Token cost: 0 input · 0 output

## Community Hubs (Navigation)
- win-tweak-gui/src/lib.rs
- RestoreFlagGuard<'a>
- TweakError
- coverage_and_regression_tests.rs
- startup.rs
- Journal
- debloat.rs
- hardware.rs
- bidi.rs
- anticheat.rs
- daemon.rs
- registry.rs
- get_tweak_plan
- win-tweak-core
- security_tests.rs
- services.rs
- restore_point.rs
- phase2_phase3_suite_tests.rs
- cleaner.rs
- catalog_slice
- AppTheme
- perf_benchmarks.rs
- reg_set_raw
- power.rs
- get_system32_exe
- security_comprehensive_tests.rs
- presets.rs
- .is_dry_run
- ActiveTab
- test_malicious_mixed_snapshot_aborts_before_any_registry_mutation
- .restore_snapshot_unlocked
- deserialize
- network.rs
- .render_content
- maintenance.rs
- .set_status
- journal.rs
- DaemonController

## God Nodes (most connected - your core abstractions)
1. `Journal` - 76 edges
2. `TweakToolApp` - 61 edges
3. `TweakError` - 38 edges
4. `reg_set_raw()` - 37 edges
5. `Snapshot` - 35 edges
6. `reg_remove_value()` - 34 edges
7. `reg_get_raw()` - 33 edges
8. `shape_arabic()` - 26 edges
9. `reg_remove_key_if_empty()` - 24 edges
10. `get_tweak_plan()` - 23 edges

## Surprising Connections (you probably didn't know these)
- `test_debloat_safety_and_protected_package_filtering()` --calls--> `is_safe_to_remove()`  [INFERRED]
  crates/win-tweak-core/tests/hardware_and_advanced_engine_tests.rs → crates/win-tweak-core/src/debloat.rs
- `test_network_apply_dns_provider_dry_run_and_unknown_provider()` --calls--> `apply_dns_provider()`  [INFERRED]
  crates/win-tweak-core/tests/coverage_and_regression_tests.rs → crates/win-tweak-core/src/network.rs
- `test_benchmark_multi_entry_journal_transaction_and_revert()` --calls--> `reg_remove_key_if_empty()`  [INFERRED]
  crates/win-tweak-core/tests/perf_benchmarks.rs → crates/win-tweak-core/src/registry.rs
- `run_cli_with_args()` --calls--> `is_elevated()`  [INFERRED]
  crates/win-tweak-cli/src/lib.rs → crates/win-tweak-core/src/lib.rs
- `run_cli_with_args()` --calls--> `get_catalog_readiness()`  [INFERRED]
  crates/win-tweak-cli/src/lib.rs → crates/win-tweak-core/src/plan.rs

## Import Cycles
- 1-file cycle: `crates/win-tweak-core/src/services.rs -> crates/win-tweak-core/src/services.rs`
- 1-file cycle: `crates/win-tweak-core/src/daemon.rs -> crates/win-tweak-core/src/daemon.rs`
- 1-file cycle: `crates/win-tweak-tool/src/main.rs -> crates/win-tweak-tool/src/main.rs`
- 2-file cycle: `crates/win-tweak-core/src/lib.rs -> crates/win-tweak-core/src/restore_point.rs -> crates/win-tweak-core/src/lib.rs`

## Communities (42 total, 7 thin omitted)

### Community 0 - "win-tweak-gui/src/lib.rs"
Cohesion: 0.15
Nodes (19): get_current_process_memory_mb(), get_startup_programs(), StartupProgram, click_at(), collect_shape_rec(), contains_presentation_forms(), find_text_center(), format_cpu_banner() (+11 more)

### Community 2 - "TweakError"
Cohesion: 0.05
Nodes (20): CachedAlgHandle, get_sha256_alg_handle(), SHA256_ALG_HANDLE, TweakError, AccessDenied, Bcd, Catalog, Debloat (+12 more)

### Community 3 - "coverage_and_regression_tests.rs"
Cohesion: 0.06
Nodes (22): AppxSnapshotEntry, BcdSnapshotEntry, deserialize_power_opt(), DnsSnapshotEntry, DohSnapshotEntry, FileMoveSnapshotEntry, PowerSettingEntry, PowerSnapshot (+14 more)

### Community 4 - "startup.rs"
Cohesion: 0.10
Nodes (13): ALLOWED_RUN_KEYS, apply_startup_program_state(), get_user_startup_dir(), move_file_no_overwrite(), resolve_allowed_run_key(), RunKeySpec, args(), cli_arguments_route_to_cli() (+5 more)

### Community 6 - "debloat.rs"
Cohesion: 0.16
Nodes (19): format_cmd_failure(), installed_packages_checked(), is_safe_to_remove(), list_installed_uwp_packages(), list_provisioned_packages(), PROTECTED_APPX_PATTERNS, PROTECTED_APPX_PATTERNS_LOWER, provisioned_packages_checked() (+11 more)

### Community 9 - "hardware.rs"
Cohesion: 0.06
Nodes (57): build_type17_record(), CpuArchitectureInfo, CpuVendor, Amd, Intel, Other, detect_cpu_architecture(), detect_hardware_profile() (+49 more)

### Community 10 - "bidi.rs"
Cohesion: 0.05
Nodes (37): dyn WrappedKeyRef + '_, get_cache(), get_reshaper(), get_wrapped_cache(), is_combining_or_modifier(), MAX_SHAPE_CACHE_ENTRIES, MAX_WRAPPED_CACHE_ENTRIES, mirror_bidi_char() (+29 more)

### Community 11 - "anticheat.rs"
Cohesion: 0.08
Nodes (30): ACTIVE_TIMER_LOCKS, active_timer_locks(), AntiCheatCheckItem, AntiCheatComplianceReport, audit_anticheat_compliance(), CODEINTEGRITY_OPTION_DEBUGMODE_ENABLED, CODEINTEGRITY_OPTION_ENABLED, CODEINTEGRITY_OPTION_HVCI_KMCI_ENABLED (+22 more)

### Community 12 - "daemon.rs"
Cohesion: 0.05
Nodes (30): AutoHandle, BoostedProcessInfo, console_ctrl_handler(), CRITICAL_SYSTEM_PROCESSES, CTRL_C_STOP_FLAG, DaemonConfig, DaemonEvent, CycleCompleted (+22 more)

### Community 13 - "registry.rs"
Cohesion: 0.19
Nodes (14): apply_service_startup_batch(), encode_reg_value(), encode_wide_nul_bytes(), parse_registry_path(), reg_enum_values(), reg_get_raw_with_key_status(), reg_key_exists(), reg_value_to_kind_and_value() (+6 more)

### Community 14 - "get_tweak_plan"
Cohesion: 0.25
Nodes (17): get_catalog(), get_tweak_plan(), get_presets(), validate_keys(), test_conflicting_options_rejected(), test_gui_only_rejected_in_cli(), test_new_gaming_and_tcp_tweaks_catalog_presets_and_plan(), selection_the_size_of_the_catalog_still_checks_conflicts() (+9 more)

### Community 15 - "win-tweak-core"
Cohesion: 0.83
Nodes (4): win-tweak-cli, win-tweak-core, win-tweak-gui, win-tweak-tool

### Community 16 - "security_tests.rs"
Cohesion: 0.12
Nodes (15): clear_safe_directory(), clear_safe_directory_with_stats(), is_reparse_point(), is_scoped_temp_path(), test_benchmark_cleaner_500_file_nested_tree(), test_cleaner_partial_failure_accounting_with_locked_file(), test_is_scoped_temp_path_boundaries(), create_junction() (+7 more)

### Community 17 - "services.rs"
Cohesion: 0.19
Nodes (8): is_win32_error_code(), open_service(), ScHandle, ServiceManager, stop_service(), test_is_win32_error_code_matches_raw_and_hresult(), test_open_service_rejects_invalid_name_before_scm(), wait_for_state()

### Community 18 - "restore_point.rs"
Cohesion: 0.13
Nodes (17): is_elevated(), create_system_restore_point(), create_with_backend(), MockBackend, RestorePointBackend, RestorePointResult, Created, Failed (+9 more)

### Community 19 - "phase2_phase3_suite_tests.rs"
Cohesion: 0.20
Nodes (15): compute_sha256(), constant_time_hex_eq(), test_sha256_standard_vectors(), verify_digest_matches(), verify_sha256(), export_profile(), import_profile(), import_profile_with_info() (+7 more)

### Community 21 - "cleaner.rs"
Cohesion: 0.06
Nodes (36): CleanupStats, clear_directory_contents_internal(), clear_explorer_caches(), clear_spool_queue_with_stats(), clear_spool_queue_with_stats_with_root(), empty_recycle_bin(), FILE_ATTRIBUTE_REPARSE_POINT_MASK, get_protected_paths_cache() (+28 more)

### Community 22 - "catalog_slice"
Cohesion: 0.18
Nodes (13): CliArgs, run_cli(), run_cli_with_args(), catalog_slice(), find_tweak(), BatchResult, BatchResultItem, invoke_tweak_batch() (+5 more)

### Community 23 - "AppTheme"
Cohesion: 0.50
Nodes (4): AppTheme, CyberNeon, DarkObsidian, MidnightOled

### Community 24 - "perf_benchmarks.rs"
Cohesion: 0.15
Nodes (9): canonical_registry_id(), get_process_memory(), GetCurrentProcess(), K32GetProcessMemoryInfo(), PROCESS_MEMORY_COUNTERS, test_benchmark_multi_entry_journal_transaction_and_revert(), test_benchmark_registry_path_parsing_and_canonical_id(), test_benchmark_snapshot_lookup_250_entries() (+1 more)

### Community 25 - "reg_set_raw"
Cohesion: 0.18
Nodes (23): reg_get_raw(), reg_remove_key_if_empty(), reg_remove_value(), reg_set_raw(), validate_mutable_registry_subpath(), test_journal_v2_full_revert_support(), test_multi_option_ownership_prevents_premature_rollback(), test_revert_unknown_or_already_restored_option_rejected() (+15 more)

### Community 26 - "power.rs"
Cohesion: 0.18
Nodes (12): CATALOG, CATALOG_INDEX, TweakDefinition, Result, ASPM, CPMAXCORES, CPMINCORES, HETEROPOLICY (+4 more)

### Community 27 - "get_system32_exe"
Cohesion: 0.18
Nodes (12): get_system32_exe(), get_active_power_scheme(), get_power_setting_value(), restore_power_setting(), set_active_power_scheme(), set_power_value(), set_power_values(), set_scheme_values() (+4 more)

### Community 28 - "security_comprehensive_tests.rs"
Cohesion: 0.10
Nodes (14): is_same_or_descendant_norm(), validate_safe_cleanup_path(), set_startup_program_state(), create_junction(), ENV_MUTEX, EnvGuard, test_cleaner_protects_current_exe_dir_and_backup_dir_and_ancestors(), test_cleaner_rejects_case_and_forward_slash_protected_paths() (+6 more)

### Community 29 - "presets.rs"
Cohesion: 0.20
Nodes (12): ProfileDiffReport, build_presets(), canonical_keys_bytes(), diff_keys(), diff_profile(), ImportedProfileInfo, MAX_PROFILE_BYTES, MAX_PROFILE_KEYS (+4 more)

### Community 31 - "ActiveTab"
Cohesion: 0.12
Nodes (14): ActiveTab, Apps, Cleanup, CpuTune, Debloat, Gaming, Hardening, Network (+6 more)

### Community 32 - "test_malicious_mixed_snapshot_aborts_before_any_registry_mutation"
Cohesion: 0.53
Nodes (4): test_malicious_mixed_snapshot_aborts_before_any_registry_mutation(), test_registry_blocks_protected_branch_delete_and_invalid_numeric_coercion(), test_registry_negative_dword_and_expand_string_roundtrip(), TestRegKeyGuard

### Community 33 - ".restore_snapshot_unlocked"
Cohesion: 0.23
Nodes (5): delete_bcd_value(), set_bcd_value(), delete_power_scheme(), start_service(), test_bcd_and_power_reject_argument_injection_and_security_bypass()

### Community 34 - "deserialize"
Cohesion: 0.60
Nodes (4): build_plan(), get_catalog_readiness(), PlanItem, TweakPlan

### Community 36 - "network.rs"
Cohesion: 0.11
Nodes (33): active_interfaces(), adapter_guid(), apply_dns_provider(), apply_gaming_nic_tuning(), apply_network_latency_tuning(), apply_tcp_latency_engine(), benchmark_dns_providers(), configured_ipv4_servers() (+25 more)

### Community 38 - ".render_content"
Cohesion: 0.18
Nodes (8): AppLang, Arabic, English, tr_text(), tr_text_lazy(), tr_text_wrapped(), TweakToolApp, wrap_plain_words()

### Community 39 - "maintenance.rs"
Cohesion: 0.06
Nodes (38): GetSystemDirectoryW(), resolve_system32_dir(), check_output(), cleanup_and_restart_errors_are_both_reported(), disk_health_requires_valid_nonempty_records(), DiskHealthInfo, export_html_benchmark_report(), export_system_report() (+30 more)

### Community 41 - ".set_status"
Cohesion: 0.09
Nodes (16): query_timer_resolution(), TimerResolutionInfo, dirs_or_desktop(), test_status_message_never_double_shaped_and_matches_lang(), WorkerMessage, ActionStatus, AntiCheatAudit, ApplyComplete (+8 more)

### Community 42 - "journal.rs"
Cohesion: 0.18
Nodes (3): JournalLock, MAX_SNAPSHOT_BYTES, RestoreFlagGuard

### Community 45 - "DaemonController"
Cohesion: 0.16
Nodes (3): DaemonController, DaemonUiSnapshot, test_daemon_controller_start_cycle_and_clean_shutdown()

## Knowledge Gaps
- **65 isolated node(s):** `Compliant`, `Warning`, `NonCompliant`, `Unknown`, `GameDetectedAndBoosted` (+60 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 303 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **7 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `Journal` connect `Journal` to `win-tweak-gui/src/lib.rs`, `TweakError`, `coverage_and_regression_tests.rs`, `startup.rs`, `debloat.rs`, `hardware.rs`, `registry.rs`, `security_tests.rs`, `phase2_phase3_suite_tests.rs`, `catalog_slice`, `perf_benchmarks.rs`, `reg_set_raw`, `power.rs`, `get_system32_exe`, `security_comprehensive_tests.rs`, `.is_dry_run`, `.restore_snapshot_unlocked`, `network.rs`, `.render_content`, `maintenance.rs`, `journal.rs`?**
  _High betweenness centrality (0.190) - this node is a cross-community bridge._
- **Are the 24 inferred relationships involving `reg_set_raw()` (e.g. with `.restore_snapshot_unlocked()` and `.set_reg()`) actually correct?**
  _`reg_set_raw()` has 24 INFERRED edges - model-reasoned connections that need verification._
- **What connects `Compliant`, `Warning`, `NonCompliant` to the rest of the system?**
  _65 weakly-connected nodes found - possible missing edges._
- **Should `TweakError` be split into smaller, more focused modules?**
  _Cohesion score 0.04734299516908213 - nodes in this community are weakly interconnected._
- **Why does `TweakError` connect `TweakError` to `.restore_snapshot_unlocked`, `coverage_and_regression_tests.rs`, `network.rs`, `startup.rs`, `debloat.rs`, `maintenance.rs`, `journal.rs`, `registry.rs`, `get_tweak_plan`, `security_tests.rs`, `services.rs`, `restore_point.rs`, `phase2_phase3_suite_tests.rs`, `cleaner.rs`, `catalog_slice`, `power.rs`, `security_comprehensive_tests.rs`, `presets.rs`?**
  _High betweenness centrality (0.128) - this node is a cross-community bridge._
- **Should `coverage_and_regression_tests.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.06127946127946128 - nodes in this community are weakly interconnected._
- **Why does `TweakToolApp` connect `.render_content` to `win-tweak-gui/src/lib.rs`, `network.rs`, `Journal`, `.set_status`, `hardware.rs`, `anticheat.rs`, `bidi.rs`, `DaemonController`, `AppTheme`, `ActiveTab`?**
  _High betweenness centrality (0.085) - this node is a cross-community bridge._