# StremioRS — Engineering Handoff

## 1. Project Summary

**StremioRS** is a native Windows 11 Stremio client written in **Rust**, built on **WinUI 3**, **Windows 11 native Mica / Mica Alt**, **DirectX 12**, and an asynchronous **Tokio / Reqwest** Stremio protocol core.

- **GitHub Repository**: <https://github.com/Guusje439/StremioRS> (Public, default branch: `main`)
- **Primary Target**: Windows 11 (`x86_64-pc-windows-msvc`, `MinVersion 10.0.22000.0`, `MaxVersionTested 10.0.26100.0`)
- **Rust Toolchain**: `1.88.0` (pinned in `rust-toolchain.toml`, components: `rustfmt`)
- **UI Stack**: WinUI 3 (`windows = "0.37"` + `windows-app` rev `52afa56f582e84601b69237431239b5b3ac1c071`), Windows App Runtime 1.8 (`Microsoft.WindowsAppRuntime.1.8`), Windows 11 `MicaController` (`Base` / `BaseAlt`) with `DesktopAcrylicController` & DWM fallbacks, Per-Monitor V2 DPI awareness (embedded manifest + runtime), and DirectX 12 (`SwapChainPanel`).
- **Packaging**: Windows MSIX (`Guusje439.StremioRS`) with `makepri.exe` (`resources.pri` + `scale-200` + `targetsize-*_altform-unplated` icons), `makeappx.exe`, and `signtool.exe`.

---

## 2. GitHub Repository & CI/CD Overview

| Item | Details |
| --- | --- |
| **Remote** | `https://github.com/Guusje439/StremioRS.git` |
| **Default Branch** | `main` (uses SHA-256 Git object format; all workflows set `GIT_DEFAULT_HASH: sha256`) |
| **Workflows** | `.github/workflows/ci.yml` (PR checks), `.github/workflows/windows-installer.yml` (`main` push x64 MSIX build), `.github/workflows/release.yml` (`v*.*.*` GitHub Release publisher) |
| **Runner** | `windows-latest` |
| **CI Steps** | 1. Checkout<br>2. Install Rust `1.88.0` (`x86_64-pc-windows-msvc`, `rustfmt`)<br>3. `Swatinem/rust-cache@v2` (`windows-msix`)<br>4. `cargo fmt --all -- --check`<br>5. `cargo test -p stremio-core-rs --target x86_64-pc-windows-msvc`<br>6. `cargo check --workspace --target x86_64-pc-windows-msvc`<br>7. `cargo build -p stremio-winui --target x86_64-pc-windows-msvc --release`<br>8. `./packaging/build-msix.ps1` (`makepri.exe` -> `makeappx.exe` -> `signtool.exe`)<br>9. Upload `stremio-rs-windows-x64-msix` (or publish GitHub Release on tags) |
| **Optional Secrets** | `MSIX_PFX_BASE64`, `MSIX_PFX_PASSWORD`. If omitted, `build-msix.ps1` creates a temporary self-signed `CN=StremioRS` certificate and exports `StremioRS-Test-Certificate.cer`. |
| **Agent Guide** | [`AGENTS.md`](AGENTS.md) documents all mandatory WinUI 3 / DirectX 12 / Rust invariants. |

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
├── LICENSE                                       # MIT License
├── README.md                                     # Project homepage
├── SECURITY.md                                   # Vulnerability reporting policy
├── rust-toolchain.toml                           # Pins Rust 1.88.0 + rustfmt
├── .github/
│   ├── dependabot.yml                            # Weekly Cargo & GitHub Actions updates
│   ├── pull_request_template.md                  # PR verification checklist
│   ├── ISSUE_TEMPLATE/                           # Bug report & feature request forms
│   └── workflows/
│       ├── ci.yml                                # PR format, test & check workflow
│       ├── windows-installer.yml                 # Main branch x64 MSIX packaging workflow
│       └── release.yml                           # Tagged GitHub Release publisher
├── packaging/
│   ├── AppxManifest.xml                          # MSIX package manifest (Win11 + WinAppRuntime 1.8)
│   ├── build-msix.ps1                            # Staging, makepri, makeappx, and signtool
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
        ├── Cargo.toml                            # WinUI 3 (`windows`, `windows-app`) + build deps
        ├── build.rs                              # Embeds PerMonitorV2 manifest + copies Bootstrap DLL
        ├── assets/runtime/x86_64/
        │   └── Microsoft.WindowsAppRuntime.Bootstrap.dll
        └── src/
            ├── main.rs                           # PerMonitorV2 DPI, AppUserModelID, STA init, packaged/unpackaged bootstrap, stremio:// args
            ├── mica.rs                           # Windows 11 Mica/MicaAlt, AppWindow tall title bar/centering/fullscreen, DWM chrome, ShellExecuteW
            ├── dx12.rs                           # Triple-buffered DirectX 12 device, direct command queue, IDXGISwapChain3 (FLIP_DISCARD), ID3D12Fence
            ├── player.rs                         # Zero-copy D3D11On12 + Windows Media Foundation frame sink + SMTC + MediaFailed logging
            └── ui.rs                             # WinUI 3 Fluent shell, custom logo, shortcuts, tooltips, UIA names, all views & Media Player deck
```

---

## 4. Architecture Highlights

### 4.1 Core Engine (`crates/core` — `stremio-core-rs`)
- **Unidirectional Store (`state.rs`)**: `AppStore` owns a thread-safe `RwLock<AppState>`, runs concurrent HTTP fetches via `tokio::task::JoinSet`, maintains an in-memory TTL cache, and notifies UI subscribers on state transitions with `content_rev` differential tracking.
- **Stremio Protocol & Account Sync (`stremio_api.rs`, `storage.rs`)**: Supports Cinemeta + arbitrary community addons, Stremio login (`/api/login`), addon sync (`/api/addonCollectionGet`), library sync (`/api/datastoreGet` & `/api/datastorePut`), and local JSON persistence (`%LOCALAPPDATA%\StremioRS\state.json`).

### 4.2 Windows 11 Native WinUI 3 App (`crates/app` — `stremio-winui`)
- **DPI & Startup Hygiene (`main.rs`, `build.rs`)**: Declares `PerMonitorV2` DPI awareness both in the embedded Win32 manifest and before window creation, detects MSIX identity via `GetCurrentPackageFullName` to skip unpackaged bootstrap, and explicitly tears down all thread-local WinUI/WinRT COM handles (`ui::shutdown_ui`, `player::shutdown`, `dx12::shutdown`) inside `window.Closed` and before `MddBootstrapShutdown` for zero exit crashes.
- **Title Bar & Shell (`mica.rs`, `ui.rs`)**: Extends content into the tall Windows 11 Mica title bar (`Window::SetTitleBar(&top_bar)` for full interactive passthrough to `Search or paste link` and title bar buttons), displays the custom StremioRS logo, uses borderless Fluent cards/icons, adds `20px` bottom scrollbar clearance on every horizontal row, and exposes full `AutomationProperties` names, `ToolTipService` tooltips, and scoped `KeyboardAccelerator` shortcuts.
- **Smooth Hardware Playback (`dx12.rs`, `player.rs`, `ui.rs`)**: Triple-buffered `IDXGISwapChain3` (`DXGI_SWAP_EFFECT_FLIP_DISCARD`, `Present(0, 0)`), pre-allocated `D3D11On12` wrapped backbuffers (`PRESENT -> PRESENT`), `SwapChainPanel::CompositionScaleChanged` DPI tracking, centered 16:9 sizing inside a pure `#000000` cinema canvas, Windows 11 Media Player bottom control deck (`SYNCING_SEEK`-guarded seek slider, Now Playing mini-card, `-10s`/Play-Pause/`+30s`, Mute/Volume, External, Fullscreen), double-click fullscreen, and SMTC integration.

---

## 5. Recommended Next Roadmap

1. **Watch Progress Sync**: Periodically write `timeOffset`, `duration`, `videoId`, and `lastWatched` back to Stremio's `/api/datastorePut` (`libraryItem`) during playback so Continue Watching updates automatically across devices.
2. **Subtitles Addon Protocol & Track Picker**: Query `subtitles/{type}/{id}.json` from installed addons and render WebVTT/SRT overlays with a subtitle selector in the player deck.
3. **Optional Embedded Torrent Engine**: Integrate a sequential-piece Rust BitTorrent HTTP server (e.g., `librqbit`) so `infoHash` streams play inline without requiring the external Stremio streaming server (`http://127.0.0.1:11470`).
4. **Virtualized Lists & `skip=N` Pagination**: Replace large catalog `StackPanel`s with `ItemsRepeater` and add infinite-scroll / "Load More" pagination in Discover and Search.
5. **Expanded Codec Support**: Add an optional `libmpv` backend for containers/audio/subtitle formats outside Windows Media Foundation's built-in codecs (e.g., ASS/SSA/PGS, DTS-HD).
6. **Production Code Signing**: Configure `MSIX_PFX_BASE64` / `MSIX_PFX_PASSWORD` (or Azure Trusted Signing) for signed GitHub Releases via `.github/workflows/release.yml`.
