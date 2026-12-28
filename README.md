<div align="center">
  <img src="packaging/assets/AppIcon.png" alt="StremioRS Logo" width="112" height="112" />
  <h1>StremioRS</h1>
  <p><strong>A native Windows 11 Stremio client built with Rust, WinUI 3, Windows 11 Acrylic & Mica, and libmpv.</strong></p>

  <p>
    <a href="https://github.com/Guusje439/StremioRS/actions/workflows/windows-installer.yml">
      <img src="https://github.com/Guusje439/StremioRS/actions/workflows/windows-installer.yml/badge.svg" alt="Windows Installer CI" />
    </a>
    <a href="LICENSE">
      <img src="https://img.shields.io/badge/license-GPL--3.0-blue.svg" alt="GNU GPL v3 License" />
    </a>
    <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-0078d4.svg" alt="Windows 11 x64" />
    <img src="https://img.shields.io/badge/rust-1.100.0-dea584.svg" alt="Rust 1.100.0" />
  </p>
</div>

---

## Highlights

- **Windows 11 Native UI, Acrylic & Mica**: Built directly on **WinUI 3** (`Windows App SDK 1.8`) with live-switchable **Acrylic**, **Mica**, & **Mica Alt**, extended tall title bar, `Segoe UI Variable` typography, Per-Monitor V2 DPI awareness, frosted Acrylic surfaces, and unplated high-DPI taskbar icons (`resources.pri`).
- **Familiar Stremio Layout**: Slim left icon rail (**Board**, **Discover**, **Library**, **Calendar**, **Addons**, **Settings**), centered `"Search or paste link"` bar (also installs `stremio://` & `manifest.json` addon links), Continue Watching cards, Discover 2-column grid + Meta Preview Sidebar, and 2-column Detail + Streams view.
- **Windows 11 Media Player–Inspired Cinema Player**:
  - Hardware-accelerated embedded playback powered by **libmpv** (`vo=gpu-next`, D3D11, `hwdec=auto`) with WASAPI audio — bundled ffmpeg decodes HEVC, AV1, Dolby TrueHD/Atmos, DTS, AAC, Opus, and FLAC with **no external codec packs required**.
  - Fullscreen live Acrylic overlay controls (Windows Media Player style): smoked-glass control bar with title, accent seek bar, timestamps, `-10s` / Play-Pause / `+30s`, conditional Next Episode, Mute, interactive volume slider, Speed, Audio tracks, Subtitles (including online addon subtitles), conditional External player launch, and Exit Fullscreen — plus floating Acrylic popup menus and a center play/pause flash. Windowed mode keeps the docked Acrylic transport deck with live seek slider, timestamps, Now Playing artwork, volume, speed, tracks, and external player launch.
  - Native subtitle rendering (libass) with audio-language and subtitle track pickers, Stremio subtitle addon support, and double-click fullscreen.
- **High-Efficiency Rust Engine**:
  - Concurrent `tokio::task::JoinSet` catalog, search, and stream fetching with HTTP connection pooling and in-memory TTL caching.
  - Differential UI rendering (`content_rev`), bounded `BitmapImage` decoding cache (`SetDecodePixelWidth`), local JSON state persistence (`%LOCALAPPDATA%\StremioRS\state.json`), Stremio account & library sync, and thin-LTO stripped release builds.
- **Accessible & Keyboard-First**: Full UI Automation (`AutomationProperties`), hover tooltips (`ToolTipService`), and scoped WinUI 3 `KeyboardAccelerator` shortcuts.

---

## Keyboard Shortcuts

| Scope | Shortcut | Action |
| --- | --- | --- |
| Global | `Alt + Left` | Navigate Back |
| Player | `Space` | Play / Pause |
| Player | `Left` / `Right` | Seek `-10s` / `+30s` |
| Player | `M` | Mute / Unmute |
| Player | `F` or Double-click video | Toggle Fullscreen |
| Player | `Esc` | Close open fullscreen menu, exit Fullscreen, or close Player |

---

## Installation (Windows 11 x64)

### Option 1: Windows Installer (`.exe`) or Portable `.zip` from GitHub Releases
1. Open the [latest GitHub Release](https://github.com/Guusje439/StremioRS/releases/latest).
2. Download `StremioRS-*-x64-setup.exe` (installer with Start Menu shortcut & `stremio://` link registration) or `StremioRS-*-x64-portable.zip`.
3. Install [Windows App Runtime 1.8](https://learn.microsoft.com/en-us/windows/apps/windows-app-sdk/downloads) if not already installed.
4. Run the installer (or extract the portable `.zip` and run `stremio-winui.exe`).

### Option 2: MSIX Package (GitHub Actions / Releases)
1. Download `StremioRS-*-x64.msix` (and `StremioRS-Test-Certificate.cer` for self-signed builds) from [GitHub Actions](https://github.com/Guusje439/StremioRS/actions/workflows/windows-installer.yml) or [Releases](https://github.com/Guusje439/StremioRS/releases).
2. For self-signed builds, install `StremioRS-Test-Certificate.cer` into **Local Machine → Trusted Root Certification Authorities** (and **Trusted People**).
3. Double-click the `.msix` package (or run `Add-AppxPackage .\StremioRS-1.0.2.0-x64.msix`).

### Option 3: Build from Source

Requirements: **Windows 11 (x64)**, **Rust `1.100.0`** (`x86_64-pc-windows-msvc`), **Windows 10/11 SDK**, and **Windows App Runtime 1.8**.

```powershell
cargo fmt --all -- --check
cargo test -p stremio-core-rs
cargo build -p stremio-winui --target x86_64-pc-windows-msvc --release
# Put libmpv next to the exe for local runs (CI downloads it automatically from
# shinchiro/mpv-winbuild-cmake; build-msix.ps1 bundles it into the MSIX when present)
copy libmpv-2.dll target\x86_64-pc-windows-msvc\release\
./packaging/build-msix.ps1 -TargetTriple x86_64-pc-windows-msvc -OutputDirectory artifacts
```

---

## Workspace Architecture

```text
StremioRS/
├── crates/
│   ├── core/               # stremio-core-rs: Tokio/Reqwest Stremio API, addons, TTL cache, persistence, AppStore
│   └── app/                # stremio-winui: WinUI 3 + Mica + libmpv player + Fluent overlay controls desktop app
├── packaging/
│   ├── AppxManifest.xml    # Windows 11 MSIX manifest + stremio:// protocol registration
│   ├── build-msix.ps1      # Staging, makepri.exe (resources.pri), makeappx.exe, signtool.exe
│   └── assets/             # Fluent StremioRS icons (base, scale-200, altform-unplated, AppIcon.ico)
└── .github/                # CI, x64 MSIX installer, tagged Releases, Dependabot, issue & PR templates
```

---

## Documentation

- [`AGENTS.md`](AGENTS.md) — Engineering guide, WinUI 3 / libmpv invariants, and contributor checklist (for both human and AI contributors).
- [`HANDOFF.md`](HANDOFF.md) — Deep architectural overview and roadmap.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — How to build, test, and submit pull requests.
- [`CHANGELOG.md`](CHANGELOG.md) — Version history and notable changes.
- [`SECURITY.md`](SECURITY.md) — Security reporting policy.
- [`PRIVACY.md`](PRIVACY.md) — Privacy policy and local/third-party data disclosures.
- [`packaging/MICROSOFT_STORE.md`](packaging/MICROSOFT_STORE.md) — Microsoft Store Partner Center publishing guide.

## License

Licensed under the [GNU General Public License v3](LICENSE).
