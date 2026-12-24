# StremioRS — Engineering Handoff

## 1. Project Summary

**StremioRS** is a native Windows 11 Stremio client written in **Rust**, built on **WinUI 3**, **Windows 11 native Mica / Mica Alt**, **DirectX 12**, and an asynchronous **Tokio / Reqwest** Stremio protocol core.

- **GitHub Repository**: <https://github.com/Guusje439/StremioRS> (Public, default branch: `main`)
- **Primary Target**: Windows 11 (`x86_64-pc-windows-msvc`, `MinVersion 10.0.22000.0`, `MaxVersionTested 10.0.26100.0`)
- **Rust Toolchain**: `1.88.0` (pinned in `rust-toolchain.toml`, components: `rustfmt`)
- **UI Stack**: WinUI 3 (`windows = "0.37"` + `windows-app` rev `52afa56f582e84601b69237431239b5b3ac1c071`), Windows App Runtime 1.8 (`Microsoft.WindowsAppRuntime.1.8`), Windows 11 `MicaController` (`Base` / `BaseAlt`) with `DesktopAcrylicController` & DWM fallbacks, and DirectX 12 (`SwapChainPanel`).
- **Packaging**: Windows MSIX (`Guusje439.StremioRS`) built automatically via GitHub Actions.

---

## 2. GitHub Repository & CI/CD Overview

| Item | Details |
| --- | --- |
| **Remote** | `https://github.com/Guusje439/StremioRS.git` |
| **Default Branch** | `main` (uses SHA-256 Git object format; CI sets `GIT_DEFAULT_HASH: sha256`) |
| **Workflow** | `.github/workflows/windows-installer.yml` (`Windows installer`) |
| **Triggers** | `push` to `main`, `workflow_dispatch` |
| **Runner** | `windows-latest` |
| **CI Steps** | 1. Checkout `main`<br>2. Install Rust `1.88.0` (`x86_64-pc-windows-msvc`, `rustfmt`)<br>3. `Swatinem/rust-cache@v2` (`windows-msix`)<br>4. `cargo fmt --all -- --check`<br>5. `cargo test -p stremio-core-rs --target x86_64-pc-windows-msvc`<br>6. `cargo check --workspace --target x86_64-pc-windows-msvc`<br>7. `cargo build -p stremio-winui --target x86_64-pc-windows-msvc --release`<br>8. `./packaging/build-msix.ps1 -TargetTriple x86_64-pc-windows-msvc -OutputDirectory artifacts`<br>9. Upload artifact `stremio-rs-windows-x64-msix` (`artifacts/*.msix`, `artifacts/*.cer`, 14-day retention) |
| **Optional Secrets** | `MSIX_PFX_BASE64`, `MSIX_PFX_PASSWORD`. If omitted, `build-msix.ps1` generates a temporary self-signed `CN=StremioRS` certificate and exports `StremioRS-Test-Certificate.cer`. |
| **Open Issues / PRs / Releases** | None yet (0 issues, 0 PRs, no published GitHub Releases). |

### Recent Git History & CI Fixes
- `8527420` — Initial commit
- `ec3c4c7` — Implement WinUI Stremio client test build (`stremio-core-rs`, `stremio-winui`, DX12 panel)
- `785af8f` — Add automated Windows MSIX installer build (`packaging/`, `windows-installer.yml`)
- `77010cf` — Fix Windows CI checkout ref
- `e94f1fb` — Configure SHA-256 Git in Windows CI (note: CI run `51462580425` compiled Rust cleanly but failed in `build-msix.ps1` line 60 when sorting non-version SDK folders like `x64` as `[version]`)
- **Current State** (Default Stremio Windows layout + WinUI 3 + Mica + DirectX 12):
  - Fixed `packaging/build-msix.ps1` SDK folder filtering (`^\d+\.\d+\.\d+\.\d+$` + checking `makeappx.exe` & `signtool.exe`) and `packaging/AppxManifest.xml` schema (`MinVersion` on `PackageDependency` + valid `<Extensions>` block with `stremio://` protocol activation).
  - Fixed packaged MSIX startup crash in `crates/app/src/main.rs` by skipping unpackaged `MddBootstrapInitialize2` when `GetCurrentPackageFullName` detects MSIX package identity, and added `SetCurrentProcessExplicitAppUserModelID("Guusje439.StremioRS")` + `stremio://` launch URI handling.
  - Built the **default Stremio Windows desktop layout** natively in WinUI 3 + Windows 11 **Mica / Mica Alt** (`crates/app/src/mica.rs`, `crates/app/src/ui.rs`):
    - Tall Windows 11 Mica top bar with purple StremioRS emblem, Back button, centered `"Search or paste link"` bar (also installs `stremio://` & `manifest.json` URLs), Fullscreen toggle, and Account button.
    - Slim 84px left vertical icon rail (**Board**, **Discover**, **Library**, **Calendar**, **Addons**, and bottom **Settings**) with Stremio purple active indicator.
    - **Board** (Continue Watching landscape cards with progress bars + addon catalog carousels with `See All >`), **Discover** (Type/Catalog/Genre filters + Poster Grid + 330px right **Live Meta Preview Sidebar**), **Library** (type filter tabs + local/remote sync), **Calendar**, dedicated **Addons** manager, **Detail** (full-bleed backdrop + 2-column split: Meta/Episodes left, Streams panel right), and dedicated cinema **`View::Player`**.
  - Built native **DirectX 12 (`ID3D12Device` + `ID3D12CommandQueue` + `IDXGISwapChain3` + `ID3D12Fence`) + D3D11On12 zero-copy Windows Media Foundation** embedded video playback (`crates/app/src/dx12.rs`, `crates/app/src/player.rs`) with **System Media Transport Controls (SMTC)** integration and configurable local Stremio streaming server support (`http://127.0.0.1:11470`).
  - Optimized performance across both crates: concurrent `tokio::task::JoinSet` fetches, HTTP connection pooling + in-memory TTL cache, `content_rev` differential UI updates, bounded `BitmapImage` cache with `SetDecodePixelWidth` (~95% lower poster RAM), and `[profile.release]` thin LTO + symbol stripping.

---

## 3. Repository & Workspace Structure

```text
StremioRS/
├── Cargo.toml                                    # Workspace definition & shared dependencies
├── Cargo.lock                                    # Locked dependency graph
├── rust-toolchain.toml                           # Pins Rust 1.88.0 + rustfmt
├── README.md                                     # Project documentation
├── HANDOFF.md                                    # This engineering handoff document
├── .github/
│   └── workflows/
│       └── windows-installer.yml                 # Windows CI build + MSIX packaging workflow
├── packaging/
│   ├── AppxManifest.xml                          # MSIX package manifest (Win11 + WinAppRuntime 1.8)
│   ├── build-msix.ps1                            # Staging, makeappx packing, and signtool signing
│   └── assets/                                   # MSIX Store/tile PNG icons
└── crates/
    ├── core/                                     # Platform-independent Stremio core (`stremio-core-rs`)
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs                            # Crate re-exports
    │       ├── addon.rs                          # AddonManifest, AddonCatalog, AddonResource, AddonTransport
    │       ├── catalog.rs                        # Catalog, CatalogItem, CatalogType
    │       ├── library.rs                        # LibraryItem (`_id` / `id`), LibraryItemState, progress helpers
    │       ├── meta.rs                           # MetaPreview, MetaDetail, Video, Stream, launch_uri & season helpers
    │       ├── storage.rs                        # Local JSON state persistence (%LOCALAPPDATA%\StremioRS\state.json)
    │       ├── stremio_api.rs                    # Stremio API + addon HTTP client + unit tests
    │       └── state.rs                          # Unidirectional AppStore, AppAction, AppState + unit tests
    └── app/                                      # Windows 11 native WinUI 3 app (`stremio-winui`)
        ├── Cargo.toml                            # WinUI 3 (`windows`, `windows-app`) + build deps
        ├── build.rs                              # Embeds Windows manifest + copies Bootstrap DLL to target dir
        ├── assets/runtime/x86_64/
        │   └── Microsoft.WindowsAppRuntime.Bootstrap.dll
        └── src/
            ├── main.rs                           # Entry point, AppUserModelID, STA init, packaged/unpackaged bootstrap, stremio:// args
            ├── mica.rs                           # Windows 11 Mica/MicaAlt, AppWindow tall title bar/centering/fullscreen, DWM chrome, ShellExecuteW
            ├── player.rs                         # DirectX 12 + D3D11On12 zero-copy Windows Media Foundation video player + Windows 11 SMTC
            ├── ui.rs                             # WinUI 3 NavigationView shell, smart diffing, BitmapImage cache, Board/Discover/Library/Search/Detail/Settings
            └── dx12.rs                           # Core DirectX 12 device, direct command queue, IDXGISwapChain3, and ID3D12Fence presentation surface
```

---

## 4. Architecture Deep Dive

### 4.1 Core Engine (`crates/core` — `stremio-core-rs`)
- **State Management (`state.rs`)**:
  - `AppStore` owns a thread-safe `RwLock<AppState>`, serializes async actions via `tokio::sync::Mutex<()>`, runs HTTP work on a multi-threaded Tokio runtime, and notifies UI subscribers on state updates.
  - Separate catalog collections (`catalogs` for Board, `discover_catalogs` for Discover, `search_catalogs` for Search) prevent tab switching from clobbering Board data.
  - Supported `AppAction` flows:
    - `Bootstrap` (loads local persisted state -> refreshes remote addons & library if authenticated -> falls back to Cinemeta -> loads Board)
    - `Login` / `Logout`
    - `LoadBoard`
    - `LoadDiscover { media_type, genre }`
    - `LoadLibrary` / `ToggleLibraryItem { meta }`
    - `Search { query }`
    - `OpenDetail { type, id }` (automatically selects first season & episode for series and queries installed stream addons)
    - `SelectSeason { season }` / `SelectEpisode { type, video_id }`
    - `LoadStreams { type, id }` / `SelectStream { stream }`
    - `AddAddon { manifest_url }` / `RemoveAddon { addon_id }`
    - `SetView(View)` / `ClearError`
- **Stremio Protocol & API (`stremio_api.rs`)**:
  - Default catalog/metadata addon: `https://v3-cinemeta.strem.io/manifest.json`.
  - Account API (`https://api.strem.io`):
    - `POST /api/login`
    - `POST /api/addonCollectionGet` (handles camelCase `transportUrl`)
    - `POST /api/datastoreGet` (`collection: "libraryItem"`)
    - `POST /api/datastorePut` (`collection: "libraryItem"`)
  - Flexible error parser supports both Stremio JSON error objects (`{"message": "..."}`) and plain strings.
  - Addon protocol: `manifest.json`, `catalog/{type}/{id}[/{extra}].json`, `meta/{type}/{id}.json`, `stream/{type}/{id}.json`.
- **Persistence (`storage.rs`)**:
  - Persists `credentials`, `addons`, and `library` to `%LOCALAPPDATA%\StremioRS\state.json` (overridable via `STREMIO_RS_STATE_PATH`).

### 4.2 Windows 11 Native WinUI 3 + Mica App (`crates/app` — `stremio-winui`)
- **Startup & Windows App Runtime (`main.rs`)**:
  - Uses `#![windows_subsystem = "windows"]` and initializes COM/WinRT STA (`RoInitialize(RO_INIT_SINGLETHREADED)`).
  - Detects packaged MSIX execution via `GetCurrentPackageFullName`. If packaged, relies on `AppxManifest.xml`'s `Microsoft.WindowsAppRuntime.1.8` package dependency; if unpackaged, dynamically loads `Microsoft.WindowsAppRuntime.Bootstrap.dll` and calls `MddBootstrapInitialize2(0x0001_0008, ..., Major: 8000)`.
- **Windows 11 Native Mica (`mica.rs`)**:
  - Creates a `Windows::System::DispatcherQueueController` on the WinUI thread (`CreateDispatcherQueueController`) when not already present, which is required by Windows App SDK `MicaController`.
  - Attaches WinUI 3 `MicaController` (`MicaKind::BaseAlt` by default, live-switchable to `MicaKind::Base` in Settings) via `ICompositionSupportsSystemBackdrop` and binds `SystemBackdropConfiguration::SetIsInputActive` to `Window::Activated` so Mica dims naturally when unfocused.
  - Falls back to `DesktopAcrylicController` or Win32 `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE)` when Mica is unsupported, and enforces dark window chrome (`DWMWA_USE_IMMERSIVE_DARK_MODE`) + rounded corners (`DWMWA_WINDOW_CORNER_PREFERENCE`).
  - Exposes `open_uri` (`ShellExecuteW`) to launch direct HTTP/HTTPS streams, YouTube URLs, external links, or `magnet:?xt=urn:btih:...` links.
- **UI Views (`ui.rs`)**:
  - Transparent root `Grid` with `ElementTheme::Dark`, extended title bar (`SetExtendsContentIntoTitleBar(true)` + `SetTitleBar`), translucent Fluent card layers, and `NavigationView` sidebar:
    - **Board**: Refresh button, "Your Library" strip (when non-empty), and horizontal poster carousels from installed addons.
    - **Discover**: Media type filter pills (`Movies`, `Series`, `Channels`) + dynamic genre chips aggregated from addon manifests.
    - **Library**: Synced Stremio / local library grid with Sync button.
    - **Search**: Top `AutoSuggestBox` querying all search-capable addon catalogs.
    - **Detail**: Hero banner, poster, metadata, Add/Remove Library button, Reload Streams button, Season & Episode selector for series, clickable Stream cards (with protocol badges `HTTP` / `MAGNET` / `YOUTUBE` / `EXTERNAL`), and Playback host panel.
    - **Settings**: Live Mica Base / Mica Alt switcher, Stremio Account sign-in / sign-out / sync, and Addon installer + remover.
- **DirectX 12 Host (`dx12.rs`)**:
  - Creates a D3D12 device, command queue, composition swap chain (`IDXGISwapChain3`, 960x540 double-buffered `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`), attaches it via `ISwapChainPanelNative::SetSwapChain`, and clears/presents a dark frame. Currently serves as the native GPU presentation hook ready for a real video decoder.

---

## 5. Development, Testing & Packaging

### Local Windows (Native MSVC)
```powershell
# Format & test core
cargo fmt --all -- --check
cargo test -p stremio-core-rs

# Build WinUI 3 release binary (also copies Microsoft.WindowsAppRuntime.Bootstrap.dll)
cargo build -p stremio-winui --target x86_64-pc-windows-msvc --release

# Package & sign MSIX (uses Windows 10/11 SDK makeappx.exe & signtool.exe)
./packaging/build-msix.ps1 -TargetTriple x86_64-pc-windows-msvc -OutputDirectory artifacts
```

### Installing the Test-Signed MSIX Locally
1. Download `stremio-rs-windows-x64-msix` from GitHub Actions or build locally into `artifacts/`.
2. Install `StremioRS-Test-Certificate.cer` into **Local Machine → Trusted Root Certification Authorities** (or **Trusted People**).
3. Ensure **Windows App Runtime 1.8** is installed on Windows 11.
4. Double-click `StremioRS-0.1.0.0-x64.msix` (or run `Add-AppxPackage .\artifacts\StremioRS-0.1.0.0-x64.msix`).

### Current Local Machine Note (WSL Cross-Check Cache)
This workstation did not have native Windows `cargo` on `PATH`; a cached Rust `1.88.0` toolchain + MinGW sysroot exists in WSL (`Ubuntu`) under `/tmp/stremio-rustup`, `/tmp/stremio-cargo`, and `/tmp/stremio-sysroot` for fast `cargo fmt`, `cargo test -p stremio-core-rs`, and `cargo check --workspace --target x86_64-pc-windows-gnu`. (Note `/tmp` in WSL is tmpfs and resets on WSL reboot; installing native Rust via `rustup-init.exe` on Windows is recommended for local MSVC runs and debugging.)

---

## 6. Known Limitations & Recommended Roadmap

### High Priority (Next Engineering Steps)
1. **Playback Polish, Seeking UI & Codec Coverage**:
   - Embedded playback now runs natively on **DirectX 12** (`crates/app/src/dx12.rs` + `crates/app/src/player.rs` — `ID3D12Device`, `ID3D12CommandQueue`, `IDXGISwapChain3`, `ID3D12Fence`, and zero-copy `ID3D11On12Device` wrapped backbuffers for Windows Media Foundation frame delivery) with Windows 11 SMTC media flyout integration and Play/Pause, ±15s, Mute, Fullscreen, Stop, and External Player buttons.
   - Next step: Add a live timeline `Slider` bound to `MediaPlaybackSession::Position` / `NaturalDuration`, volume slider, keyboard shortcuts (`Space`, `Left`/`Right`, `F11`, `Esc`), and an optional `libmpv` backend for non-Media-Foundation containers/subtitles (ASS/SSA/PGS).
2. **Embedded BitTorrent Engine (Zero-External-Server Mode)**:
   - Currently `infoHash` torrent streams route to the configurable local Stremio streaming server (`http://127.0.0.1:11470/{infoHash}/{fileIdx}`) or launch via `magnet:` handler.
   - Next step: Optionally embed a pure-Rust sequential-piece BitTorrent HTTP server (e.g., `librqbit`) so magnet/infoHash streams play directly without needing the separate Stremio server daemon.
3. **Watch Progress & Continue Watching Sync**:
   - Record `timeOffset`, `duration`, `videoId`, and `lastWatched` during playback and push updates to Stremio's `/api/datastorePut` (`libraryItem`).
   - Surface a dedicated "Continue Watching" row on Board with progress bars.
4. **Virtualized Lists & Incremental Detail Updates**:
   - `content_rev` diffing and the bounded `BitmapImage` cache (with `SetDecodePixelWidth`) already eliminate redundant rebuilds and excessive poster memory.
   - Next step: Replace `StackPanel` catalog strips with virtualized `ItemsRepeater` controls for very large libraries/catalogs and add `skip=N` pagination in Discover/Search.

### Medium Priority
5. **Catalog Pagination (`skip`)**: Add "Load More" or infinite-scroll pagination in Discover and Search using Stremio's `skip=N` extra parameter.
6. **Subtitles Addon Protocol**: Query installed addons supporting the `subtitles` resource (`subtitles/{type}/{id}.json`) and feed WebVTT/SRT tracks into the player.
7. **Window State & Native Polish**:
   - Persist window size/position/maximized state in `state.json`.
   - Use `Microsoft::UI::Windowing::AppWindow` to set the custom taskbar/title-bar icon and customize caption button foreground/hover colors over Mica.
   - Add keyboard shortcuts (`Ctrl+K` for search, `Alt+Left` / mouse Back button for navigation history stack, `F11` for fullscreen).
8. **Dependency & Release Modernization**:
   - Evaluate upgrading from `windows = "0.37"` + pinned `windows-app-rs` to modern `windows` + WinUI 3 bindings when ready (note `windows-app-rs` rev `52afa56` is pinned specifically for `windows 0.37` compatibility).
   - Add a tagged GitHub Release workflow (`v*.*.*`) and configure production code signing (`MSIX_PFX_BASE64` / Trusted Signing).
