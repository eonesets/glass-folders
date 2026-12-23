// Sidebar v1.2: UI controller for the desktop sidebar (pure geometry / hover rules in sidebar.rs).
//
// One always-existing topmost, never-focused window (Kind::Sidebar). Collapsed it is an icon rail
// (56px) or thin strip (8px) on the chosen work-area edge, or a floating pill; expanded it slides out
// of the same edge / pill. Hover expands after HOVER_DELAY_MS, leaving collapses after LEAVE_GRACE_MS;
// a click (touch / script) toggles. Floating: dragging the pill moves it (saved in settings).

use std::cell::RefCell;
use std::path::Path;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};
use windows::Win32::Foundation::RECT;

use crate::model;
use crate::sidebar::{self, ResolvedApp, SidebarSpec};
use crate::{g, icons, plat, px, win, Sidebar, SidebarApp};

/// Hover polling interval (ms): the straight cursor read is cheap and the event loop sleeps otherwise.
const POLL_MS: u64 = 16;

struct Anim {
    from: f32,
    to: f32,
    start: Instant,
    ms: f32,
    expanding: bool,
}

struct Sb {
    win: Sidebar,
    spec: SidebarSpec,
    expanded: bool,
    progress: f32, // 0 collapsed .. 1 expanded
    anim: Option<Anim>,
    anim_timer: slint::Timer,
    _poll_timer: slint::Timer,
    inside_since: Option<Instant>,
    outside_since: Option<Instant>,
    dragging: bool,
    /// Opened by a click without the mouse pointer inside (touch): stay open until toggled / app launch.
    keep_open: bool,
    /// Closed by a click while the pointer is still inside / dragged: hover waits until the pointer leaves.
    suppress_hover: bool,
    apps: Vec<ResolvedApp>,
}

thread_local! {
    static SB: &'static RefCell<Option<Sb>> = Box::leak(Box::new(RefCell::new(None)));
}

fn sb() -> &'static RefCell<Option<Sb>> {
    SB.with(|s| *s)
}

fn spec_from(s: &model::Settings, scale: f32) -> SidebarSpec {
    SidebarSpec {
        edge: s.sidebar_pos.clamp(0, 2),
        floating: s.sidebar_floating,
        icons: s.sidebar_icons,
        scale,
        float_pos: s.sidebar_float_pos,
    }
}

/// Start the sidebar (hidden until shown). Call once at startup after the window system is up.
pub(crate) fn init() {
    if sb().borrow().is_some() {
        return;
    }
    let win = match Sidebar::new() {
        Ok(w) => w,
        Err(e) => {
            eprintln!("glass-folders: sidebar window: {e}");
            return;
        }
    };
    let dark = g().dark.get();
    let scale = win.window().scale_factor();
    plat::set_kind(win.window(), plat::Kind::Sidebar);
    plat::set_compact_frame(win.window(), true, dark);
    win.set_dark(dark);
    let s = g().set.borrow().clone();
    win.set_en(s.en());
    let spec = spec_from(&s, scale);
    win.set_icons_on(spec.icons);
    win.set_floating(spec.floating);
    win.set_edge(spec.edge);
    win.set_expanded(false);

    win.on_toggle(toggle);
    win.on_launch(launch);
    win.on_app_menu(app_menu);
    win.on_drag_start(drag_start);
    plat::set_on_moved(win.window(), float_moved);

    let poll = slint::Timer::default();
    poll.start(slint::TimerMode::Repeated, Duration::from_millis(POLL_MS), tick);
    let anim_timer = slint::Timer::default();

    *sb().borrow_mut() = Some(Sb {
        win: win.clone_strong(),
        spec,
        expanded: false,
        progress: 0.0,
        anim: None,
        anim_timer,
        _poll_timer: poll,
        inside_since: None,
        outside_since: None,
        dragging: false,
        keep_open: false,
        suppress_hover: false,
        apps: Vec::new(),
    });
    {
        let mut slot = sb().borrow_mut();
        if let Some(st) = slot.as_mut() {
            rebuild_apps(st);
            apply_now(st);
        }
    }
    let _ = win.show();
}

/// Settings changed in any panel: edge / floating / icons / language / pins.
pub(crate) fn on_settings_changed(s: &model::Settings) {
    let mut slot = sb().borrow_mut();
    let Some(st) = slot.as_mut() else { return };
    let old = st.spec;
    let scale = st.win.window().scale_factor();
    let new = spec_from(s, scale);
    let moved = old.edge != new.edge || old.floating != new.floating || old.icons != new.icons;
    st.spec = new;
    st.win.set_dark(g().dark.get());
    st.win.set_en(s.en());
    st.win.set_icons_on(new.icons);
    st.win.set_floating(new.floating);
    st.win.set_edge(new.edge);
    if moved {
        // new spot/orientation: settle at the current openness without hover-expanding on the way
        st.keep_open = false;
        st.inside_since = None;
        st.outside_since = None;
        if !st.dragging {
            st.suppress_hover = true;
            apply_now(st);
        }
    }
    rebuild_apps(st);
}

/// New icons landed in the cache (main icons_ready).
pub(crate) fn refresh_icons() {
    let mut slot = sb().borrow_mut();
    if let Some(st) = slot.as_mut() {
        rebuild_apps(st);
    }
}

/// Shortcut context menu: pin the shortcut to the sidebar, or remove it (pin dropped + hidden from
/// the most-launched fallback). Returns true when it is pinned now.
pub(crate) fn toggle_shortcut_pin(path: &Path) -> bool {
    let now_pinned;
    {
        let mut s = g().set.borrow_mut();
        let model::Settings { sidebar_pins, sidebar_hidden, .. } = &mut *s;
        if sidebar::is_pinned(sidebar_pins, path) {
            sidebar::unpin_app(sidebar_pins, sidebar_hidden, path);
            now_pinned = false;
        } else {
            sidebar::pin_app(sidebar_pins, sidebar_hidden, path);
            now_pinned = true;
        }
        model::save_settings(&s);
    }
    refresh_apps();
    now_pinned
}

/// Rescan desktop shortcuts for the three sidebar apps (pins / launch counts / rename changes).
pub(crate) fn refresh_apps() {
    let mut slot = sb().borrow_mut();
    if let Some(st) = slot.as_mut() {
        rebuild_apps(st);
    }
}

// ---------- state helpers ----------

fn rebuild_apps(st: &mut Sb) {
    let desktop = win::desktop_dir();
    let (pins, hidden) = {
        let s = g().set.borrow();
        (s.sidebar_pins.clone(), s.sidebar_hidden.clone())
    };
    let apps = sidebar::resolve_apps(&pins, &hidden, &desktop);
    let ipx = px(32.0, st.win.window().scale_factor());
    let mut rows = Vec::with_capacity(apps.len());
    let mut missing = Vec::new();
    for a in &apps {
        let icon = match icons::get(&a.path, ipx) {
            Some(i) => i,
            None => {
                missing.push(a.path.clone());
                Default::default()
            }
        };
        rows.push(SidebarApp { name: a.name.clone().into(), icon, pinned: sidebar::is_pinned(&pins, &a.path) });
    }
    if !missing.is_empty() {
        icons::want(missing, ipx, true);
    }
    st.apps = apps;
    st.win.set_apps(ModelRc::new(VecModel::from(rows)));
}

fn current_wa(st: &Sb) -> RECT {
    match plat::rect_of(st.win.window()) {
        Some(r) => win::work_area_for_rect(r),
        None => win::work_area(),
    }
}

/// Put the window at the rect for the current settings + openness (position + size in one move).
fn apply_now(st: &mut Sb) {
    let w = st.win.window();
    st.spec.scale = w.scale_factor();
    let wa = current_wa(st);
    let r = sidebar::rect_at(&st.spec, wa, st.progress);
    plat::set_physical_rect(w, r.left, r.top, (r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32);
}

/// Expand / collapse (animated from the current openness, so reversals are smooth).
fn set_expanded(st: &mut Sb, on: bool) {
    if st.expanded != on {
        st.expanded = on;
        st.win.set_expanded(on);
    }
    let from = st.progress;
    let to = if on { 1.0 } else { 0.0 };
    if (from - to).abs() < 0.001 {
        st.progress = to;
        st.anim = None;
        st.anim_timer.stop();
        apply_now(st);
        return;
    }
    let full = if on { sidebar::EXPAND_MS } else { sidebar::COLLAPSE_MS };
    let ms = full * (to - from).abs().max(0.25);
    st.anim = Some(Anim { from, to, start: Instant::now(), ms, expanding: on });
    st.anim_timer.start(slint::TimerMode::Repeated, plat::FRAME, anim_step);
    apply_now(st);
}

fn anim_step() {
    let mut slot = sb().borrow_mut();
    let Some(st) = slot.as_mut() else { return };
    let (from, to, expanding, start, ms) = match st.anim.as_ref() {
        Some(a) => (a.from, a.to, a.expanding, a.start, a.ms),
        None => return,
    };
    let k = (start.elapsed().as_secs_f32() * 1000.0 / ms.max(1.0)).min(1.0);
    let e = sidebar::anim_ease(expanding, k);
    st.progress = (from + (to - from) * e).clamp(0.0, 1.0);
    if k >= 1.0 {
        st.progress = to;
        st.anim = None;
        st.anim_timer.stop();
    }
    apply_now(st);
}

// ---------- window callbacks ----------

/// Click / tap on the sidebar background: expand when collapsed, collapse when expanded.
/// Clicking collapsed while the pointer is inside is the mouse path (hover owns leaving); without a
/// pointer inside (touch / script click) the panel stays open until clicked again or an app launches.
fn toggle() {
    let mut slot = sb().borrow_mut();
    let Some(st) = slot.as_mut() else { return };
    let Some(rect) = plat::rect_of(st.win.window()) else { return };
    let mouse_inside = sidebar::inside(rect, plat::cursor_pos());
    if st.expanded {
        st.keep_open = false;
        st.suppress_hover = mouse_inside;
        set_expanded(st, false);
    } else {
        st.keep_open = !mouse_inside;
        st.suppress_hover = false;
        st.inside_since = None;
        set_expanded(st, true);
    }
}

fn launch(i: i32) {
    let (path, root, touch_open) = {
        let slot = sb().borrow();
        let Some(st) = slot.as_ref() else { return };
        let Some(app) = st.apps.get(i.max(0) as usize) else { return };
        (app.path.clone(), app.root.clone(), st.keep_open)
    };
    win::open(&path);
    if let Some(root) = root {
        model::bump_use(&root, &path);
        crate::refresh_tile(&root);
    }
    let mut slot = sb().borrow_mut();
    let Some(st) = slot.as_mut() else { return };
    st.keep_open = false;
    rebuild_apps(st);
    if touch_open {
        // touch: launching from the open panel folds it back
        st.suppress_hover = true;
        set_expanded(st, false);
    }
}

fn app_menu(i: i32) {
    let (hwnd, path, pinned, en, dark) = {
        let slot = sb().borrow();
        let Some(st) = slot.as_ref() else { return };
        let Some(app) = st.apps.get(i.max(0) as usize) else { return };
        let Some(hwnd) = plat::hwnd_of(st.win.window()) else { return };
        let s = g().set.borrow();
        let pinned = sidebar::is_pinned(&s.sidebar_pins, &app.path);
        (hwnd, app.path.clone(), pinned, s.en(), g().dark.get())
    };
    let t = |fa: &str, e: &str| if en { e.to_string() } else { fa.to_string() };
    let pin_label = if pinned {
        t("حذف از نوار کناری", "Remove from sidebar")
    } else {
        t("پین به نوار کناری", "Pin to sidebar")
    };
    let items = vec![(1, t("باز کردن", "Open"), true), (2, pin_label, true)];
    g().modal.set(true);
    let pick = plat::take_menu_pick().unwrap_or_else(|| win::popup_menu(hwnd, &items, dark));
    g().modal.set(false);
    {
        // fresh hover timers after the menu closed: no instant expand / collapse from a stale timer
        let mut slot = sb().borrow_mut();
        if let Some(st) = slot.as_mut() {
            st.inside_since = None;
            st.outside_since = None;
        }
    }
    match pick {
        1 => launch(i),
        2 => {
            {
                let mut s = g().set.borrow_mut();
                let model::Settings { sidebar_pins, sidebar_hidden, .. } = &mut *s;
                if pinned {
                    sidebar::unpin_app(sidebar_pins, sidebar_hidden, &path);
                } else {
                    sidebar::pin_app(sidebar_pins, sidebar_hidden, &path);
                }
                model::save_settings(&s);
            }
            refresh_apps();
        }
        _ => {}
    }
}

/// Floating pill grabbed: fold it and let the native drag move the collapsed window.
fn drag_start() {
    let mut slot = sb().borrow_mut();
    let Some(st) = slot.as_mut() else { return };
    if !st.spec.floating {
        return;
    }
    st.dragging = true;
    st.keep_open = false;
    st.suppress_hover = true;
    st.inside_since = None;
    st.outside_since = None;
    st.progress = 0.0;
    st.anim = None;
    st.anim_timer.stop();
    if st.expanded {
        st.expanded = false;
        st.win.set_expanded(false);
    }
    apply_now(st);
    plat::start_move(st.win.window());
}

/// Native drag of the floating pill ended at rect `r`: remember the clamped home.
fn float_moved(r: RECT) {
    let mut slot = sb().borrow_mut();
    let Some(st) = slot.as_mut() else { return };
    settle_float_drag(st, r);
}

/// Finish a floating drag at screen rect `r`: clamp the home into the work area, save it, fold back.
/// Called on release (`float_moved`) and from the poll when the native drag vanished without a release
/// (capture lost e.g. UAC / Win key / Alt+Tab), so the sidebar can never stay stuck "dragging".
fn settle_float_drag(st: &mut Sb, r: RECT) {
    st.dragging = false;
    if !st.spec.floating {
        return;
    }
    let scale = st.win.window().scale_factor();
    st.spec.scale = scale;
    let wa = win::work_area_for_rect(r);
    let pos = sidebar::clamp_float_pos([r.left, r.top], st.spec.icons, scale, wa);
    st.spec.float_pos = Some(pos);
    {
        let mut s = g().set.borrow_mut();
        s.sidebar_float_pos = Some(pos);
        model::save_settings(&s);
    }
    st.keep_open = false;
    st.suppress_hover = true;
    st.inside_since = None;
    st.outside_since = None;
    st.progress = 0.0;
    st.anim = None;
    st.anim_timer.stop();
    apply_now(st);
}

// ---------- hover tick ----------

fn tick() {
    let mut slot = sb().borrow_mut();
    let Some(st) = slot.as_mut() else { return };
    let Some(rect) = plat::rect_of(st.win.window()) else { return };
    if st.dragging {
        if !plat::is_dragging(st.win.window()) {
            settle_float_drag(st, rect);
        }
        return;
    }
    if g().modal.get() {
        // popup menu / dialog is up (possibly the sidebar's own app menu): hold the current state
        st.inside_since = None;
        st.outside_since = None;
        return;
    }
    // self-heal: DPI / work area / monitor change (taskbar moved, resolution, unplugged screen)
    if st.anim.is_none() {
        let w = st.win.window();
        st.spec.scale = w.scale_factor();
        let wa = win::work_area_for_rect(rect);
        let want = sidebar::rect_at(&st.spec, wa, st.progress);
        if (want.left - rect.left).abs() > 1 || (want.top - rect.top).abs() > 1 || (want.right - rect.right).abs() > 1 || (want.bottom - rect.bottom).abs() > 1 {
            apply_now(st);
        }
    }
    let now = Instant::now();
    let cursor_inside = sidebar::inside(rect, plat::cursor_pos());
    if cursor_inside {
        if st.inside_since.is_none() {
            st.inside_since = Some(now);
        }
        st.outside_since = None;
    } else {
        st.inside_since = None;
        if st.outside_since.is_none() {
            st.outside_since = Some(now);
        }
    }
    if st.suppress_hover && !cursor_inside {
        st.suppress_hover = false;
    }
    if st.keep_open {
        if cursor_inside {
            // the mouse came back over a touch-opened panel: normal hover rules take over
            st.keep_open = false;
        } else {
            st.outside_since = None;
            return;
        }
    }
    if st.suppress_hover {
        // still over the window after a click-close / drag: no hover expand until it leaves
        st.inside_since = None;
    }
    let inside = cursor_inside && !st.suppress_hover;
    let inside_ms = st.inside_since.map(|t| now.saturating_duration_since(t).as_millis() as u64).unwrap_or(0);
    let outside_ms = st.outside_since.map(|t| now.saturating_duration_since(t).as_millis() as u64).unwrap_or(0);
    if let Some(on) = sidebar::hover_decision(st.expanded, inside, inside_ms, outside_ms, false, sidebar::HOVER_DELAY_MS, sidebar::LEAVE_GRACE_MS) {
        set_expanded(st, on);
    }
}

// ---------- script / test accessors ----------

pub(crate) fn exists() -> bool {
    sb().borrow().is_some()
}

pub(crate) fn with_window<R>(f: impl FnOnce(&slint::Window) -> R) -> Option<R> {
    // clone the component out: `f` may dispatch events whose callbacks borrow the sidebar state
    let win = sb().borrow().as_ref().map(|st| st.win.clone_strong())?;
    Some(f(win.window()))
}

pub(crate) fn is_expanded() -> bool {
    sb().borrow().as_ref().is_some_and(|st| st.expanded)
}

pub(crate) fn app_count() -> usize {
    sb().borrow().as_ref().map(|st| st.apps.len()).unwrap_or(0)
}

pub(crate) fn app_paths() -> Vec<String> {
    sb().borrow().as_ref().map(|st| st.apps.iter().map(|a| a.path.to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

pub(crate) fn is_floating() -> bool {
    sb().borrow().as_ref().is_some_and(|st| st.spec.floating)
}

pub(crate) fn edge() -> i32 {
    sb().borrow().as_ref().map(|st| st.spec.edge).unwrap_or(0)
}
