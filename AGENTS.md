# AGENTS.md — StremioRS Agent & Contributor Engineering Guide

This repository (**StremioRS**) is a native **Windows 11** Stremio client written in **Rust** (`1.100.0`), built with **WinUI 3** (`Windows App SDK 1.8`), **Windows 11 Acrylic & Mica / Mica Alt**, a **libmpv** playback engine (hardware-accelerated D3D11 video + WASAPI audio), and an asynchronous **Tokio / Reqwest** core.

Read this guide before making any edits so changes compile cleanly on the first CI run and adhere to Windows 11 / WinUI 3 invariants.

---

## 1. Repository Map

| Path | Purpose |
| --- | --- |
| `crates/core/` (`stremio-core-rs`) | Platform-independent async Stremio protocol client, addon transport, TTL cache, local JSON state persistence (`%LOCALAPPDATA%\StremioRS\state.json`), and unidirectional `AppStore` (`RwLock<AppState>`). Contains unit tests (`cargo test -p stremio-core-rs`). |
| `crates/app/` (`stremio-winui`) | Windows 11 WinUI 3 desktop executable (see file map below). |
| `crates/app/src/main.rs` | Entry point: PerMonitorV2 DPI, AppUserModelID, STA init, packaged/unpackaged Windows App Runtime bootstrap, `stremio://` activation args. |
| `crates/app/src/mica.rs` | Acrylic, Mica, and Mica Alt backdrops, `AppWindow` setup (tall title bar, centering), DWM chrome, fullscreen presenter transitions, `window_hwnd`. |
| `crates/app/src/mpv.rs` | libmpv loader (`libmpv-2.dll` via `LoadLibrary`) and `MpvPlayer`: option setup, `wid` embedding into a child HWND, bounds, transport, track enumeration, mute, diagnostics. |
| `crates/app/src/player.rs` | Public player API over `MpvPlayer`: `attach_and_play`, `set_video_bounds`, `fill_client_area`, transport, volume/mute, progress, speed, audio/subtitle tracks, and external subtitles. |
| `crates/app/src/overlay.rs` | Fullscreen DWM Acrylic overlay controls: `StremioRsOverlayBar` (full settings bar), `StremioRsOverlayMenu` (floating Speed/Audio/Subtitles popup menu with scrolling), and layered `StremioRsOverlayFlash` center play/pause flash. |
| `crates/app/src/theme.rs` | System light/dark detection (`UISettings`), accent color, `ThemePreference` state, live theme-change counter. |
| `crates/app/src/ui.rs` | WinUI 3 Fluent shell & all views, Windows Media Player–inspired player page, color mapping (`map_color`), libmpv host bounds sync, fullscreen chrome logic, keyboard accelerators. |
| `crates/app/build.rs` | Embeds the Windows application manifest (`PerMonitorV2` DPI awareness + `long_path_aware`) via `embed-manifest` and copies `Microsoft.WindowsAppRuntime.Bootstrap.dll` beside the built `.exe`. |
| `packaging/AppxManifest.xml` | MSIX manifest (`Guusje439.StremioRS`, Windows 11 `10.0.22000.0`–`10.0.26100.0`, `Microsoft.WindowsAppRuntime.1.8`, `stremio://` protocol handler). |
| `packaging/build-msix.ps1` | Stages binaries + assets (+ `libmpv-2.dll` when present), runs `makepri.exe` (`resources.pri`), packs with `makeappx.exe`, and signs with `signtool.exe`. |
| `packaging/assets/` | StremioRS Fluent icon set (`AppIcon.png`, `AppIcon.ico`, base logos, `scale-200`, and `targetsize-*_altform-unplated` taskbar variants). |
| `.github/workflows/` | Automated Windows CI (`ci.yml`), x64 MSIX packaging (`windows-installer.yml`, bundles `libmpv-2.dll` from `shinchiro/mpv-winbuild-cmake`), and tagged GitHub Releases (`release.yml`). |

---

## 2. Build, Format, Test & Packaging Commands

Rust `1.100.0` is pinned in `rust-toolchain.toml` (with `rustfmt`). CI enforces **strict formatting** and zero compilation errors on `x86_64-pc-windows-msvc`.

```powershell
# 1. Formatting check (mandatory — enforced by CI)
cargo fmt --all -- --check

# 2. Core unit tests
cargo test -p stremio-core-rs --target x86_64-pc-windows-msvc

# 3. Workspace typecheck
cargo check --workspace --target x86_64-pc-windows-msvc

# 4. Release binary (thin-LTO, stripped)
cargo build -p stremio-winui --target x86_64-pc-windows-msvc --release

# 5. Put libmpv next to the exe for local runs (CI does this automatically;
#    download mpv-dev-x86_64 from shinchiro/mpv-winbuild-cmake releases)
copy libmpv-2.dll target\x86_64-pc-windows-msvc\release\

# 6. Package & sign MSIX installer (bundles libmpv-2.dll when present)
./packaging/build-msix.ps1 -TargetTriple x86_64-pc-windows-msvc -OutputDirectory artifacts
```

> **Note on SHA-256 Git**: This repository uses Git's `sha256` object format. Every GitHub Actions workflow MUST set `env: GIT_DEFAULT_HASH: sha256`.

---

## 3. Critical WinUI 3, Rust (`windows 0.37`), & Playback Invariants

Violating any of the rules below causes subtle build failures, UI bugs, or shutdown crashes:

1. **Pinned WinUI 3 Bindings (`windows = "0.37"` + `windows-app` rev `52afa56`)**:
   - Do **not** upgrade `windows` or `windows-app` independently; `windows-app` rev `52afa56f582e84601b69237431239b5b3ac1c071` is pinned specifically for `windows 0.37`.
   - `Slider::SetValue` is shadowed by `DependencyObject::SetValue(dp, val)`. Always update sliders via the `set_slider_value(&slider, val)` helper using `RangeBase::ValueProperty()` + `PropertyValue::CreateDouble(val)`.
   - Event handler closures (`RoutedEventHandler`, `TypedEventHandler`, `SizeChangedEventHandler`, `DoubleTappedEventHandler`) require **`Send + 'static`**. Never capture `!Send` WinUI controls directly; use the callback `sender` parameter or access UI-thread `thread_local!` handles (`UI`, `PLAYER_UI`).
   - Double-tap handler type is `DoubleTappedEventHandler` (not `DoubleTappedRoutedEventHandler`).

2. **Prevent `combase.dll` (`0xC0000005`) Exit Crashes**:
   - All WinUI / WinRT COM objects stored in `thread_local!` (`UI`, `PLAYER_UI`, `IMAGE_CACHE`, `NATIVE_PLAYER`) **must** be explicitly released inside `window.Closed` AND before `MddBootstrapShutdown` in `main.rs` (`ui::shutdown_ui()`, `player::shutdown()`).
   - `overlay::shutdown()` (called from `ui::shutdown_ui()`) releases the Direct2D / DirectWrite / WIC COM references held by the overlay module — keep that call or exit crashes return.

3. **Prevent `RefCell` Re-entrancy Panics**:
   - Programmatically updating `Slider` values synchronously fires `ValueChanged`. Always guard programmatic seek updates with `static SYNCING_SEEK: AtomicBool` so the `ValueChanged` handler never borrows `PLAYER_UI` while it is mutably borrowed.

4. **Packaged vs. Unpackaged Bootstrap & DPI**:
   - `crates/app/src/main.rs` checks `GetCurrentPackageFullName` and **skips** `MddBootstrapInitialize2` when running as a packaged MSIX (where `AppxManifest.xml` resolves `Microsoft.WindowsAppRuntime.1.8`). Never remove this guard.
   - `PerMonitorV2` DPI awareness is declared both in the embedded manifest (`crates/app/build.rs`) and at process startup (`SetProcessDpiAwarenessContext` in `main.rs`).

5. **Custom Title Bar & Fullscreen Presenter Pairing**:
   - Call `window.SetExtendsContentIntoTitleBar(true)` before setting `TitleBarHeightOption::Tall`.
   - Pass the actual `top_bar` container (which owns interactive children like `AutoSuggestBox` and `Button`s) to `window.SetTitleBar(&top_bar)`. **Never** pass an empty sibling overlay covering the top bar, or Windows will swallow clicks to the search box and buttons as `HTCAPTION`.
   - `mica.rs::toggle_fullscreen` / `exit_fullscreen_inner` disable and restore `AppWindowTitleBar.ExtendsContentIntoTitleBar` **in pairs** around the `FullScreen` presenter transition. A custom title bar otherwise survives fullscreen as a frame-colored strip, and unpaired toggles break window dragging after exit. Keep the two paths symmetric.
   - Keep the Fullscreen button **only** inside the video player — do not add a fullscreen button to the top title bar.

6. **libmpv Playback Pipeline (`mpv.rs`, `player.rs`, `ui.rs`)**:
   - `libmpv-2.dll` must sit next to `stremio-winui.exe`; `mpv.rs` loads it dynamically (`libmpv-2.dll`, then `mpv-2.dll`). CI downloads it from the latest `shinchiro/mpv-winbuild-cmake` `mpv-dev-x86_64` release; `build-msix.ps1` bundles it into the MSIX when present. Never commit the DLL itself.
   - All mpv options must be set **before** `mpv_initialize`: `vo=gpu-next`, `gpu-api=d3d11`, `hwdec=auto`, `ao=wasapi`, `keep-open=yes`, `osc=no`, `input-default-bindings=no`, `input-vo-keyboard=no`. libmpv bundles ffmpeg, so HEVC/AV1/TrueHD/DTS/Atmos/AAC/Opus/FLAC decode without MS Store codec extensions.
   - Embedding uses the `wid` option: mpv renders into our child HWND (class `StremioRsVideoHost`, `HTTRANSPARENT` hit-test so clicks fall through to XAML) and creates its **own disabled child window** inside it on its **own GUI thread**, plus a `WH_CALLWNDPROC` hook on the host window's thread. Do not assume the host HWND itself receives or can be relied on for mouse input.
   - Host bounds are DIPs relative to the main window's client area, converted to physical pixels with `GetDpiForWindow` in `mpv.rs`. They are synced on the video stage's `Loaded`/`SizeChanged` **plus** a 250 ms tick safety net (`sync_mpv_bounds` in `ui.rs`); in fullscreen the surface is pinned to the full client area (`player::fill_client_area`). `apply_bounds` caches the last applied rect — keep that cache or the periodic re-sync becomes expensive.
   - Verify hardware decoding via the one-shot pipeline snapshot written to `%LOCALAPPDATA%\StremioRS\playback-diagnostics.txt` (`hwdec-current` should name a real decoder such as `d3d11va`, not `no`).

7. **Fullscreen Overlay Controls (`overlay.rs`)**:
   - A child HWND always renders above WinUI 3 XAML content, so XAML controls can never overlay the video. `overlay.rs` therefore stacks two small **layered** (`WS_EX_LAYERED`, per-pixel alpha via `UpdateLayeredWindow`) child windows above the video surface in fullscreen only: a bottom control bar (smoked-glass gradient, accent seek bar with click/drag, timestamps, SkipBack10 / PlayPause / SkipForward30 / Mute / ExitFullscreen glyph buttons) and a center play/pause flash.
   - All overlay state is UI-thread-confined (`thread_local!` + `RefCell`); the windows are `WS_EX_NOACTIVATE` so they never steal keyboard focus from the main window. Direct2D draws into a WIC bitmap (`GUID_WICPixelFormat32bppPBGRA`, premultiplied) whose pixels are copied into a top-down 32 bpp DIB for `UpdateLayeredWindow`.
   - Visibility is driven from the 250 ms player tick: fade in on any input (including inside the bar), stay visible while paused, fade out after 3 s of idle playback; every play/pause toggle flashes the center glyph. Windowed mode keeps the regular XAML control deck.
   - Derived D2D interfaces do **not** auto-convert in `windows 0.37` — `.cast::<ID2D1Brush>()` brushes explicitly before passing them to `FillRectangle`/`DrawText`/`FillEllipse`.

8. **WinUI 3 Layout, Accessibility & Scrollbar Rules**:
   - Every horizontal `ScrollViewer` (`Continue Watching`, catalog carousels, Discover genre chips, Detail season chips) must include bottom clearance (`Margin.Bottom = 20.0`, plus `MinHeight(56.0)` on chip rows) so the overlay horizontal scrollbar never overlaps posters, year/rating lines, or filter chips.
   - Every icon-only button must call `set_accessibility(&btn, name, tooltip)` (`AutomationProperties::SetName` + `ToolTipService::SetToolTip`).
   - Single-key player `KeyboardAccelerator`s (`Space`, `Left`, `Right`, `M`, `F`) must set `ScopeOwner` to the player root so they never hijack typing in `Search or paste link`.
   - Subscribe to `store.subscribe(...)` **before** calling the initial `render_state(self.store.snapshot())` to avoid missing concurrent `Bootstrap` updates.

---

## 4. Packaging & Assets Conventions

- Base icons (`Square44x44Logo.png`, `Square150x150Logo.png`, `StoreLogo.png`, `Wide310x150Logo.png`), `AppIcon.png` (256×256), `AppIcon.ico` (multi-size 16/24/32/48/64/256), `scale-200`, and `targetsize-*_altform-unplated` variants live in `packaging/assets/`.
- `packaging/build-msix.ps1` automatically invokes `makepri.exe` to generate `resources.pri` before `makeappx.exe` and `signtool.exe`, and copies `libmpv-2.dll` from the release directory into the package when present.
- Never commit `artifacts/`, `*.msix`, `*.cer`, `*.pfx`, or `libmpv-2.dll` files.

---

## 5. Mandatory Full-Functionality Testing Policy

**Every time ANY change is made to StremioRS** (code, UI, playback, state logic, configuration, packaging, or documentation), **every functionality of StremioRS MUST be tested end-to-end** before pushing or considering the work finished. Do not skip checks or test only a single screen.

### A. Build, Format & Static Checks (Required Before Every Push)
1. `cargo fmt --all -- --check` passes (`rustfmt` import order: `snake_case`, then `CamelCase`, then `SCREAMING_SNAKE_CASE`, 100-char line width).
2. `cargo test -p stremio-core-rs --target x86_64-pc-windows-msvc` passes with zero failures.
3. `cargo check --workspace --target x86_64-pc-windows-msvc` compiles cleanly with no unused imports or warnings in edited modules.
4. No `RefCell` borrow hazards in `crates/app/src/`, and all COM / thread-local handles are released on shutdown.
5. `libmpv-2.dll` sits next to `stremio-winui.exe` for local runs (CI bundles it automatically; `build-msix.ps1` includes it in the MSIX when present).

### B. Full Live End-to-End Feature Test Suite (Required After Every Build)
Deploy the built executable + `Microsoft.WindowsAppRuntime.Bootstrap.dll` + `libmpv-2.dll` + `Assets\` to the local test folder (`%LOCALAPPDATA%\StremioRS\Test\`), launch the live Windows 11 app, **test and visually inspect screenshots (`read_file`)** of every functional area:

1. **Shell, Chrome & Navigation**:
   - App logo button returns to `Board`; Back button (`Alt+Left`) navigates backward cleanly.
   - Centered `Search or paste link` box accepts queries and navigates to `Search` results.
   - Top bar Account button opens `Settings`; window title-bar drag & Min/Max/Close buttons work cleanly.
   - Left rail switches cleanly across `Board`, `Discover`, `Library`, `Calendar`, `Addons`, and `Settings`.
2. **Board & Search**:
   - `Continue Watching` landscape cards show progress indicators and open Detail.
   - Catalog carousels load, scroll horizontally with proper 20px bottom scrollbar clearance, and `See All >` jumps into Discover.
   - `Search` returns categorized movie/series results across installed addons.
3. **Discover & Preview Sidebar**:
   - Type chips (`Movies`, `Series`, `Channels`), Catalog filter chips, and Genre filter chips update results (without scrollbar overlap).
   - Selecting a poster updates the right-hand Live Meta Preview Sidebar and `Show Details & Streams` opens `Detail`.
4. **Detail Page & Account Sync**:
   - Displays hero backdrop, metadata, genres, description, `▶ Watch Now` / `▶ Resume (...)`.
   - Library & Watch actions work: `+ Add to Library` / `✓ In Library`, `Mark Watched` / `✓ Watched`, `Reset Progress`, and `Trailer` link.
   - Series episodes: switching Season chips & picking Episodes refreshes episode metadata and streams.
   - Streams side panel: lists addon streams, `Reload` refreshes streams, selecting a stream starts playback (or launches external URI when non-embeddable).
5. **Library, Calendar & Addons**:
   - `Library`: filter chips (`All`, `Movies`, `Series`, `Channels`), `Sync Stremio`, and opening saved titles work.
   - `Calendar`: shows tracked series from Library with `Open Episodes`.
   - `Addons`: lists installed addons, supports adding/installing an addon (`manifest.json` / `stremio://`) and uninstalling (while keeping at least 1 addon).
6. **Settings & Customization**:
   - `General • Stremio Account`: signed-in profile card (avatar/initials, stats tiles, `Sync Account Now`, `Manage on stremio.com`, `Sign out`) or login/register form works cleanly.
   - `Playback Engine`: concise `libmpv` info card (`libmpv — All Codecs Built In`).
   - `Interface • Windows 11 Acrylic & Mica`: toggling `Acrylic` / `Mica Base` / `Mica Alt` and `Theme` (`System`, `Light`, `Dark`) updates live backdrop, Acrylic surfaces, and Windows accent colors across pages.
   - `Player • Streaming server URL`: saving a streaming server URL persists across updates.
7. **Video Player, Tracks, Subtitles & Fullscreen Overlay**:
   - `libmpv` renders hardware-accelerated video smoothly inside the stage (`%LOCALAPPDATA%\StremioRS\playback-diagnostics.txt` confirms active `hwdec-current` != `no`) with working WASAPI audio.
   - Transport & UI: Play/Pause (`Space` / button), Skip `-10s` (`Left`), Skip `+30s` (`Right`), timeline Seek slider drag (no raw-seconds tooltip), Mute/Unmute (`M`), and Volume slider work cleanly.
   - **Audio Language** (`MenuFlyout`): lists tracks with language/codec and switches tracks live.
   - **Subtitles (`CC`)** (`MenuFlyout`): supports `Off`, embedded subtitle tracks, and online OpenSubtitles tracks rendered via `libass`.
   - **Windowed drag + Fullscreen**: dragging the player top bar moves the window; toggling Fullscreen (`F`, player button, or double-tap) hides chrome and activates the DWM Acrylic fullscreen overlay bar (including Speed, Audio, Subtitles, Volume, Next Episode, External player, Exit Fullscreen) + floating Acrylic popup menus + center Play/Pause flash; exiting Fullscreen (`Esc` or overlay button) cleanly restores window chrome and dragging (`Esc` dismisses an open popup menu first); pressing `Esc` in windowed player closes back to Detail (with no floating `"Esc"` badge).
8. **Clean Exit & Zero Crash Verification**:
   - Closing the window persists progress & window bounds cleanly and exits completely.
   - Check the Windows Application Event Log (`Level = 2` around test timestamp) and verify **zero** crash events (`0xC0000005` / `combase.dll` / `.exe` faults).
