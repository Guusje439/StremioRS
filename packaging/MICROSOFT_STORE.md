# Publishing StremioRS to the Microsoft Store

Microsoft Partner Center individual developer accounts are **$0 (free)** at
<https://storedeveloper.microsoft.com/>. After completing personal Microsoft
account sign-in, government ID verification, and live selfie verification,
follow these steps to submit StremioRS.

## 1. Reserve the App & Get Your Assigned Identity
1. In **Microsoft Partner Center → Apps and games → New product → MSIX or PWA app**, reserve your Store display name (note: reviewers may flag `"StremioRS"` if it looks official — consider clearly noting *unofficial client* or choosing a distinct display name).
2. Open **Product management → Product Identity** and copy:
   - `Package/Identity/Name`
   - `Package/Identity/Publisher` (starts with `CN=...`)
   - `Package/Properties/PublisherDisplayName`

## 2. Build the Unsigned Store `.msix`
Microsoft signs your package automatically on upload, so **do not** sign it
with a self-signed test certificate.

### Option A — Local Build
```powershell
./packaging/build-msix.ps1 `
  -TargetTriple x86_64-pc-windows-msvc `
  -OutputDirectory artifacts `
  -Unsigned `
  -PackageName "<Package/Identity/Name>" `
  -Publisher "<Package/Identity/Publisher>" `
  -PublisherDisplayName "<PublisherDisplayName>" `
  -OutputFileName "StremioRS-1.0.0.0-x64-store-unsigned.msix"
```

### Option B — Automatic GitHub Actions Build
Add these optional repository secrets under **Settings → Secrets and variables → Actions**:
- `MSSTORE_IDENTITY_NAME`
- `MSSTORE_PUBLISHER`
- `MSSTORE_PUBLISHER_DISPLAY_NAME`

Then dispatch or tag a release in `.github/workflows/release.yml` — it automatically produces `StremioRS-<ver>.0-x64-store-unsigned.msix` using your assigned Store identity.

## 3. Pre-Submission Checklist
- **Upload package**: Submit the unsigned `.msix` under **Packages** in Partner Center (note: every subsequent Store update must increment the version in `Cargo.toml` / `AppxManifest.xml`).
- **Restricted capability (`runFullTrust`)**: Provide a brief note stating this is a native Rust desktop media player (`WinUI 3` + `libmpv`) that uses `runFullTrust` as a standard full-trust desktop app.
- **Privacy policy URL**: Required by Store certification (state what stays local in `%LOCALAPPDATA%\StremioRS\state.json` and that account sync talks directly to Stremio's API).
- **Licensing note (`libmpv-2.dll`)**: CI currently bundles standard `shinchiro/mpv-winbuild-cmake` builds (GPLv3), while this repository is MIT-licensed. Before public Store distribution, either switch to an LGPL `libmpv` build or update bundled notices/licensing accordingly.
- **Third-party branding**: Clearly state in the Store description that StremioRS is an independent, unofficial client and is not affiliated with Stremio.
