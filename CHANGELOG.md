# Changelog

All notable changes to Glass Folders are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed
- Pinned folders: while the header is collapsed, clicking empty space inside a group box (the colored plate
  background, including its header) now opens the header/options just like clicking the gray frame around the
  plates; clicking a shortcut still launches it directly.
- Folder resize is one L mark on the panel's outer bottom-left corner (the per-plate bottom-right grip was
  removed). Dragging it left/down grows the box toward the left/down and right/up shrinks it in whole slots
  (the panel's right edge stays put, so the box's left edge and the L follow the pointer; snapping back to the
  2x2 minimum). Resizing no longer adds drop-room padding to the panel, and the L is hidden while a plate is
  unfolded so it can no longer resize in reverse there.
- Default box grid is now 3×3: a group with more than 9 shortcuts shows 8 shortcuts and a "+N / بیشتر" cell
  in the 9th slot (matching the phone-folder look) instead of growing wider. Small groups still hug their items,
  and a saved custom size is kept.
- UI language: Persian replaces Russian (English · فارسی in Settings, follows the Windows display language;
  `lang` 0 = Persian, 1 = English). The loose-items group is now shown as «سایر» (was «Разное»).

### Added
- Group boxes control: Settings → «تعداد کادرها» / "Number of boxes" picks 1–4 boxes per folder (saved in its
  `.glassfolder.json`). Fewer boxes than groups merges groups into contiguous plates balanced by item count; merged
  plates have no title/dot and show all their shortcuts in one grid (1 box = everything in a single box).
- Desktop tile overflow: when a folder has more shortcuts than the tile's cells, the last cell now shows the next
  four shortcuts as a 2x2 mini grid of small icons (like a phone folder) instead of a `+N` label. The mini grid is
  a preview only: clicking it (or any empty tile space) opens the folder instead of launching a mini shortcut.
  Tiles now keep up to 36 icons ready (was 24) so big tiles also get the mini grid.
- Desktop sidebar: an always-present sidebar docked to the Left, Top or Right edge of the desktop (Settings → Sidebar).
  Collapsed it shows the three pinned app icons (explicit pins first, then the most-launched shortcuts; right-click an
  app for Open / Pin to sidebar / Remove from sidebar; pin or unpin any shortcut from its context menu), or a thin strip
  when icons are turned off. Hovering expands it after a short delay and leaving folds it back; clicking toggles it.
  Optional Floating mode lets you drag the collapsed pill anywhere on the desktop (its position is remembered).

### Removed
- Widget creation options: the `+` button and its Note / Photo from file… / Photo from clipboard menu are gone
  from folder panels, and the tray menu no longer offers New note / Add photo… / Photo from clipboard.
  Existing desktop notes and photos still open, render and can be edited, moved, resized or deleted as before.

### Fixed
- One-box folders no longer collapse to a tiny "+N"-only box or leave an empty left column: a single box is
  always anchored at the panel corner (stale saved coordinates from an earlier multi-box layout are ignored),
  and a folded box always shows at least 3 shortcuts (smaller sizes snap back to the 2?2 minimum, e.g. 3
  shortcuts + "+N"). Unfolding keeps the box at the corner and widens it in place.
- Open/close folder animation stutter: zoom frames keep using the cached render instead of being
  re-rendered (and invalidated) every frame by Slint's hover/reveal animations; hidden windows no longer keep the
  event loop at 60 Hz; the per-frame bilinear scale is SSE2-accelerated (scalar fallback on other CPUs).
- Tiles can no longer settle half off-screen: after a drag/resize (or when loading an old saved position) the tile
  is kept fully inside its monitor's work area, stepping back one grid cell if snap would push it past the edge.
- Settings panel no longer runs off small screens: its height is capped to the monitor's work area and the settings
  content scrolls with the mouse wheel instead of being clipped (the scroll position resets to the top on reopen).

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
