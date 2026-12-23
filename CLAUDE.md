Summary: project map for contributors and AI agents — where things live, how to build and test. Read this instead of the whole codebase; history: docs/dev/STATUS.md.

# glass-folders — code map

Windows desktop app: each Desktop folder -> glass tile on the desktop; click -> panel with groups (= subfolders).
Rust + Slint 1.x, software renderer, own Win32 platform layer. State/progress: docs/dev/STATUS.md. Spec: docs/SPEC.md.
Rule: when files / key functions / props change, update this map in the same commit. Read only the code the task touches.

## Repo (public, github.com/eonesets/glass-folders)
- README.md (EN) + README.fa.md (FA), LICENSE (MIT), docs/media/en/*.gif = README demos. promo/ is gitignored (local social drafts).
- CHANGELOG.md (Keep a Changelog), CONTRIBUTING.md, SECURITY.md, rust-toolchain.toml.
- `.github/workflows/ci.yml` — clippy, `cargo test --release`, release build, UI scenarios on windows-latest.
- `.github/workflows/release.yml` — on a `v*` tag: tests + build + `glass-folders.zip` + `glass-folders.zip.sha256` + GitHub Release.
  Bump app/Cargo.toml version and CHANGELOG.md first; local fallback: `gh release create vX.Y.Z`.
- Internal planning notes: docs/dev/ (STATUS.md, TICKETS.md, review-*.md).

## Files (app/)
- `build.rs` — compiles `ui/app.slint` and embeds the Windows resources (exe icon `icon.ico`, ProductName/version from
  `CARGO_PKG_VERSION_*` via `winresource`). `icon.ico` = 16/32/48 BMP + 256 PNG entries of the tray folder mark.
- `src/dev.rs` — `GF_*` developer/test environment hooks (`env`, `flag`): active in `cfg(test)` and with
  `--features testing`; compiled to `None`/`false` in normal release builds. `testing` feature also adds the
  `glass-folders-testing-hooks` marker that `tests/ui/run.ps1` checks before starting headless scenarios.
- `ui/app.slint` — folder Panel, Tile, Hint, Ask, Fly; re-exports `PhotoWidget`, `NoteWidget`, `NoteToolbar` from `ui/widgets.slint`. Only draws; geometry comes from Rust.
  - Small controls on top: Dot, CapButton, Switch, Seg, Card, RowText, SwitchRow, Hairline, SectionTitle.
  - `Slot` — one shortcut cell 76px (also "+N" when more>0, "fold" when more<0).
  - `Grip` ? edge strip of a group plate = move handle. A single 18x18 resize grip (L mark) sits on the panel's
    outer bottom-left corner (not inside the box) and resizes the plate nearest that corner (`model::left_grip` ->
    `left-idx`; Rust group_drag mode 0 = move, 1 = resize). Dragging it left/down grows the box and right/up
    shrinks it in whole slots (clamped to the 2x2 minimum); the panel window slides so its right edge stays put
    (box's left edge and the L follow the pointer), with a tight preview (no drop-room padding). Hidden while
    that plate is unfolded (`left-idx` = -1); no per-plate grip.
  - `Panel` — folder window. page 0 = groups, page 1 = settings. Props from Rust: groups, grid-w/h, settings
    (labels names dots ptitle tnames autostart gravity glass snap note-toolbar), drop-target/index, ghost-*, lift-* (dragged group, free px),
    chrome-open (pinned header auto-collapse: open pad 16/top 48/min-w 168; closed thin frame 10/min-w 0; click on empty frame
    or on a plate's background/header -> wake-chrome while slots still launch directly). No "+" widget creation button/menu (removed).
    grow-anim = window size glides (off while opening). land-* = released shortcut glides cursor -> slot (Rust main.rs land()).
    Callbacks -> Rust: launch, open-group (unfold/fold "+N"), item-drag/drop, group-drag/drop, set-opt(key,int), rename-group, quit,
    wake-chrome, collapse-chrome.
    Header: folder dot (x 16) + name (x 36), gear, pin (toggle-pin, `pinned`), X. `hover(id, rect)` -> name hint. `isize` = icon size seg. `settings-h: 1154px` (incl. Notes -> Formatting toolbar switch + Sidebar card). Settings page body
    sits in a `Flickable` (`settings-flick`, `content-y <=> root.settings-scroll-y`, scroll offset reset on `changed page`), so
    content taller than the window scrolls instead of being clipped; Rust caps the panel height with `settings-max-h`
    (`main.rs::panel_size` = work-area height minus the 8px fit margin per side, never below the top padding).
    `plates` = per-folder group boxes (1..4) seg, side by side with gravity in the "Folder subgroups" card ("Number of boxes"/«تعداد کادرها»).
    GroupData `titled`/`head`: a merged plate (several groups) has no title/dot and content offset 0; single-group plates keep the 30px header.
    `en` = UI language (all strings inline `en ? "EN" : "FA"`; Slot gets it too). Settings page "lang" seg (0 Persian, 1 English). Loose group shown as Misc/سایر via `g.fixed` (model::LOOSE = "سایر").
  - `Hint` — name hint window (text, pw = width for Rust). Frameless popup (plat set_kind Hint strips thick frame: framed
    windows stay >= ~39px tall -> empty strip under the label), no backdrop (win::clear).
  - `Ask` — rename box (TextInput, done(ok, text)). `Fly` — icon following a shortcut dragged out of its window (Kind Hint).
  - Slot / Tile icon right click -> item-menu(id / index). Tile `drop-hot` = shortcut from another folder is over it.
  - `Tile` — desktop tile. `named` = name strip (else square 48px cells). icons = most launched first (up to 36);
    icon click -> launch(i); overflow (total > cap): last cell shows the next 4 shortcuts (cap-1..cap+2) as a 2x2
    mini grid of 16px icons (mini-n = 1..4; 1 or 2 minis centered) — preview only, no own hit area: clicking it opens
    the folder via the tile's TouchArea, like the name strip; empty space -> open.
- `ui/widgets.slint` — v1.2 desktop widgets (no panel "+" widgets menu / PlusBtn / AddMenu; removed):
  - `PhotoWidget` — thin 4px glass frame at rest (`chrome-open == false`); click picture -> 32px header (Menu, Pin, Collapse, Close X) + 18x18 aspect-preserving resize grip; collapsed 160x36 mini-plate.
  - `NoteWidget` — thin glass frame + scrollable rendered Markdown (`Flickable` + `HitMap` clicks for checkboxes/links) at rest; plain click -> 36px header (Color dot + in-window palette overlay at (10, 34), Done ✓, Pin, Collapse, Close X) + multi-line `TextInput` editor + 18x18 resize grip; collapsed `width x 36` bar with preview title.
  - `NoteToolbar` — 328x40 floating formatting bar (10 buttons: B, I, S, H, •, checkbox, code, link, table, formula).
- `ui/sidebar.slint` — desktop sidebar window: collapsed rail (56px, 3 pinned app icons) or thin strip (8px), expanded
  panel 300px (160px on Top edge), floating pill 56x156 (thin 10x120) / expanded float 300x264; props icons-on, floating,
  edge, expanded, apps (SidebarApp name/icon/pinned), en, dark; callbacks toggle (click/tap), launch(i), app-menu(i),
  drag-start (floating drag > 6px).
- `src/sidebar.rs` — pure sidebar logic, no UI: rect_at (edge left/top/right + floating, collapsed/expanded interpolated by
  progress), clamp_float_pos, inside, hover_decision (HOVER_DELAY_MS 70, LEAVE_GRACE_MS 220), anim_ease (EXPAND_MS 170,
  COLLAPSE_MS 150), resolve_apps (explicit pins first, then most-launched desktop shortcuts, max 3, hidden excluded),
  pin/unpin helpers, is_pinned (case-insensitive). Unit tests in `sidebar_tests.rs` (`cargo test --release sidebar_tests`).
- `src/sidebar_ui.rs` — sidebar controller (`SB` via `sb()`): one always-existing topmost never-focused window (Kind::Sidebar);
  init (wire callbacks, 16ms hover poll `tick`, initial place), on_settings_changed (edge/floating/icons/lang/pins; moved ->
  suppress_hover + apply_now), refresh_icons/refresh_apps/rebuild_apps (32px icons), toggle (click toggle, touch `keep_open`),
  launch (open + bump_use; touch-open folds back), app_menu (Open / Pin to sidebar / Remove from sidebar; resets hover timers),
  drag_start/settle_float_drag (floating drag -> clamp home into work area, save `sidebar_float_pos`), tick (poll: drag
  settle fallback, modal hold, work-area/DPI self-heal, hover delay/grace -> set_expanded), set_expanded/anim_step
  (progress animation), apply_now -> `plat::set_physical_rect` (move+resize in one SetWindowPos).
- `src/main.rs` — app glue. `Global` via `g()` (settings, tiles, tile_items, panels, hint): app-wide.
  `App` = state of ONE folder window (folder, base/prev rects, ghost, target, lift, unfolded, anim, pinned).
  - panels: make_panel wires a window; panels[0] = the one tiles open; set_pin / pin_open (cfg "pin"); finish_close drops
    non-[0] windows. hint_at / hide_hint. set_opt applies to all panels (isize -> plat::set_zoom, icon_scale).
  - startup: guard args (`--guard-start` / `--guard`), `--uninstall-info`, then single-instance check (`guard::mark_running()`;
    second instance for the same desktop + settings exits before any UI), win::com_init (OLE STA) before platform ->
    make_tiles (add_tile per folder: wire, place, enable_tile_drop) -> hide::start. quit/panic -> give_back_icons.
  - external drop (files from Explorer / desktop): enable_tile_drop / enable_panel_drop (plat::enable_drop callbacks:
    drop-hot / drop-target highlight; panel_drop_dir = group under cursor or root) -> handle_external_drop
    (model::external_drop_ex, deferred shell::move_items fallback for Public Desktop / UAC / locked / cross-volume dirs, refresh_folder of target + source tiles/panels; tiled folder moved away -> sync_desktop).
  - live desktop sync: start_watcher (watch.rs) -> schedule_sync (250 ms debounce) -> sync_with / sync_desktop:
    model::sync_plan -> remove_tile (closes its panels) / add_tiles (tile + prefetch + hide::hide_new,
    waits while desk::renaming) / refresh_folder (skips busy panels: anim, drag, rename -> retry 300 ms).
  - set_opt (settings page, incl. autostart), push_settings. tray_menu / quit_app (removes tray icon, gives back icons).
  - drag: item_drag / group_drag (preview, uses plat::cursor_logical for group moves; bottom-left resize reads
    plat::cursor_screen_logical, turns grow-anim off and slides the window so its right edge stays put) -> show_preview; drop_item / drop_group (fs moves, cfg save) -> rescan -> render.
    Out of the window: outside_target (other tile / other pinned panel / plat::desktop_at) -> App.out, set_hot, fly_at;
    release -> drop_out (move_into, uses follow, Desktop: desk::place_icon at drop point, retried until Explorer lists it).
  - shortcut menu: item_menu(Owner Panel|Tile) -> win::popup_menu -> open / ask_rename / shell::pick_icon /
    shell::recycle / shell::uninstaller+confirm+run_uninstall (none found -> Windows apps settings). g().modal keeps the panel
    open while a menu / dialog is up. model::rekey_item moves launch count + group order to the new name.
  - tiles: tile_icons (top_items -> icons, returns paths) -> App.tile_items; refresh_tile after launch / rescan.
    Launch (panel or tile) -> model::bump_use.
  - render: model::plates + layout_plates + unfold, updates existing VecModel rows in place (plates animate).
    Unfolded plate keeps its folded x/y (single plate = panel corner) and widens to at most 6 rows.
    App.plates = plate -> real groups; merged plate items are shown as one sequence (SlotData.k = display index). set_plates saves cfg `plates` (1..4) per folder.
    Drag/drop: within a plate reorders only inside the dragged item's own group (clamped); dropping on another plate picks the real group by drop position; external drops go to the plate's first group.
  - open_folder / animate / close / finish_close: panel grows out of tile and folds back (plat::set_view, zoom_rect).
- `src/icons.rs` — shell icons on 4 worker threads + cache (path, px) -> Image. get() = cache only, want() queues
  (urgent first), on_ready -> main.rs icons_ready patches panel slots / waiting tiles in place. prefetch_icons at start.
- `src/model.rs` — data, no UI. Folder scan (subdirs + visible files, skips `.glassfolder.json` / `desktop.ini` / `thumbs.db`), per-folder cfg `.glassfolder.json` (tile rect, group x/y/w/h/color/items order),
  launch counts `uses` (top_items, bump_use), app Settings (lang 0 fa / 1 en, default = Windows UI lang: LANG_PERSIAN 0x29 -> 0 else 1) (%APPDATA%/glass-folders/settings.json), panel grid: GRect (cols 84px PITCH, half-rows 42px ROW,
  h = 2*rows + head), resolve (push overlaps down), settle (gravity), layout_plates, grid_px. Auto plate grid is 3x3
  (9 cells: 8 shortcuts + "+N / بیشتر" when more; small groups hug items); saved w/h wins, but a folded plate always shows at least 3 shortcuts (min_capacity/grow_to_min: 4+ items need >= 4 cells, e.g. a stale 1x1 snaps to 2x2 = 3 shortcuts + "+N"; resize preview is clamped too). A folder with a single plate ignores saved x/y and anchors it at the panel corner (no empty leading column from an old multi-plate layout). Per-folder cfg `plates` 1..4 (default 4): plate_count + plates() merge groups into contiguous plates balancing item counts (DP); a merged plate has head=0 and uses its first group's cfg keys for place/size/color. Legacy cfg group "Разное" migrates to LOOSE. Unit tests at bottom.
  External drop: can_drop_into (not into itself / own subfolder, path components, case-insensitive), copy_into
  (" (2)" numbering, never overwrites), move_into (MOVEFILE_COPY_ALLOWED + cross-drive dir copy-remove fallback),
  external_drop_ex / external_drop + is_shell_fallback_err (uses + group order follow; PermissionDenied/locked/cross-dev queued in `needs_shell`).
  v1.2 pinned header: ChromeEvent, pinned_chrome_next_state (chrome_open, page), pinned_chrome_geometry (open pad 16/top 48,
  closed frame 10, groups stay anchored, clamp to work area). Settings.note_toolbar, sidebar_pos (0 left, 1 top, 2 right),
  sidebar_floating, sidebar_icons, sidebar_float_pos, sidebar_pins, sidebar_hidden.
  Sync: sync_plan -> FolderDiff {added, removed, kept} (our hidden tile folders stay kept), ignored_change (.glassfolder.json).
- `src/plat.rs` — Slint platform on raw Win32: window per Slint window, DIB paint, mouse/keys, tile drag/resize
  (free follow, glide to cells on release), tile cell math (tile_cells/tile_size/snap_pos, TILE_NAMED, SNAP),
  `fit_tile_pos`/`settle_tile` keep a tile fully inside its monitor's work area (snap steps back a cell at the edge),
  set_view (show part of panel = open animation, ZoomSnap cache + aspect-preserving scale_pixels, SSE2 on x86_64),
  cursor_logical / cursor_screen_logical. Kind Panel/Tile/Hint/Sidebar; set_zoom (scale = dpi*zoom);
  set_physical_rect(window, x, y, w, h) = move+resize in one SetWindowPos (sidebar animation frames), is_dragging(window),
  start_move(window) + set_on_moved (floating sidebar pill drag);
  set_pinned (pinned panel: bottom z, live glass; coalesced WM_TILES_DOWN keeps tiles under it).
  Win+D & wake protection: desktop_host() owner (GWLP_HWNDPARENT), SC_MINIMIZE blocked, fg_hook (EVENT_SYSTEM_FOREGROUND),
  REORDER_DEPTH RAII guard (prevents shared-owner WM_WINDOWPOSCHANGING/WM_TILES_DOWN livelock), WM_POWERBROADCAST/WM_DISPLAYCHANGE
  desktop reconcile, and z_place/z_layer keep tiles and pinned panels above desktop host (pinned above tiles) on Show Desktop.
  Event loop: bounded message batch (MAX_MSG_BATCH); while animating, one pass per screen refresh (DwmFlush + FlushGuard fallback
  when DwmFlush fails/busy-spins); animation timers use plat::FRAME. Only visible windows animate; zoom (zview) frames skip
  request_redraw (cached render, real content changes still redraw). WM_GETMINMAXINFO min 1x1 (else Windows clamps small
  windows: hint strip, open anim start size). GF_PERF=file = timing log.
  Mouse path: wndproc -> GfWindow::mouse_move/down/up (shared with scripts). cursor_pos() = real cursor, or virtual in script mode.
  Test hooks (bottom): set_offscreen / offscreen (layered alpha 0 + click-through + no activate), inject (Ptr event -> dispatch_event),
  shot (render DIB -> PNG), record/take_frames (every drawn frame, shown part only), save_png.
  OLE/legacy drop target (DropTarget, #[implement(IDropTarget)], CF_HDROP + IShellItemArray fallback, IDropTargetHelper image;
  WM_DROPFILES + ChangeWindowMessageFilterEx fallback when elevated above desktop_host or if RegisterDragDrop fails): enable_drop(window, Fn(DropEv))
  registers (not offscreen); drop_effect (Ctrl = copy); drop_at = same callback for scripts. Move done by us -> returns NONE
  (source deletes nothing). GfWindow Drop: RevokeDragDrop / DragAcceptFiles(false) + DestroyWindow (removed tiles, closed pinned panels).
- `src/plat_widgets.rs` — v1.2 child module of plat (`#[path] mod plat_widgets; pub use plat_widgets::*` in plat.rs,
  so paths stay `plat::*`; sees plat privates). thread_local test hooks (clipboard image/text, file pick, opened url,
  launched path), Win32 CF_UNICODETEXT clipboard (GfPlatform + clipboard_text_now/set_clipboard_text_now/restore_clipboard_text; offscreen = virtual slot),
  with_clipboard / clipboard_bytes, wheel_scroll_delta + WM_MOUSEWHEEL -> PointerScrolled, Kind rules (takes_focus:
  Panel/Widget; close_quits_app: Tile/Hint; Toolbar shows topmost no-activate), start_resize (widget corner, ResizeLimits in Drag),
  set_compact_frame (strips/restores thick frame for 36px collapsed widgets & 40px toolbar), trigger_deactivate, inject_wheel.
- `src/widgets.rs` — v1.2 widget data, no UI: widgets.json store (notes .md in widgets/, photo copies in widgets/media/),
  create/remove (cascade edges), add_edge (v1.3 links), clamp_widget_rect / photo_fit_rect / aspect_resize,
  photo_aspect_rect (exact aspect, min side grows the other axis, fit work area), pick_monitor_work_area (pure twin of MonitorFromRect).
  widgets_ui: every widget / toolbar / pinned-panel placement uses win::work_area_for_rect of its own rect (multi-monitor), never primary work_area.
- `src/widgets_ui.rs` — v1.2 widget UI controller + Panel pinned-chrome glue (`WidgetsGlobal` via `wg()`): startup restore (`init`),
  creation helper used only by the test hook `addwidget` (`handle_create_widget`, `create_note_at`, `create_photo_from_picker`, `create_photo_from_clipboard`); the user-facing "+" menu and tray creation entries were removed,
  `NoteWidget` (view/edit switch, Markdown render via `note_render`, checkbox toggle + safe link open, color/pin/collapse/delete, move/resize),
  `NoteToolbar` (non-activating floating bar, clipboard-preserving `probe_copy`/`apply_paste` formatting), `PhotoWidget` (rest frame, header, menu,
  external image drop replacement, pin/collapse/delete), pinned folder chrome (`pin_open`, `apply_panel_chrome`, `on_panel_deactivate`, `wire_panel_v12`).
- `src/markdown.rs`, `src/math.rs`, `src/gdi_text.rs`, `src/note_render.rs` — v1.2 Markdown (GFM tables, tasklists, links, TeX math) parser, TeX AST + GDI alpha-mask rasterizer, HiDPI note RGBA renderer + `HitBox` click map.
  Math glyphs use gdi_text::measure_math_glyph (ink-tight metrics, cached; Cambria Math font box is huge) + Canvas::draw_text_baseline (TextMask.baseline_y).
  note_render::emit_flow returns (height, first-line ascent): list markers / checkboxes align to the first baseline.
- `src/script.rs` + `src/script_v12.rs` — headless scenario runner (env GF_SCRIPT). Command list in its header + v1.2 commands in `script_v12.rs`
  (pinned/note/photo/toolbar targets, deactivate, pickfile, clipimg, cliptext, chrome, collapsed, notecount/photocount, notetext, noteedit,
  clickhit, widgetjson, rectsaved, lasturl, lastlaunch, wheel, widgetfile, notetoolbar, addwidget note|photo_file|photo_clip, Ctrl+key, extdrop photo,
  sidebar (window target, e.g. `target sidebar`, `shot sidebar`), sidebarexpanded on|off, sidebarapps N, sidebarapp I NAME,
  sidebarfloatpos X Y, sidebaropt KEY VALUE (sidebar_pos|sidebar_floating|sidebar_icons), sidebaredge N, sidebarfloating on|off). Ends app with exit code 0/1, writes OUT/log.txt.
- `src/desk.rs` — Explorer desktop: desktop_host (Progman/WorkerW holding SHELLDLL_DefView), is_desktop_class, icon positions (IShellWindows/IFolderView), hide tiled folders via
  FILE_ATTRIBUTE_HIDDEN, restore + put icons back to exact spots. hide_folder / forget_folder (one folder, while running),
  renaming (Explorer rename box open on the desktop: LVM_GETEDITCONTROL).
- `src/hide.rs` — hides icons of tiled folders: start (known spots at once, then one 500 ms poll chain while Explorer is still
  loading at Windows start; gives up 5 s after the desktop view is up / 60 s total -> tile spot), hide_new (tile made while running),
  hides_icons. Saves settings.homes first, starts guard once. desk::icon_positions() = None while Explorer has no desktop view.
- `src/watch.rs` — thread: ReadDirectoryChangesW on the desktop dir (subtree, DIR_NAME | FILE_NAME, never ATTRIBUTES:
  our hide attribute would loop) -> changed top-level entries (None = overflow) to main.rs.
- `src/win.rs` — misc Win32: com_init (OleInitialize, STA), work_area / work_area_for_rect (monitor of a rect), acrylic glass, clear (frameless alpha popup), popup_menu / popup_menu_checked,
  Tray (Shell_NotifyIconW, 32x32 tray_icon_rgba, tray_menu_items, TaskbarCreated recovery + plat::schedule_desktop_reconcile, hidden top-level window), dark mode, work area, shell icons,
  ShellExecute open (offscreen: plat::record_launched_path), open_url (markdown::is_safe_url gate, returns true only when
  ShellExecuteW succeeds: HINSTANCE > 32), wallpaper blur fallback.
  v1.2 images: load_image_rgba (WIC, own ComScope, downscale only), clipboard_image_rgba ("PNG" -> CF_DIBV5/CF_DIB as .bmp).
- `src/guard.rs` — single instance + folders back when the app is killed. `mark_running()` creates/opens the mutex
  `Local\GlassFolders.Main.<hash(APPDATA, desktop)>` and returns false if it already exists (startup exits).
  After hide.rs hides the first folder, `--guard-start PID` -> `--guard PID` (launcher exits, so the guard is outside the process tree)
  waits for PID, restores settings.homes unless a newer instance holds that mutex. Clean quit clears homes -> guard does nothing.
  plat WM_CLOSE (non-panel) / WM_ENDSESSION -> set_on_quit (give_back_icons). Test: `powershell -File tests/ui/guard.ps1`.
- `src/shell.rs` — shortcut actions, shell move, + autostart: recycle (IFileOperation, undo-able), move_items (IFileOperation batch move with UAC elevation prompt), rename (keeps ext), pick_icon (PickIconDlg, .lnk/.url),
  uninstaller (registry Uninstall keys: DisplayIcon == target, else longest InstallLocation; never Windows dir / nameless keys),
  run_uninstall, confirm; pick_image_file (IFileOpenDialog; offscreen: plat::take_file_pick); autostart_key (GF_AUTOSTART_KEY or Run),
  autostart_enabled / autostart_enabled_at (true only if the stored value equals the quoted current exe — stale path reads off),
  set_autostart / set_autostart_at.
  Dev: `glass-folders.exe --uninstall-info OUT FILE...` writes matches, runs nothing.

## Build / run / check
- Build: `cd app; cargo build --release`. Running exe locks the file: stop THAT exe first (killed run is safe:
  hidden folders restored on next start from settings "homes"). Release builds ignore all `GF_*` env hooks.
- Tests: `cargo test --release` (unit tests: model, layout, registry/autostart, markdown, widgets, chrome, sidebar, ...).
- Run: `app/target/release/glass-folders.exe` (dev hooks need `cargo build --release --features testing`:
  `--open NAME`, GF_STAY=1 keep panel open, GF_KEEP_ICONS=1, GF_TILE_AT=x,y, GF_FAKE_GLASS=1,
  GF_DESKTOP=dir = demo folder instead of real Desktop, GF_DUMP_ICONS=file, GF_PERF=file).
- UI tests (default, safe while user works): first `cargo build --release --features testing`, then
  `powershell -File tests/ui/run.ps1 [name ...]` -> PASS/FAIL per `tests/ui/scenarios/*.gfs`, PNGs + log in
  tests/ui/out/<name>/ (gitignored). Fresh demo desktop + APPDATA in %TEMP%.
  `run.ps1` refuses to run if the exe lacks the `testing` marker (otherwise GF_SCRIPT would be ignored and the app
  would use the real desktop). GF_SCRIPT implies GF_OFFSCREEN=1 (windows invisible, click-through, never focused)
  + virtual cursor + no desktop icon hiding.
  Coords in scripts = logical px of window content; find them from a `shot` first. `#settings {json}` line = settings for that run.
  Not covered headless: DWM acrylic look, real timing on screen, Explorer icon hide/restore.
- CI: `.github/workflows/ci.yml` runs clippy, `cargo test --release`, debug-free release build, then a second
  `--features testing` build for the UI scenarios. Release: push a `v*` tag -> `release.yml` attaches
  `glass-folders.zip` + SHA-256 to the GitHub Release.
- Real-screen check (rare): synthetic mouse via PowerShell (SetCursorPos/mouse_event, CopyFromScreen) hijacks the user's PC.
  Such scripts MUST start with `& tests/ui/idle.ps1 -Require 120; if ($LASTEXITCODE) { exit 1 }` (abort if user active).
  Screen 2560x1440, scale 1. Careful: drags in the panel move REAL files (user's Desktop folders).
- Never `taskkill /IM glass-folders.exe` blindly: it kills the user's running copy too (their folders stay hidden until restart).
  Kill by path, or not at all (worktree exe is a different file, no lock).

## Gotchas
- Never rebuild the Slint groups model inside a slot's own event handler: defer with Timer::single_shot(ZERO).
- Drag math: pointer pos relative to an element that moves with the drag drifts -> use real cursor (plat::cursor_logical); a drag that moves the window itself (bottom-left resize) uses plat::cursor_screen_logical.
- Explorer clamps icon moves to the screen -> folders are hidden by attribute, not moved away.
- Panel size formula duplicated: app.slint (pad 16, top 48) and main.rs open_folder / fit_panel (+32, +64).
- Bash heredocs with Cyrillic/backslashes break -> write patch scripts with the Write tool.
