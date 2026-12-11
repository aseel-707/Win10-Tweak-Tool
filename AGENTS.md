# Repository Guidelines

## Toolchain & Configuration

- **Pinned Rust toolchain**: `rust-toolchain.toml` pins `1.89.0` with the `rustfmt` and `clippy` components (matching `rust-version = "1.89"` across all workspace crates). `rustup` automatically selects this toolchain when running Cargo commands in this repository.
- **Formatting**: `rustfmt.toml` enforces `edition = "2021"` and `max_width = 100`.
- **Workspace lints**: `[workspace.lints.rust]` and `[workspace.lints.clippy]` in the root `Cargo.toml` are inherited by all four workspace crates (`win-tweak-core`, `win-tweak-cli`, `win-tweak-gui`, and `win-tweak-tool`). Do not disable clippy rules or add crate-wide `#![allow(...)]` attributes.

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

## Local Quality Checks

Run the exact checks enforced by `scripts/release.ps1` before committing or opening a pull request:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

To auto-format Rust code before re-running checks:

```sh
cargo fmt --all
```
