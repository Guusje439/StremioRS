# StremioRS — Engineering Handoff

## 1. Project Summary

**StremioRS** is a native Windows 11 Stremio client written in **Rust**, built on **WinUI 3**, **Windows 11 native Mica / Mica Alt**, a **libmpv** playback engine (hardware-accelerated D3D11 video + WASAPI audio), and an asynchronous **Tokio / Reqwest** Stremio protocol core.

- **GitHub Repository**: <https://github.com/Guusje439/StremioRS> (Public, default branch: `main`)
- **Primary Target**: Windows 11 (`x86_64-pc-windows-msvc`, `MinVersion 10.0.22000.0`, `MaxVersionTested 10.0.26100.0`)
- **Rust Toolchain**: `1.100.0` (pinned in `rust-toolchain.toml`, components: `rustfmt`)
- **UI Stack**: WinUI 3 (`windows = "0.37"` + `windows-app` rev `52afa56f582e84601b69237431239b5b3ac1c071`), Windows App Runtime 1.8 (`Microsoft.WindowsAppRuntime.1.8`), Windows 11 `MicaController` (`Base` / `BaseAlt`) with `DesktopAcrylicController` & DWM fallbacks, Per-Monitor V2 DPI awareness (embedded manifest + runtime), and system theme adaptation (light/dark + accent).
- **Playback Stack**: **libmpv** (`libmpv-2.dll`, bundled beside the exe and inside the MSIX) — `vo=gpu-next` with `gpu-api=d3d11` and `hwdec=auto` hardware decoding, `ao=wasapi` audio, embedded into a Win32 child HWND via the `wid` option. Bundled ffmpeg decodes HEVC/AV1/TrueHD/Atmos/DTS/AAC/Opus/FLAC without MS Store codec extensions. Fullscreen controls are translucent layered Direct2D overlay windows (`overlay.rs`).
- **Packaging**: Windows MSIX (`Guusje439.StremioRS`) with `makepri.exe` (`resources.pri` + `scale-200` + `targetsize-*_altform-unplated` icons), `makeappx.exe`, and `signtool.exe`.

---

## 2. GitHub Repository & CI/CD Overview

| Item | Details |
| --- | --- |
| **Remote** | `https://github.com/Guusje439/StremioRS.git` |
| **Default Branch** | `main` (uses SHA-256 Git object format; all workflows set `GIT_DEFAULT_HASH: sha256`) |
| **Workflows** | `.github/workflows/ci.yml` (PR checks), `.github/workflows/windows-installer.yml` (`main` push x64 MSIX build), `.github/workflows/release.yml` (`v*.*.*` GitHub Release publisher) |
| **Runner** | `windows-latest` |
| **CI Steps** | 1. Checkout<br>2. Install Rust `1.100.0` (`x86_64-pc-windows-msvc`, `rustfmt`)<br>3. `Swatinem/rust-cache@v2` (`windows-msix`)<br>4. `cargo fmt --all -- --check`<br>5. `cargo test -p stremio-core-rs --target x86_64-pc-windows-msvc`<br>6. `cargo check --workspace --target x86_64-pc-windows-msvc`<br>7. `cargo build -p stremio-winui --target x86_64-pc-windows-msvc --release`<br>8. Bundle `libmpv-2.dll` from the latest `shinchiro/mpv-winbuild-cmake` `mpv-dev-x86_64` release<br>9. `./packaging/build-msix.ps1` (`makepri.exe` -> `makeappx.exe` -> `signtool.exe`)<br>10. Upload `stremio-rs-windows-x64-msix` (or publish GitHub Release on tags) |
| **Optional Secrets** | `MSIX_PFX_BASE64`, `MSIX_PFX_PASSWORD`. If omitted, `build-msix.ps1` creates a temporary self-signed `CN=StremioRS` certificate and exports `StremioRS-Test-Certificate.cer`. |
| **Agent Guide** | [`AGENTS.md`](AGENTS.md) documents all mandatory WinUI 3 / libmpv / Rust invariants. |

---

## 3. Repository & Workspace Structure

```text
StremioRS/
├── AGENTS.md                                     # Agent & contributor engineering invariants
├── Cargo.toml                                    # Workspace definition & thin-LTO release profile
├── Cargo.lock                                    # Locked dependency graph
├── CHANGELOG.md                                  # Release history
├── CODE_OF_CONDUCT.md                            # Community guidelines
├── CONTRIBUTING.md                               # Build, test, and PR instructions
├── HANDOFF.md                                    # This architecture & roadmap handoff
├── LICENSE                                       # GNU General Public License v3
├── README.md                                     # Project homepage
├── SECURITY.md                                   # Vulnerability reporting policy
├── rust-toolchain.toml                           # Pins Rust 1.100.0 + rustfmt
├── .github/
│   ├── dependabot.yml                            # Weekly Cargo & GitHub Actions updates
│   ├── pull_request_template.md                  # PR verification checklist
│   ├── ISSUE_TEMPLATE/                           # Bug report & feature request forms
│   └── workflows/
│       ├── ci.yml                                # PR format, test & check workflow
│       ├── windows-installer.yml                 # Main branch x64 MSIX packaging workflow (+ libmpv bundle)
│       └── release.yml                           # Tagged GitHub Release publisher (+ libmpv bundle)
├── packaging/
│   ├── AppxManifest.xml                          # MSIX package manifest (Win11 + WinAppRuntime 1.8)
│   ├── build-msix.ps1                            # Staging (+ libmpv-2.dll), makepri, makeappx, signtool
│   └── assets/                                   # Custom Fluent icons (PNG, ICO, scale-200, unplated)
└── crates/
    ├── core/                                     # Platform-independent Stremio core (`stremio-core-rs`)
    │   └── src/
    │       ├── lib.rs                            # Crate re-exports
    │       ├── addon.rs                          # AddonManifest, AddonCatalog, AddonResource, AddonTransport
    │       ├── catalog.rs                        # Catalog, CatalogItem, CatalogType
    │       ├── library.rs                        # LibraryItem (`_id` / `id`), LibraryItemState, progress helpers
    │       ├── meta.rs                           # MetaPreview, MetaDetail, Video, Stream, launch_uri & season helpers
    │       ├── storage.rs                        # Local JSON state persistence (%LOCALAPPDATA%\StremioRS\state.json)
    │       ├── stremio_api.rs                    # Stremio API + addon HTTP client + TTL cache + unit tests
    │       └── state.rs                          # Unidirectional AppStore, AppAction, AppState + unit tests
    └── app/                                      # Windows 11 native WinUI 3 app (`stremio-winui`)
        ├── Cargo.toml                            # WinUI 3 (`windows`, `windows-app`) + Direct2D/DirectWrite/WIC features
        ├── build.rs                              # Embeds PerMonitorV2 manifest + copies Bootstrap DLL
        ├── assets/runtime/x86_64/
        │   └── Microsoft.WindowsAppRuntime.Bootstrap.dll
        └── src/
            ├── main.rs                           # PerMonitorV2 DPI, AppUserModelID, STA init, packaged/unpackaged bootstrap, stremio:// args
            ├── mica.rs                           # Mica/MicaAlt, AppWindow tall title bar/centering, fullscreen presenter + ExtendsContentIntoTitleBar pairing, DWM chrome
            ├── mpv.rs                            # libmpv-2.dll loader, MpvPlayer (options, wid embedding, bounds cache, transport, tracks, diagnostics)
            ├── player.rs                         # Public player API over MpvPlayer (attach_and_play, bounds, fill_client_area, transport, mute, tracks, codec probe)
            ├── overlay.rs                        # Fullscreen translucent overlay controls (layered Direct2D bar + center play/pause flash)
            ├── theme.rs                          # System light/dark + accent detection, ThemePreference state, live change counter
            └── ui.rs                             # WinUI 3 Fluent shell, all views, Media Player design, map_color theming, host bounds sync, fullscreen chrome logic
```

---

## 4. Architecture Highlights

### 4.1 Core Engine (`crates/core` — `stremio-core-rs`)
- **Unidirectional Store (`state.rs`)**: `AppStore` owns a thread-safe `RwLock<AppState>`, runs concurrent HTTP fetches via `tokio::task::JoinSet`, maintains an in-memory TTL cache, and notifies UI subscribers on state transitions with `content_rev` differential tracking. Chrome-only updates (`update_status`) skip page rebuilds; playback progress records persist without re-rendering.
- **Stremio Protocol & Account Sync (`stremio_api.rs`, `storage.rs`)**: Supports Cinemeta + arbitrary community addons, Stremio login (`/api/login`), addon sync (`/api/addonCollectionGet`), library sync (`/api/datastoreGet` & `/api/datastorePut`), watch-progress sync (`save_library_item`), and local JSON persistence (`%LOCALAPPDATA%\StremioRS\state.json`).

### 4.2 Windows 11 Native WinUI 3 App (`crates/app` — `stremio-winui`)
- **DPI & Startup Hygiene (`main.rs`, `build.rs`)**: Declares `PerMonitorV2` DPI awareness both in the embedded Win32 manifest and before window creation, detects MSIX identity via `GetCurrentPackageFullName` to skip unpackaged bootstrap, and explicitly tears down all thread-local WinUI/WinRT COM handles (`ui::shutdown_ui` incl. `overlay::shutdown`, `player::shutdown`) inside `window.Closed` and before `MddBootstrapShutdown` for zero exit crashes.
- **Title Bar & Shell (`mica.rs`, `ui.rs`)**: Extends content into the tall Windows 11 Mica title bar (`Window::SetTitleBar(&top_bar)` for full interactive passthrough to `Search or paste link` and title bar buttons), displays the custom StremioRS logo, uses borderless Fluent cards/icons, adds `20px` bottom scrollbar clearance on every horizontal row, and exposes full `AutomationProperties` names, `ToolTipService` tooltips, and scoped `KeyboardAccelerator` shortcuts.
- **libmpv Playback (`mpv.rs`, `player.rs`, `ui.rs`)**: libmpv renders into a child HWND (`StremioRsVideoHost`, `HTTRANSPARENT` hit-test) via the `wid` option; mpv creates its own disabled child window inside it on its own GUI thread. Host bounds are synced from the XAML video stage via `TransformToVisual` on `Loaded`/`SizeChanged` plus a 250 ms tick safety net, and pinned to the full client area in fullscreen. `vo=gpu-next` + `gpu-api=d3d11` + `hwdec=auto` gives hardware decode (verified `d3d11va`); `ao=wasapi` audio; bundled ffmpeg covers every codec without MS Store extensions. A one-shot diagnostics snapshot (`playback-diagnostics.txt`) records `hwdec-current` for verification.
- **Fullscreen & Overlay Controls (`mica.rs`, `overlay.rs`, `ui.rs`)**: The `AppWindow` FullScreen presenter is entered/exited with paired `ExtendsContentIntoTitleBar` toggling (a custom title bar otherwise leaves a frame-colored strip). In fullscreen the XAML chrome rows stay collapsed (full-bleed video) and two layered per-pixel-alpha Direct2D windows provide Windows Media Player–style controls: a translucent bottom bar (accent seek bar with click/drag, timestamps, transport/mute/exit buttons) that fades in on input, stays while paused, and fades out after 3 s idle, plus a center play/pause flash on every toggle. Windowed mode keeps the docked XAML transport deck.
- **Theme Adaptation (`theme.rs`, `ui.rs`)**: `ThemePreference { System, Light, Dark }` persisted in core preferences; `UISettings` foreground-luminance detection, accent color, live `ColorValuesChanged` handling, `map_color()` brush mapping in `ui.rs`, and Mica/DWM backdrop theme sync.

---

## 5. Recommended Next Roadmap

1. **Window Dragging During Playback** (in progress): dragging the window by the player top bar fails while a video is loaded. Diagnostics suggest investigating the interaction between the player page's `SetTitleBar` drag region and mpv's embedded-window hook (`WH_CALLWNDPROC` installed on the UI thread while the VO is alive). See `AGENTS.md` §3.6 for the embedding architecture.
2. **Production Code Signing**: Configure `MSIX_PFX_BASE64` / `MSIX_PFX_PASSWORD` (or Azure Trusted Signing) for signed GitHub Releases via `.github/workflows/release.yml`.
3. **Optional Embedded Torrent Engine**: Integrate a sequential-piece Rust BitTorrent HTTP server (e.g., `librqbit`) so `infoHash` streams play inline without requiring the external Stremio streaming server (`http://127.0.0.1:11470`).
4. **Virtualized Lists & `skip=N` Pagination**: Replace large catalog `StackPanel`s with `ItemsRepeater` and add infinite-scroll / "Load More" pagination in Discover and Search.
5. **mpv Render API Migration** (long-term): Move from `wid` embedding to `mpv_render_context` with an app-owned D3D11 swap chain so XAML controls can overlay the video in windowed mode too, and mpv's extra GUI thread/hook disappear.
6. **Windowed-Mode Overlay Controls**: Extend the translucent overlay bar to windowed playback once (5) lands, unifying the control experience.
