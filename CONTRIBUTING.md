# Contributing to StremioRS

Thank you for your interest in contributing to **StremioRS**!

## Development Prerequisites

- **OS**: Windows 11 (x64)
- **Rust**: `1.100.0` (`x86_64-pc-windows-msvc` target + `rustfmt`, pinned in `rust-toolchain.toml`)
- **Windows SDK**: Windows 10/11 SDK (provides `makepri.exe`, `makeappx.exe`, `signtool.exe`)
- **Runtime**: [Windows App Runtime 1.8](https://learn.microsoft.com/en-us/windows/apps/windows-app-sdk/downloads)

## Getting Started

1. Fork and clone the repository:
   ```powershell
   git clone https://github.com/Guusje439/StremioRS.git
   cd StremioRS
   ```
2. Read [`AGENTS.md`](AGENTS.md) and [`HANDOFF.md`](HANDOFF.md) for architecture details and WinUI 3 / libmpv invariants.
3. Run formatting, tests, and a local build (place `libmpv-2.dll` next to the release `.exe` for playback — CI downloads it automatically from `shinchiro/mpv-winbuild-cmake`):
   ```powershell
   cargo fmt --all -- --check
   cargo test -p stremio-core-rs
   cargo check --workspace --target x86_64-pc-windows-msvc
   cargo build -p stremio-winui --target x86_64-pc-windows-msvc --release
   ```

## Pull Request Guidelines

- Keep PRs focused on a single feature or bug fix.
- Run `cargo fmt --all` and `cargo test -p stremio-core-rs` before opening a PR.
- Follow the [Microsoft Windows App Development](https://learn.microsoft.com/en-us/windows/apps/) Fluent Design, DPI, and accessibility guidelines (`AutomationProperties`, `ToolTipService`, scoped `KeyboardAccelerator`s).
- For UI changes, attach before/after Windows 11 screenshots in the PR description and confirm clean window close with zero crash events in Event Viewer.
- Do not commit secrets, personal Stremio credentials, `.pfx` signing keys, or build artifacts under `artifacts/`.

## Code of Conduct

All contributors are expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).
