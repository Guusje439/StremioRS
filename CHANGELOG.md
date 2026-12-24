# Changelog

All notable changes to **StremioRS** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Custom **StremioRS** Fluent logo (`AppIcon.png`, multi-size `AppIcon.ico`, `scale-200`, and `targetsize-*_altform-unplated` MSIX taskbar assets) indexed into `resources.pri` via `makepri.exe`.
- Windows 11 Media Player–inspired cinema player with docked bottom transport deck (full-width seek slider, elapsed/duration timestamps, `40×40` Now Playing poster mini-card, `-10s` / circular Play-Pause / `+30s`, Mute + Volume slider, external launch, Fullscreen, double-click fullscreen, and SMTC media flyout integration).
- Full WinUI 3 accessibility (`AutomationProperties::SetName`), hover tooltips (`ToolTipService::SetToolTip`), and keyboard accelerators (`Space`, `Left`, `Right`, `M`, `F`, `Escape`, `Alt+Left`).
- Embedded `PerMonitorV2` DPI awareness and `long_path_aware` in the Win32 application manifest (`crates/app/build.rs`) plus runtime `SetProcessDpiAwarenessContext`.
- `SwapChainPanel::CompositionScaleChanged` DPI handling, `MediaPlayer::MediaFailed` logging, and centered 16:9 playback inside a pure `#000000` cinema canvas.
- Complete GitHub project scaffolding (`AGENTS.md`, `LICENSE`, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, issue/PR templates, Dependabot, PR CI, and tagged Release workflow).

### Changed
- Upgraded embedded hardware video presentation to triple-buffered `DXGI_SWAP_EFFECT_FLIP_DISCARD` with non-blocking `Present(0, 0)`, pre-allocated `D3D11On12` wrapped backbuffers (`PRESENT -> PRESENT`), and low-overhead per-second progress polling for smooth playback.
- Bound `Window::SetTitleBar` directly to the top bar container so `Search or paste link` and title bar buttons stay clickable while empty areas drag and snap cleanly.
- Replaced outlined controls and concentric borders with borderless Windows 11 Fluent buttons, poster cards, and rail accents.
- Removed the top-bar Fullscreen button so Fullscreen stays exclusively in the video player.
- Added `20px` bottom clearance to all horizontal scroll rows (`Continue Watching`, catalog carousels, Discover genres, Detail seasons) so scrollbars never overlap posters or filter chips.

### Fixed
- Startup race condition where early concurrent `Bootstrap` updates could be missed before `store.subscribe(...)`.
- `combase.dll` (`0xC0000005`) shutdown crash by explicitly releasing thread-local WinUI/WinRT COM handles before `Application::Start` / `MddBootstrapShutdown` teardown.
- `RefCell` re-entrancy panic when programmatically syncing the seek slider (`SYNCING_SEEK` atomic guard).
- Packaged MSIX bootstrap crash by skipping unpackaged `MddBootstrapInitialize2` when `GetCurrentPackageFullName` detects MSIX identity.

## [0.1.0] - 2026-12-23

### Added
- Initial Rust workspace (`stremio-core-rs` + `stremio-winui`) with Stremio protocol client, concurrent `JoinSet` fetching, HTTP TTL caching, local JSON persistence, Stremio account/library sync, WinUI 3 + Windows 11 Mica/Mica Alt shell, default Stremio layout (Board, Discover, Library, Calendar, Addons, Detail, Player, Settings), `stremio://` protocol activation, and automated Windows x64 MSIX packaging.
