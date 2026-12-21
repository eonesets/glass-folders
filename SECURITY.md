# Security Policy

## Supported versions

Only the latest release is supported with security fixes.

| Version | Supported |
| ------- | --------- |
| 1.2.x   | ✅        |
| < 1.2   | ❌        |

## Reporting a vulnerability

Please **do not** open a public issue for security problems. Use GitHub's private
[Report a vulnerability](https://github.com/eonesets/glass-folders/security/advisories/new)
form (Security → Advisories → Report a vulnerability).

Include the app version, Windows version, reproduction steps and, if possible, a proof of concept.
You can expect an initial reply within a few days.

## Scope and threat model

Glass Folders is a local desktop app that:

- hides the icons of tiled desktop folders through the Explorer desktop (restored on quit/crash),
- writes `.glassfolder.json` inside tiled folders and `widgets.json` / `settings.json` under `%APPDATA%\glass-folders`,
- opens links from Markdown notes through `ShellExecuteW` only for `http://`, `https://`, and `mailto:` URLs,
- runs an uninstaller only after showing a confirmation prompt,
- writes its autostart entry under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (nothing under `HKLM`).

Reports about bypassing the link-scheme check, path traversal in widget files (e.g. `widgets.json` referencing files
outside its data folder), or unintended file deletion/move are especially welcome.

## Release integrity

Releases are built from tagged commits by GitHub Actions and published with a `SHA256` checksum.
The executables are currently **not code-signed**, so Windows SmartScreen may show a warning on first launch.
Only download builds from the official [Releases](https://github.com/eonesets/glass-folders/releases) page
and verify the checksum if in doubt.
