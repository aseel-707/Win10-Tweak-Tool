# Agent & Contributor Guidelines

## Overview

`Win10-Tweak-Tool` is a native Windows Rust workspace (`edition = "2021"`, `rust-version = "1.89"`) consisting of four crates:

- `crates/win-tweak-core`: Core Win32 registry, service, power, and transaction/snapshot engine.
- `crates/win-tweak-cli`: Standalone CLI interface.
- `crates/win-tweak-gui`: GPU-accelerated `eframe` / `egui` GUI.
- `crates/win-tweak-tool`: Unified release executable bundling GUI and CLI with embedded Windows manifest and icon (`app.rc`).

## Prerequisites & Toolchain Configuration

- **Target platform**: Windows 10/11 (`x86_64-pc-windows-msvc` target).
- **Pinned Rust toolchain**: `rust-toolchain.toml` pins `1.89.0` with the `rustfmt` and `clippy` components (matching `rust-version = "1.89"` across all workspace crates). `rustup` automatically selects this toolchain when running Cargo commands in this repository.
- **Windows SDK `rc.exe`**: Must be available on `PATH` for release MSVC builds so `crates/win-tweak-tool/build.rs` embeds `app.rc`.
- **Formatting**: `rustfmt.toml` enforces `edition = "2021"` and `max_width = 100`.
- **Workspace lints**: `[workspace.lints.rust]` and `[workspace.lints.clippy]` in the root `Cargo.toml` are inherited by all four workspace crates (`win-tweak-core`, `win-tweak-cli`, `win-tweak-gui`, and `win-tweak-tool`).

## Git Hooks Setup

Enable the versioned pre-commit hook (`.githooks/pre-commit`) once per clone:

- **Windows (PowerShell 5.1+)**:
  ```powershell
  .\scripts\setup-hooks.ps1
  ```
- **Unix / Git Bash**:
  ```sh
  ./scripts/setup-hooks.sh
  ```

Both scripts configure `git config core.hooksPath .githooks`. On every commit, `.githooks/pre-commit` runs the formatting and clippy checks in strict mode and aborts the commit if either fails.

## Local CI & Quality Verification Commands

Every pull request targeting `main` and every push to `main` runs four parallel GitHub Actions jobs in `.github/workflows/ci.yml` (`fmt`, `clippy`, `test`, and `build-and-smoke`). Run the exact same checks locally (matching `scripts/release.ps1`) before committing or opening/updating a pull request:

### 1. Formatting (`fmt`)

```powershell
cargo fmt --all -- --check
```

To auto-format Rust code before re-running checks:

```powershell
cargo fmt --all
```

### 2. Linting (`clippy`)

```powershell
cargo clippy --workspace --all-targets --locked -- -D warnings
```

### 3. Tests (`test`)

```powershell
cargo test --workspace --locked
```

### 4. Release Build & Read-Only CLI Smoke Checks (`build-and-smoke`)

```powershell
cargo build --release --locked -p win-tweak-tool
```

Then run the 6 read-only CLI smoke checks against `target\release\win-tweak-tool.exe` (mirroring `scripts\release.ps1`):

```powershell
$exe = '.\target\release\win-tweak-tool.exe'
$expectedVersion = (Select-String -Path 'crates\win-tweak-tool\Cargo.toml' -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

& $exe --help                                  # expects exit code 0
& $exe --version                               # expects exit code 0 and contains $expectedVersion
& $exe --check --json                          # expects exit code 0 and JSON .Success -eq $true
& $exe --hardware-diag --json                  # expects exit code 0
& $exe --safe --plan --json                    # expects exit code 0 and '"ReadOnly": true'
& $exe --safe --plan --clean-caches --json     # expects exit code 2 (rejects mutating action in --plan mode)
```

Or run the full local release verification script (which runs `fmt`, `clippy`, `test`, `build`, SHA-256 hashing, and all 6 read-only smoke checks):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\release.ps1
```

## Guardrails

- **Never run mutating tweaks or elevated commands in CI or automated verification.** Only read-only CLI checks (`--help`, `--version`, `--check`, `--hardware-diag`, `--plan`) are permitted.
- **Do not set `WIN_TWEAK_ALLOW_MISSING_MANIFEST=1` in CI.** Release MSVC builds must fail if `rc.exe` is missing or fails to compile `app.rc`.
- **Do not disable clippy rules or add crate-wide `#![allow(...)]` attributes.** Workspace lints in the root `Cargo.toml` apply to all crates.
- **Keep `Cargo.lock` up to date.** All CI commands pass `--locked`.
- **Do not add `paths` or `paths-ignore` filters to `.github/workflows/ci.yml`** so branch-protection status checks always report on every pull request.
