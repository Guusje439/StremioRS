# AGENTS.md — StremioRS Agent & Contributor Engineering Guide

This repository (**StremioRS**) is a native **Windows 11** Stremio client written in **Rust** (`1.88.0`), built with **WinUI 3** (`Windows App SDK 1.8`), **Windows 11 Mica / Mica Alt**, **DirectX 12** (`D3D11On12` + Windows Media Foundation), and an asynchronous **Tokio / Reqwest** core.

Read this guide before making any edits so changes compile cleanly on the first CI run and adhere to Windows 11 / WinUI 3 invariants.

---

## 1. Repository Map

| Path | Purpose |
| --- | --- |
| `crates/core/` (`stremio-core-rs`) | Platform-independent async Stremio protocol client, addon transport, TTL cache, local JSON state persistence (`%LOCALAPPDATA%\StremioRS\state.json`), and unidirectional `AppStore` (`RwLock<AppState>`). Contains unit tests (`cargo test -p stremio-core-rs`). |
| `crates/app/` (`stremio-winui`) | Windows 11 WinUI 3 desktop executable: entry point & packaged/unpackaged bootstrap (`main.rs`), Mica / `AppWindow` / DWM chrome (`mica.rs`), DirectX 12 swap chain (`dx12.rs`), D3D11On12 + Media Foundation + SMTC player (`player.rs`), and WinUI 3 UI shell & views (`ui.rs`). |
| `crates/app/build.rs` | Embeds the Windows application manifest (`PerMonitorV2` DPI awareness + `long_path_aware`) via `embed-manifest` and copies `Microsoft.WindowsAppRuntime.Bootstrap.dll` beside the built `.exe`. |
| `packaging/AppxManifest.xml` | MSIX manifest (`Guusje439.StremioRS`, Windows 11 `10.0.22000.0`–`10.0.26100.0`, `Microsoft.WindowsAppRuntime.1.8`, `stremio://` protocol handler). |
| `packaging/build-msix.ps1` | Stages binaries + assets, runs `makepri.exe` (`resources.pri`), packs with `makeappx.exe`, and signs with `signtool.exe`. |
| `packaging/assets/` | StremioRS Fluent icon set (`AppIcon.png`, `AppIcon.ico`, base logos, `scale-200`, and `targetsize-*_altform-unplated` taskbar variants). |
| `.github/workflows/` | Automated Windows CI (`ci.yml`), x64 MSIX packaging (`windows-installer.yml`), and tagged GitHub Releases (`release.yml`). |

---

## 2. Build, Format, Test & Packaging Commands

Rust `1.88.0` is pinned in `rust-toolchain.toml` (with `rustfmt`). CI enforces **strict formatting** and zero compilation errors on `x86_64-pc-windows-msvc`.

```powershell
# 1. Formatting check (mandatory — enforced by CI)
cargo fmt --all -- --check

# 2. Core unit tests
cargo test -p stremio-core-rs --target x86_64-pc-windows-msvc

# 3. Workspace typecheck
cargo check --workspace --target x86_64-pc-windows-msvc

# 4. Release binary (thin-LTO, stripped)
cargo build -p stremio-winui --target x86_64-pc-windows-msvc --release

# 5. Package & sign MSIX installer
./packaging/build-msix.ps1 -TargetTriple x86_64-pc-windows-msvc -OutputDirectory artifacts
```

> **Note on SHA-256 Git**: This repository uses Git's `sha256` object format. Every GitHub Actions workflow MUST set `env: GIT_DEFAULT_HASH: sha256`.

---

## 3. Critical WinUI 3, Rust (`windows 0.37`), & DirectX 12 Invariants

Violating any of the rules below causes subtle build failures, UI bugs, or shutdown crashes:

1. **Pinned WinUI 3 Bindings (`windows = "0.37"` + `windows-app` rev `52afa56`)**:
   - Do **not** upgrade `windows` or `windows-app` independently; `windows-app` rev `52afa56f582e84601b69237431239b5b3ac1c071` is pinned specifically for `windows 0.37`.
   - `Slider::SetValue` is shadowed by `DependencyObject::SetValue(dp, val)`. Always update sliders via the `set_slider_value(&slider, val)` helper using `RangeBase::ValueProperty()` + `PropertyValue::CreateDouble(val)`.
   - Event handler closures (`RoutedEventHandler`, `TypedEventHandler`, `SizeChangedEventHandler`, `DoubleTappedEventHandler`) require **`Send + 'static`**. Never capture `!Send` WinUI controls directly; use the callback `sender` parameter or access UI-thread `thread_local!` handles (`UI`, `PLAYER_UI`).
   - Double-tap handler type is `DoubleTappedEventHandler` (not `DoubleTappedRoutedEventHandler`).

2. **Prevent `combase.dll` (`0xC0000005`) Exit Crashes**:
   - All WinUI / WinRT COM objects stored in `thread_local!` (`UI`, `PLAYER_UI`, `IMAGE_CACHE`, `NATIVE_PLAYER`, `FALLBACK_SURFACE`) **must** be explicitly released inside `window.Closed` AND before `MddBootstrapShutdown` in `main.rs` (`ui::shutdown_ui()`, `player::shutdown()`, `dx12::shutdown()`).

3. **Prevent `RefCell` Re-entrancy Panics**:
   - Programmatically updating `Slider` values synchronously fires `ValueChanged`. Always guard programmatic seek updates with `static SYNCING_SEEK: AtomicBool` so the `ValueChanged` handler never borrows `PLAYER_UI` while it is mutably borrowed.

4. **Packaged vs. Unpackaged Bootstrap & DPI**:
   - `crates/app/src/main.rs` checks `GetCurrentPackageFullName` and **skips** `MddBootstrapInitialize2` when running as a packaged MSIX (where `AppxManifest.xml` resolves `Microsoft.WindowsAppRuntime.1.8`). Never remove this guard.
   - `PerMonitorV2` DPI awareness is declared both in the embedded manifest (`crates/app/build.rs`) and at process startup (`SetProcessDpiAwarenessContext` in `main.rs`).

5. **Custom Title Bar & Click Passthrough**:
   - Call `window.SetExtendsContentIntoTitleBar(true)` before setting `TitleBarHeightOption::Tall`.
   - Pass the actual `top_bar` container (which owns interactive children like `AutoSuggestBox` and `Button`s) to `window.SetTitleBar(&top_bar)`. **Never** pass an empty sibling overlay covering the top bar, or Windows will swallow clicks to the search box and buttons as `HTCAPTION`.
   - Keep the Fullscreen button **only** inside the video player — do not add a fullscreen button to the top title bar.

6. **DirectX 12 + D3D11On12 Smooth Video Pipeline (`dx12.rs`, `player.rs`)**:
   - `CreateSwapChainForComposition` on DirectX 12 **must** receive `&queue` (`ID3D12CommandQueue`), not `&device`.
   - Keep `BUFFER_COUNT = 3`, `DXGI_SWAP_EFFECT_FLIP_DISCARD`, `Present(0, 0)`, pre-allocated `[Option<ID3D11Resource>; 1]` wrapped buffers, and `CreateWrappedResource(..., D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_PRESENT, ...)` so Windows Media Foundation's PTS-paced video clock never stalls waiting for VSync while DWM composes tear-free.
   - Keep `playback_panel` centered at 16:9 inside a `#000000` `Grid` and keep both `root.SizeChanged` and `playback_panel.CompositionScaleChanged` wired to `player::update_viewport`.
   - **Product / UX Rule**: Do **not** mention "DirectX 12" in user-facing UI strings or `AppxManifest.xml` descriptions (DirectX 12 stays the underlying rendering engine; user-facing copy describes native Windows 11 hardware-accelerated playback).

7. **WinUI 3 Layout, Accessibility & Scrollbar Rules**:
   - Every horizontal `ScrollViewer` (`Continue Watching`, catalog carousels, Discover genre chips, Detail season chips) must include bottom clearance (`Margin.Bottom = 20.0`, plus `MinHeight(56.0)` on chip rows) so the overlay horizontal scrollbar never overlaps posters, year/rating lines, or filter chips.
   - Every icon-only button must call `set_accessibility(&btn, name, tooltip)` (`AutomationProperties::SetName` + `ToolTipService::SetToolTip`).
   - Single-key player `KeyboardAccelerator`s (`Space`, `Left`, `Right`, `M`, `F`) must set `ScopeOwner` to the player root so they never hijack typing in `Search or paste link`.
   - Subscribe to `store.subscribe(...)` **before** calling the initial `render_state(self.store.snapshot())` to avoid missing concurrent `Bootstrap` updates.

---

## 4. Packaging & Assets Conventions

- Base icons (`Square44x44Logo.png`, `Square150x150Logo.png`, `StoreLogo.png`, `Wide310x150Logo.png`), `AppIcon.png` (256×256), `AppIcon.ico` (multi-size 16/24/32/48/64/256), `scale-200`, and `targetsize-*_altform-unplated` variants live in `packaging/assets/`.
- `packaging/build-msix.ps1` automatically invokes `makepri.exe` to generate `resources.pri` before `makeappx.exe` and `signtool.exe`.
- Never commit `artifacts/`, `*.msix`, `*.cer`, or `*.pfx` files.

---

## 5. Verification Checklist Before Pushing

1. `cargo fmt --all -- --check` passes (remember `rustfmt` sorts imports `snake_case`, then `CamelCase`, then `SCREAMING_SNAKE_CASE`, and wraps code lines at 100 chars).
2. `cargo test -p stremio-core-rs` passes.
3. No unused imports, dead constants, or `RefCell` borrow hazards in `crates/app/src/`.
4. No user-facing mentions of "DirectX 12" in `crates/app/src/ui.rs` or `packaging/AppxManifest.xml`.
5. Visually verify UI changes on Windows 11 and check the Windows Application Event Log for zero crash events on window close.
