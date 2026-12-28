# Privacy Policy — StremioRS

**Last updated:** December 28, 2026

StremioRS is an independent, unofficial open-source Stremio client for Windows 11, licensed under the [GNU General Public License v3](LICENSE).

## Summary

- **No developer telemetry or tracking:** StremioRS does not collect, transmit, sell, or store any telemetry, analytics, crash reports, advertising identifiers, or personal data on behalf of the StremioRS developers.
- **No developer servers:** All network connections go directly from your device to Stremio's official API, public/user-installed addons, or external services you choose to open.

## Data Stored Locally on Your Device

StremioRS stores application state locally in `%LOCALAPPDATA%\StremioRS\`:

- **`state.json`**: App preferences (theme, backdrop material, streaming server URL), installed addon manifest URLs, library items, watch progress, window size/position, and—only if you choose to sign in—your Stremio account session key and profile metadata.
- **`playback-diagnostics.txt`**: A one-shot local playback pipeline snapshot (such as active video/audio decoder details) used solely for local troubleshooting. It is never uploaded automatically.

## Optional Stremio Account Sync

You can use StremioRS without creating or signing in to an account. If you choose to sign in, StremioRS communicates directly over HTTPS with Stremio's API (`https://api.strem.io`) to authenticate your account and sync your addon collection, library, and watch progress. Data processed by Stremio's servers is governed by [Stremio's Privacy Policy](https://www.stremio.com/privacy).

## Third-Party Network Connections

To display catalogs, metadata, subtitles, and media streams, StremioRS connects directly to:

- **Default public addons:** Cinemeta (`https://v3-cinemeta.strem.io`) for movie/series catalogs and metadata, and OpenSubtitles v3 (`https://opensubtitles-v3.strem.io`) if you install it.
- **User-installed addons:** Any additional Stremio addon URLs you explicitly install. External `stremio://` addon installation links require your explicit approval before StremioRS installs or contacts them.
- **Streaming server (optional):** If configured, StremioRS connects to your chosen streaming server URL (default: `http://127.0.0.1:11470` on your local machine).
- **External links:** Choosing actions such as opening a trailer (`https://www.youtube.com`) or managing your account (`https://www.stremio.com/acc-settings`) opens those URLs in your default web browser under their respective privacy policies.

Each third-party server receives standard HTTP request metadata (such as your IP address and requested resource) directly from your device. StremioRS developers do not receive or proxy this traffic.

## Removing Your Data

You can remove all data stored by StremioRS at any time by:

1. Opening **Settings → General → Stremio Account** and selecting **Sign out** (if signed in).
2. Deleting the folder `%LOCALAPPDATA%\StremioRS\`.
3. Uninstalling StremioRS through Windows **Settings → Apps → Installed apps**.

## Changes to This Policy

Updates to this privacy policy will be published in this file in the [StremioRS GitHub repository](https://github.com/Guusje439/StremioRS/blob/main/PRIVACY.md).

## Contact

For privacy questions or concerns, please open an issue at <https://github.com/Guusje439/StremioRS/issues>.
