# StremioRS

A native **Windows 11** Stremio client built with **Rust**, **WinUI 3**, **Mica**, and **DirectX 12**.

## Features

- **Default Stremio Layout, Built Native for Windows 11**: Slim 84px left icon rail (**Board**, **Discover**, **Library**, **Calendar**, **Addons**, **Settings**), centered `"Search or paste link"` bar, Discover 2-column grid + Meta Preview Sidebar, 2-column Detail + Streams view, and dedicated cinema Player — rendered with WinUI 3 Fluent Dark, Windows 11 **Mica** & **Mica Alt**, `AppWindow` tall title bar, `Segoe UI Variable`, and `stremio://` protocol activation.
- **High-Efficiency Rust Engine**:
  - Concurrent `tokio::task::JoinSet` catalog, search, and stream fetching with HTTP connection pooling and in-memory TTL caching.
  - Smart differential UI updates (`content_rev`), persistent indeterminate top `ProgressBar`, bounded `BitmapImage` cache with `SetDecodePixelWidth` (~95% lower poster memory), and thin-LTO stripped release builds.
- **Native Windows 11 DirectX 12 GPU Playback**:
  - Embedded hardware-accelerated **DirectX 12 (`ID3D12Device` + `ID3D12CommandQueue` + `IDXGISwapChain3` + `ID3D12Fence`)** video presentation via zero-copy `D3D11On12` wrapped backbuffers for **Windows Media Foundation** frame delivery into `SwapChainPanel`, with **Windows 11 System Media Transport Controls (SMTC)** flyout integration, native fullscreen, local Stremio streaming server support, and external player fallback.
- **Automated Windows MSIX Packaging**: Built and packaged on GitHub Actions via `.github/workflows/windows-installer.yml` and `packaging/build-msix.ps1`.

## Workspace Layout

- `crates/core` (`stremio-core-rs`) — Async Tokio/Reqwest Stremio API client, addon transport, local JSON persistence, and unidirectional `AppStore`.
- `crates/app` (`stremio-winui`) — Native Windows 11 WinUI 3 + Mica + DirectX 12 desktop application.
- `packaging/` — MSIX `AppxManifest.xml`, store assets, and PowerShell packaging/signing script.
- `HANDOFF.md` — Full architecture, GitHub CI/CD details, and development roadmap.

## Building on Windows

Requirements: Windows 11, Rust `1.88.0` (`x86_64-pc-windows-msvc`), Windows 10/11 SDK, and Windows App Runtime 1.8.

```powershell
cargo fmt --all -- --check
cargo test -p stremio-core-rs
cargo build -p stremio-winui --target x86_64-pc-windows-msvc --release
./packaging/build-msix.ps1 -TargetTriple x86_64-pc-windows-msvc -OutputDirectory artifacts
```
