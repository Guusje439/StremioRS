# Changelog

All notable changes to **StremioRS** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.0.2] - 2026-12-28

### Added
- `PRIVACY.md` privacy policy documenting local-only storage (`%LOCALAPPDATA%\StremioRS\`), optional Stremio API sync, and direct third-party addon requests.
- `packaging/MICROSOFT_STORE.md` Partner Center publishing guide, copy-paste listing metadata, compliance checklist, and CI automation instructions.
- `.github/workflows/store-publish.yml` manual workflow to build identity-bound unsigned Microsoft Store MSIX packages and optionally upload them via `microsoft/microsoft-store-apppublisher@v1.4` (`msstore` CLI).

### Changed
- Changed repository license to **GNU General Public License v3 (`GPL-3.0-only`)** for compatibility with bundled `libmpv-2.dll`.
- Updated `packaging/AppxManifest.xml` to version `1.0.2.0`, refreshed description, and declared `Wide310x150Logo.png` as `<uap:DefaultTile>`.
- Updated `packaging/build-msix.ps1` to support `-DisplayName`, omit `Microsoft.WindowsAppRuntime.Bootstrap.dll` from unsigned Store MSIX packages, and bundle `LICENSE`.
- Restored unsigned Microsoft Store MSIX packaging in `.github/workflows/release.yml` with optional `MSSTORE_*` secrets.

## [1.0.1] - 2026-12-27

### Added
- Live Windows 11 Acrylic materials and complete fullscreen overlay settings bar and popup menus (Speed, Audio, Subtitles, Volume, Next Episode, External player).

### Security
- Validate addon-supplied links (`http`, `https`, and `magnet` only) and require explicit user confirmation before installing external `stremio://` addons (#5).

### Fixed
- Statically link the MSVC CRT (`+crt-static` in `.cargo/config.toml`) so `stremio-winui.exe` runs on clean Windows 11 systems without requiring the Visual C++ Redistributable (`VCRUNTIME140.dll`, fixing exit code `0xC0000135` / WinGet `Validation-Executable-Error`).
- Eliminate fullscreen overlay `WM_PAINT` `RefCell` re-entrancy and return `MA_NOACTIVATE` from fullscreen overlay bar and menu popups.
- Locate the Cargo profile output directory robustly from `OUT_DIR` in `crates/app/build.rs` for Cargo `1.100.0` (#8).

### Changed
- Bump pinned Rust toolchain to `1.100.0` (#6), upgrade `parking_lot` to `0.13.0` (#3), update compatible Cargo dependencies (#7), and update GitHub Actions (`actions/checkout@v7` and `actions/upload-artifact@v7`, #1 & #2).

## [1.0.0] - 2026-12-27

### Added
- **Floating frosted glass fullscreen overlay controls** (`overlay.rs`): rounded Windows 11 smoked-glass capsule with media title, accent seek bar with click/drag seeking, timestamps, `-10s` / Play-Pause / `+30s` / Mute / Exit-Fullscreen glyph buttons with hover feedback, plus a center play/pause flash. Fades in on input, stays up while paused, fades out after 3 s of idle playback.
- **Official Stremio parity upgrades**:
  - `Continue Watching` now filters strictly to in-progress, unwatched items and displays `S{s} E{e}` badges on series.
  - `Detail`: director and top cast credits, human-readable `Streams • S{s} E{e}` header, `124×70` rounded episode thumbnails with `YYYY-MM-DD` release dates, uniform `6px` action buttons, and automatic resume of the saved episode for series.
  - `Calendar`: `44×66` rounded series poster thumbnails and short `YYYY-MM-DD` dates.
  - `Addons`: `40×40` rounded addon logos, clean `Uninstall` spacing, automatic Board catalog reload after uninstalling, and one-click `+ Install OpenSubtitles v3` helper.
  - `Search`: automatically clears search text when navigating away and hides `"See All >"` on search rows.
  - `Player`: **Playback Speed** selector (`0.5×`–`2.0×`), **Next Episode** button for series, contextual `"Series — S{s} E{e}"` title across title bar/deck/overlay, live state initialization on page rebuild/fullscreen toggle, and `1×1` focus anchor for `Space`/`Escape` shortcuts.
- **Distribution & packaging**: Inno Setup dual-scope Windows installer (`StremioRS-1.0.0-x64-setup.exe`), portable `.zip`, and signed `.msix` packaging.
- **libmpv playback engine** (`mpv.rs`, `player.rs`): bundled `libmpv-2.dll` loaded dynamically next to the exe, `vo=gpu-next` + `gpu-api=d3d11` with `hwdec=auto` hardware decoding (verified `d3d11va` on NVIDIA GPUs) and `ao=wasapi` audio. Bundled ffmpeg decodes HEVC, AV1, Dolby TrueHD/Atmos, DTS, AAC, Opus, and FLAC **with no external codec packs required**.
- **System theme adaptation** (`theme.rs`): `System` / `Light` / `Dark` theme preference (Settings → Interface), live accent color, `UISettings` color-change handling, Mica/DWM theme sync, and matching Light/Dark title bar caption button (`-`, `□`, `×`) colors via `IReference<Color>`.
- **Audio & subtitle track pickers**: native WinUI 3 `MenuFlyout` selectors for audio language and subtitle tracks, Stremio subtitle addon support, and external subtitle loading; subtitles render natively inside libmpv via libass.
- Custom **StremioRS** Fluent logo (`AppIcon.png`, multi-size `AppIcon.ico`, `scale-200`, and `targetsize-*_altform-unplated` MSIX taskbar assets) indexed into `resources.pri` via `makepri.exe`.
- Full WinUI 3 accessibility (`AutomationProperties::SetName`), hover tooltips (`ToolTipService::SetToolTip`), and keyboard accelerators (`Space`, `Left`, `Right`, `M`, `F`, `Escape`, `Alt+Left`).
- Embedded `PerMonitorV2` DPI awareness and `long_path_aware` in the Win32 application manifest (`crates/app/build.rs`) plus runtime `SetProcessDpiAwarenessContext`.
- Playback diagnostics snapshot (`%LOCALAPPDATA%\StremioRS\playback-diagnostics.txt`) recording the active video/audio pipeline and `hwdec-current` hardware decoder for verification.
- Complete GitHub project scaffolding (`AGENTS.md`, `LICENSE`, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, issue/PR templates, Dependabot, PR CI, and tagged Release workflow).

### Changed
- Replaced the legacy system player backend with **libmpv**: the previous pipeline could not decode the target streams (Dolby TrueHD audio, 10-bit HDR HEVC) and its frame-server mode broke audio rendering entirely.
- Unified single `48px` Windows 11 title bar across all windowed views (including Player) so the Back button stays aligned and never duplicates; player deck uses a borderless `98px` Windows 11 Media Player layout over a pure `#000000` mathematically centered cinema stage.
- Fullscreen now uses the `AppWindow` FullScreen presenter with paired `ExtendsContentIntoTitleBar` toggling, `DWMWCP_DONOTROUND`, and `DWMWA_COLOR_NONE` borderless chrome so video is full-bleed with sharp 90° corners.
- Bound `Window::SetTitleBar` directly to the top bar container so `Search or paste link` and title bar buttons stay clickable while empty areas drag and snap cleanly.
- Replaced outlined controls and concentric borders with borderless Windows 11 Fluent buttons, poster cards, and rail accents.
- Removed the top-bar Fullscreen button so Fullscreen stays exclusively in the video player.
- Added `20px` bottom clearance to all horizontal scroll rows (`Continue Watching`, catalog carousels, Discover genres, Detail seasons) so scrollbars never overlap posters or filter chips.
- CI (`windows-installer.yml`, `release.yml`) now downloads and bundles `libmpv-2.dll` from the latest `shinchiro/mpv-winbuild-cmake` `mpv-dev-x86_64` release; `build-msix.ps1` includes it in the MSIX when present.

### Fixed
- Fullscreen overlay windows failed to render because DirectWrite `CreateTextFormat` received a null `localeName`; switched to `""` (user default locale), guaranteed `rt.EndDraw()`, and passed explicit `SIZE` to `UpdateLayeredWindow`.
- Fullscreen player corners remained rounded due to forced `DWMWCP_ROUND`; switched to `DWMWCP_DONOTROUND` + `DWMWA_COLOR_NONE` in fullscreen and `DWMWCP_DEFAULT` in windowed mode.
- Light mode caption buttons (`-`, `□`, `×`) and title label lacked contrast on light Mica.
- Fullscreen video surface kept stale windowed bounds (black borders on all sides) because the mpv host HWND was only re-synced on XAML `SizeChanged`; added a 200 ms tick safety-net re-sync plus direct client-area pinning in fullscreen.
- Custom title bar survived the FullScreen presenter as a frame-colored strip across the top; `ExtendsContentIntoTitleBar` is now disabled on fullscreen entry and restored on exit.
- Startup race condition where early concurrent `Bootstrap` updates could be missed before `store.subscribe(...)`.
- `combase.dll` (`0xC0000005`) shutdown crash by explicitly releasing thread-local WinUI/WinRT COM handles (including overlay Direct2D/WIC resources) before `Application::Start` / `MddBootstrapShutdown` teardown.
- `RefCell` re-entrancy panic when programmatically syncing the seek slider (`SYNCING_SEEK` atomic guard).
- Packaged MSIX bootstrap crash by skipping unpackaged `MddBootstrapInitialize2` when `GetCurrentPackageFullName` detects MSIX identity.
- Silent audio with the legacy frame-server video pipeline — root cause of the original no-audio bug; the libmpv backend eliminates the entire class of system codec/renderer issues.

## [0.1.0] - 2026-12-23

### Added
- Initial Rust workspace (`stremio-core-rs` + `stremio-winui`) with Stremio protocol client, concurrent `JoinSet` fetching, HTTP TTL caching, local JSON persistence, Stremio account/library sync, WinUI 3 + Windows 11 Mica/Mica Alt shell, default Stremio layout (Board, Discover, Library, Calendar, Addons, Detail, Player, Settings), `stremio://` protocol activation, and automated Windows x64 MSIX packaging.
