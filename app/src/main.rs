// Кратко: точка входа. При запуске ставит вместо папок на столе плитки (папки скрываются, ярлыки
// и выделение на столе остаются); при выходе значки папок возвращаются на места. Окно папки вырастает из плитки.
// Закреплённая папка висит открытой на столе (своё окно), её плитка спрятана. Подсказка с именем ярлыка при наведении.

#![windows_subsystem = "windows"]

slint::include_modules!();
mod desk;
mod dev;
mod icons;
mod model;
mod plat;
mod guard;
mod hide;
mod script;
mod shell;
mod watch;
mod win;
#[cfg(test)] mod v11_tests;
// v1.2: notes, photos, pinned-header chrome
mod markdown;
mod math;
mod note_render;
mod widgets;
mod widgets_ui;
mod sidebar;
mod sidebar_ui;
#[cfg(test)] mod sidebar_tests;
#[cfg(test)] mod widgets_tests;
#[cfg(test)] mod chrome_tests;
#[cfg(test)] mod photo_tests;
#[cfg(test)] mod markdown_math_tests;
#[cfg(test)] mod note_render_tests;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use model::{GRect, GAP, HEAD, PITCH, ROW};
use slint::{ComponentHandle, Image, Model, ModelRc, PhysicalPosition, PhysicalSize, VecModel};
use windows::Win32::Foundation::{POINT, RECT};

const OPEN_MS: f32 = 260.0; // panel zooms out of the tile
const CLOSE_MS: f32 = 190.0; // ... and back into it
const HINT_MS: u64 = 400; // pointer rests this long on a shortcut -> its name shows

// Icons are requested at exact on-screen pixel size: big sizes make the shell add a frame around low-res icons.
fn px(logical: f32, scale: f32) -> i32 {
    (logical * scale).round() as i32
}

/// What a dragged shortcut will do on release.
#[derive(Clone, Copy, PartialEq, Default)]
enum Target {
    #[default]
    None,
    /// into group (index), at place
    Group(usize, usize),
    /// new group at App::ghost
    New,
}

/// State of one folder window (panel).
#[derive(Default)]
struct App {
    folder: Option<model::Folder>,
    ids: Vec<PathBuf>,    // slot id -> file
    id_group: Vec<usize>, // slot id -> real group index
    /// plate index -> real group indices (1 group = own plate; several = merged untitled plate)
    plates: Vec<Vec<usize>>,
    // panel layout: base = as rendered, prev = shown now (while dragging), ghost = new-group plate
    base: Vec<GRect>,
    prev: Vec<GRect>,
    ghost: Option<GRect>,
    target: Target,
    out: Option<Out>, // dragged shortcut is outside the window, over this target
    grab: Option<(f32, f32)>, // group move: cursor offset from group corner
    resizing: bool,           // group resized from the panel's bottom-left corner (tight preview)
    grip_rect: Option<(i32, i32)>, // resize drag: panel window (right, top) at drag start (physical px)
    lift: [f32; 4],           // moved / resized group as drawn under the cursor (grid px)
    groups: Option<Rc<VecModel<GroupData>>>,
    // open / close animation of the panel: openness 0 (= tile) .. 1 (= panel), and its two ends
    anim: Option<slint::Timer>,
    closing: bool,
    open_p: f32,
    geo: Option<(RECT, RECT)>, // (tile rect, panel rect), screen px
    // group unfolded by its "+N" slot (until folded back or panel closed)
    unfolded: Option<usize>,
    /// pinned open on the desktop: stays on focus loss / launch, its tile is hidden
    pinned: bool,
}

/// App-wide state, shared by all folder windows.
#[derive(Default)]
struct Global {
    set: RefCell<model::Settings>,
    dark: Cell<bool>,
    tiles: RefCell<Vec<(PathBuf, Tile)>>,
    tile_items: RefCell<HashMap<PathBuf, Vec<PathBuf>>>, // folder -> files behind its tile icons (index = icon)
    /// tiles whose icons are still loading: folder -> candidate files (most launched first)
    tile_wait: RefCell<HashMap<PathBuf, Vec<PathBuf>>>,
    /// Folder windows. [0] = the one tiles open; others = pinned (or just unpinned, closing).
    panels: RefCell<Vec<(Panel, Shared)>>,
    hint: RefCell<Option<Hint>>,
    hint_timer: RefCell<Option<slint::Timer>>,
    hint_on: Cell<bool>,
    ask: RefCell<Option<Ask>>,
    fly: RefCell<Option<Fly>>,           // icon following a shortcut dragged out of its window
    fly_anim: RefCell<Option<slint::Timer>>,
    /// shortcut menu / rename box / system dialog open: folder window stays open while it is inactive
    modal: Cell<bool>,
    /// guard process started (folders hidden at least once)
    guard_on: Cell<bool>,
    /// desktop watcher: changed desktop entries waiting for the debounce (None inside = everything)
    watch_touched: RefCell<Option<Option<Vec<PathBuf>>>>,
    watch_timer: RefCell<Option<slint::Timer>>,
    tray: RefCell<Option<win::Tray>>,
}

thread_local! {
    static GL: &'static Global = Box::leak(Box::default());
}

fn g() -> &'static Global {
    GL.with(|g| *g)
}

impl App {
    /// Group header height in panel px. No title and no dot: plate hugs its slots.
    fn head(&self) -> f32 {
        let s = g().set.borrow();
        if s.names || s.dots {
            HEAD
        } else {
            0.0
        }
    }
    fn tile_rect(&self, dir: &Path) -> Option<RECT> {
        g().tiles.borrow().iter().find(|(d, _)| d == dir).and_then(|(_, t)| plat::rect_of(t.window()))
    }
    /// Content offset under the plate header: 30px for a titled plate (when shown), 0 otherwise.
    fn plate_head(&self, r: &GRect) -> f32 {
        if r.head != 0 {
            self.head()
        } else {
            0.0
        }
    }
}

type Shared = Rc<RefCell<App>>;

/// The folder window tiles open.
fn main_panel() -> Option<(Panel, Shared)> {
    g().panels.borrow().first().map(|(p, a)| (p.clone_strong(), a.clone()))
}

fn all_panels() -> Vec<(Panel, Shared)> {
    g().panels.borrow().iter().map(|(p, a)| (p.clone_strong(), a.clone())).collect()
}

fn main() -> Result<(), slint::PlatformError> {
    // dev: --uninstall-info OUT FILE... = which uninstaller the shortcut menu would run (no UI, nothing run)
    let args: Vec<String> = std::env::args().collect();
    // guard process (see guard.rs): no UI at all
    if guard::handle_args(&args) {
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--uninstall-info") && args.len() > 2 {
        win::com_init();
        let rep: String = args[3..]
            .iter()
            .map(|f| match shell::uninstaller(Path::new(f)) {
                Some(u) => format!("{f}\n  -> {} | {}\n", u.name, u.cmd),
                None => format!("{f}\n  -> none\n"),
            })
            .collect();
        let _ = std::fs::write(&args[2], rep);
        return Ok(());
    }
    // headless test (GF_SCRIPT): no real input, invisible windows, desktop icons untouched
    let script = dev::env("GF_SCRIPT").map(PathBuf::from);
    if script.is_some() {
        plat::set_virtual_cursor();
        dev::mark_testing_build();
    } else if !guard::mark_running() {
        // a guard of a killed older run leaves the folders to us; a live instance already owns this desktop
        return Ok(());
    }
    plat::set_offscreen(match dev::env("GF_OFFSCREEN").as_deref() {
        Some("1") => true,
        Some("0") => false,
        _ => script.is_some(),
    });
    win::com_init();
    slint::platform::set_platform(Box::new(plat::GfPlatform::new())).expect("platform");
    // any crash: give the user their desktop icons back
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| {
        desk::restore_folders(&HashMap::new());
        hook(i);
    }));
    let desktop = win::desktop_dir();
    *g().set.borrow_mut() = model::load_settings();
    g().dark.set(win::system_dark());
    {
        let s = g().set.borrow();
        plat::set_snap(s.snap);
        plat::set_tile_named(s.tnames);
        model::set_header(s.names || s.dots);
    }
    let hint = Hint::new()?;
    plat::set_kind(hint.window(), plat::Kind::Hint);
    if let Some(h) = plat::hwnd_of(hint.window()) {
        win::clear(h);
    }
    hint.set_dark(g().dark.get());
    *g().hint.borrow_mut() = Some(hint);
    let ask = Ask::new()?;
    if let Some(h) = plat::hwnd_of(ask.window()) {
        win::clear(h);
    }
    ask.set_dark(g().dark.get());
    {
        let w = ask.as_weak();
        plat::set_on_deactivate(ask.window(), move || {
            if let Some(a) = w.upgrade() {
                a.invoke_done(false, "".into()); // click away = cancel
            }
        });
    }
    *g().ask.borrow_mut() = Some(ask);
    let fly = Fly::new()?;
    plat::set_kind(fly.window(), plat::Kind::Hint); // topmost, click-through, never focused
    if let Some(h) = plat::hwnd_of(fly.window()) {
        win::clear(h);
    }
    *g().fly.borrow_mut() = Some(fly);

    let first = make_panel()?;
    g().panels.borrow_mut().push(first);

    // v0.4 left-over (whole icon layer hidden by a killed run) + folder icons parked by a killed run
    let killed: HashMap<PathBuf, POINT> = if script.is_some() {
        HashMap::new()
    } else {
        desk::unhide_icon_layer();
        g().set.borrow().homes.iter().map(|(k, [x, y])| (PathBuf::from(k), POINT { x: *x, y: *y })).collect()
    };
    desk::restore_folders(&killed);

    icons::on_ready(icons_ready);
    let native = make_tiles(&desktop, &killed)?;
    prefetch_icons();
    // tiles stand where the folders were -> hide the folder icons (dev: GF_KEEP_ICONS=1 keeps them)
    hide::start(&native);
    // folders made / deleted / renamed / changed on the desktop while running: tiles follow
    start_watcher(desktop.clone());
    // taskkill / Task Manager "End task" (WM_CLOSE to our windows), log off / shut down: folders back, then quit
    plat::set_on_quit(quit_app);
    if script.is_none() && !plat::offscreen() {
        *g().tray.borrow_mut() = win::Tray::new(tray_menu);
    }

    // pinned folders: open on the desktop again, where they were left
    let pins: Vec<(PathBuf, [i32; 2])> =
        g().tiles.borrow().iter().filter_map(|(d, _)| model::load_cfg(d).pin.map(|p| (d.clone(), p))).collect();
    for (dir, [x, y]) in pins {
        let (p, a) = make_panel()?;
        widgets_ui::pin_open(&p, &a, &dir, x, y);
        g().panels.borrow_mut().push((p, a));
    }
    widgets_ui::init();
    sidebar_ui::init();

    // Dev helper: glass-folders.exe --open GAMES
    let args: Vec<String> = std::env::args().collect();
    if let Some(name) = args.iter().position(|a| a == "--open").and_then(|i| args.get(i + 1)) {
        let d = desktop.join(name);
        slint::Timer::single_shot(Duration::from_millis(150), move || {
            if let Some((p, a)) = main_panel() {
                open_folder(&p, &a, &d);
            }
        });
    }

    if let Some(path) = script.as_deref() {
        script::start(path, desktop.clone());
    }

    let r = slint::run_event_loop();
    give_back_icons();
    *g().tray.borrow_mut() = None;
    if let Some(code) = script::exit_code() {
        std::process::exit(code);
    }
    r
}

/// Background: icons of every folder at panel size, so the first open is instant too.
fn prefetch_icons() {
    let Some((p, _)) = main_panel() else { return };
    let ipx = px(48.0, icon_scale(p.window()));
    for (d, _) in g().tiles.borrow().iter() {
        let f = model::scan(d);
        icons::want(f.groups.iter().flat_map(|g| g.items.iter().cloned()), ipx, false);
    }
}

/// New folder window (hidden) with all its callbacks.
fn make_panel() -> Result<(Panel, Shared), slint::PlatformError> {
    let app: Shared = Rc::new(RefCell::new(App::default()));
    let dark = g().dark.get();
    let panel = Panel::new()?;
    if let Some(h) = plat::hwnd_of(panel.window()) {
        win::glass(h, dark);
    }
    plat::set_zoom(panel.window(), g().set.borrow().zoom());
    {
        let (a, p) = (app.clone(), panel.as_weak());
        let stay = dev::flag("GF_STAY"); // dev: keep panel open on focus loss
        plat::set_on_deactivate(panel.window(), move || {
            if let Some(p) = p.upgrade() {
                widgets_ui::on_panel_deactivate(&p, &a, stay);
            }
        });
    }
    {
        // pinned window moved by its header: remember the spot
        let a = app.clone();
        plat::set_on_moved(panel.window(), move |r| {
            let st = a.borrow();
            let (true, Some(f)) = (st.pinned, st.folder.as_ref()) else { return };
            let mut cfg = model::load_cfg(&f.dir);
            cfg.pin = Some([r.left, r.top]);
            let _ = model::save_cfg(&f.dir, &cfg);
        });
    }
    panel.set_dark(dark);
    push_settings(&panel, &g().set.borrow());
    let pal: Vec<slint::Color> = model::PAL.iter().map(|h| model::color(h)).collect();
    panel.set_pal(ModelRc::new(VecModel::from(pal)));

    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_launch(move |id| {
            hide_hint();
            let path = a.borrow().ids.get(id as usize).cloned();
            let root = a.borrow().folder.as_ref().map(|f| f.dir.clone());
            if let Some(path) = path {
                win::open(&path);
                if let Some(root) = root {
                    model::bump_use(&root, &path);
                    refresh_tile(&root);
                }
            }
            if a.borrow().pinned {
                return;
            }
            if let Some(p) = p.upgrade() {
                close(&p, &a);
            }
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_item_menu(move |id| {
            let path = a.borrow().ids.get(id as usize).cloned();
            let root = a.borrow().folder.as_ref().map(|f| f.dir.clone());
            let (Some(path), Some(root)) = (path, root) else { return };
            let o = Owner::Panel(p.clone(), a.clone(), id);
            // deferred: the menu runs its own message loop, not inside the slot's event handler
            slint::Timer::single_shot(Duration::ZERO, move || item_menu(o, path, root));
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_open_group(move |idx| {
            // deferred: the clicked slot belongs to the model that render() updates
            let (a, p) = (a.clone(), p.clone());
            slint::Timer::single_shot(Duration::ZERO, move || {
                let Some(p) = p.upgrade() else { return };
                {
                    let mut st = a.borrow_mut();
                    let i = idx as usize;
                    st.unfolded = if st.unfolded == Some(i) { None } else { Some(i) };
                }
                render(&p, &a);
                fit_panel(&p);
            });
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_pick_color(move |idx, c| {
            if let Some(p) = p.upgrade() {
                set_color(&p, &a, idx, Some(model::hex(c)));
            }
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_clear_color(move |idx| {
            if let Some(p) = p.upgrade() {
                set_color(&p, &a, idx, None);
            }
        });
    }
    {
        let p = panel.as_weak();
        panel.on_drag_start(move || {
            if let Some(p) = p.upgrade() {
                plat::start_move(p.window());
            }
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_set_opt(move |key, v| {
            if key.as_str() == "plates" {
                if let Some(p) = p.upgrade() {
                    set_plates(&p, &a, v);
                }
            } else {
                set_opt(key.as_str(), v);
            }
        });
    }
    {
        let p = panel.as_weak();
        panel.on_page_changed(move |pg| {
            if let Some(p) = p.upgrade() {
                on_page_changed(&p, pg);
            }
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_close_panel(move || {
            if let Some(p) = p.upgrade() {
                if a.borrow().pinned {
                    set_pin(&p, &a, false); // X on a pinned folder: unpin + fold back into its tile
                }
                close(&p, &a);
            }
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_toggle_pin(move || {
            if let Some(p) = p.upgrade() {
                let on = !a.borrow().pinned;
                set_pin(&p, &a, on);
            }
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_hover(move |id, x, y, w, h| {
            // names under icons shown already: no hint
            let name = if id < 0 || g().set.borrow().labels { None } else { a.borrow().ids.get(id as usize).map(|f| model::name_of(f)) };
            if let Some(p) = p.upgrade() {
                hint_at(p.window(), name, x, y, w, h);
            }
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_item_drag(move |id, x, y, inside| {
            if let Some(p) = p.upgrade() {
                // outside the window: another folder / the desktop, icon follows the cursor
                let (root, path) = {
                    let st = a.borrow();
                    (st.folder.as_ref().map(|f| f.dir.clone()), st.ids.get(id as usize).cloned())
                };
                let out = if inside { None } else { root.as_deref().and_then(outside_target) };
                set_hot(match &out {
                    Some(Out::Folder(d)) => Some(d.as_path()),
                    _ => None,
                });
                let icon = path.filter(|_| !inside).map(|f| icons::get(&f, px(48.0, icon_scale(p.window()))).unwrap_or_default());
                fly_at(icon);
                a.borrow_mut().out = out;
                item_drag(&mut a.borrow_mut(), id, x, y, inside);
                show_preview(&p, &a.borrow(), true);
            }
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_item_drop(move |id, _, _, _| {
            // defer: rebuilding the groups model inside the slot's own event handler is unsafe
            let (a, p) = (a.clone(), p.clone());
            slint::Timer::single_shot(Duration::ZERO, move || {
                if let Some(p) = p.upgrade() {
                    set_hot(None);
                    let out = a.borrow_mut().out.take();
                    if let Some(out) = out {
                        reset_preview(&mut a.borrow_mut());
                        show_preview(&p, &a.borrow(), false);
                        p.set_land_on(false);
                        drop_out(&p, &a, id, out);
                        return;
                    }
                    fly_at(None);
                    let to = drop_item(&p, &a, id);
                    land(&p, &a, to);
                }
            });
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_group_drag(move |idx, x, y, mode| {
            if let Some(p) = p.upgrade() {
                let (pad, top) = widgets_ui::panel_offsets(&p);
                let (x, y) = if mode == 1 {
                    // bottom-left corner resize: the window itself slides left/right, so read the
                    // pointer in screen coords (window-relative x would shift as the window moves)
                    plat::cursor_screen_logical(p.window()).unwrap_or((x, y))
                } else {
                    plat::cursor_logical(p.window()).map_or((x, y), |(cx, cy)| (cx - pad, cy - top))
                };
                if mode == 1 {
                    let mut st = a.borrow_mut();
                    if st.grip_rect.is_none() {
                        st.grip_rect = plat::rect_of(p.window()).map(|r| (r.right, r.top));
                        p.set_grow_anim(false);
                    }
                }
                group_drag(&mut a.borrow_mut(), idx as usize, x, y, mode);
                show_preview(&p, &a.borrow(), true);
                if mode == 1 {
                    let anchor = a.borrow().grip_rect;
                    if let Some((right, top)) = anchor {
                        // keep the window's right edge where it was: the box's left edge (and the
                        // corner grip) follow the pointer; growing left / down, shrinking right / up
                        let (w, h) = panel_size(&p);
                        let s = p.window().scale_factor();
                        let left = (right - w).max(win::work_area().left + (8.0 * s) as i32);
                        p.window().set_size(PhysicalSize::new(w as u32, h as u32));
                        p.window().set_position(PhysicalPosition::new(left, top));
                    }
                }
            }
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_group_drop(move |idx, _, _, mode| {
            let (a, p) = (a.clone(), p.clone());
            slint::Timer::single_shot(Duration::ZERO, move || {
                if let Some(p) = p.upgrade() {
                    drop_group(&p, &a, idx as usize, mode != 0);
                    if mode != 0 {
                        p.set_grow_anim(true);
                    }
                }
            });
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_drag_cancel(move || {
            if let Some(p) = p.upgrade() {
                set_hot(None);
                fly_at(None);
                a.borrow_mut().out = None;
                let resizing = a.borrow().resizing;
                reset_preview(&mut a.borrow_mut());
                if resizing {
                    p.set_grow_anim(true);
                }
                show_preview(&p, &a.borrow(), false);
                // a shortcut was let go outside: back to its slot
                let back = if p.get_land_on() { a.borrow().ids.get(p.get_land_id().max(0) as usize).cloned() } else { None };
                land(&p, &a, back);
            }
        });
    }
    {
        let (a, p) = (app.clone(), panel.as_weak());
        panel.on_rename_group(move |old, new| {
            let (a, p) = (a.clone(), p.clone());
            slint::Timer::single_shot(Duration::ZERO, move || {
                if let Some(p) = p.upgrade() {
                    rename_group(&p, &a, &old, &new);
                }
            });
        });
    }
    panel.on_quit(quit_app);
    widgets_ui::wire_panel_v12(&panel, &app);
    enable_panel_drop(&panel, &app);
    Ok((panel, app))
}

/// Pin / unpin the folder shown in this window. Pinned: window stays on the desktop, tile hides.
fn set_pin(panel: &Panel, app: &Shared, on: bool) {
    widgets_ui::apply_panel_chrome(panel, app, model::ChromeEvent::TogglePin(on));
    let dir = {
        let mut st = app.borrow_mut();
        let Some(dir) = st.folder.as_ref().map(|f| f.dir.clone()) else { return };
        st.pinned = on;
        dir
    };
    panel.set_pinned(on);
    plat::set_pinned(panel.window(), on);
    let mut cfg = model::load_cfg(&dir);
    cfg.pin = if on { plat::rect_of(panel.window()).map(|r| [r.left, r.top]) } else { None };
    if let Err(e) = model::save_cfg(&dir, &cfg) {
        eprintln!("glass-folders: save config in {}: {e}", dir.display());
    }
    show_tile(&dir, !on);
    // this window stays on the desktop: tiles open folders in a fresh one from now on
    let is_main = g().panels.borrow().first().is_some_and(|(_, a)| Rc::ptr_eq(a, app));
    if on && is_main {
        match make_panel() {
            Ok(n) => g().panels.borrow_mut().insert(0, n),
            Err(e) => eprintln!("glass-folders: new panel: {e}"),
        }
    }
}

fn show_tile(dir: &Path, on: bool) {
    let tiles = g().tiles.borrow();
    if let Some((_, t)) = tiles.iter().find(|(d, _)| d == dir) {
        let _ = if on { t.show() } else { t.hide() };
    }
}

/// Scale to fetch icons at. Large icon size: no bigger than plain DPI — above 48 px the shell
/// draws low-res icons inside a square frame; a slight upscale looks better.
fn icon_scale(win: &slint::Window) -> f32 {
    win.scale_factor() / g().set.borrow().zoom().max(1.0)
}

/// Panel window size (physical px) = same formula as Panel width/height in app.slint.
/// The settings page is capped to its monitor's work area (minus the 8px fit margin); taller content
/// scrolls inside the panel (Panel.settings-max-h).
pub(crate) fn panel_size(panel: &Panel) -> (i32, i32) {
    let s = panel.window().scale_factor();
    let (pad, top) = widgets_ui::panel_offsets(panel);
    let w = ((panel.get_grid_w() + 2.0 * pad).max(panel.get_min_w()) * s).round() as i32;
    let h_log = if panel.get_page() == 1 {
        let full = (panel.get_grid_h() + top + pad).max(panel.get_settings_h());
        let pos = panel.window().position();
        let full_px = (full * s).round() as i32;
        let wa = win::work_area_for_rect(RECT { left: pos.x, top: pos.y, right: pos.x + w, bottom: pos.y + full_px });
        let m = (8.0 * s) as i32;
        let max_log = (((wa.bottom - wa.top) - 2 * m).max(1) as f32 / s).floor().max(top + pad);
        panel.set_settings_max_h(max_log);
        full.min(max_log)
    } else {
        panel.get_grid_h() + top + pad
    };
    let h = (h_log * s).round() as i32;
    (w, h)
}

fn on_page_changed(panel: &Panel, page: i32) {
    if page == 1 {
        panel.set_chrome_open(true);
        panel.set_autostart(shell::autostart_enabled());
        fit_panel(panel);
    }
}

pub(crate) fn set_panel_page(panel: &Panel, page: i32) {
    panel.set_page(page);
    on_page_changed(panel, page);
}

// ---------- name hint ----------

/// Pointer rests on a shortcut (window coords x, y, w, h of it): its name shows under it after a moment.
/// None = pointer left: hide now. Moving between shortcuts while shown: follows at once.
fn hint_at(win: &slint::Window, text: Option<String>, x: f32, y: f32, w: f32, h: f32) {
    g().hint_timer.borrow_mut().take();
    let Some(text) = text.filter(|t| !t.is_empty()) else {
        hide_hint();
        return;
    };
    let Some(r) = plat::rect_of(win) else { return };
    // panel still growing out of its tile: content corner is not the window corner
    let o = POINT { x: r.left, y: r.top };
    let s = win.scale_factor();
    let item = RECT {
        left: o.x + px(x, s),
        top: o.y + px(y, s),
        right: o.x + px(x + w, s),
        bottom: o.y + px(y + h, s),
    };
    let show = move || {
        let hint = g().hint.borrow();
        let Some(hint) = hint.as_ref() else { return };
        hint.set_text(text.clone().into());
        let hs = hint.window().scale_factor();
        let (pw, ph) = (px(hint.get_pw(), hs), px(28.0, hs));
        let wa = win::work_area();
        let gap = px(4.0, hs);
        let cx = (item.left + item.right) / 2;
        let x = (cx - pw / 2).clamp(wa.left, (wa.right - pw).max(wa.left));
        let mut y = item.bottom + gap;
        if y + ph > wa.bottom {
            y = item.top - gap - ph; // no room below: above
        }
        hint.window().set_size(PhysicalSize::new(pw as u32, ph as u32));
        hint.window().set_position(PhysicalPosition::new(x, y));
        let _ = hint.show();
        g().hint_on.set(true);
    };
    if g().hint_on.get() {
        show();
    } else {
        let t = slint::Timer::default();
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(HINT_MS), show);
        *g().hint_timer.borrow_mut() = Some(t);
    }
}

fn hide_hint() {
    g().hint_timer.borrow_mut().take();
    if g().hint_on.replace(false) {
        if let Some(h) = g().hint.borrow().as_ref() {
            let _ = h.hide();
        }
    }
}

// ---------- shortcut dragged out of its folder window ----------

/// Where a shortcut dragged outside its window goes on release.
#[derive(Clone, PartialEq, Debug)]
enum Out {
    /// another folder (its tile or its pinned window): into that folder's loose items
    Folder(PathBuf),
    /// free desktop: file moves to the Desktop, icon at this screen point
    Desktop(POINT),
}

fn in_rect(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

/// Drop target under the cursor for a shortcut from folder `root`. Own tile / other apps' windows = none.
fn outside_target(root: &Path) -> Option<Out> {
    let c = plat::cursor_pos();
    for (d, t) in g().tiles.borrow().iter() {
        if plat::is_shown(t.window()) && plat::rect_of(t.window()).is_some_and(|r| in_rect(&r, c)) {
            return (d != root).then(|| Out::Folder(d.clone()));
        }
    }
    for (p, a) in all_panels() {
        let dir = a.borrow().folder.as_ref().map(|f| f.dir.clone());
        let Some(dir) = dir else { continue };
        if plat::is_shown(p.window()) && plat::rect_of(p.window()).is_some_and(|r| in_rect(&r, c)) {
            return (dir != root).then_some(Out::Folder(dir));
        }
    }
    plat::desktop_at(c).then_some(Out::Desktop(c))
}

/// Tile under a dragged shortcut lights up (None = none lit).
fn set_hot(dir: Option<&Path>) {
    for (d, t) in g().tiles.borrow().iter() {
        t.set_drop_hot(dir == Some(d.as_path()));
    }
}

/// Icon that follows the cursor outside the folder window (None = hide).
fn fly_at(icon: Option<Image>) {
    let fly = g().fly.borrow();
    let Some(fly) = fly.as_ref() else { return };
    let Some(icon) = icon else {
        g().fly_anim.borrow_mut().take();
        let _ = fly.hide();
        return;
    };
    let s = fly.window().scale_factor();
    let c = plat::cursor_pos();
    let half = px(28.0, s);
    fly.set_pic(icon);
    fly.set_fade(1.0);
    fly.window().set_size(PhysicalSize::new((half * 2) as u32, (half * 2) as u32));
    fly.window().set_position(PhysicalPosition::new(c.x - half, c.y - half));
    if !plat::is_shown(fly.window()) {
        let _ = fly.show();
    }
}

/// Flying icon glides into a tile and fades (drop onto another folder).
fn fly_into(to: RECT) {
    const MS: f32 = 170.0;
    let fly = g().fly.borrow();
    let Some(fly) = fly.as_ref() else { return };
    let Some(from) = plat::rect_of(fly.window()) else { return };
    let (fx, fy) = (from.left as f32, from.top as f32);
    let half = (from.right - from.left) as f32 / 2.0;
    let (tx, ty) = ((to.left + to.right) as f32 / 2.0 - half, (to.top + to.bottom) as f32 / 2.0 - half);
    let start = std::time::Instant::now();
    let t = slint::Timer::default();
    t.start(slint::TimerMode::Repeated, plat::FRAME, move || {
        let k = (start.elapsed().as_secs_f32() * 1000.0 / MS).min(1.0);
        let e = 1.0 - (1.0 - k).powi(3);
        let fly = g().fly.borrow();
        let Some(fly) = fly.as_ref() else { return };
        fly.window().set_position(PhysicalPosition::new((fx + (tx - fx) * e) as i32, (fy + (ty - fy) * e) as i32));
        fly.set_fade(1.0 - e * 0.85);
        if k >= 1.0 {
            let _ = fly.hide();
            if let Some(t) = g().fly_anim.borrow_mut().take() {
                slint::Timer::single_shot(Duration::ZERO, move || drop(t));
            }
        }
    });
    *g().fly_anim.borrow_mut() = Some(t);
}

/// Released outside the window over a target: move the file there. Source folder forgets it
/// (order, emptied group); its launch count goes along to the other folder.
fn drop_out(panel: &Panel, app: &Shared, id: i32, out: Out) {
    let (root, src, sg_dir, sname) = {
        let st = app.borrow();
        let (Some(f), Some(src), Some(&sg)) = (st.folder.as_ref(), st.ids.get(id as usize), st.id_group.get(id as usize)) else { return };
        (f.dir.clone(), src.clone(), f.groups[sg].dir.clone(), f.groups[sg].name.clone())
    };
    let dst = match &out {
        Out::Folder(d) => d.clone(),
        Out::Desktop(_) => win::desktop_dir(),
    };
    let moved = match model::move_into(&src, &dst) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("glass-folders: move {} -> {}: {e}", src.display(), dst.display());
            fly_at(None);
            return;
        }
    };
    let name = model::file_name(&src).unwrap_or_default();
    let mut cfg = model::load_cfg(&root);
    let uses = cfg.uses.remove(&name);
    if let Some(gc) = cfg.groups.get_mut(&sname) {
        gc.items.retain(|n| *n != name);
    }
    if sg_dir != root && model::remove_if_empty(&sg_dir) {
        cfg.forget_group(&sname);
    }
    let _ = model::save_cfg(&root, &cfg);
    if let (Out::Folder(d), Some(n)) = (&out, uses) {
        let mut c = model::load_cfg(d);
        *c.uses.entry(model::file_name(&moved).unwrap_or_default()).or_insert(0) += n;
        let _ = model::save_cfg(d, &c);
    }
    rescan(panel, app, &root);
    match out {
        Out::Folder(d) => {
            refresh_tile(&d);
            // the other folder may be open (pinned): show it there too
            for (p, a) in all_panels() {
                if a.borrow().folder.as_ref().is_some_and(|f| f.dir == d) {
                    rescan(&p, &a, &d);
                }
            }
            let tile = g().tiles.borrow().iter().find(|(x, _)| *x == d).and_then(|(_, t)| plat::is_shown(t.window()).then(|| plat::rect_of(t.window())).flatten());
            match tile {
                Some(r) => fly_into(r),
                None => fly_at(None),
            }
        }
        Out::Desktop(pt) => {
            fly_at(None);
            // Explorer sees the new file a bit later: put its icon where it was dropped once it shows up
            let s = panel.window().scale_factor();
            let at = POINT { x: pt.x - px(38.0, s), y: pt.y - px(24.0, s) };
            let tries = Rc::new(Cell::new(0));
            let t = slint::Timer::default();
            let tm = Rc::new(RefCell::new(None::<slint::Timer>));
            let tm2 = tm.clone();
            t.start(slint::TimerMode::Repeated, Duration::from_millis(120), move || {
                tries.set(tries.get() + 1);
                if desk::place_icon(&moved, at) || tries.get() > 20 {
                    if let Some(t) = tm2.borrow_mut().take() {
                        slint::Timer::single_shot(Duration::ZERO, move || drop(t));
                    }
                }
            });
            *tm.borrow_mut() = Some(t);
        }
    }
}

// ---------- shortcut menu (right click in a folder window or on a tile) ----------

/// Where the menu was opened: folder window (slot id) or desktop tile (folder, icon index).
#[derive(Clone)]
enum Owner {
    Panel(slint::Weak<Panel>, Shared, i32),
    Tile(PathBuf, i32),
}

impl Owner {
    fn hwnd(&self) -> Option<windows::Win32::Foundation::HWND> {
        match self {
            Owner::Panel(p, ..) => p.upgrade().and_then(|p| plat::hwnd_of(p.window())),
            Owner::Tile(d, _) => g().tiles.borrow().iter().find(|(x, _)| x == d).and_then(|(_, t)| plat::hwnd_of(t.window())),
        }
    }
    /// folder contents changed: panel re-reads it (and its tile), tile alone re-reads otherwise
    fn refresh(&self, root: &Path) {
        match self {
            Owner::Panel(p, a, _) => {
                if let Some(p) = p.upgrade() {
                    rescan(&p, a, root);
                }
            }
            Owner::Tile(..) => refresh_tile(root),
        }
    }
    /// menu / dialog over: folder window takes focus back (so a click away closes it again)
    fn done(&self) {
        g().modal.set(false);
        if let Owner::Panel(p, a, _) = self {
            if let Some(p) = p.upgrade() {
                let open = { let st = a.borrow(); !st.closing && st.folder.is_some() };
                if open {
                    plat::activate(p.window());
                }
            }
        }
    }
}

fn item_menu(o: Owner, path: PathBuf, root: PathBuf) {
    hide_hint();
    let Some(hwnd) = o.hwnd() else { return };
    let en = g().set.borrow().en();
    let t = |fa: &str, e: &str| if en { e.to_string() } else { fa.to_string() };
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let un = shell::uninstaller(&path);
    let un_text = match &un {
        Some(u) if en => format!("Uninstall {}…", u.name),
        Some(u) => format!("حذف برنامه {}…", u.name),
        None => t("حذف برنامه…", "Uninstall program…"),
    };
    let pin_now = sidebar::is_pinned(&g().set.borrow().sidebar_pins, &path);
    let pin_text = if pin_now {
        t("حذف از نوار کناری", "Remove from sidebar")
    } else {
        t("پین به نوار کناری", "Pin to sidebar")
    };
    let items = vec![
        (1, t("باز کردن", "Open"), true),
        (2, t("تغییر نام", "Rename"), true),
        (3, t("تغییر آیکون…", "Change icon…"), ext == "lnk" || ext == "url"),
        (0, String::new(), true),
        (6, pin_text, true),
        (4, t("حذف میان‌بر", "Delete shortcut"), true),
        (5, un_text, true),
    ];
    g().modal.set(true);
    let id = plat::take_menu_pick().unwrap_or_else(|| win::popup_menu(hwnd, &items, g().dark.get()));
    let key = model::file_name(&path).unwrap_or_default();
    match id {
        1 => {
            o.done();
            match &o {
                Owner::Panel(p, _, id) => {
                    if let Some(p) = p.upgrade() {
                        p.invoke_launch(*id);
                    }
                }
                Owner::Tile(d, i) => {
                    if let Some((_, t)) = g().tiles.borrow().iter().find(|(x, _)| x == d) {
                        t.invoke_launch(*i);
                    }
                }
            }
            return;
        }
        2 => return ask_rename(o, path, root), // box closes -> done
        3 => {
            if shell::pick_icon(hwnd, &path) {
                o.refresh(&root);
            }
        }
        6 => {
            sidebar_ui::toggle_shortcut_pin(&path);
            o.refresh(&root);
        }
        4 => {
            if shell::recycle(&path) {
                model::rekey_item(&root, &key, None);
                o.refresh(&root);
            }
        }
        5 => match un {
            Some(u) => {
                let (title, text) = if en {
                    ("Uninstall program".to_string(), format!("Uninstall {}?\nIts own uninstaller will start.", u.name))
                } else {
                    (
                        "حذف برنامه".to_string(),
                        format!("برنامهٔ {} حذف شود؟\nحذف‌کنندهٔ خود آن اجرا می‌شود.", u.name),
                    )
                };
                if shell::confirm(hwnd, &title, &text) {
                    shell::run_uninstall(&u);
                }
            }
            None => shell::open_apps_settings(), // not found in the registry: Windows' own app list
        },
        _ => {}
    }
    o.done();
}

/// Rename box at the cursor; Enter renames the file (extension kept), Esc / click away cancels.
fn ask_rename(o: Owner, path: PathBuf, root: PathBuf) {
    let ask = g().ask.borrow();
    let Some(ask) = ask.as_ref() else { return o.done() };
    ask.set_dark(g().dark.get());
    ask.set_text(model::name_of(&path).into());
    let s = ask.window().scale_factor();
    let (w, h) = (px(280.0, s), px(44.0, s));
    let c = plat::cursor_pos();
    let wa = win::work_area();
    let x = (c.x - w / 2).clamp(wa.left, (wa.right - w).max(wa.left));
    let y = (c.y + px(12.0, s)).clamp(wa.top, (wa.bottom - h).max(wa.top));
    ask.window().set_position(PhysicalPosition::new(x, y));
    let open = Rc::new(Cell::new(true));
    ask.on_done(move |ok, typed| {
        if !open.replace(false) {
            return; // Enter, then focus loss: once
        }
        let (o, path, root) = (o.clone(), path.clone(), root.clone());
        // deferred: hiding the window from inside its own key handler
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(a) = g().ask.borrow().as_ref() {
                let _ = a.hide();
            }
            if ok {
                let old = model::file_name(&path).unwrap_or_default();
                if let Some(np) = shell::rename(&path, &typed).filter(|np| *np != path) {
                    model::rekey_item(&root, &old, model::file_name(&np).as_deref());
                    o.refresh(&root);
                }
            }
            o.done();
        });
    });
    let _ = ask.show();
    plat::activate(ask.window());
    ask.invoke_start();
}


/// Folder icons back to their spots; nothing left to restore next start.
fn give_back_icons() {
    desk::restore_folders(&HashMap::new());
    let mut s = g().set.borrow_mut();
    if !s.homes.is_empty() {
        s.homes.clear();
        model::save_settings(&s);
    }
}

fn quit_app() {
    give_back_icons();
    if let Some(tray) = g().tray.borrow().as_ref() {
        tray.remove_icon();
    }
    let _ = slint::quit_event_loop();
}

fn tray_menu(hwnd: windows::Win32::Foundation::HWND) {
    let en = g().set.borrow().en();
    let auto = shell::autostart_enabled();
    let items = win::tray_menu_items(en, auto);
    match win::popup_menu_checked(hwnd, &items, g().dark.get()) {
        1 => set_opt("autostart", if auto { 0 } else { 1 }),
        2 => sync_desktop(&win::desktop_dir()),
        3 => quit_app(),
        _ => {}
    }
}

fn push_settings(panel: &Panel, set: &model::Settings) {
    panel.set_labels(set.labels);
    panel.set_names(set.names);
    panel.set_dots(set.dots);
    panel.set_glass(set.glass);
    panel.set_gravity(set.gravity);
    panel.set_snap(set.snap);
    panel.set_ptitle(set.ptitle);
    panel.set_tnames(set.tnames);
    panel.set_autostart(shell::autostart_enabled());
    panel.set_isize(set.isize);
    panel.set_en(set.en());
    panel.set_note_toolbar(set.note_toolbar);
    panel.set_sidebar_pos(set.sidebar_pos.clamp(0, 2));
    panel.set_sidebar_floating(set.sidebar_floating);
    panel.set_sidebar_icons(set.sidebar_icons);
}

/// One setting changed in the settings page (any folder window): applies to all windows + tiles.
pub(crate) fn set_opt(key: &str, v: i32) {
    if key == "plates" {
        for (p, a) in all_panels() {
            set_plates(&p, &a, v);
        }
        return;
    }
    if key == "autostart" {
        let _ = shell::set_autostart(v != 0);
        let on = shell::autostart_enabled();
        for (p, _) in all_panels() {
            p.set_autostart(on);
        }
        return;
    }
    let gl = g();
    let (relayout, snap_now, retile, rezoom) = {
        let mut s = gl.set.borrow_mut();
        let on = v != 0;
        let (mut relayout, mut snap_now, mut retile, mut rezoom) = (false, false, false, false);
        match key {
            "labels" => s.labels = on,
            "names" => (s.names, relayout) = (on, true),
            "dots" => (s.dots, relayout) = (on, true),
            "ptitle" => s.ptitle = on,
            "tnames" => (s.tnames, retile) = (on, true),
            "gravity" => (s.gravity, relayout) = (v.clamp(0, 2), true),
            "glass" => s.glass = v.clamp(0, 2),
            "snap" => (s.snap, snap_now) = (on, on),
            "isize" => (s.isize, rezoom) = (v.clamp(0, 2), v.clamp(0, 2) != s.isize),
            "lang" => s.lang = v.clamp(0, 1),
            "note_toolbar" => s.note_toolbar = on,
            "sidebar_pos" => s.sidebar_pos = v.clamp(0, 2),
            "sidebar_floating" => s.sidebar_floating = on,
            "sidebar_icons" => s.sidebar_icons = on,
            _ => return,
        }
        model::save_settings(&s);
        plat::set_snap(s.snap);
        model::set_header(s.names || s.dots);
        (relayout, snap_now, retile, rezoom)
    };
    let s = gl.set.borrow().clone();
    let panels = all_panels();
    for (p, _) in &panels {
        push_settings(p, &s);
    }
    widgets_ui::on_settings_changed(&s);
    sidebar_ui::on_settings_changed(&s);
    for (_, t) in gl.tiles.borrow().iter() {
        reblur(t, gl.dark.get(), s.glass);
    }
    if retile {
        // same cells, new cell shape: tile grows / shrinks by the name strip
        for (d, t) in gl.tiles.borrow().iter() {
            let Some(r) = plat::rect_of(t.window()) else { continue };
            let sc = t.window().scale_factor();
            plat::set_tile_named(!s.tnames); // measure the old way
            let (c, rows) = plat::tile_cells(r.right - r.left, r.bottom - r.top, sc);
            plat::set_tile_named(s.tnames);
            let (w, h) = plat::tile_size(c, rows, sc);
            t.set_named(s.tnames);
            let to = plat::settle_tile(RECT { left: r.left, top: r.top, right: r.left + w, bottom: r.top + h }, sc, s.snap);
            t.window().set_position(PhysicalPosition::new(to.left, to.top));
            t.window().set_size(PhysicalSize::new((to.right - to.left) as u32, (to.bottom - to.top) as u32));
            let mut cfg = model::load_cfg(d);
            cfg.tile = Some([to.left, to.top, to.right - to.left, to.bottom - to.top]);
            let _ = model::save_cfg(d, &cfg);
        }
    }
    if snap_now {
        // grid switched on: every tile onto the grid now (and back inside the work area)
        for (d, t) in gl.tiles.borrow().iter() {
            let Some(r) = plat::rect_of(t.window()) else { continue };
            let to = plat::settle_tile(r, t.window().scale_factor(), true);
            t.window().set_position(PhysicalPosition::new(to.left, to.top));
            let mut cfg = model::load_cfg(d);
            cfg.tile = Some([to.left, to.top, to.right - to.left, to.bottom - to.top]);
            let _ = model::save_cfg(d, &cfg);
        }
    }
    if rezoom {
        // icon size = zoom: tiles keep their cells (grow / shrink with them), panels re-render
        let z = s.zoom();
        let dirs: Vec<PathBuf> = {
            let tiles = gl.tiles.borrow();
            for (d, t) in tiles.iter() {
                let Some(r) = plat::rect_of(t.window()) else { continue };
                let (c, rows) = plat::tile_cells(r.right - r.left, r.bottom - r.top, t.window().scale_factor());
                plat::set_zoom(t.window(), z);
                let (w, h) = plat::tile_size(c, rows, t.window().scale_factor());
                let to = plat::settle_tile(RECT { left: r.left, top: r.top, right: r.left + w, bottom: r.top + h }, t.window().scale_factor(), g().set.borrow().snap);
                t.window().set_position(PhysicalPosition::new(to.left, to.top));
                t.window().set_size(PhysicalSize::new((to.right - to.left) as u32, (to.bottom - to.top) as u32));
                let mut cfg = model::load_cfg(d);
                cfg.tile = Some([to.left, to.top, to.right - to.left, to.bottom - to.top]);
                let _ = model::save_cfg(d, &cfg);
            }
            tiles.iter().map(|(d, _)| d.clone()).collect()
        };
        // only the new pixel sizes stay cached; the rest loads in the background
        let mut sizes = Vec::new();
        if let Some((p, _)) = main_panel() {
            sizes.push(px(48.0, icon_scale(p.window())));
        }
        if let Some((_, t)) = g().tiles.borrow().first() {
            sizes.push(px(36.0, icon_scale(t.window())));
        }
        icons::keep_sizes(&sizes);
        for d in dirs {
            refresh_tile(&d); // icons at the new pixel size
        }
        prefetch_icons();
        for (p, a) in &panels {
            plat::set_zoom(p.window(), z);
            if a.borrow().folder.is_some() {
                render(p, a);
                let (w, h) = panel_size(p);
                p.window().set_size(PhysicalSize::new(w as u32, h as u32));
                fit_panel(p);
            }
        }
    }
    if relayout {
        for (p, a) in &panels {
            if a.borrow().folder.is_some() {
                render(p, a);
            }
        }
    }
}

/// Per-folder setting: number of group plates shown (1..=4), saved in the folder's .glassfolder.json.
fn set_plates(panel: &Panel, app: &Shared, v: i32) {
    let v = v.clamp(1, 4) as u32;
    let Some(root) = app.borrow().folder.as_ref().map(|f| f.dir.clone()) else { return };
    let mut cfg = model::load_cfg(&root);
    cfg.plates = Some(v);
    if let Err(e) = model::save_cfg(&root, &cfg) {
        eprintln!("glass-folders: save config in {}: {e}", root.display());
    }
    {
        let mut st = app.borrow_mut();
        st.unfolded = None;
        if let Some(f) = st.folder.as_mut() {
            f.cfg.plates = Some(v);
        }
    }
    render(panel, app);
    fit_panel(panel);
}

/// Desktop tiles: one per folder on Desktop. Place: saved rect; else where the folder icon stands
/// on the desktop (first run); else a column at the right edge. Never on top of another tile.
/// Returns spots of the desktop icons known so far (Explorer may still be loading at Windows start).
fn make_tiles(desktop: &Path, killed: &HashMap<PathBuf, POINT>) -> Result<HashMap<PathBuf, POINT>, slint::PlatformError> {
    let mut native = desk::icon_positions().unwrap_or_default();
    // killed run: its saved spots win (icon may not be back on the desktop yet)
    for (k, p) in killed {
        native.insert(k.clone(), *p);
    }
    // dev: GF_DUMP_ICONS=file writes where Explorer has each desktop icon
    if let Some(out) = dev::env("GF_DUMP_ICONS") {
        let txt: String = native.iter().map(|(p, pt)| format!("{}\t{}\t{}\n", p.display(), pt.x, pt.y)).collect();
        let _ = std::fs::write(out, txt);
    }
    let folders: Vec<model::Folder> = model::list_folders(desktop).iter().map(|d| model::scan(d)).collect();
    let mut taken: Vec<RECT> = folders
        .iter()
        .filter_map(|f| f.cfg.tile)
        .map(|[x, y, w, h]| RECT { left: x, top: y, right: x + w, bottom: y + h })
        .collect();
    let dev_row = dev::env("GF_TILE_AT")
        .and_then(|v| v.split_once(',').map(|(a, b)| (a.parse::<i32>().unwrap_or(0), b.parse::<i32>().unwrap_or(0))));

    for (i, f) in folders.into_iter().enumerate() {
        add_tile(f, &native, &mut taken, dev_row.map(|(ax, ay)| (ax, ay, i)))?;
    }
    Ok(native)
}

/// One desktop tile for folder `f` (wired, placed, shown unless pinned), pushed to g().tiles.
/// Place: dev row; saved rect; else near the folder icon (`native`) / right column, never over `taken`.
fn add_tile(
    f: model::Folder,
    native: &HashMap<PathBuf, POINT>,
    taken: &mut Vec<RECT>,
    dev_row: Option<(i32, i32, usize)>,
) -> Result<(), slint::PlatformError> {
    let dark = g().dark.get();
    let (glass, named, zoom) = {
        let s = g().set.borrow();
        (s.glass, s.tnames, s.zoom())
    };
    let wa = win::work_area();
    let dir = f.dir.clone();
    let t = Tile::new()?;
    plat::set_kind(t.window(), plat::Kind::Tile);
    plat::set_zoom(t.window(), zoom);
    t.set_dark(dark);
    t.set_name(f.name.clone().into());
    t.set_named(named);
    let (c, on) = model::tint(&f.tint());
    t.set_tint(c);
    t.set_colored(on);
    let items = tile_icons(&t, &f);
    g().tile_items.borrow_mut().insert(dir.clone(), items);
    {
        let d = dir.clone();
        t.on_open(move || {
            hide_hint();
            if let Some((p, a)) = main_panel() {
                open_folder(&p, &a, &d);
            }
        });
    }
    {
        // click on a tile icon: run it right from the desktop, no panel
        let d = dir.clone();
        t.on_launch(move |i| {
            hide_hint();
            let path = g().tile_items.borrow().get(&d).and_then(|v| v.get(i as usize).cloned());
            let Some(path) = path else { return };
            win::open(&path);
            model::bump_use(&d, &path);
            // deferred: icons model is rebuilt, the clicked icon belongs to it
            let d = d.clone();
            slint::Timer::single_shot(Duration::ZERO, move || refresh_tile(&d));
        });
    }
    {
        // pointer rests on a tile icon: its name
        let (d, tw) = (dir.clone(), t.as_weak());
        {
            let d = dir.clone();
            t.on_item_menu(move |i| {
                let path = g().tile_items.borrow().get(&d).and_then(|v| v.get(i as usize).cloned());
                let Some(path) = path else { return };
                let (o, d) = (Owner::Tile(d.clone(), i), d.clone());
                slint::Timer::single_shot(Duration::ZERO, move || item_menu(o, path, d));
            });
        }
        t.on_hover(move |i, x, y, w, h| {
            let name = if i < 0 { None } else { g().tile_items.borrow().get(&d).and_then(|v| v.get(i as usize)).map(|f| model::name_of(f)) };
            if let Some(t) = tw.upgrade() {
                hint_at(t.window(), name, x, y, w, h);
            }
        });
    }
    if let Some(h) = plat::hwnd_of(t.window()) {
        win::glass(h, dark);
    }
    let s = t.window().scale_factor();
    let (side_w, side_h) = plat::snap_size(0, 0, s); // min tile = 2x2 cells
    let (x, y, w, h) = if let Some((ax, ay, i)) = dev_row {
        // dev: GF_TILE_AT=x,y puts tiles in a row from that point (free, not snapped)
        (ax + i as i32 * (side_w + 16), ay, side_w, side_h)
    } else if let Some([sx, sy, sw, sh]) = f.cfg.tile {
        let to = plat::settle_tile(RECT { left: sx, top: sy, right: sx + sw, bottom: sy + sh }, s, g().set.borrow().snap);
        let (x, y, w, h) = (to.left, to.top, to.right - to.left, to.bottom - to.top);
        if [x, y, w, h] != [sx, sy, sw, sh] {
            // healed on load: old cell size, or a spot snapped partly off-screen
            let mut cfg = f.cfg.clone();
            cfg.tile = Some([x, y, w, h]);
            let _ = model::save_cfg(&dir, &cfg);
        }
        (x, y, w, h)
    } else {
        let start = match native.get(&dir) {
            Some(p) => (p.x, p.y),
            None => (wa.right - ((24.0 + 112.0) * s) as i32, wa.top + (24.0 * s) as i32),
        };
        let (x, y) = free_spot(start, side_w, side_h, &taken, s);
        // remember right away: next start puts it in the same place
        let mut cfg = f.cfg.clone();
        cfg.tile = Some([x, y, side_w, side_h]);
        let _ = model::save_cfg(&dir, &cfg);
        (x, y, side_w, side_h)
    };
    taken.push(RECT { left: x, top: y, right: x + w, bottom: y + h });
    t.window().set_size(PhysicalSize::new(w as u32, h as u32));
    t.window().set_position(PhysicalPosition::new(x, y));
    reblur(&t, dark, glass);
    {
        // user moved/resized the tile: remember it, re-blur what is under it now
        let (tw, d) = (t.as_weak(), dir.clone());
        plat::set_on_moved(t.window(), move |r| {
            let mut cfg = model::load_cfg(&d);
            cfg.tile = Some([r.left, r.top, r.right - r.left, r.bottom - r.top]);
            let _ = model::save_cfg(&d, &cfg);
            if let Some(t) = tw.upgrade() {
                reblur(&t, g().dark.get(), g().set.borrow().glass);
            }
        });
    }
    // pinned folder: its open window stands in for the tile (shown by pin_open, not here)
    if f.cfg.pin.is_none() {
        t.show()?;
    }
    enable_tile_drop(&t, &dir);
    g().tiles.borrow_mut().push((dir, t));
    Ok(())
}

/// Snapped spot near `start` (physical px) where a w x h tile hits no taken rect.
/// Walks down the column, then the next column to the right; stays inside the work area.
fn free_spot(start: (i32, i32), w: i32, h: i32, taken: &[RECT], s: f32) -> (i32, i32) {
    let wa = win::work_area();
    let (cw, ch) = ((plat::CELL_W * s).round() as i32, (plat::CELL_H * s).round() as i32);
    let clamp = |x: i32, y: i32| plat::snap_pos(x.clamp(wa.left, (wa.right - w).max(wa.left)), y.clamp(wa.top, (wa.bottom - h).max(wa.top)), s);
    let (x0, y0) = clamp(start.0, start.1);
    let free = |x: i32, y: i32| !taken.iter().any(|r| x < r.right && r.left < x + w && y < r.bottom && r.top < y + h);
    let mut x = x0;
    for _ in 0..200 {
        let mut y = y0;
        while y + h <= wa.bottom {
            if free(x, y) {
                return (x, y);
            }
            y += ch;
        }
        x += cw;
        if x + w > wa.right {
            x = wa.left; // wrap to the left edge
        }
    }
    (x0, y0)
}

/// Tile icons: most launched first. Enough for a big tile; Slint shows only what fits.
/// Returns the files behind the icons (same order) for launch from the tile.
fn tile_icons(t: &Tile, f: &model::Folder) -> Vec<PathBuf> {
    let all = f.top_items();
    t.set_total(all.len() as i32);
    let cand: Vec<PathBuf> = all.into_iter().take(36).collect();
    let (items, done) = set_tile_icons(t, &cand);
    let mut wait = g().tile_wait.borrow_mut();
    if done {
        wait.remove(&f.dir);
    } else {
        wait.insert(f.dir.clone(), cand);
    }
    items
}

/// Tile icons from the cache; missing ones queued and shown empty (in place) until they land.
/// Files the shell has no icon for are left out. Returns (files behind the icons, all loaded).
fn set_tile_icons(t: &Tile, cand: &[PathBuf]) -> (Vec<PathBuf>, bool) {
    let ipx = px(36.0, icon_scale(t.window()));
    let mut missing = Vec::new();
    let mut items = Vec::new();
    let mut imgs = Vec::new();
    for p in cand {
        match icons::get(p, ipx) {
            Some(i) if i.size().width == 0 => continue,
            Some(i) => imgs.push(i),
            None => {
                missing.push(p.clone());
                imgs.push(Image::default());
            }
        }
        items.push(p.clone());
    }
    let done = missing.is_empty();
    icons::want(missing, ipx, true);
    t.set_icons(ModelRc::new(VecModel::from(imgs)));
    (items, done)
}

/// New icons arrived: fill the empty slots of open panels and of tiles still waiting.
fn icons_ready() {
    for (p, a) in all_panels() {
        patch_icons(&p, &a);
    }
    let wait: Vec<(PathBuf, Vec<PathBuf>)> = g().tile_wait.borrow().iter().map(|(d, c)| (d.clone(), c.clone())).collect();
    for (dir, cand) in wait {
        let Some(t) = g().tiles.borrow().iter().find(|(d, _)| *d == dir).map(|(_, t)| t.clone_strong()) else { continue };
        let (items, done) = set_tile_icons(&t, &cand);
        g().tile_items.borrow_mut().insert(dir.clone(), items);
        if done {
            g().tile_wait.borrow_mut().remove(&dir);
        }
    }
    sidebar_ui::refresh_icons();
}

/// Put freshly loaded icons into the panel's slots, in place (no relayout).
fn patch_icons(panel: &Panel, app: &Shared) {
    let st = app.borrow();
    let Some(groups) = st.groups.as_ref() else { return };
    let ipx = px(48.0, icon_scale(panel.window()));
    for gi in 0..groups.row_count() {
        let Some(gd) = groups.row_data(gi) else { continue };
        for k in 0..gd.items.row_count() {
            let Some(mut s) = gd.items.row_data(k) else { continue };
            if s.icon.size().width > 0 {
                continue;
            }
            let Some(path) = st.ids.get(s.id as usize) else { continue };
            if let Some(i) = icons::get(path, ipx).filter(|i| i.size().width > 0) {
                s.icon = i;
                gd.items.set_row_data(k, s);
            }
        }
    }
}

/// Re-read one folder from disk and redraw its desktop tile (launch counts changed).
pub(crate) fn refresh_tile(dir: &Path) {
    let f = model::scan(dir);
    let items = g().tiles.borrow().iter().find(|(d, _)| d == dir).map(|(_, t)| tile_icons(t, &f));
    if let Some(items) = items {
        g().tile_items.borrow_mut().insert(dir.to_path_buf(), items);
    }
}

// ---------- files dragged in from Explorer / the desktop ----------

/// Some of `files` may go into `dst` (exists, not the folder itself / its parent).
fn drop_allowed(files: &[PathBuf], dst: &Path) -> bool {
    files.iter().any(|f| f.exists() && model::can_drop_into(f, dst))
}

/// Tile accepts dropped files: lights up while they are over it, takes them into the folder root.
fn enable_tile_drop(t: &Tile, dir: &Path) {
    let (tw, d) = (t.as_weak(), dir.to_path_buf());
    plat::enable_drop(t.window(), move |ev| {
        let Some(t) = tw.upgrade() else { return false };
        match ev {
            plat::DropEv::Over(_, _, files) => {
                let ok = drop_allowed(files, &d);
                t.set_drop_hot(ok);
                ok
            }
            plat::DropEv::Leave => {
                t.set_drop_hot(false);
                true
            }
            plat::DropEv::Drop(_, _, files, copy) => {
                t.set_drop_hot(false);
                handle_external_drop(&d, files, copy)
            }
        }
    });
}

/// Folder window accepts dropped files: group under the cursor lights up and takes them;
/// empty space = folder root (Misc). Folder page only.
fn enable_panel_drop(panel: &Panel, app: &Shared) {
    let (a, p) = (app.clone(), panel.as_weak());
    plat::enable_drop(panel.window(), move |ev| {
        let Some(p) = p.upgrade() else { return false };
        let own_drag = a.borrow().target != Target::None; // our own shortcut drag owns the highlight
        match ev {
            plat::DropEv::Over(x, y, files) => {
                let Some((dir, idx, n)) = panel_drop_dir(&p, &a, x, y) else { return false };
                let ok = drop_allowed(files, &dir);
                if !own_drag {
                    p.set_drop_target(if ok { idx } else { -2 });
                    p.set_drop_index(n);
                }
                ok
            }
            plat::DropEv::Leave => {
                if !own_drag {
                    p.set_drop_target(-2);
                }
                true
            }
            plat::DropEv::Drop(x, y, files, copy) => {
                let Some((dir, _, _)) = panel_drop_dir(&p, &a, x, y) else { return false };
                handle_external_drop(&dir, files, copy)
            }
        }
    });
}

/// Where files dropped at window point (x, y) go: (dir, group index or -2 = root, items in that group).
/// None = no folder shown / settings page / closing.
fn panel_drop_dir(panel: &Panel, app: &Shared, x: f32, y: f32) -> Option<(PathBuf, i32, i32)> {
    if panel.get_page() != 0 {
        return None;
    }
    let st = app.borrow();
    if st.closing {
        return None;
    }
    let f = st.folder.as_ref()?;
    let (pad, top) = widgets_ui::panel_offsets(panel);
    let (gx, gy) = (x - pad, y - top);
    match st.base.iter().position(|r| hit(r, gx, gy, 0.0)) {
        Some(i) => {
            let members = st.plates.get(i)?;
            let g = f.groups.get(*members.first()?)?;
            let n: i32 = members.iter().map(|&gi| f.groups[gi].items.len() as i32).sum();
            Some((g.dir.clone(), i as i32, n))
        }
        None => Some((f.dir.clone(), -2, 0)),
    }
}

/// Desktop folder (tile) that holds path `p` (or is `p`).
fn tile_root(p: &Path) -> Option<PathBuf> {
    g().tiles.borrow().iter().map(|(d, _)| d).find(|d| !model::can_drop_into(d, p)).cloned()
}

fn rehide_if_kept(released: &[PathBuf]) {
    for r in released {
        if r.exists() {
            let home = g().set.borrow().homes.get(&*r.to_string_lossy()).map(|[x, y]| POINT { x: *x, y: *y });
            if let Some(h) = home {
                desk::hide_folder(r, h);
            }
        }
    }
}

fn refresh_drop_roots(srcs: &[PathBuf], dst: &Path) {
    let mut roots: Vec<PathBuf> = Vec::new();
    for p in srcs.iter().map(PathBuf::as_path).chain([dst]) {
        if let Some(r) = tile_root(p).filter(|r| !roots.contains(r)) {
            roots.push(r);
        }
    }
    for r in &roots {
        refresh_folder(r);
    }
}

/// Files dropped from outside into folder `dst` (move, or copy with Ctrl). Refreshes the target and
/// source folders (tiles + open windows); a tiled folder moved away loses its tile. Returns true if
/// anything moved or was queued for Shell move (e.g. Public Desktop UAC fallback).
pub(crate) fn handle_external_drop(dst: &Path, srcs: &[PathBuf], copy: bool) -> bool {
    let desktop = win::desktop_dir();
    // a tiled folder moved into another one: its icon was hidden by us -> visible again where it lands
    let released: Vec<PathBuf> = if copy {
        Vec::new()
    } else {
        let tiles = g().tiles.borrow();
        srcs.iter()
            .filter(|s| tiles.iter().any(|(d, _)| model::same_path(d, s)) && model::can_drop_into(s, dst))
            .cloned()
            .collect()
    };
    for r in &released {
        desk::forget_folder(r);
    }
    let res = model::external_drop_ex(srcs, dst, &desktop, copy);
    let (pending_released, done_released): (Vec<PathBuf>, Vec<PathBuf>) = released
        .into_iter()
        .partition(|r| res.needs_shell.iter().any(|s| model::same_path(r, s)));
    rehide_if_kept(&done_released);
    if !res.moved.is_empty() {
        refresh_drop_roots(srcs, dst);
        if done_released.iter().any(|r| !r.exists()) {
            sync_desktop(&desktop); // its tile goes away now, not on the watcher's next tick
        }
    }
    let queued_shell = !res.needs_shell.is_empty() && !plat::offscreen();
    if queued_shell {
        let needs = res.needs_shell;
        let dst = dst.to_path_buf();
        // Defer outside IDropTarget::Drop so Explorer's DoDragDrop loop unblocks before any UAC prompt.
        slint::Timer::single_shot(Duration::ZERO, move || {
            g().modal.set(true);
            let ok = shell::move_items(&needs, &dst);
            g().modal.set(false);
            rehide_if_kept(&pending_released);
            if ok || needs.iter().any(|p| !p.exists()) {
                refresh_drop_roots(&needs, &dst);
                if pending_released.iter().any(|r| !r.exists()) {
                    sync_desktop(&desktop);
                }
            }
        });
    } else if !pending_released.is_empty() {
        rehide_if_kept(&pending_released);
    }
    !res.moved.is_empty() || queued_shell
}

// ---------- desktop folders made / deleted / renamed / changed while running ----------

/// Same groups and items (what the window shows).
fn same_content(a: &model::Folder, b: &model::Folder) -> bool {
    a.groups.len() == b.groups.len()
        && a.groups.iter().zip(&b.groups).all(|(x, y)| x.name == y.name && x.dir == y.dir && x.items == y.items)
}

/// Window busy: open / close animation, a drag, a group name being typed. Re-read it later.
fn panel_busy(panel: &Panel, app: &Shared) -> bool {
    let st = app.borrow();
    st.anim.is_some()
        || st.closing
        || st.target != Target::None
        || st.out.is_some()
        || st.grab.is_some()
        || st.ghost.is_some()
        || panel.get_drag_id() >= 0
        || panel.get_gdrag() >= 0
        || panel.get_rename_idx() >= 0
}

/// Folder contents changed on disk: its tile and every window showing it re-read it.
fn refresh_folder(dir: &Path) {
    refresh_tile(dir);
    for (p, a) in all_panels() {
        if !a.borrow().folder.as_ref().is_some_and(|f| f.dir == dir) {
            continue;
        }
        if panel_busy(&p, &a) {
            let d = dir.to_path_buf();
            slint::Timer::single_shot(Duration::from_millis(300), move || refresh_folder(&d));
            continue;
        }
        let fresh = model::scan(dir);
        if a.borrow().folder.as_ref().is_some_and(|f| same_content(f, &fresh)) {
            continue;
        }
        a.borrow_mut().folder = Some(fresh);
        render(&p, &a);
    }
}

/// Tiles follow the desktop: new folders get a tile, deleted / renamed-away ones lose it,
/// changed ones are re-read. Watcher and "refresh" call it.
pub(crate) fn sync_desktop(desktop: &Path) {
    sync_with(desktop, None);
}

/// `touched` = desktop entries that changed (None = re-read every tile).
fn sync_with(desktop: &Path, touched: Option<&[PathBuf]>) {
    let current: Vec<PathBuf> = g().tiles.borrow().iter().map(|(d, _)| d.clone()).collect();
    let plan = model::sync_plan(desktop, &current);
    for d in &plan.removed {
        remove_tile(d);
    }
    if !plan.added.is_empty() {
        if hide::hides_icons() && desk::renaming() {
            // the user is typing the new folder's name on the desktop: a tile would cover the box
            schedule_sync(None, 500);
        } else {
            add_tiles(&plan.added);
        }
    }
    for d in &plan.kept {
        if touched.is_none_or(|t| t.iter().any(|x| model::same_path(x, d))) {
            refresh_folder(d);
        }
    }
    sidebar_ui::refresh_apps();
}

/// Tile of a folder that is gone: its windows fold away, the tile and everything about it is dropped.
fn remove_tile(dir: &Path) {
    for (p, a) in all_panels() {
        if !a.borrow().folder.as_ref().is_some_and(|f| f.dir == dir) {
            continue;
        }
        if a.borrow().pinned {
            a.borrow_mut().pinned = false; // nothing to save: the folder is gone
            p.set_pinned(false);
            plat::set_pinned(p.window(), false);
        }
        close(&p, &a); // folds into the tile spot (rect taken now, tile still there)
    }
    let t = {
        let mut ts = g().tiles.borrow_mut();
        ts.iter().position(|(d, _)| d == dir).map(|i| ts.remove(i))
    };
    if let Some((_, t)) = t {
        let _ = t.hide();
        slint::Timer::single_shot(Duration::ZERO, move || drop(t)); // window destroyed outside any handler
    }
    g().tile_items.borrow_mut().remove(dir);
    g().tile_wait.borrow_mut().remove(dir);
    desk::forget_folder(dir);
    let mut s = g().set.borrow_mut();
    if s.homes.remove(&*dir.to_string_lossy()).is_some() {
        model::save_settings(&s);
    }
}

/// New desktop folders: tiles (near their icon, else a free spot), icons prefetched, folder icons hidden.
fn add_tiles(dirs: &[PathBuf]) {
    let native = if dev::flag("GF_SCRIPT") { HashMap::new() } else { desk::icon_positions().unwrap_or_default() };
    let mut taken: Vec<RECT> = g().tiles.borrow().iter().filter_map(|(_, t)| plat::rect_of(t.window())).collect();
    let ipx = main_panel().map(|(p, _)| px(48.0, icon_scale(p.window()))).unwrap_or(48);
    for d in dirs {
        let f = model::scan(d);
        let items: Vec<PathBuf> = f.groups.iter().flat_map(|g| g.items.iter().cloned()).collect();
        let pin = f.cfg.pin;
        if let Err(e) = add_tile(f, &native, &mut taken, None) {
            eprintln!("glass-folders: tile for {}: {e}", d.display());
            continue;
        }
        icons::want(items, ipx, false);
        if let Some([x, y]) = pin {
            // came back with "pinned" in its settings: opens on the desktop like at start
            match make_panel() {
                Ok((p, a)) => {
                    widgets_ui::pin_open(&p, &a, d, x, y);
                    g().panels.borrow_mut().push((p, a));
                }
                Err(e) => eprintln!("glass-folders: new panel: {e}"),
            }
        }
        hide::hide_new(d, &native);
    }
}

/// Resync after `ms` (debounce): changes arriving meanwhile are merged. None = re-read all tiles.
fn schedule_sync(touched: Option<Vec<PathBuf>>, ms: u64) {
    {
        let mut w = g().watch_touched.borrow_mut();
        *w = Some(match (w.take(), touched) {
            (None, t) => t,
            (Some(None), _) | (_, None) => None,
            (Some(Some(mut a)), Some(b)) => {
                a.extend(b);
                a.sort();
                a.dedup();
                Some(a)
            }
        });
    }
    let mut tm = g().watch_timer.borrow_mut();
    let t = tm.get_or_insert_with(slint::Timer::default);
    t.start(slint::TimerMode::SingleShot, Duration::from_millis(ms), || {
        // run outside the timer's own callback: sync may restart this timer
        slint::Timer::single_shot(Duration::ZERO, || {
            let Some(touched) = g().watch_touched.borrow_mut().take() else { return };
            sync_with(&win::desktop_dir(), touched.as_deref());
        });
    });
}

/// Background watcher on the desktop folder -> debounced sync on the UI thread.
fn start_watcher(desktop: PathBuf) {
    watch::start(desktop, |touched| {
        let _ = slint::invoke_from_event_loop(move || schedule_sync(touched, 250));
    });
}

// ---------- panel drag: preview ----------

fn hit(r: &GRect, x: f32, y: f32, pad: f32) -> bool {
    let [rx, ry, rw, rh] = r.px();
    x >= rx - pad && x <= rx + rw + pad && y >= ry - pad && y <= ry + rh + pad
}

fn reset_preview(st: &mut App) {
    st.prev = st.base.clone();
    st.ghost = None;
    st.target = Target::None;
    st.grab = None;
    st.resizing = false;
    st.grip_rect = None;
}

/// Dragged shortcut at grid point (x, y): pick target group + place, or a new-group plate
/// right under the cursor (groups below make room).
fn item_drag(st: &mut App, id: i32, x: f32, y: f32, inside: bool) {
    let Some(&src) = st.id_group.get(id as usize) else { return };
    if !inside {
        reset_preview(st);
        return;
    }
    // still over the plate: keep it (no jitter)
    if st.ghost.is_some_and(|g| hit(&g, x, y, GAP / 2.0)) {
        return;
    }
    // over a group (as shown now; gaps count as the nearer group)
    if let Some(i) = st.prev.iter().position(|r| hit(r, x, y, GAP / 2.0)) {
        // group at its own place: undo pushes left by a plate the cursor passed over
        if hit(&st.base[i], x, y, GAP / 2.0) {
            st.prev = st.base.clone();
        }
        let r = st.prev[i];
        let [rx, ry, _, _] = r.px();
        let Some(f) = st.folder.as_ref() else { return };
        let members = st.plates.get(i).cloned().unwrap_or_default();
        let col = ((x - rx) / PITCH).floor().clamp(0.0, (r.w - 1) as f32) as usize;
        let head = st.plate_head(&r);
        let row = ((y - ry - head) / PITCH).floor().max(0.0) as usize;
        // items of this plate besides the dragged one (it comes from this plate only if its group is a member)
        let total: usize = members.iter().map(|&gi| f.groups[gi].items.len()).sum();
        let n = total - usize::from(members.contains(&src));
        let cap = (r.w * r.rows()) as usize;
        let k = (row * r.w as usize + col).min(n).min(cap.saturating_sub(1));
        st.ghost = None; // groups stay as shown: what you see is where you drop
        st.target = Target::Group(i, k);
        return;
    }
    // empty space: 1x1 plate with its slot under the cursor, never over a group above it
    let mut g = GRect::slots(1, 1, (x / PITCH).floor().max(0.0) as i32, ((y - st.head() - model::CELL / 2.0) / ROW).round().max(0.0) as i32);
    while let Some(b) = st.base.iter().filter(|r| r.hits(&g) && r.y < g.y).map(|r| r.y + r.h).max() {
        g.y = b;
    }
    let mut all = st.base.clone();
    all.push(g);
    let last = all.len() - 1;
    model::resolve(&mut all, Some(last));
    model::settle(&mut all, crate::g().set.borrow().gravity); // local `g` = plate
    st.ghost = all.pop();
    st.prev = all;
    st.target = Target::New;
}

/// Group header / grip dragged to grid point (x, y): move or resize it; others make room.
/// mode: 0 = move (window coords); 1 = resize from the panel's bottom-left corner grip: dragging
/// left / down grows, right / up shrinks (whole slots, screen coords); clamped to show >= 3 shortcuts.
fn group_drag(st: &mut App, idx: usize, x: f32, y: f32, mode: i32) {
    let Some(mut r) = st.base.get(idx).copied() else { return };
    let [rx, ry, rw, rh] = r.px();
    let head_px = r.head as f32 * model::ROW;
    st.resizing = mode != 0;
    if mode != 0 {
        let n_items: usize = st
            .plates
            .get(idx)
            .zip(st.folder.as_ref())
            .map(|(m, f)| m.iter().map(|&gi| f.groups[gi].items.len()).sum())
            .unwrap_or(0);
        let cap = n_items.max(1) as i32;
        let (ox, oy) = *st.grab.get_or_insert((x, y));
        // no larger than the items need (saved size would be clamped to that after the drop anyway)
        let mut w = (r.w as f32 - (x - ox) / model::PITCH).round().clamp(1.0, cap as f32) as i32;
        let mut rows = (r.rows() as f32 + (y - oy) / model::PITCH).round().max(1.0) as i32;
        w = w.min(cap);
        rows = rows.min(((cap + w - 1) / w).max(1));
        let (w, rows) = model::grow_to_min(w, rows, n_items);
        r = GRect::slots_h(w, rows, r.x, r.y, r.head);
        st.lift = [
            rx,
            ry,
            w as f32 * model::PITCH - model::GAP,
            rows as f32 * model::PITCH - model::GAP + head_px,
        ];
    } else {
        let (ox, oy) = *st.grab.get_or_insert((x - rx, y - ry));
        r.x = ((x - ox) / model::PITCH).round().max(0.0) as i32;
        r.y = ((y - oy) / model::ROW).round().max(0.0) as i32;
        st.lift = [(x - ox).max(0.0), (y - oy).max(0.0), rw, rh];
    }
    let mut all = st.base.clone();
    all[idx] = r;
    model::resolve(&mut all, Some(idx));
    model::settle(&mut all, g().set.borrow().gravity);
    st.prev = all;
}

/// Push preview into the panel: group rects (rows keep their item models, so a drag in progress
/// is not broken), plate, drop target, canvas size (room to drop right / below while dragging).
fn show_preview(panel: &Panel, st: &App, dragging: bool) {
    if let Some(m) = st.groups.as_ref() {
        for (i, r) in st.prev.iter().enumerate() {
            let Some(mut d) = m.row_data(i) else { continue };
            let [x, y, w, h] = r.px();
            if (d.x, d.y, d.w, d.h) != (x, y, w, h) {
                (d.x, d.y, d.w, d.h, d.cols, d.rows) = (x, y, w, h, r.w, r.rows());
                m.set_row_data(i, d);
            }
        }
    }
    let (t, k) = match st.target {
        Target::None => (-2, 0),
        Target::Group(i, k) => (i as i32, k as i32),
        Target::New => (-1, 0),
    };
    panel.set_drop_target(t);
    panel.set_drop_index(k);
    let [lx, ly, lw, lh] = st.lift;
    panel.set_lift_x(lx);
    panel.set_lift_y(ly);
    panel.set_lift_w(lw);
    panel.set_lift_h(lh);
    if let Some(g) = st.ghost {
        let [x, y, w, h] = g.px();
        panel.set_ghost_x(x);
        panel.set_ghost_y(y);
        panel.set_ghost_w(w);
        panel.set_ghost_h(h);
    }
    panel.set_ghost_on(st.ghost.is_some());
    let mut all: Vec<GRect> = st.base.iter().chain(&st.prev).copied().chain(st.ghost).collect();
    if all.is_empty() {
        all.push(GRect::slots(1, 1, 0, 0));
    }
    let (w, h) = if st.resizing {
        // tight: the corner grip stays on the resized box (no drop-room padding while resizing)
        model::grid_px(&st.prev, 0, 0)
    } else if dragging {
        model::grid_px(&all, 1, 3)
    } else {
        model::grid_px(&st.base, 0, 0)
    };
    panel.set_grid_w(w);
    panel.set_grid_h(h);
}

// ---------- panel drag: drop ----------

/// Save shown plate places (prev) into cfg under each plate's first group name.
fn keep_places(cfg: &mut model::Config, f: &model::Folder, plates: &[Vec<usize>], prev: &[GRect]) {
    for (members, r) in plates.iter().zip(prev) {
        let Some(&first) = members.first() else { continue };
        let c = cfg.groups.entry(f.groups[first].name.clone()).or_default();
        (c.x, c.y) = (Some(r.x), Some(r.y));
    }
}

fn names(items: &[PathBuf]) -> Vec<String> {
    items.iter().filter_map(|p| model::file_name(p)).collect()
}

/// Destination (real group index, local insert index) inside a plate for a drop at display index k.
fn pick_drop_group(f: &model::Folder, members: &[usize], k: usize) -> (usize, usize) {
    let mut acc = 0usize;
    for (n, &gi) in members.iter().enumerate() {
        let len = f.groups[gi].items.len();
        if n + 1 == members.len() || k < acc + len {
            return (gi, k.saturating_sub(acc).min(len));
        }
        acc += len;
    }
    let gi = *members.last().unwrap();
    (gi, f.groups[gi].items.len())
}

/// Drop a dragged shortcut. Returns the file where it ended up (for the landing glide), None = gone.
/// On a merged plate the drop position picks the real group; dropping within the same plate only
/// reorders inside the dragged item's own group (clamped to its segment, never moves the file).
fn drop_item(panel: &Panel, app: &Shared, id: i32) -> Option<PathBuf> {
    let (root, created, landed) = {
        let mut st = app.borrow_mut();
        let target = st.target;
        let st = &mut *st;
        if target == Target::None {
            reset_preview(st);
            show_preview(panel, st, false);
            return st.ids.get(id as usize).cloned(); // back to its own slot
        }
        let (Some(f), Some(src), Some(&sg)) = (st.folder.as_ref(), st.ids.get(id as usize), st.id_group.get(id as usize)) else { return None };
        let root = f.dir.clone();
        let src_name = model::file_name(src).unwrap_or_default();
        let mut cfg = model::load_cfg(&root); // fresh from disk: tile rect may have changed since open
        let mut created = None;
        let mut landed = src.clone();
        match target {
            Target::Group(t, k) if st.plates.get(t).is_some_and(|m| m.contains(&sg)) => {
                // same plate: reorder inside the source group's own segment (clamped)
                let members = &st.plates[t];
                let start: usize = members.iter().take_while(|&&gi| gi != sg).map(|&gi| f.groups[gi].items.len()).sum();
                let remain = f.groups[sg].items.len().saturating_sub(1);
                let local = k.clamp(start, start + remain) - start;
                let mut order = names(&f.groups[sg].items);
                order.retain(|n| *n != src_name);
                order.insert(local.min(order.len()), src_name);
                cfg.groups.entry(f.groups[sg].name.clone()).or_default().items = order;
                keep_places(&mut cfg, f, &st.plates, &st.prev);
            }
            _ => {
                let src_dir = f.groups[sg].dir.clone();
                let (dst, k, dst_group, new_name) = match target {
                    Target::Group(t, k) => {
                        let Some(members) = st.plates.get(t) else { return None };
                        let (gi, local) = pick_drop_group(f, members, k);
                        (f.groups[gi].dir.clone(), local, Some(gi), None)
                    }
                    _ => match model::create_group(&root, g().set.borrow().en()) {
                        Ok(n) => (root.join(&n), 0, None, Some(n)),
                        Err(e) => {
                            eprintln!("glass-folders: create group in {}: {e}", root.display());
                            return None;
                        }
                    },
                };
                let moved = match model::move_into(src, &dst) {
                    Ok(p) => p,
                    Err(e) => {
                        eprintln!("glass-folders: move {} -> {}: {e}", src.display(), dst.display());
                        if new_name.is_some() {
                            model::remove_if_empty(&dst);
                        }
                        return None;
                    }
                };
                landed = moved.clone();
                keep_places(&mut cfg, f, &st.plates, &st.prev);
                // target order: new name at drop place
                if let Some(gi) = dst_group {
                    let mut order = names(&f.groups[gi].items);
                    order.insert(k.min(order.len()), model::file_name(&moved).unwrap_or_default());
                    cfg.groups.entry(f.groups[gi].name.clone()).or_default().items = order;
                }
                // source order: without it
                let sname = f.groups[sg].name.clone();
                let mut sorder = names(&f.groups[sg].items);
                sorder.retain(|n| *n != src_name);
                cfg.groups.entry(sname.clone()).or_default().items = sorder;
                // emptied subfolder: removed, settings forgotten
                if src_dir != root && model::remove_if_empty(&src_dir) {
                    cfg.forget_group(&sname);
                }
                if let (Some(n), Some(g)) = (&new_name, st.ghost) {
                    cfg.forget_group(n); // stale settings of an old group with the same name
                    let c = cfg.groups.entry(n.clone()).or_default();
                    (c.x, c.y) = (Some(g.x), Some(g.y));
                }
                created = new_name;
            }
        }
        if let Err(e) = model::save_cfg(&root, &cfg) {
            eprintln!("glass-folders: save config in {}: {e}", root.display());
        }
        (root, created, landed)
    };
    rescan(panel, app, &root);
    if let Some(n) = created {
        // inline rename only on a single-group plate (merged plates have no title)
        let idx = {
            let st = app.borrow();
            st.folder.as_ref().and_then(|f| {
                let gi = f.groups.iter().position(|g| g.name == n)?;
                st.plates.iter().position(|m| m.len() == 1 && m[0] == gi)
            })
        };
        if let Some(i) = idx {
            panel.set_rename_idx(i as i32);
        }
    }
    Some(landed)
}

/// Released shortcut glides from the cursor into its slot (Slint put land-* at the cursor;
/// here: target point + the slot kept hidden meanwhile). path None = no landing.
fn land(panel: &Panel, app: &Shared, path: Option<PathBuf>) {
    const LAND_MS: u64 = 190;
    let spot = path.and_then(|path| {
        let st = app.borrow();
        let f = st.folder.as_ref()?;
        let id = st.ids.iter().position(|p| *p == path)?;
        let gi = *st.id_group.get(id)?;
        let local_k = f.groups.get(gi)?.items.iter().position(|p| *p == path)?;
        let pi = st.plates.iter().position(|m| m.contains(&gi))?;
        let members = &st.plates[pi];
        let total: i32 = members.iter().map(|&g| f.groups[g].items.len() as i32).sum();
        let mut k: i32 = members.iter().take_while(|&&g| g != gi).map(|&g| f.groups[g].items.len()).sum::<usize>() as i32
            + local_k as i32;
        let r = *st.base.get(pi)?;
        let cap = r.w * r.rows();
        let mut hide = id as i32;
        if st.unfolded != Some(pi) && total > cap && k >= cap - 1 {
            k = cap - 1; // behind "+N": fly into that slot, it stays as is
            hide = -1;
        }
        let [gx, gy, _, _] = r.px();
        let (pad, top) = widgets_ui::panel_offsets(panel);
        let icon_top = if g().set.borrow().labels { 6.0 } else { 14.0 };
        let x = pad + gx + (k % r.w) as f32 * PITCH + 38.0;
        let y = top + gy + st.plate_head(&r) + (k / r.w) as f32 * PITCH + icon_top + 24.0;
        Some((hide, x, y))
    });
    let Some((hide, x, y)) = spot else {
        panel.set_land_on(false);
        return;
    };
    panel.set_land_id(hide);
    panel.set_land_go(true);
    panel.set_land_x(x);
    panel.set_land_y(y);
    let p = panel.as_weak();
    slint::Timer::single_shot(Duration::from_millis(LAND_MS), move || {
        if let Some(p) = p.upgrade() {
            p.set_land_on(false);
            p.set_land_go(false);
            p.set_land_id(-1);
        }
    });
}

/// Group moved / resized: save all shown places (others may have made room) + new size.
fn drop_group(panel: &Panel, app: &Shared, idx: usize, resize: bool) {
    let root = {
        let st = app.borrow();
        let Some(f) = st.folder.as_ref() else { return };
        let mut cfg = model::load_cfg(&f.dir);
        keep_places(&mut cfg, f, &st.plates, &st.prev);
        if let (true, Some(members), Some(r)) = (resize, st.plates.get(idx), st.prev.get(idx)) {
            if let Some(&first) = members.first() {
                let c = cfg.groups.entry(f.groups[first].name.clone()).or_default();
                (c.w, c.h) = (Some(r.w as u32), Some(r.rows() as u32));
            }
        }
        if let Err(e) = model::save_cfg(&f.dir, &cfg) {
            eprintln!("glass-folders: save config in {}: {e}", f.dir.display());
        }
        f.dir.clone()
    };
    rescan(panel, app, &root);
}

/// Inline rename committed (Enter). Empty / unchanged = keep name.
fn rename_group(panel: &Panel, app: &Shared, old: &str, typed: &str) {
    panel.set_rename_idx(-1);
    let name = model::clean_name(typed);
    let root = app.borrow().folder.as_ref().map(|f| f.dir.clone());
    if let (Some(root), false) = (root, name.is_empty() || name == old || old == model::LOOSE) {
        match model::rename_group(&root, old, &name) {
            Ok(n) => {
                let mut cfg = model::load_cfg(&root);
                if cfg.groups.contains_key(old) || cfg.order.iter().any(|o| o == old) {
                    cfg.rename_group(old, &n);
                    if let Err(e) = model::save_cfg(&root, &cfg) {
                        eprintln!("glass-folders: save config in {}: {e}", root.display());
                    }
                }
            }
            Err(e) => eprintln!("glass-folders: rename group {old} -> {name}: {e}"),
        }
        rescan(panel, app, &root);
    }
    panel.invoke_focus_keys();
}

/// Folder changed on disk: re-read, redraw panel and the folder's desktop tile.
fn rescan(panel: &Panel, app: &Shared, root: &Path) {
    app.borrow_mut().folder = Some(model::scan(root));
    render(panel, app);
    refresh_tile(root);
}

/// Tile glass look. Default: real live acrylic (win::glass + NC-active trick), only a matte layer
/// by glass level. Env GF_FAKE_GLASS=1: old fallback, frosted copy of wallpaper under the tile.
fn reblur(t: &Tile, dark: bool, glass: i32) {
    t.set_glass(glass);
    if !dev::flag("GF_FAKE_GLASS") {
        return;
    }
    let p = t.window().position();
    let sz = t.window().size();
    let r = RECT { left: p.x, top: p.y, right: p.x + sz.width as i32, bottom: p.y + sz.height as i32 };
    if let Some(img) = win::wallpaper_blur(r, dark, glass) {
        t.set_backdrop(img);
    }
}

/// Folder (idx < 0) or group color. None = colorless.
fn set_color(panel: &Panel, app: &Shared, idx: i32, hx: Option<String>) {
    {
        let mut st = app.borrow_mut();
        let st = &mut *st;
        let Some(f) = st.folder.as_mut() else { return };
        if idx < 0 {
            f.cfg.color = hx;
        } else {
            // plate index -> its first (or only) group's color key
            let first = st.plates.get(idx as usize).and_then(|m| m.first()).copied();
            if let Some(name) = first.and_then(|gi| f.groups.get(gi)).map(|g| g.name.clone()) {
                f.cfg.groups.entry(name).or_default().color = hx;
            }
        }
        // merge into fresh cfg: tile rect may have changed since open
        let mut cfg = model::load_cfg(&f.dir);
        cfg.color = f.cfg.color.clone();
        for (n, g) in &f.cfg.groups {
            cfg.groups.entry(n.clone()).or_default().color = g.color.clone();
        }
        let _ = model::save_cfg(&f.dir, &cfg);
        let (dir, (c, on)) = (f.dir.clone(), model::tint(&f.tint()));
        for (d, t) in g().tiles.borrow().iter() {
            if *d == dir {
                t.set_tint(c);
                t.set_colored(on);
            }
        }
    }
    render(panel, app);
}

fn open_folder(panel: &Panel, app: &Shared, dir: &Path) {
    // a fold-back still running (click on another tile closed the panel): finish it now
    finish_close(panel, app);
    let t0 = std::time::Instant::now();
    {
        let mut st = app.borrow_mut();
        st.folder = Some(model::scan(dir));
        st.unfolded = None;
    }
    plat::perf(|| format!("open {:?}: scan {:.1}ms", dir.file_name().unwrap_or_default(), t0.elapsed().as_secs_f64() * 1000.0));
    panel.set_grow_anim(false); // new folder: window takes its size at once
    panel.set_page(0);
    panel.set_pinned(false);
    panel.set_chrome_open(true);
    panel.set_autostart(shell::autostart_enabled());
    render(panel, app);
    plat::perf(|| format!("open: +render {:.1}ms", t0.elapsed().as_secs_f64() * 1000.0));
    let s = panel.window().scale_factor();
    let (w, h) = panel_size(panel);
    panel.window().set_size(PhysicalSize::new(w as u32, h as u32));
    // place: centered on the tile, kept inside the work area
    let wa = win::work_area();
    let m = (8.0 * s) as i32;
    let from = app.borrow().tile_rect(dir).unwrap_or_else(|| {
        let (cx, cy) = ((wa.left + wa.right) / 2, (wa.top + wa.bottom) / 2);
        RECT { left: cx - 40, top: cy - 40, right: cx + 40, bottom: cy + 40 }
    });
    let (cx, cy) = ((from.left + from.right) / 2, (from.top + from.bottom) / 2);
    let mx = m.min(((wa.right - wa.left - w) / 2).max(0));
    let my = m.min(((wa.bottom - wa.top - h) / 2).max(0));
    let x = (cx - w / 2).clamp(wa.left + mx, (wa.right - w - mx).max(wa.left + mx));
    let y = (cy - h / 2).clamp(wa.top + my, (wa.bottom - h - my).max(wa.top + my));
    let to = RECT { left: x, top: y, right: x + w, bottom: y + h };
    {
        let mut st = app.borrow_mut();
        st.geo = Some((from, to));
        st.open_p = 0.0;
    }
    panel.set_reveal(1.0);
    plat::set_zoom_view(panel.window(), zoom_rect(from, to, 0.0), 0.0);
    let _ = panel.show();
    panel.invoke_focus_keys();
    animate(panel, app, true);
}

/// Window rect at openness p: per-edge linear interpolation from `tile` (p = 0) to `panel` (p = 1).
/// Strictly monotonic on every edge and size, zero 1px rounding oscillation.
pub(crate) fn zoom_rect(tile: RECT, panel: RECT, p: f32) -> RECT {
    let p = p.clamp(0.0, 1.0) as f64;
    let lerp = |a: i32, b: i32| (a as f64 + (b - a) as f64 * p).round() as i32;
    let left = lerp(tile.left, panel.left);
    let top = lerp(tile.top, panel.top);
    let right = lerp(tile.right, panel.right).max(left + 1);
    let bottom = lerp(tile.bottom, panel.bottom).max(top + 1);
    RECT { left, top, right, bottom }
}

/// Panel zooms out of its tile (opening) or back into it: openness glides to 1 / 0 from where it is
/// (a close during the open turns around smoothly). Content fades in early, out late.
fn animate(panel: &Panel, app: &Shared, opening: bool) {
    let start = std::time::Instant::now();
    let (p0, geo) = {
        let st = app.borrow();
        (st.open_p, st.geo)
    };
    let Some((tile, full)) = geo else { return };
    let target = if opening { 1.0 } else { 0.0 };
    let ms = (if opening { OPEN_MS } else { CLOSE_MS }) * (target - p0 as f32).abs().max(0.2);
    let (a, p) = (app.clone(), panel.as_weak());
    let t = slint::Timer::default();
    t.start(slint::TimerMode::Repeated, plat::FRAME, move || {
        let Some(p) = p.upgrade() else { return };
        if a.borrow().anim.is_none() {
            return; // stopped
        }
        let k = (start.elapsed().as_secs_f32() * 1000.0 / ms).min(1.0);
        plat::perf(|| format!("anim k={k:.3}"));
        // open: strong ease-out (quick start, long soft landing); close: smoothstep (lands on the tile
        // softly; plain ease-in vanished at half size = pop)
        let e = if opening { 1.0 - (1.0 - k).powi(4) } else { k * k * (3.0 - 2.0 * k) };
        let o = p0 + (target - p0) * e;
        a.borrow_mut().open_p = o;
        plat::set_zoom_view(p.window(), zoom_rect(tile, full, o), (o / 0.55).min(1.0));
        if k >= 1.0 {
            if let Some(t) = a.borrow_mut().anim.take() {
                slint::Timer::single_shot(Duration::ZERO, move || drop(t));
            }
            if opening {
                plat::end_zoom_view(p.window(), Some(POINT { x: full.left, y: full.top }));
                p.set_grow_anim(true);
            } else {
                finish_close(&p, &a);
            }
        }
    });
    app.borrow_mut().anim = Some(t);
}

/// Start folding the panel back into its tile; hidden + cleared at the end.
fn close(panel: &Panel, app: &Shared) {
    {
        let mut st = app.borrow_mut();
        if st.closing || st.folder.is_none() {
            return;
        }
        st.closing = true;
        st.anim.take(); // an unfinished open: turns around from where it is
        panel.set_grow_anim(false);
        let Some(cur) = plat::rect_of(panel.window()) else { return };
        // fully open: the panel may have been moved / resized since -> fold from where it is now
        let full = if plat::zoom_view_on(panel.window()) { st.geo.map(|g| g.1).unwrap_or(cur) } else { cur };
        let dir = st.folder.as_ref().map(|f| f.dir.clone()).unwrap_or_default();
        let tile = st.tile_rect(&dir).unwrap_or_else(|| {
            let (cx, cy) = ((full.left + full.right) / 2, (full.top + full.bottom) / 2);
            RECT { left: cx - 40, top: cy - 40, right: cx + 40, bottom: cy + 40 }
        });
        if !plat::zoom_view_on(panel.window()) {
            st.open_p = 1.0;
        }
        st.geo = Some((tile, full));
    }
    animate(panel, app, false);
}

/// Hide panel and free everything (end of fold-back, or cut short by a new open).
fn finish_close(panel: &Panel, app: &Shared) {
    {
        let mut st = app.borrow_mut();
        st.anim.take();
        if !st.closing {
            if st.folder.is_some() {
                // open still running: just land it
                let home = st.geo.map(|g| POINT { x: g.1.left, y: g.1.top });
                st.open_p = 1.0;
                drop(st);
                plat::end_zoom_view(panel.window(), home);
                panel.set_grow_anim(true);
            }
            return;
        }
        st.closing = false;
    }
    let _ = panel.hide();
    plat::end_zoom_view(panel.window(), None);
    panel.set_page(0);
    panel.set_chrome_open(true);
    panel.set_groups(ModelRc::default());
    panel.set_rename_idx(-1);
    panel.set_drop_target(-2);
    panel.set_ghost_on(false);
    let mut st = app.borrow_mut();
    st.folder = None;
    st.ids.clear();
    st.id_group.clear();
    st.plates.clear();
    st.base.clear();
    st.groups = None;
    st.unfolded = None;
    reset_preview(&mut st);
    drop(st);
    hide_hint();
    // closed window that is not the tiles' one (was pinned): gone for good
    let me = app.clone();
    slint::Timer::single_shot(Duration::ZERO, move || {
        let mut ps = g().panels.borrow_mut();
        let gone = ps.iter().position(|(_, a)| Rc::ptr_eq(a, &me)).filter(|&i| i > 0).map(|i| ps.remove(i));
        drop(ps);
        drop(gone);
    });
}

/// Push folder data + layout into the panel. All items go in (overflow "+N" is drawn by Slint,
/// so resizing a group shows more / fewer at once).
fn render(panel: &Panel, app: &Shared) {
    let mut st = app.borrow_mut();
    let st = &mut *st;
    let Some(f) = st.folder.as_ref() else { return };
    let gravity = g().set.borrow().gravity;
    let plates = model::plates(f);
    let mut rects = model::layout_plates(f, &plates, gravity);
    let plate_len = |m: &[usize]| -> usize { m.iter().map(|&gi| f.groups[gi].items.len()).sum() };
    // unfolded plate: only while it really overflows
    let unfolded = st
        .unfolded
        .filter(|&i| plates.get(i).is_some_and(|m| plate_len(m) as i32 > rects[i].w * rects[i].rows()));
    st.unfolded = unfolded;
    if let Some(i) = unfolded {
        // all items + fold slot; wider if it would get very tall
        let n = plate_len(&plates[i]) as i32 + 1;
        let w = rects[i].w.max((n + 5) / 6);
        rects[i] = GRect::slots_h(w, (n + w - 1) / w, rects[i].x, rects[i].y, rects[i].head);
        model::resolve(&mut rects, Some(i));
        model::settle(&mut rects, gravity);
    }
    let icon_px = px(48.0, icon_scale(panel.window()));
    let show_head = {
        let s = g().set.borrow();
        s.names || s.dots
    };
    st.ids.clear();
    st.id_group.clear();
    let mut missing = Vec::new();
    let mut groups = Vec::new();
    for (pi, members) in plates.iter().enumerate() {
        let r = &rects[pi];
        let mut slots = Vec::new();
        for &gi in members {
            for path in &f.groups[gi].items {
                let id = st.ids.len() as i32;
                st.ids.push(path.clone());
                st.id_group.push(gi);
                // not loaded yet: empty now (Slot fades it in), patched by patch_icons when it lands
                let icon = icons::get(path, icon_px).unwrap_or_else(|| {
                    missing.push(path.clone());
                    Image::default()
                });
                let k = slots.len() as i32;
                slots.push(SlotData { name: model::name_of(path).into(), icon, id, k });
            }
        }
        let first = members.first().copied().unwrap_or(0);
        let (tint, colored) = model::tint(&f.group_tint(first));
        let [x, y, w, h] = r.px();
        let titled = members.len() == 1;
        let head = if r.head != 0 && show_head { HEAD } else { 0.0 };
        let n = slots.len() as i32;
        groups.push(GroupData {
            name: if titled { f.groups[first].name.clone().into() } else { "".into() },
            tint,
            colored,
            fixed: !titled || f.groups[first].dir == f.dir,
            titled,
            idx: pi as i32,
            x,
            y,
            w,
            h,
            head,
            cols: r.w,
            rows: r.rows(),
            n,
            open: unfolded == Some(pi),
            items: ModelRc::new(VecModel::from(slots)),
        });
    }
    icons::want(missing, icon_px, true);
    panel.set_folder_name(f.name.clone().into());
    let (c, on) = model::tint(&f.tint());
    panel.set_folder_tint(c);
    panel.set_folder_colored(on);
    panel.set_plates(f.cfg.plates.unwrap_or(4).clamp(1, 4) as i32);
    st.plates = plates;
    st.base = rects;
    panel.set_left_idx(
        model::left_grip(&st.base).filter(|&i| unfolded != Some(i)).map_or(-1, |i| i as i32),
    );
    reset_preview(st);
    let (gw, gh) = model::grid_px(&st.base, 0, 0);
    panel.set_grid_w(gw);
    panel.set_grid_h(gh);
    panel.set_drop_target(-2);
    panel.set_ghost_on(false);
    // same groups: update rows in place (plates glide to new places); else new model
    if let Some(m) = st.groups.as_ref().filter(|m| m.row_count() == groups.len()) {
        for (i, g) in groups.into_iter().enumerate() {
            m.set_row_data(i, g);
        }
    } else {
        let m = Rc::new(VecModel::from(groups));
        panel.set_groups(ModelRc::from(m.clone()));
        st.groups = Some(m);
    }
}

/// Panel grew (unfolded group or settings page): keep it inside the work area.
fn fit_panel(panel: &Panel) {
    let s = panel.window().scale_factor();
    let (w, h) = panel_size(panel);
    let p = panel.window().position();
    let wa = win::work_area();
    let m = (8.0 * s) as i32;
    let mx = m.min(((wa.right - wa.left - w) / 2).max(0));
    let my = m.min(((wa.bottom - wa.top - h) / 2).max(0));
    let x = p.x.clamp(wa.left + mx, (wa.right - w - mx).max(wa.left + mx));
    let y = p.y.clamp(wa.top + my, (wa.bottom - h - my).max(wa.top + my));
    if (x, y) != (p.x, p.y) {
        panel.window().set_position(PhysicalPosition::new(x, y));
    }
}
