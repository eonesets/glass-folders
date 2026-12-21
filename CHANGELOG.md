# Changelog

All notable changes to Glass Folders are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Fixed
- Tiles can no longer settle half off-screen: after a drag/resize (or when loading an old saved position) the tile
  is kept fully inside its monitor's work area, stepping back one grid cell if snap would push it past the edge.

## [1.2.0] - 2026-12-22

### Added
- **Desktop notes and photos.** Pin Markdown notes (GFM tables, task lists, links, TeX math, formatting toolbar)
  and photos directly to the desktop. Highlight the `+` button in a folder or use the tray menu to create them.
- Auto-collapsing header for pinned folders, so a pinned folder stays compact until you point at it.
- `+` menu in the folder panel for creating notes and photos.
- Windows exe metadata and icon: product name, version (`1.2.0`), copyright and a folder icon in Explorer/taskbar.
- Continuous integration (clippy, unit tests, headless UI scenarios) and an automated release workflow that
  publishes `glass-folders.zip` with a SHA-256 checksum.

### Changed
- Developer/test hooks (`GF_*` environment variables) now require `--features testing` (or `cargo test`).
  Normal builds ignore them, so they cannot switch the shipped app into script/offscreen mode or redirect its desktop.
- Internal planning notes moved to `docs/dev/`.

### Fixed
- Icons of tiled folders no longer stay visible when the app starts together with Windows.
- Running the app a second time no longer starts a duplicate copy (same desktop + settings); the second launch exits.
- **Start with Windows** now verifies the stored path against the current exe: after moving or re-unzipping the app
  it reads as off and can be re-enabled with the new path instead of silently failing at logon.
- Links in notes report failure when Windows cannot open them instead of always claiming success.

## [1.1.1] - 2026-11-30

### Fixed
- Drag-and-drop from Explorer / desktop: works for items on the Public Desktop, for regular files (not only
  shortcuts), and when the app runs at a different privilege level (UIPI).
- Tiles and pinned panels keep their place after sleep / wake, display changes, and Show Desktop (Win+D).

## [1.1.0] - 2026-11-26

### Added
- External drag-and-drop: drop files or shortcuts from the desktop or File Explorer onto a tile or into a group
  (hold `Ctrl` to copy; launch counts follow between desktop folders).
- Live desktop sync: creating, renaming, or deleting folders and shortcuts updates tiles and open panels.
- System tray icon and **Start with Windows**, plus a clean Quit action from the tray.
- Win+D protection: tiles and pinned folders stay on the desktop.

### Changed
- Smoother open/close animations with cached zoom frames; Settings always fits inside the work area.
- Re-shot all 7 EN and 7 RU demo GIFs.

## [1.0.0] - 2026-11-23

### Added
- Shortcut context menu (in a folder or on a tile): rename, change icon, delete to Recycle Bin, uninstall the app.
- Drag shortcuts out of a folder onto another folder's tile or onto the free desktop.
- A tiny guard process restores folders if the app crashes or is ended in Task Manager.

### Changed
- Much faster folder opening (130 shortcuts: 3.9 s → 24 ms) with background icon loading.
- Frame-rate independent animations and fitted folder windows without empty columns.

## [0.9.0] - 2026-11-23

### Added
- English interface alongside Russian, following the Windows display language and switchable in Settings.

## [0.8.0] - 2026-11-22

### Added
- First public release: desktop folder tiles with app icons, folder panels with groups (drag, create, rename,
  color, move, resize), settings (names, labels, grid, group gravity, glass density, icon size), and pinned folders.

[Unreleased]: https://github.com/eonesets/glass-folders/compare/v1.2.0...HEAD
[1.2.0]: https://github.com/eonesets/glass-folders/compare/v1.1.1...v1.2.0
[1.1.1]: https://github.com/eonesets/glass-folders/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/eonesets/glass-folders/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/eonesets/glass-folders/compare/v0.9.0...v1.0.0
[0.9.0]: https://github.com/eonesets/glass-folders/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/eonesets/glass-folders/releases/tag/v0.8.0
