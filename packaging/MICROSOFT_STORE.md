# Publishing StremioRS to the Microsoft Store

Microsoft Partner Center individual developer accounts are **$0 (free)** at
<https://storedeveloper.microsoft.com/>. After completing personal Microsoft
account sign-in and identity verification, follow the steps below to submit
**StremioRS** as a Microsoft Store MSIX app.

Microsoft signs your MSIX package automatically on ingestion — you do **not**
need to purchase a code-signing certificate or sign the Store `.msix` with a
self-signed certificate.

---

## 1. Reserve the App & Copy Your Product Identity

1. Open **Microsoft Partner Center → Apps and games → New product → MSIX or PWA app**.
2. Reserve your Store display name.
   - **Branding note (Policy 10.1.3):** Because StremioRS is an independent, unofficial client, reviewers may ask that the display name not look like an official Stremio product (for example, choosing something clearly distinct or noting *Unofficial* in the listing). If your reserved Store name differs from `StremioRS`, pass it via `-DisplayName` (or the `MSSTORE_DISPLAY_NAME` GitHub secret).
3. Open **Product management → Product Identity** and copy:
   - `Package/Identity/Name` → secret `MSSTORE_IDENTITY_NAME`
   - `Package/Identity/Publisher` (starts with `CN=...`) → secret `MSSTORE_PUBLISHER`
   - `Package/Properties/PublisherDisplayName` → secret `MSSTORE_PUBLISHER_DISPLAY_NAME`
   - **Store ID** (also called Product ID, e.g. `9N...`) → secret `MSSTORE_PRODUCT_ID` (used for CI uploads after the first published submission)

---

## 2. Build the Identity-Bound Unsigned Store `.msix`

Store submissions must match your Partner Center **Product Identity** exactly
and must be **unsigned** (`-Unsigned`). Notice that `build-msix.ps1 -Unsigned`
automatically omits `Microsoft.WindowsAppRuntime.Bootstrap.dll` (packaged MSIX
apps resolve `Microsoft.WindowsAppRuntime.1.8` statically from `AppxManifest.xml`)
and bundles `LICENSE` alongside `libmpv-2.dll`.

### Option A — GitHub Actions (Recommended)

Add these repository secrets under **Settings → Secrets and variables → Actions**:

- `MSSTORE_IDENTITY_NAME`
- `MSSTORE_PUBLISHER`
- `MSSTORE_PUBLISHER_DISPLAY_NAME`
- `MSSTORE_DISPLAY_NAME` *(optional — only needed if your reserved Store name differs from `StremioRS`)*

Then either:
- Run the **Microsoft Store Publish** workflow (`Actions → Microsoft Store Publish → Run workflow`) with `tag: v1.0.2` and `upload_to_store: false`, then download the `stremio-rs-windows-x64-store-msix` artifact; **or**
- Tag a new release (`v*.*.*`), and `.github/workflows/release.yml` automatically builds and attaches `StremioRS-<ver>.0-x64-store-unsigned.msix` using your assigned identity.

### Option B — Local Windows Build

```powershell
cargo build -p stremio-winui --target x86_64-pc-windows-msvc --release
copy libmpv-2.dll target\x86_64-pc-windows-msvc\release\
./packaging/build-msix.ps1 `
  -TargetTriple x86_64-pc-windows-msvc `
  -OutputDirectory artifacts `
  -Unsigned `
  -Version "1.0.2.0" `
  -PackageName "<Package/Identity/Name>" `
  -Publisher "<Package/Identity/Publisher>" `
  -PublisherDisplayName "<PublisherDisplayName>" `
  -OutputFileName "StremioRS-1.0.2.0-x64-store-unsigned.msix"
# Optional: add -DisplayName "<Reserved Store Name>" if different from StremioRS
```

---

## 3. Local Pre-Flight Validation (WACK)

Before uploading your first package to Partner Center, optionally run the
**Windows App Certification Kit (WACK)** included with the Windows SDK on
Windows 11 to catch manifest, binary, or resource issues early:

1. Sideload a test-signed copy of the package built with the same manifest, or validate the package via **Windows App Cert Kit** (`appcertui.exe`).
2. Confirm all technical checks pass (binary analyzer, manifest validation, assets, and launch/terminate check).

---

## 4. Store Listing & Submission Metadata (Copy-Paste Ready)

| Field | Value |
| --- | --- |
| **Package type** | MSIX (`StremioRS-1.0.2.0-x64-store-unsigned.msix`, x64) |
| **Supported OS** | Windows 11 (`10.0.22000.0` minimum; `Windows.Desktop`) |
| **Category** | Entertainment (or Photo & video) |
| **Privacy Policy URL** | `https://github.com/Guusje439/StremioRS/blob/main/PRIVACY.md` |
| **Website URL** | `https://github.com/Guusje439/StremioRS` |
| **Support Contact / URL** | `https://github.com/Guusje439/StremioRS/issues` |
| **Store Logo (300×300 PNG)** | `packaging/assets/Square150x150Logo.scale-200.png` |
| **Screenshots** | Capture at least 1 (4–6 recommended) Windows 11 screenshots: Board, Discover, Detail, Player, and Settings |
| **Age Rating** | Complete the IARC questionnaire (no developer-hosted content; user-installed addons and online media access) |

### Short Description
> Unofficial, native Windows 11 Stremio client built with Rust, WinUI 3, Acrylic, Mica, and libmpv.

### Full Description
> StremioRS is an independent, unofficial open-source Stremio client for Windows 11 licensed under the GNU General Public License v3 (GPL-3.0-only). It is not affiliated with, endorsed by, or sponsored by Stremio.
>
> Key features:
> - Native Windows 11 WinUI 3 interface with live-switchable Acrylic, Mica, and Mica Alt backdrops, Light/Dark/System themes, and Per-Monitor V2 DPI scaling.
> - Hardware-accelerated video playback powered by libmpv (D3D11 + WASAPI) with native libass subtitle rendering, audio/subtitle track pickers, playback speed controls, and floating Acrylic fullscreen overlay controls.
> - Board, Discover with live metadata preview, Library, Calendar, Addons management (with explicit approval for external stremio:// addon links), and optional Stremio account sync.
> - Requires Windows 11 (x64) and Windows App Runtime 1.8 (installed automatically by the Microsoft Store).
>
> StremioRS does not host, bundle, or provide copyrighted video content. Media catalogs and streams come from public or user-installed third-party addons.
>
> Source code and license (GPL-3.0-only): https://github.com/Guusje439/StremioRS

### Restricted Capability Declaration (`runFullTrust`)
> StremioRS is a native Rust desktop application using WinUI 3 (Windows App SDK 1.8) and an embedded libmpv media playback engine (`libmpv-2.dll`, D3D11 + WASAPI). It declares `runFullTrust` as a standard full-trust Win32/WinUI 3 desktop application in order to host the native video surface and launch external playback URLs requested by the user.

### Notes for Certification
> No account or sign-in is required to test core app functionality. On first launch, StremioRS loads public movie and series catalogs from Cinemeta (`https://v3-cinemeta.strem.io`). Reviewers can browse **Board** and **Discover**, open title **Detail** pages, inspect **Calendar**, **Addons**, and **Settings** (including toggling Acrylic/Mica backdrops and Light/Dark/System themes) without signing in. Optional Stremio account sign-in syncs directly with `https://api.strem.io`. StremioRS does not host or distribute media content; addons are managed by the user, and external `stremio://` addon installs require explicit user confirmation.

---

## 5. Policy & Compliance Checklist

- **Policy 10.1.3 (Naming & Trademarks):** Clearly state that StremioRS is an independent, unofficial client not affiliated with Stremio. If Partner Center requests a different reserved display name, set `MSSTORE_DISPLAY_NAME` (or `-DisplayName`).
- **Policy 10.8 (Third-Party Content / Addons):** StremioRS includes no pirate addons and does not host content; external `stremio://` addon links require explicit user confirmation (`#5`). Keep screenshots showing public/safe metadata (e.g., Cinemeta public catalogs or open-source media).
- **Licensing (GPL-3.0-only + `libmpv-2.dll`):** Both StremioRS (`Cargo.toml` / `LICENSE`) and the bundled `shinchiro/mpv-winbuild-cmake` `libmpv-2.dll` are GPLv3-compatible. `build-msix.ps1` includes `LICENSE` inside every packaged MSIX.
- **Store Versioning:** The 4th segment of `Identity/@Version` must always be `.0` (`MAJOR.MINOR.PATCH.0`), and every Store submission must strictly increase the version number.

---

## 6. Automated Updates from CI (`store-publish.yml`)

After your **first submission is manually created and published** in Partner Center, you can automate subsequent releases using the official `microsoft/microsoft-store-apppublisher` GitHub Action and the **Microsoft Store Developer CLI** (`msstore`).

1. In **Microsoft Entra ID**, create or associate a tenant with Partner Center (**Account settings → Tenants**).
2. Create an App Registration in Entra ID (**single tenant**, no redirect URI), generate a client secret, and copy:
   - `Tenant ID` → secret `MSSTORE_TENANT_ID`
   - `Application (client) ID` → secret `MSSTORE_CLIENT_ID`
   - `Client secret` value → secret `MSSTORE_CLIENT_SECRET`
3. In **Partner Center → Account settings → User management → Microsoft Entra applications**, add that app registration with the **Manager (Windows)** role.
4. From **Partner Center → Account settings → Identifiers**, copy your **Seller ID** → secret `MSSTORE_SELLER_ID`.
5. From **Product management → Product Identity**, copy your **Store ID** → secret `MSSTORE_PRODUCT_ID`.
6. Trigger **Actions → Microsoft Store Publish → Run workflow**:
   - `tag`: release tag (e.g. `v1.0.3`)
   - `upload_to_store`: `true`
   - `commit_submission`: `false` *(recommended — uploads as a draft via `--noCommit` so you can review release notes/screenshots before submitting for certification; set `true` once routine)*

> **Note:** Client secrets expire (up to 24 months in Entra ID). Renew the secret and update `MSSTORE_CLIENT_SECRET` before expiration.
