# Rust 5.3.0 audit and implementation brief

Baseline: the four Rust crates and the previous verified PowerShell 5.2 archive at `../Win10-Tweak-Tool-verified-5.2-20261025-163803.zip`. Read legacy sources directly from the ZIP or extract only into a separate scratch directory. The previous chat records 5.2.1 readiness and release tests. The available archive is 5.2, so verify exact 5.2.1 behavior against an artifact if one becomes available.

## Verified baseline

- `cargo check --locked --offline --workspace --all-targets` passed on Windows with GNU Rust 1.99.1. `cargo fmt --all -- --check` failed on 29 files. The distributed EXE matches the existing target/release EXE by SHA-256. Locked Windows dependency metadata reports Rust 1.89.0 for uuid and 1.88 for several others.
- Packaged EXE `--check --json` ran without elevation and marked 71/71 supported. `--safe --plan --json` returned a read-only plan. Conflicting DNS choices returned exit 1 in text mode while both lines said SUPPORTED and no conflict was printed. `--hardware-diag` returned exit 2.
- All 62 legacy catalog IDs remain and nine IDs were added. Matching IDs do not establish feature or behavior parity.

## P0 · safety and transactional correctness

1. **Cleanup scope** — `cleaner.rs:17`, `catalog.rs:691`. Canonicalizing an arbitrary target and checking descendants against itself does not validate the target. In particular TEMP supplies the target itself, and only the final path component is checked before canonicalization. Reject relative and drive-relative paths, volume roots, protected directories and their ancestors, and reparse parents. Derive approved cache subdirectories from trusted Windows locations and scope TEMP conservatively. Preserve reparse checks during traversal and avoid path-based race escapes. Surface partial I/O failures and actual bytes or counts. Add pure rejection tests and isolated temp-only fixtures for allowed paths and junctions. Never test deletion against real or protected paths.
2. **CLI plan must always be read-only** — `win-tweak-cli/src/lib.rs:531,628,681,724`. Dispatch currently uses branch precedence, export runs before plan and restore explicitly bypasses it. Validate actions up front with a shared action model. Reject or safely preview plan with restore, restore point, daemon, export and other mutating actions, on either elevation state. Include plan errors and item reasons in text. Add process or fake-backend tests that prove no mutator or backup initialization is reached and JSON is clean. Do not run the currently unsafe combinations against the host.
3. **Power and other uncovered rollback** — `catalog.rs:499,514`, `power.rs:49`, `journal.rs:1020–1125`, `models.rs:131`. Record per-scheme, subgroup, setting and AC/DC baselines durably before writes. Handle command/status errors and distinguish verified success from skipped. Restore power, DoH configuration and file-move entries when supported, and reject unsupported sections before performing any action. Add fixtures for selective/full/repeated restore, dependency ordering and injected failure.
4. **Journal baselines and recovery** — `journal.rs:48,154,397,468,589,746,754,964,1007,1147`, `registry.rs:54,280`. Distinguish NotFound from read/command failure before writes. Capture service runtime state when stop/start is affected. Propagate actual rollback errors and handle per-entry progress, partially restored snapshots and repeat attempts without clobbering already restored settings. Serialize apply/restore across processes and keep journal state retryable after disk failure. Validate every snapshot fully before mutation. For PowerShell compatibility, parse UTF-8 BOM and documented legacy v2/v3 structures (including DNS fields, service types, signed representations of registry bits, and legacy Power/DoH/FileMoves); provide non-mutating import validation and explicit guidance if a format or operation is unsupported. Never guess baselines or silently skip corrupt newer records during dependency decisions.
5. **Restore points** — `restore_point.rs:54`, `operations.rs:42`. Do not change restore frequency or enable System Protection implicitly, especially before journal creation. Report skipped/disabled, throttled, created and failed distinctly. Use checked system operations with tests that simulate each status.
6. **Checked system calls** — `network.rs:575,636`, `catalog.rs:301,612,806,1222`, `debloat.rs:93,205,261`. Report command failures and failing sub-operations. DNS needs stable interface identity, both address families, exact automatic/static semantics and a checked rollback. Use fixed trusted executable resolution, bounded waits, checked outputs and structured argument handling for elevated operations. Treat provisioned AppX removal as irreversible unless a documented restoration source exists.

## P1 · correctness, readiness and user-visible parity

7. **Shared capabilities** — `plan.rs:29`, `operations.rs:33`, `gui/src/lib.rs` (crate `win-tweak-gui`, apply at 565, cards at 1728). Separate catalog inventory from selection validation; equal lengths do not imply a full-catalog probe. Use canonical catalog metadata and explicit Windows build/edition, hardware, program and feature probes. Surface an unknown state where probes cannot determine availability. Disable unsupported UI actions, show localized reasons, and require review of sensitive and irreversible choices. Move slow operations off the UI thread and prevent re-entry.
8. **Named options that misreport behavior** — `catalog.rs:277,285,301,483,859,883,1033,1044,1252,1372`. Wire Auto Booster selection to the existing daemon or consolidate it into the existing real control; wire Auto RAM Cleaner to a real scoped opt-in or mark unavailable. GPU MSI currently writes the wrong subsystem. Mark it unavailable unless supported device capability and safe restoration can be established. BCD tick flags are not evidence of 0.5 ms timer resolution; use the verified scoped timer API for a session control or rename/disable the tweak. Audit HAGS duplicate entries, DoH policy vs actual provider encryption, Exploit Guard claims vs policy writes, and OneDrive policy vs actual removal. Keep truthful bilingual labels and test effect, support and ordering. MSI source: https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/enabling-message-signaled-interrupts-in-the-registry
9. **Missing legacy workflows** — Restore the hardware diagnostics workflow and `--hardware-diag --json` as a fuller report alongside existing `--recommend`. Restore Startup item listing and per-item enable/disable with rollback, app install/update using verified WinGet package IDs and official runtime sources, and maintenance actions for Store, Windows Update, audio/network, spooler and system-file repair where supported. Restore disk health and exportable TXT/HTML system and benchmark reports. Check these against the old GUI's actual button handlers and prefer a localized unavailable reason when a dependency is absent. Preserve legacy CLI conveniences for clean caches, flush RAM, DNS test and upgrade apps where behavior is supported, including the distinction between trimming a working set and clearing standby memory. Audit cleanup parity (Recycle Bin and browser cache labels vs actual coverage).
10. **Diagnostics accuracy** — `hardware.rs:476`, `network.rs:80`, `anticheat.rs:291`, `presets.rs:376`. Label sleep overshoot as scheduler wake-up jitter instead of measured kernel DPC/ISR. Verify DNS benchmarks measure a valid DNS request/response and distinguish encrypted traffic from basic latency. Report local anti-cheat prerequisites with Unknown for missing evidence and avoid compatibility guarantees. Represent uncovered operations and unreadable registry state in profile previews. A SHA-256 checksum alone is not a publisher signature.

## P2 · release verification

11. `win-tweak-tool/build.rs:5` silently omits resources if windres fails. Make declared GNU/MSVC build support explicit and verify the packaged icon and manifest. Correct the unsupported Rust 1.75 claim using the locked dependency metadata and actual build. Update README to disclose use of PowerShell and system executables where applicable. Add a repeatable build/test/package pipeline with SHA-256 and real EXE CLI smoke tests, plus a non-mutating native-window startup smoke check both languages. Keep the existing root EXE until a verified replacement is produced.
12. Isolate normal tests with temporary filesystem/repository roots, fake Windows mutation backends and randomized HKCU test paths where needed. Existing daemon tests and GUI startup currently use real Windows facilities, and some journal tests touch default paths. In particular, `presets_and_plan_tests.rs:378` temporarily writes two real HKCU visual preferences and only rolls back at the end of the test. Convert it to a mock or a dry-run fixture. Put tests that exercise real machine configuration, reboot, DISM, BCD, service, networking, cleanup of real caches, or package operations into opt-in Windows 10/11 VM scenarios only.
13. **Additional audit detail** — `services.rs:79,116` changes the service error-control field even when the user only requests a startup change, and discards the service stop result. Verify preserved fields and restore runtime state. `daemon.rs:206` restores priority by PID alone and drains failed restores; retain or verify process identity and surface partial teardown. The DNS benchmark is specifically a TCP handshake on port 53. Test graceful failure and describe that metric or implement DNS query timing.

## Execution and acceptance

Implement in order P0, P1, P2. Use the crate interfaces and the Bidi implementation already present. Keep unrelated user files, existing backup archives and the root EXE intact. On this host run only non-mutating smoke, isolated tests, and builds; never apply real tweaks or restore host settings. Use no administrator elevation for validation. Do not add exploits or anti-cheat bypass behavior. Record changed files, checks with counts, outstanding items, and real machine scenarios requiring a VM. Run `cargo fmt --all -- --check`, `cargo check --locked --workspace --all-targets` and isolated tests for each completed phase; correct all resulting regressions. The priority order is intentional: do not replace or publish the release EXE with unresolved P0 issues.

## First implementation pass

- Antigravity added the early guard against combining `--plan` with mutating CLI actions and removed the automatic System Protection / restore-frequency changes. Codex integrated the restore point statuses into CLI/GUI, removed global test overrides, moved automatic restore-point creation after journal initialization, and added process tests for the CLI guard and text errors.
- Catalog inventory now uses a separate entry point from selection validation. Hardware/OS probes remain open. The real HKCU visual-preference test now checks the dry-run output instead of applying settings.
- Post-edit verification passed `cargo check --locked --offline --workspace --all-targets` and 33 selected tests (2 CLI process, 6 core unit, 10 preset/plan, 12 GUI unit, 3 text). The baseline run initially exercised the old visual-preference test, which verified restoration of the two HKCU values it wrote. No full workspace test claim.
- Pending: cleanup scope, full journal/rollback, truthful system-operation results and capabilities, legacy workflow parity and release verification. Restore point failure classification should use stable Windows error information for full locale coverage. The current root EXE predates these source changes.

## Subsequent Implementation & Security Passes (5.3.0 Audit Follow-up)

### 1. Print Spooler Cleanup & Path Whitelisting
- Implemented `validate_spool_cleanup_path_with_root` and `validate_spool_cleanup_path` in `cleaner.rs`: Whitelists exclusively `%WINDIR%\System32\spool\PRINTERS` while rejecting all other System32 directories, drive roots, relative paths, and junction ancestors.
- Refactored `repair_spooler` and `repair_spooler_with_controller` with `SpoolerServiceController` trait:
  - Guarantees service state restoration (start/stop) both on success and on error.
  - Strictly considers `files_failed > 0` or `dirs_failed > 0` as failure even if `errors` is empty.
  - Aggregates and surfaces detailed error reasons to the caller.
- Added isolated unit tests:
  - `test_spool_cleanup_path_validation_allowed_and_rejected`.
  - `test_repair_spooler_simulated_partial_and_complete_failures_and_service_restoration`.

### 2. Deletion Safety & TOCTOU Junction Mitigation via Windows Handles
- Resolved path-based race window and eliminated all fallbacks to `fs::remove_file` / `fs::remove_dir`:
  - `safe_delete_file_via_handle`: Opens file with `FILE_FLAG_OPEN_REPARSE_POINT`, checks attributes on open handle, disposes via `SetFileInformationByHandle` (`FileDispositionInfo`), and returns explicit `TweakError::Safety` on failure without path fallback.
  - `safe_delete_dir_via_handle`: Opens directory with `FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT`, checks attributes, and deletes via handle without fallback.
  - `verify_ancestor_chain_handles`: Verifies using kernel handles that no ancestor directory up to `canonical_root` is a reparse point or junction before reading or deleting any item.
  - `open_verified_dir_handle`: Opens directories verifying `FILE_ATTRIBUTE_REPARSE_POINT_MASK == 0` on open kernel descriptors.
- Added isolated unit tests:
  - `test_handle_based_deletion_blocks_directory_replaced_with_junction`.
  - `test_ancestor_directory_replaced_with_junction_during_traversal`.
  - `test_handle_open_failure_returns_explicit_safety_error_and_no_fallback`.
  - `test_handle_dir_deletion_failure_does_not_fallback_to_text_path`.

### 3. Trusted Windows Tool Executable Resolution
- Refactored `get_system32_exe(name: &str) -> Result<PathBuf>` in `win-tweak-core/src/lib.rs` to query `%SystemRoot%\System32` and `%SystemRoot%\System32\WindowsPowerShell\v1.0`, returning `Err(TweakError::System(...))` instead of falling back to a bare executable string.
- Audited and updated all tool invocations across `maintenance.rs`, `network.rs`, `power.rs`, `bcd.rs`, `anticheat.rs`, `debloat.rs`, `catalog.rs`, `journal.rs`, `restore_point.rs`, and `relaunch_elevated`.
- Added unit tests `test_system32_exe_resolver_found_and_not_found` verifying existing system tools return valid file paths and missing tools return `TweakError::System`.

### 4. GUI Parity & Diagnostic Workflows
- Integrated full legacy parity tabs in `win-tweak-gui`:
  - Startup Programs tab (`StartupTab`): list startup items from Run keys and Startup folder, enable/disable toggle with journal recording.
  - Applications tab (`AppsTab`): WinGet package management and direct runtime installations.
  - Maintenance & Repair tab (`RepairTab`): Windows Store (wsreset), DISM/SFC system repairs, Windows Update reset, Network/Winsock reset, Audio restart, and Print Spooler repair.
- Integrated Anti-Cheat audit widget, dynamic Arabic/English BiDi layout, and headless layout tests.

### 5. Verification Status
- `cargo fmt --all -- --check`: PASSED (clean formatting across workspace).
- `cargo check --locked --offline --workspace --all-targets`: PASSED (0 errors, 0 warnings).
- `cargo test --locked --offline --workspace`: PASSED (103 passed, 0 failed, 0 ignored).
- `cargo build --release --locked --offline --workspace`: PASSED (Release binaries built in `target/release/win-tweak-tool.exe`, root binary untouched).
- Graphify graph updated via `graphify update .` (736 nodes, 1824 edges).

## Additional Audit & Bug-Fix Pass (2026-11-17)

1. **Clippy & Code Quality Cleanup (`win-tweak-core`)**
   - Resolved all 6 clippy warnings in `cleaner.rs`, `journal.rs`, `maintenance.rs`, and `registry.rs`; `cargo clippy --workspace --all-targets -- -D warnings` passes with 0 warnings.
2. **CLI `--plan` & Routing Hardening (`win-tweak-cli`, `win-tweak-tool`)**
   - Added `--clean-caches`, `--flush-ram`, and `--export-report` to the mutator guard when `--plan` is active (`read_only_plan.rs` updated to verify exit code 2).
   - Added `--gui`/`-g` to `CliArgs` and ensured `--help`/`-h`/`--version`/`-V` always route to CLI in `win-tweak-tool/src/main.rs`.
   - Printed `uncovered_operations` in `--diff-profile` text output.
3. **Startup Toggle Transaction & Path Safety (`startup.rs`, `journal.rs`, `cleaner.rs`)**
   - Updated `set_startup_program_state` to automatically create and complete a snapshot transaction when called outside an active batch (e.g. from the GUI Startup tab), use `dunce::canonicalize`, respect `is_dry_run()`, and propagate `remove_reg_value` errors.
   - Added personal user folders (`Desktop`, `Documents`, `Downloads`, `Pictures`, `Music`, `Videos`, `OneDrive`) to protected paths in `validate_safe_cleanup_path`, added `is_scoped_temp_path`/`safe_user_temp_dirs()` for `cleanup` and `--clean-caches`, and checked `SHEmptyRecycleBinW` `HRESULT` (`S_OK` and `E_UNEXPECTED` accepted).
   - Rejected `ParentDir` (`..`) in `file_moves` during `validate_snapshot_for_restore`.
4. **Checked System Calls & Win32 HRESULT Matching (`catalog.rs`, `daemon.rs`, `debloat.rs`, `services.rs`, `journal.rs`, `presets.rs`)**
   - Fixed `services.rs` (`start_service`/`stop_service`) and `journal.rs` service restoration to check both raw Win32 codes (`1056`/`1060`/`1062`) and `HRESULT_FROM_WIN32` codes (`0x80070420`/`0x80070424`/`0x80070426`).
   - Updated `catalog.rs` `services`/`aggressive` via shared `apply_service_startup_batch`, `rebuildicons` via `safe_delete_file_via_handle`, and `ramopt` via `trim_all_background_working_sets()` (which now uses `enumerate_process_ids()`).
   - Updated `debloat.rs` to check `Remove-AppxPackage` status, fall back to PowerShell on non-zero DISM exit or spawn failure, and surface errors.
   - Expanded `diff_keys` `non_reg_keys` to cover `aggressive`, `network`, `tcp_latency`, `gaming_nic`, `autoBooster`, and `autoRamClean`.
5. **Hardware SMBIOS Memory Diagnostics & GUI Daemon Wiring (`hardware.rs`, `win-tweak-gui/src/lib.rs`, `README.md`)**
   - Implemented SMBIOS Type 17 parsing via `GetSystemFirmwareTable('RSMB', 0, ...)` to report real DIMM count, rated/configured RAM speeds, and XMP/EXPO status (or `Unknown` when unavailable).
   - Wired `autoBooster` / `autoRamClean` apply & `restore_defaults` daemon lifecycle and `!self.is_busy` guard in `TweakToolApp`.
   - Fixed processor power-setting GUID constants in `power.rs` (`CPMINCORES` -> `0cc5b647-c1df-4637-891a-dec35c318583`, `CPMAXCORES` -> `ea062031-0e34-4ff1-9b6d-eb1059334028`, `SCHEDPOLICY` -> `93b8b6dc-0698-4d1c-9ee4-0644e900c85d`, `HETEROPOLICY` -> `7f2f5cfa-f10c-4823-b5e1-e93ae85f46b5`), switched fallback query to `powercfg /qh`, surfaced `powercfg /setacvalueindex` stderr/stdout details, and separated Arabic prefix from English error text with `\n` in `win-tweak-gui/src/lib.rs`.
   - Updated `README.md` catalog count (71), backup directory path, and CLI flags table.
6. **Verification Results (2026-11-17)**
   - `cargo fmt --all -- --check`: PASSED.
   - `cargo clippy --workspace --all-targets -- -D warnings`: PASSED (0 errors, 0 warnings).
   - `cargo test --workspace`: PASSED (135 passed, 0 failed, 0 ignored across all workspace crates and integration test binaries).
   - `cargo build --release --workspace`: PASSED (`target/release/win-tweak-tool.exe`, SHA-256 `FB62D73512F26BE4EFF164FDA5A7085C9C87D2F1BF5A88717988F28D75E65D77`, 8,723,456 bytes; copied to root `win-tweak-tool.exe` per user request with matching SHA-256).
   - Release & root EXE CLI smoke checks (`--help`, `--gui --help`, `--version`, `--check --json`, `--hardware-diag --json`, `--safe --plan --json`, `--safe --plan --clean-caches --json`): PASSED.
