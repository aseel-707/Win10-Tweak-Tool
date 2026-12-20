# Windows 10 & 11 Tweak Tool (Rust Edition) v5.3.0

**English** | [العربية](README.ar.md)

A 100% native **Rust** tool built directly on **Native Win32 APIs** to tweak, optimize and harden Windows 10 and Windows 11 safely and fast.

> [!NOTE]
> All legacy PowerShell scripts, Batch files and C# wrappers have been replaced by a single native Rust engine with memory safety, near-instant response (< 10 ms) and a stable architecture.

---

## Features (Native Rust Engine)

1. **Fast native engine**
   - Direct Windows Registry access (`RegOpenKeyExW`, `RegSetValueExW`).
   - Direct service control through the Win32 Service Control Manager (`OpenSCManagerW`, `ChangeServiceConfigW`).
   - Power plans and processor settings through the Win32 Power Management API.
   - Disk cleanup refuses to follow reparse points (`FILE_ATTRIBUTE_REPARSE_POINT` / junctions) and never escapes its root.
2. **Transaction journal with safe rollback**
   - Compatible with the JSON Schema v3 snapshot format.
   - Every value is snapshotted before it is changed.
   - Ownership tracking for selective, safe rollback, with no guessed default values.
3. **Modern GPU-accelerated GUI**
   - Built with `eframe` / `egui`.
   - Full English and Arabic support with instant switching. The GUI starts in your Windows display language and remembers the last language you chose; exported reports use the selected language.
   - 3 dark themes: Dark Obsidian, Midnight OLED, Cyber Neon.
   - Live CPU and RAM telemetry.
   - 12 tabs: security, gaming, CPU tuning, cleanup, network, Windows 11 UI, debloat, apps, startup, repair, hardening and snapshots.
4. **Single unified executable**
   - Double-click from Explorer to open the GUI.
   - Pass arguments in a terminal to run the CLI.

---

## Workspace Structure

The project is a single Cargo workspace:
- `crates/win-tweak-core`: core library (Win32 APIs, registry, services, transaction and snapshot engine, the 71-option catalog, and pre-flight validation).
- `crates/win-tweak-cli`: lightweight command-line engine (~1 MB).
- `crates/win-tweak-gui`: GPU-accelerated GUI (~7.5 MB).
- `crates/win-tweak-tool`: the unified package that ships the GUI and CLI in one standalone executable (~7.8 MB).

---

## Download & Verify (GitHub Releases)

Prebuilt Windows executables are published automatically on [GitHub Releases](https://github.com/aseel-707/Win10-Tweak-Tool/releases/latest) for every tagged release:
- `win-tweak-tool-x86_64-pc-windows-msvc.exe` (recommended all-in-one executable with embedded icon and manifest)
- `win-tweak-cli-x86_64-pc-windows-msvc.exe` (standalone CLI)
- `win-tweak-gui-x86_64-pc-windows-msvc.exe` (standalone GUI)
- `SHA256SUMS.txt` (SHA-256 checksums for all release binaries)

Verify the downloaded binary before running it:

```powershell
# 1. Verify the SHA-256 checksum against SHA256SUMS.txt
Get-FileHash .\win-tweak-tool-x86_64-pc-windows-msvc.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt

# 2. Verify GitHub Actions build provenance attestation (requires GitHub CLI)
gh attestation verify .\win-tweak-tool-x86_64-pc-windows-msvc.exe --repo aseel-707/Win10-Tweak-Tool
```

---

## Build Instructions

Requires **Rust 1.89.0+** (from the locked `Cargo.lock` dependency metadata; GNU or MSVC toolchain):

```powershell
# Build all crates in release mode with the locked dependency set
cargo build --release --locked --workspace

# Run the isolated unit and integration test suites
cargo test --workspace --locked

# Local release dry run: fmt + clippy + tests + workspace build + SHA-256 + read-only smoke tests
# Stages binaries and .sha256 checksums into dist/ without modifying the repository root
powershell -ExecutionPolicy Bypass -File scripts\release.ps1
```

Local build output in `target\release\` (and staged into `dist\` by `scripts\release.ps1`):
- `win-tweak-tool.exe` (recommended all-in-one executable with embedded icon and manifest)
- `win-tweak-cli.exe` (standalone CLI)
- `win-tweak-gui.exe` (standalone GUI)

### Platform Executables Disclosure
The tool uses native Win32 APIs for the registry, services, memory monitoring, file handling and the GUI. For system administration tasks that need specialized Windows interfaces (physical disk health, re-registering the Windows Store, DISM/SFC system-file repair, clearing the update cache, and installing official runtimes through WinGet), it calls trusted system tools from `%SystemRoot%\System32` with checked arguments:
- `powershell.exe` (`Get-PhysicalDisk` queries and Store package re-registration).
- `dism.exe` and `sfc.exe` (built-in system-file repair).
- `netsh.exe` and `ipconfig.exe` (TCP/IP stack and DNS reset).
- `powercfg.exe` (advanced power plan settings).
- `winget.exe` (silent install and upgrade of Visual C++, DirectX and official apps).

---

## CLI Usage

```powershell
# Check system readiness without changing anything
.\win-tweak-tool.exe --check

# Readiness report as JSON
.\win-tweak-tool.exe --check --json

# Preview the gaming plan without applying it
.\win-tweak-tool.exe --gaming --plan

# Apply the stable privacy & security preset
.\win-tweak-tool.exe --safe

# Apply the Esports Boost gaming preset
.\win-tweak-tool.exe --gaming

# Apply the Max Performance preset
.\win-tweak-tool.exe --performance

# Apply the full Max preset
.\win-tweak-tool.exe --max

# Roll back every setting recorded in the snapshots
.\win-tweak-tool.exe --restore-defaults
```

### Options & Flags
| Option | Description |
|---|---|
| `--safe` | Apply the stable baseline security & privacy preset |
| `--gaming` | Apply gaming optimizations (IFEO and CPU scheduling priority) |
| `--performance` | Apply system responsiveness tweaks and the maximum power plan |
| `--balanced` | Apply the balanced everyday preset |
| `--privacy` | Reduce privacy leakage and telemetry |
| `--max` | Maximum debloat and security hardening |
| `--restore-defaults` | Roll back every recorded change to its original state |
| `--plan` | Preview the execution plan and compatibility without changing anything (100% read-only) |
| `--check` | Check system capabilities and environment readiness |
| `--hardware-diag` | Full hardware diagnostics (RAM channels, XMP speed, TRIM and HAGS status, CPU) |
| `--flush-ram` | Trim idle program working sets |
| `--clean-caches` | Safely clean caches, temporary files and the Recycle Bin |
| `--startup` | List startup programs with their state and paths |
| `--repair <task>` | Run maintenance and repair tasks (`sfc`, `store`, `update`, `spooler`, `audio-net`) |
| `--disk-health` | Check physical storage health and operational status |
| `--export-report [txt\|html]` | Export a full system report as a text file or an HTML page (English) |
| `--upgrade-apps` | Upgrade all installed apps through official WinGet packages |
| `--tweak`, `-t` | Select one or more catalog options directly (or pass them as positional arguments) |
| `--profile <path>` | Import and apply a custom JSON profile |
| `--export-profile <path>` | Export the selected options to a SHA-256 checksummed JSON file |
| `--diff-profile <path>` | Verify the SHA-256 checksum and preview registry changes without modifying the system |
| `--recommend` | Detect the CPU and hardware and recommend the best preset |
| `--dpc` | Measure scheduler wake-up jitter (a responsiveness estimate, not a DPC trace) |
| `--dns-bench` | Measure DNS provider latency and rank the fastest |
| `--restore-point` | Manually create a Windows System Restore point |
| `--debloat-list` | List unnecessary UWP apps that can be removed safely |
| `--anticheat-check` | Check local security settings against anti-cheat requirements |
| `--daemon` | Run the automatic background game-boost service |
| `--daemon-interval <ms>` | Background service polling interval in milliseconds (default 5000) |
| `--daemon-once` | Run one background monitoring cycle, then exit |
| `--json` | Output structured JSON for scripting |
| `--silent` | Silent mode with no interactive prompts (must already run as administrator) |
| `--gui`, `-g` | Force the GUI to open |

---

## Snapshots & Rollbacks

- Before any registry, service or system change, the current value, type and data are recorded automatically in a JSON snapshot (`snapshot_*.json`) under `%USERPROFILE%\WindowsTweakTool_Backup`.
- `--restore-defaults` restores reversible changes from its journal, respecting dependencies and the recorded value types (`REG_DWORD`, `REG_SZ`, `REG_QWORD`, `REG_EXPAND_SZ`, etc.). Provisioned Windows package changes may require manual review; if only the reversible work could be restored, the tool reports a partial restore.

---

## License
Licensed under the MIT License.
