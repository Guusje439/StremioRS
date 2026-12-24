# Security Policy

## Supported Versions

StremioRS is currently in active pre-1.0 development on the `main` branch. Security fixes are applied to `main` and included in the next release build.

| Version | Supported |
| --- | --- |
| `main` / latest `0.1.x` | Yes |
| Older builds | No |

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities (such as credential leakage, unsafe URI/protocol handling, memory safety issues, or code-signing/packaging flaws).

Instead, report vulnerabilities privately via [GitHub Security Advisories](https://github.com/Guusje439/StremioRS/security/advisories/new) on this repository with:

1. A clear description of the vulnerability and its potential impact.
2. Minimal steps to reproduce (or a proof-of-concept).
3. Affected commit SHA or release version and Windows 11 build number.

We aim to acknowledge reports within 72 hours and coordinate a fix before public disclosure.

## Security Notes for Users

- StremioRS stores local session state in `%LOCALAPPDATA%\StremioRS\state.json`. Never share this file in bug reports or logs.
- Test-signed CI MSIX builds include a temporary self-signed certificate (`StremioRS-Test-Certificate.cer`) for local testing only.
