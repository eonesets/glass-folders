// Кратко: UI и состояние виджетов v1.2 (NoteWidget, PhotoWidget, NoteToolbar) + автосворачивание шапки закреплённых папок.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Image, ModelRc, PhysicalPosition, PhysicalSize, Rgba8Pixel, SharedPixelBuffer, VecModel};
use windows::Win32::Foundation::{HWND, RECT};

use crate::markdown::{self, FormatOp};
use crate::model::{self, ChromeEvent};
use crate::note_render::{self, HitBox, HitKind};
use crate::{g, plat, px, shell, widgets, win, NoteToolbar, NoteWidget, Panel, PhotoWidget, Shared};

const NOTE_DEF_W: f32 = 280.0;
const NOTE_DEF_H: f32 = 220.0;
const NOTE_MIN_W: i32 = 200;
const NOTE_MIN_H: i32 = 160;
const PHOTO_MIN_W: i32 = 120;
const PHOTO_MIN_H: i32 = 90;
const PHOTO_MAX_CREATE_SIDE: f32 = 360.0;
const MAX_PHOTO_DIM: u32 = 1920;
const COLLAPSED_H: f32 = 36.0;
const PHOTO_COLLAPSED_W: f32 = 160.0;
const TB_W: f32 = 328.0;
const TB_H: f32 = 40.0;
const TB_GAP: f32 = 6.0;
const CASCADE_STEP: i32 = 24;
const PANEL_MIN_W_OPEN: f32 = 168.0;
const SEL_SENTINEL: &str = "\u{E000}__GF_EMPTY_SEL__\u{E001}";

struct NoteEntry {
    id: String,
    win: NoteWidget,
    hits: Vec<HitBox>,
    editing: bool,
    collapsed: bool,
    pinned: bool,
}

struct PhotoEntry {
    id: String,
    win: PhotoWidget,
    collapsed: bool,
    pinned: bool,
}

#[derive(Default)]
struct WidgetsGlobal {
    store: RefCell<widgets::WidgetStore>,
    notes: RefCell<Vec<NoteEntry>>,
    photos: RefCell<Vec<PhotoEntry>>,
    toolbar: RefCell<Option<NoteToolbar>>,
    active_note: RefCell<Option<String>>,
    cascade: Cell<i32>,
}

thread_local! {
    static WG: &'static WidgetsGlobal = Box::leak(Box::default());
}

fn wg() -> &'static WidgetsGlobal {
    WG.with(|w| *w)
}

fn rgba_to_image(w: u32, h: u32, rgba: &[u8]) -> Image {
    if w == 0 || h == 0 || rgba.len() != (w as usize) * (h as usize) * 4 {
        return Image::default();
    }
    let mut pb = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    pb.make_mut_bytes().copy_from_slice(rgba);
    Image::from_rgba8(pb)
}

/// [x, y, w, h] -> Win32 RECT (min 1x1) for monitor lookup.
fn rect4_to_win(r: [i32; 4]) -> RECT {
    RECT { left: r[0], top: r[1], right: r[0].saturating_add(r[2].max(1)), bottom: r[1].saturating_add(r[3].max(1)) }
}

/// Work area of the monitor near `near` (the "+" panel), else primary.
fn work_area_near(near: Option<RECT>) -> RECT {
    near.map(win::work_area_for_rect).unwrap_or_else(win::work_area)
}

/// Expanded photo rect: exact aspect, min size grows the other side, inside `wa`.
fn photo_rect(rect: [i32; 4], aspect: f32, s: f32, wa: RECT) -> [i32; 4] {
    widgets::photo_aspect_rect(rect, aspect, px(PHOTO_MIN_W as f32, s), px(PHOTO_MIN_H as f32, s), wa)
}

/// Stored image aspect of a photo record (0 = unknown -> photo_aspect_rect uses the rect ratio).
fn photo_aspect_of(rec: &widgets::WidgetRecord) -> f32 {
    match rec.kind {
        widgets::WidgetKind::Photo { aspect, .. } => aspect,
        _ => 0.0,
    }
}

fn next_origin(near: Option<RECT>, w: i32, h: i32) -> [i32; 2] {
    let wa = work_area_near(near);
    let step = wg().cascade.get();
    wg().cascade.set((step + 1) % 8);
    let off = step * CASCADE_STEP;
    let (bx, by) = match near {
        Some(r) => (r.right + 16, r.top + off),
        None => ((wa.left + wa.right - w) / 2 + off, (wa.top + wa.bottom - h) / 2 + off),
    };
    [bx.clamp(wa.left, (wa.right - w).max(wa.left)), by.clamp(wa.top, (wa.bottom - h).max(wa.top))]
}

fn save_store_now() {
    let base = widgets::app_data_dir();
    let store = wg().store.borrow();
    if let Err(e) = widgets::save_store(&base, &store) {
        eprintln!("glass-folders: save widgets.json: {e}");
    }
}

fn apply_rect(window: &slint::Window, r: [i32; 4]) {
    window.set_size(PhysicalSize::new(r[2].max(1) as u32, r[3].max(1) as u32));
    window.set_position(PhysicalPosition::new(r[0], r[1]));
}

// ---------- Panel pinned-chrome helpers ----------

/// Current (pad, top) logical offsets of `panel` (must match app.slint Panel).
pub(crate) fn panel_offsets(panel: &Panel) -> (f32, f32) {
    let vis = !panel.get_pinned() || panel.get_chrome_open() || panel.get_page() == 1;
    if vis { (16.0, 48.0) } else { (10.0, 10.0) }
}

/// Wire v1.2 callbacks on `Panel` ("+" widget creation, pinned header wake/collapse).
pub(crate) fn wire_panel_v12(panel: &Panel, app: &Shared) {
    let pw = panel.as_weak();
    panel.on_create_widget(move |kind| {
        let (pw, kind) = (pw.clone(), kind.to_string());
        slint::Timer::single_shot(Duration::ZERO, move || {
            let (owner, near) = pw
                .upgrade()
                .map(|p| (plat::hwnd_of(p.window()), plat::rect_of(p.window())))
                .unwrap_or((None, None));
            handle_create_widget(&kind, owner, near);
        });
    });
    let (a, pw) = (app.clone(), panel.as_weak());
    panel.on_wake_chrome(move || {
        if let Some(p) = pw.upgrade() {
            apply_panel_chrome(&p, &a, ChromeEvent::ClickEmpty);
            if !plat::offscreen() {
                plat::activate(p.window());
            }
            p.invoke_focus_keys();
        }
    });
    let (a, pw) = (app.clone(), panel.as_weak());
    panel.on_collapse_chrome(move || {
        if let Some(p) = pw.upgrade() {
            apply_panel_chrome(&p, &a, ChromeEvent::Escape);
        }
    });
}

/// Start: a pinned folder opens where it was left (no animation, no focus, header collapsed).
pub(crate) fn pin_open(panel: &Panel, app: &Shared, dir: &Path, x: i32, y: i32) {
    {
        let mut st = app.borrow_mut();
        st.folder = Some(model::scan(dir));
        st.pinned = true;
    }
    panel.set_grow_anim(false);
    panel.set_pinned(true);
    panel.set_chrome_open(false);
    panel.set_add_open(false);
    crate::render(panel, app);
    let (w, h) = crate::panel_size(panel);
    panel.window().set_size(PhysicalSize::new(w as u32, h as u32));
    let wa = win::work_area_for_rect(RECT { left: x, top: y, right: x + w, bottom: y + h });
    let x = x.clamp(wa.left, (wa.right - w).max(wa.left));
    let y = y.clamp(wa.top, (wa.bottom - h).max(wa.top));
    panel.window().set_position(PhysicalPosition::new(x, y));
    plat::set_pinned(panel.window(), true);
    let _ = panel.show();
    panel.set_grow_anim(true);
    crate::show_tile(dir, false);
}

/// Focus loss on a folder panel: pinned collapses chrome (unless "+" menu or rename is open); unpinned closes unless `stay`.
pub(crate) fn on_panel_deactivate(panel: &Panel, app: &Shared, stay: bool) {
    if g().modal.get() {
        return;
    }
    if app.borrow().pinned {
        if panel.get_add_open() || panel.get_rename_idx() >= 0 {
            return;
        }
        apply_panel_chrome(panel, app, ChromeEvent::Deactivate);
        return;
    }
    if !stay {
        crate::close(panel, app);
    }
}

/// Apply a pinned-panel chrome state transition, keeping group plates anchored on screen inside work_area.
pub(crate) fn apply_panel_chrome(panel: &Panel, app: &Shared, ev: ChromeEvent) {
    let pinned = app.borrow().pinned;
    let old_chrome = panel.get_chrome_open();
    let old_page = panel.get_page();
    let (new_chrome, new_page) = model::pinned_chrome_next_state(pinned, old_chrome, old_page, ev);
    if new_chrome == old_chrome && new_page == old_page {
        return;
    }
    let s = panel.window().scale_factor();
    let (old_pad, old_top) = panel_offsets(panel);
    let anchor = plat::rect_of(panel.window()).map(|r| [r.left + px(old_pad, s), r.top + px(old_top, s)]);

    panel.set_grow_anim(false);
    panel.set_add_open(false);
    panel.set_page(new_page);
    panel.set_chrome_open(new_chrome);

    if let Some(anchor) = anchor {
        let wa = win::work_area_for_rect(RECT { left: anchor[0], top: anchor[1], right: anchor[0] + 1, bottom: anchor[1] + 1 });
        let rect = if new_page == 1 {
            let (w, h) = crate::panel_size(panel);
            let x = (anchor[0] - px(16.0, s)).min(wa.right - w).max(wa.left);
            let y = (anchor[1] - px(48.0, s)).min(wa.bottom - h).max(wa.top);
            RECT { left: x, top: y, right: x + w, bottom: y + h }
        } else {
            model::pinned_chrome_geometry(anchor, panel.get_grid_w(), panel.get_grid_h(), PANEL_MIN_W_OPEN, s, new_chrome, wa)
        };
        apply_rect(panel.window(), [rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top]);
    }
    if new_page == 1 {
        panel.set_autostart(shell::autostart_enabled());
    }
    let pw = panel.as_weak();
    slint::Timer::single_shot(Duration::ZERO, move || {
        if let Some(p) = pw.upgrade() {
            p.set_grow_anim(true);
        }
    });
}

// ---------- Startup restore & settings sync ----------

/// Restore all saved widgets from %APPDATA%/glass-folders/widgets.json on startup.
pub(crate) fn init() {
    let base = widgets::app_data_dir();
    let store = widgets::load_store(&base);
    let recs = store.widgets.clone();
    *wg().store.borrow_mut() = store;
    for rec in recs {
        match &rec.kind {
            widgets::WidgetKind::Note { .. } => {
                let md = wg().store.borrow().read_note_md(&base, &rec.id).unwrap_or_default();
                if let Err(e) = spawn_note(rec, md, false) {
                    eprintln!("glass-folders: restore note: {e}");
                }
            }
            widgets::WidgetKind::Photo { image_file, .. } => {
                let path = widgets::media_dir(&base).join(image_file);
                let img = win::load_image_rgba(&path, MAX_PHOTO_DIM)
                    .map(|(w, h, rgba)| rgba_to_image(w, h, &rgba))
                    .unwrap_or_default();
                if let Err(e) = spawn_photo(rec, img) {
                    eprintln!("glass-folders: restore photo: {e}");
                }
            }
        }
    }
}

/// Propagate app settings (glass, language, note_toolbar) to all live widgets and toolbar.
pub(crate) fn on_settings_changed(s: &model::Settings) {
    let en = s.en();
    let note_ids: Vec<String> = {
        let notes = wg().notes.borrow();
        for n in notes.iter() {
            n.win.set_glass(s.glass);
            n.win.set_en(en);
        }
        notes.iter().map(|n| n.id.clone()).collect()
    };
    for id in note_ids {
        render_note_by_id(&id);
    }
    for p in wg().photos.borrow().iter() {
        p.win.set_glass(s.glass);
        p.win.set_en(en);
    }
    if let Some(tb) = wg().toolbar.borrow().as_ref() {
        tb.set_en(en);
    }
    on_note_toolbar_setting_changed(s.note_toolbar);
}

pub(crate) fn on_note_toolbar_setting_changed(enabled: bool) {
    if !enabled {
        hide_toolbar();
    } else if let Some(id) = wg().active_note.borrow().clone() {
        let editing = wg().notes.borrow().iter().any(|n| n.id == id && n.editing && !n.collapsed);
        if editing {
            show_toolbar_for(&id);
        }
    }
}

// ---------- Creation entry points ("+" menu & tray menu) ----------

pub(crate) fn handle_create_widget(kind: &str, owner: Option<HWND>, near: Option<RECT>) {
    match kind {
        "note" => create_note_at(near),
        "photo_file" => create_photo_from_picker(owner.unwrap_or_default(), near),
        "photo_clip" => create_photo_from_clipboard(near),
        _ => {}
    }
}

pub(crate) fn create_note_at(near: Option<RECT>) {
    let base = widgets::app_data_dir();
    let scale = crate::main_panel().map(|(p, _)| p.window().scale_factor()).unwrap_or(1.0);
    let (w, h) = (px(NOTE_DEF_W, scale), px(NOTE_DEF_H, scale));
    let wa = work_area_near(near);
    let origin = next_origin(near, w, h);
    let rect = widgets::clamp_widget_rect([origin[0], origin[1], w, h], wa, px(NOTE_MIN_W as f32, scale), px(NOTE_MIN_H as f32, scale));
    let rec = match wg().store.borrow_mut().create_note(&base, rect, "") {
        Ok(r) => r,
        Err(e) => return eprintln!("glass-folders: create note: {e}"),
    };
    save_store_now();
    if let Err(e) = spawn_note(rec, String::new(), true) {
        eprintln!("glass-folders: spawn note: {e}");
    }
}

pub(crate) fn create_photo_from_picker(owner: HWND, near: Option<RECT>) {
    let en = g().set.borrow().en();
    g().modal.set(true);
    let picked = shell::pick_image_file(owner, en);
    g().modal.set(false);
    let Some(path) = picked else { return };
    if !widgets::is_supported_image(&path) {
        return;
    }
    let Some((iw, ih, rgba)) = win::load_image_rgba(&path, MAX_PHOTO_DIM) else { return };
    let scale = crate::main_panel().map(|(p, _)| p.window().scale_factor()).unwrap_or(1.0);
    let max_side = px(PHOTO_MAX_CREATE_SIDE, scale);
    let wa = work_area_near(near);
    let est = widgets::photo_fit_rect([0, 0], iw, ih, max_side, wa);
    let origin = next_origin(near, est[2], est[3]);
    let aspect = iw as f32 / ih as f32;
    let rect = photo_rect(widgets::photo_fit_rect(origin, iw, ih, max_side, wa), aspect, scale, wa);
    let base = widgets::app_data_dir();
    let rec = match wg().store.borrow_mut().create_photo_from_file(&base, &path, rect, aspect) {
        Ok(r) => r,
        Err(e) => return eprintln!("glass-folders: create photo: {e}"),
    };
    save_store_now();
    if let Err(e) = spawn_photo(rec, rgba_to_image(iw, ih, &rgba)) {
        eprintln!("glass-folders: spawn photo: {e}");
    }
}

pub(crate) fn create_photo_from_clipboard(near: Option<RECT>) {
    let Some((iw, ih, rgba)) = win::clipboard_image_rgba() else { return };
    let scale = crate::main_panel().map(|(p, _)| p.window().scale_factor()).unwrap_or(1.0);
    let max_side = px(PHOTO_MAX_CREATE_SIDE, scale);
    let wa = work_area_near(near);
    let est = widgets::photo_fit_rect([0, 0], iw, ih, max_side, wa);
    let origin = next_origin(near, est[2], est[3]);
    let aspect = iw.max(1) as f32 / ih.max(1) as f32;
    let rect = photo_rect(widgets::photo_fit_rect(origin, iw, ih, max_side, wa), aspect, scale, wa);
    let base = widgets::app_data_dir();
    let rec = match wg().store.borrow_mut().create_photo_from_rgba(&base, iw, ih, &rgba, rect) {
        Ok(r) => r,
        Err(e) => return eprintln!("glass-folders: create photo from clip: {e}"),
    };
    save_store_now();
    if let Err(e) = spawn_photo(rec, rgba_to_image(iw, ih, &rgba)) {
        eprintln!("glass-folders: spawn photo: {e}");
    }
}

// ---------- NoteWidget ----------

fn spawn_note(rec: widgets::WidgetRecord, md: String, start_edit: bool) -> Result<(), slint::PlatformError> {
    let w = NoteWidget::new()?;
    let dark = g().dark.get();
    let (glass, en) = {
        let s = g().set.borrow();
        (s.glass, s.en())
    };
    plat::set_kind(w.window(), plat::Kind::Widget);
    if let Some(h) = plat::hwnd_of(w.window()) {
        win::glass(h, dark);
    }
    let color_hex = match &rec.kind {
        widgets::WidgetKind::Note { color, .. } => color.clone(),
        _ => None,
    };
    let (tint, colored) = model::tint(&color_hex);
    let pal: Vec<slint::Color> = model::PAL.iter().map(|h| model::color(h)).collect();
    w.set_dark(dark);
    w.set_glass(glass);
    w.set_en(en);
    w.set_tint(tint);
    w.set_colored(colored);
    w.set_pal(ModelRc::new(VecModel::from(pal)));
    w.set_pinned(rec.pinned);
    w.set_collapsed(rec.collapsed);
    w.set_text(md.clone().into());
    w.set_preview_title(markdown::note_preview_title(&md, en).into());
    w.set_editing(false);
    w.set_chrome_open(false);

    let s = w.window().scale_factor();
    let wa = win::work_area_for_rect(rect4_to_win(rec.rect));
    let full = widgets::clamp_widget_rect(rec.rect, wa, px(NOTE_MIN_W as f32, s), px(NOTE_MIN_H as f32, s));
    if rec.collapsed {
        plat::set_compact_frame(w.window(), true, dark);
        let ch = px(COLLAPSED_H, s);
        let cr = widgets::clamp_widget_rect([full[0], full[1], full[2], ch], wa, px(NOTE_MIN_W as f32, s), ch);
        apply_rect(w.window(), cr);
    } else {
        apply_rect(w.window(), full);
    }
    plat::set_pinned(w.window(), rec.pinned);

    wire_note_callbacks(&w, &rec.id);
    let id = rec.id.clone();
    wg().notes.borrow_mut().push(NoteEntry {
        id: id.clone(),
        win: w.clone_strong(),
        hits: Vec::new(),
        editing: false,
        collapsed: rec.collapsed,
        pinned: rec.pinned,
    });
    render_note_by_id(&id);
    w.show()?;
    if start_edit && !rec.collapsed {
        enter_note_edit(&id);
    }
    Ok(())
}

fn wire_note_callbacks(w: &NoteWidget, id: &str) {
    let id_s = id.to_string();
    plat::set_on_deactivate(w.window(), move || {
        if g().modal.get() {
            return;
        }
        exit_note_edit(&id_s);
    });
    let id_m = id.to_string();
    plat::set_on_moved(w.window(), move |r| on_note_moved(&id_m, r));

    let id_v = id.to_string();
    w.on_view_click(move |x, y| on_note_view_click(&id_v, x, y));

    let id_d = id.to_string();
    w.on_done_edit(move || exit_note_edit(&id_d));

    let id_t = id.to_string();
    w.on_text_edited(move |txt| on_note_text_edited(&id_t, txt.as_str()));

    let id_pc = id.to_string();
    w.on_pick_color(move |c| set_note_color(&id_pc, Some(model::hex(c))));

    let id_cc = id.to_string();
    w.on_clear_color(move || set_note_color(&id_cc, None));

    let id_p = id.to_string();
    w.on_toggle_pin(move || toggle_note_pin(&id_p));

    let id_c = id.to_string();
    w.on_toggle_collapse(move || toggle_note_collapse(&id_c));

    let id_x = id.to_string();
    w.on_close_widget(move || delete_note(&id_x));

    let ww = w.as_weak();
    w.on_move_start(move || {
        if let Some(w) = ww.upgrade() {
            plat::start_move(w.window());
        }
    });
    let wr = w.as_weak();
    w.on_resize_start(move || {
        if let Some(w) = wr.upgrade() {
            plat::start_resize(w.window(), NOTE_MIN_W, NOTE_MIN_H, None);
        }
    });
}

fn render_note_by_id(id: &str) {
    let (win, md, logical_w, scale) = {
        let notes = wg().notes.borrow();
        let Some(entry) = notes.iter().find(|n| n.id == id) else { return };
        let s = entry.win.window().scale_factor();
        let full_w = wg().store.borrow().get(id).map(|r| r.rect[2]).unwrap_or_else(|| px(NOTE_DEF_W, s));
        let lw = (full_w as f32 / s - 16.0).max(40.0);
        (entry.win.clone_strong(), entry.win.get_text().to_string(), lw, s)
    };
    let dark = g().dark.get();
    let en = g().set.borrow().en();
    let out = note_render::render_note(&md, logical_w, scale, dark, en);
    win.set_rendered(rgba_to_image(out.width, out.height, &out.rgba));
    win.set_rendered_w(out.logical_w);
    win.set_rendered_h(out.logical_h);
    win.set_preview_title(markdown::note_preview_title(&md, en).into());
    if let Some(entry) = wg().notes.borrow_mut().iter_mut().find(|n| n.id == id) {
        entry.hits = out.hits;
    }
}

fn on_note_view_click(id: &str, doc_x: f32, doc_y: f32) {
    let hit = {
        let notes = wg().notes.borrow();
        let Some(entry) = notes.iter().find(|n| n.id == id) else { return };
        if entry.collapsed || entry.editing {
            return;
        }
        note_render::hit_test(&entry.hits, doc_x, doc_y).cloned()
    };
    match hit {
        Some(HitKind::Checkbox { idx, .. }) => {
            let win = {
                let notes = wg().notes.borrow();
                let Some(entry) = notes.iter().find(|n| n.id == id) else { return };
                entry.win.clone_strong()
            };
            let next = markdown::toggle_checkbox(win.get_text().as_str(), idx);
            win.set_text(next.clone().into());
            let _ = wg().store.borrow().write_note_md(&widgets::app_data_dir(), id, &next);
            render_note_by_id(id);
        }
        Some(HitKind::Link { url }) => {
            win::open_url(&url);
        }
        None => enter_note_edit(id),
    }
}

fn enter_note_edit(id: &str) {
    let prev = wg().active_note.borrow().clone();
    if let Some(old) = prev.filter(|o| o != id) {
        exit_note_edit(&old);
    }
    let win = {
        let mut notes = wg().notes.borrow_mut();
        let Some(entry) = notes.iter_mut().find(|n| n.id == id) else { return };
        if entry.collapsed {
            return;
        }
        entry.editing = true;
        entry.win.set_editing(true);
        entry.win.set_chrome_open(true);
        entry.win.set_cp_open(false);
        entry.win.clone_strong()
    };
    *wg().active_note.borrow_mut() = Some(id.to_string());
    if !plat::offscreen() {
        plat::activate(win.window());
    }
    win.invoke_focus_editor();
    if g().set.borrow().note_toolbar {
        show_toolbar_for(id);
    }
}

fn exit_note_edit(id: &str) {
    let md = {
        let mut notes = wg().notes.borrow_mut();
        let Some(entry) = notes.iter_mut().find(|n| n.id == id) else { return };
        if !entry.editing && !entry.win.get_chrome_open() {
            return;
        }
        entry.editing = false;
        entry.win.set_editing(false);
        entry.win.set_chrome_open(false);
        entry.win.set_cp_open(false);
        entry.win.get_text().to_string()
    };
    let was_active = wg().active_note.borrow().as_deref() == Some(id);
    if was_active {
        *wg().active_note.borrow_mut() = None;
        hide_toolbar();
    }
    let _ = wg().store.borrow().write_note_md(&widgets::app_data_dir(), id, &md);
    render_note_by_id(id);
}

fn on_note_text_edited(id: &str, text: &str) {
    let _ = wg().store.borrow().write_note_md(&widgets::app_data_dir(), id, text);
    let en = g().set.borrow().en();
    if let Some(entry) = wg().notes.borrow().iter().find(|n| n.id == id) {
        entry.win.set_preview_title(markdown::note_preview_title(text, en).into());
    }
}

fn set_note_color(id: &str, hx: Option<String>) {
    {
        let mut store = wg().store.borrow_mut();
        if let Some(rec) = store.get_mut(id) {
            if let widgets::WidgetKind::Note { color, .. } = &mut rec.kind {
                *color = hx.clone();
            }
        }
    }
    save_store_now();
    let (tint, colored) = model::tint(&hx);
    if let Some(entry) = wg().notes.borrow().iter().find(|n| n.id == id) {
        entry.win.set_tint(tint);
        entry.win.set_colored(colored);
    }
}

fn toggle_note_pin(id: &str) {
    let (win, pinned) = {
        let mut notes = wg().notes.borrow_mut();
        let Some(entry) = notes.iter_mut().find(|n| n.id == id) else { return };
        entry.pinned = !entry.pinned;
        entry.win.set_pinned(entry.pinned);
        (entry.win.clone_strong(), entry.pinned)
    };
    plat::set_pinned(win.window(), pinned);
    if let Some(rec) = wg().store.borrow_mut().get_mut(id) {
        rec.pinned = pinned;
    }
    save_store_now();
}

fn toggle_note_collapse(id: &str) {
    let collapsing = wg().notes.borrow().iter().find(|n| n.id == id).map(|n| !n.collapsed);
    let Some(collapsing) = collapsing else { return };
    if collapsing {
        exit_note_edit(id);
    }
    let dark = g().dark.get();
    let en = g().set.borrow().en();
    let (win, full_rect) = {
        let mut notes = wg().notes.borrow_mut();
        let Some(entry) = notes.iter_mut().find(|n| n.id == id) else { return };
        entry.collapsed = collapsing;
        entry.editing = false;
        entry.win.set_collapsed(collapsing);
        entry.win.set_editing(false);
        entry.win.set_chrome_open(false);
        entry.win.set_cp_open(false);
        let md = entry.win.get_text().to_string();
        entry.win.set_preview_title(markdown::note_preview_title(&md, en).into());
        let rect = wg().store.borrow().get(id).map(|r| r.rect).unwrap_or([100, 100, 280, 220]);
        (entry.win.clone_strong(), rect)
    };
    let s = win.window().scale_factor();
    let wa = win::work_area_for_rect(rect4_to_win(full_rect));
    if collapsing {
        plat::set_compact_frame(win.window(), true, dark);
        let ch = px(COLLAPSED_H, s);
        let cr = widgets::clamp_widget_rect([full_rect[0], full_rect[1], full_rect[2], ch], wa, px(NOTE_MIN_W as f32, s), ch);
        apply_rect(win.window(), cr);
    } else {
        plat::set_compact_frame(win.window(), false, dark);
        let er = widgets::clamp_widget_rect(full_rect, wa, px(NOTE_MIN_W as f32, s), px(NOTE_MIN_H as f32, s));
        apply_rect(win.window(), er);
        render_note_by_id(id);
    }
    if let Some(rec) = wg().store.borrow_mut().get_mut(id) {
        rec.collapsed = collapsing;
    }
    save_store_now();
}

fn delete_note(id: &str) {
    if wg().active_note.borrow().as_deref() == Some(id) {
        *wg().active_note.borrow_mut() = None;
        hide_toolbar();
    }
    let removed = {
        let mut notes = wg().notes.borrow_mut();
        notes.iter().position(|n| n.id == id).map(|i| notes.remove(i))
    };
    wg().store.borrow_mut().remove_widget(&widgets::app_data_dir(), id);
    save_store_now();
    if let Some(entry) = removed {
        let _ = entry.win.hide();
        slint::Timer::single_shot(Duration::ZERO, move || drop(entry));
    }
}

fn on_note_moved(id: &str, r: RECT) {
    let collapsed = wg().notes.borrow().iter().find(|n| n.id == id).is_some_and(|n| n.collapsed);
    let mut width_changed = false;
    {
        let mut store = wg().store.borrow_mut();
        if let Some(rec) = store.get_mut(id) {
            if collapsed {
                rec.rect[0] = r.left;
                rec.rect[1] = r.top;
            } else {
                let nw = r.right - r.left;
                let nh = r.bottom - r.top;
                width_changed = nw != rec.rect[2];
                rec.rect = [r.left, r.top, nw, nh];
            }
        }
    }
    save_store_now();
    if width_changed && !collapsed {
        render_note_by_id(id);
    }
    if wg().active_note.borrow().as_deref() == Some(id) && g().set.borrow().note_toolbar {
        reposition_toolbar_for(id);
    }
}

// ---------- NoteToolbar ----------

fn ensure_toolbar() -> Option<NoteToolbar> {
    if let Some(tb) = wg().toolbar.borrow().as_ref() {
        return Some(tb.clone_strong());
    }
    let tb = NoteToolbar::new().ok()?;
    let dark = g().dark.get();
    plat::set_kind(tb.window(), plat::Kind::Toolbar);
    plat::set_compact_frame(tb.window(), true, dark);
    tb.set_dark(dark);
    tb.set_en(g().set.borrow().en());
    tb.on_format(apply_toolbar_op);
    *wg().toolbar.borrow_mut() = Some(tb.clone_strong());
    Some(tb)
}

fn reposition_toolbar_for(note_id: &str) {
    let Some(tb) = wg().toolbar.borrow().as_ref().map(|t| t.clone_strong()) else { return };
    let note_rect = {
        let notes = wg().notes.borrow();
        notes.iter().find(|n| n.id == note_id).and_then(|n| plat::rect_of(n.win.window()))
    };
    let Some(nr) = note_rect else { return };
    let s = tb.window().scale_factor();
    let wa = win::work_area_for_rect(nr);
    let (tw, th, gap) = (px(TB_W, s), px(TB_H, s), px(TB_GAP, s));
    let x = ((nr.left + nr.right - tw) / 2).clamp(wa.left, (wa.right - tw).max(wa.left));
    let above = nr.top - gap - th;
    let below = nr.bottom + gap;
    let y = if above >= wa.top {
        above
    } else if below + th <= wa.bottom {
        below
    } else {
        above.clamp(wa.top, (wa.bottom - th).max(wa.top))
    };
    apply_rect(tb.window(), [x, y, tw, th]);
}

fn show_toolbar_for(note_id: &str) {
    let Some(tb) = ensure_toolbar() else { return };
    reposition_toolbar_for(note_id);
    let _ = tb.show();
}

fn hide_toolbar() {
    if let Some(tb) = wg().toolbar.borrow().as_ref() {
        let _ = tb.hide();
    }
}

fn op_from_index(idx: i32) -> Option<FormatOp> {
    Some(match idx {
        0 => FormatOp::Bold,
        1 => FormatOp::Italic,
        2 => FormatOp::Strike,
        3 => FormatOp::Heading,
        4 => FormatOp::BulletList,
        5 => FormatOp::Checkbox,
        6 => FormatOp::Code,
        7 => FormatOp::Link,
        8 => FormatOp::Table,
        9 => FormatOp::Formula,
        _ => return None,
    })
}

/// Apply toolbar button `idx` to the active note without losing focus or clobbering the user's clipboard.
fn apply_toolbar_op(idx: i32) {
    let Some(op) = op_from_index(idx) else { return };
    let Some(id) = wg().active_note.borrow().clone() else { return };
    let note = {
        let notes = wg().notes.borrow();
        let Some(e) = notes.iter().find(|n| n.id == id && n.editing && !n.collapsed) else { return };
        e.win.clone_strong()
    };

    let saved = plat::clipboard_text_now();
    plat::set_clipboard_text_now(SEL_SENTINEL);
    note.invoke_probe_copy();
    let selected = match plat::clipboard_text_now() {
        Some(s) if s != SEL_SENTINEL => s,
        _ => String::new(),
    };
    let snippet = markdown::format_snippet_for_selection(&selected, op);
    plat::set_clipboard_text_now(&snippet);
    note.invoke_apply_paste();
    plat::restore_clipboard_text(saved);

    // Caret lands after the pasted snippet; step back into the empty marker pair / link URL.
    let left_steps = match op {
        FormatOp::Link => 1,
        FormatOp::Bold | FormatOp::Strike if selected.is_empty() => 2,
        FormatOp::Italic | FormatOp::Code | FormatOp::Formula if selected.is_empty() => 1,
        _ => 0,
    };
    for _ in 0..left_steps {
        note.window().dispatch_event(WindowEvent::KeyPressed { text: Key::LeftArrow.into() });
        note.window().dispatch_event(WindowEvent::KeyReleased { text: Key::LeftArrow.into() });
    }
    note.invoke_focus_editor();
    let md = note.get_text().to_string();
    on_note_text_edited(&id, &md);
}

// ---------- PhotoWidget ----------

fn spawn_photo(rec: widgets::WidgetRecord, img: Image) -> Result<(), slint::PlatformError> {
    let w = PhotoWidget::new()?;
    let dark = g().dark.get();
    let (glass, en) = {
        let s = g().set.borrow();
        (s.glass, s.en())
    };
    plat::set_kind(w.window(), plat::Kind::Widget);
    if let Some(h) = plat::hwnd_of(w.window()) {
        win::glass(h, dark);
    }
    w.set_pic(img);
    w.set_dark(dark);
    w.set_glass(glass);
    w.set_en(en);
    w.set_pinned(rec.pinned);
    w.set_collapsed(rec.collapsed);
    w.set_chrome_open(false);

    let s = w.window().scale_factor();
    let wa = win::work_area_for_rect(rect4_to_win(rec.rect));
    let full = photo_rect(rec.rect, photo_aspect_of(&rec), s, wa);
    if rec.collapsed {
        plat::set_compact_frame(w.window(), true, dark);
        let (cw, ch) = (px(PHOTO_COLLAPSED_W, s), px(COLLAPSED_H, s));
        let cr = widgets::clamp_widget_rect([full[0], full[1], cw, ch], wa, cw, ch);
        apply_rect(w.window(), cr);
    } else {
        apply_rect(w.window(), full);
    }
    plat::set_pinned(w.window(), rec.pinned);

    wire_photo_callbacks(&w, &rec.id);
    wg().photos.borrow_mut().push(PhotoEntry {
        id: rec.id,
        win: w.clone_strong(),
        collapsed: rec.collapsed,
        pinned: rec.pinned,
    });
    w.show()?;
    Ok(())
}

fn wire_photo_callbacks(w: &PhotoWidget, id: &str) {
    let id_de = id.to_string();
    plat::set_on_deactivate(w.window(), move || {
        if !g().modal.get() {
            set_photo_chrome(&id_de, false);
        }
    });
    let id_mv = id.to_string();
    plat::set_on_moved(w.window(), move |r| on_photo_moved(&id_mv, r));

    let id_ac = id.to_string();
    w.on_activate(move || activate_photo(&id_ac));

    let id_cl = id.to_string();
    w.on_collapse_chrome(move || set_photo_chrome(&id_cl, false));

    let id_mn = id.to_string();
    w.on_open_menu(move || {
        let id = id_mn.clone();
        slint::Timer::single_shot(Duration::ZERO, move || open_photo_menu(&id));
    });

    let id_pn = id.to_string();
    w.on_toggle_pin(move || toggle_photo_pin(&id_pn));

    let id_co = id.to_string();
    w.on_toggle_collapse(move || toggle_photo_collapse(&id_co));

    let id_x = id.to_string();
    w.on_close_widget(move || delete_photo(&id_x));

    let wm = w.as_weak();
    w.on_move_start(move || {
        if let Some(w) = wm.upgrade() {
            plat::start_move(w.window());
        }
    });
    let (wr, id_r) = (w.as_weak(), id.to_string());
    w.on_resize_start(move || {
        if let Some(w) = wr.upgrade() {
            let aspect = photo_aspect(&id_r);
            plat::start_resize(w.window(), PHOTO_MIN_W, PHOTO_MIN_H, aspect);
        }
    });
    enable_photo_drop(w, id);
}

fn enable_photo_drop(w: &PhotoWidget, id: &str) {
    let (ww, id_d) = (w.as_weak(), id.to_string());
    plat::enable_drop(w.window(), move |ev| {
        let Some(w) = ww.upgrade() else { return false };
        match ev {
            plat::DropEv::Over(_, _, files) => {
                let ok = files.len() == 1 && files[0].is_file() && widgets::is_supported_image(&files[0]);
                w.set_drop_hot(ok);
                ok
            }
            plat::DropEv::Leave => {
                w.set_drop_hot(false);
                true
            }
            plat::DropEv::Drop(_, _, files, _) => {
                w.set_drop_hot(false);
                if files.len() != 1 {
                    return false;
                }
                replace_photo_from_file(&id_d, &files[0])
            }
        }
    });
}

fn photo_aspect(id: &str) -> Option<f32> {
    match &wg().store.borrow().get(id)?.kind {
        widgets::WidgetKind::Photo { aspect, .. } => Some(*aspect),
        _ => None,
    }
}

fn activate_photo(id: &str) {
    let win = {
        let photos = wg().photos.borrow();
        let Some(e) = photos.iter().find(|p| p.id == id && !p.collapsed) else { return };
        e.win.set_chrome_open(true);
        e.win.clone_strong()
    };
    if !plat::offscreen() {
        plat::activate(win.window());
    }
    win.invoke_focus_keys();
}

fn set_photo_chrome(id: &str, open: bool) {
    if let Some(e) = wg().photos.borrow().iter().find(|p| p.id == id) {
        e.win.set_chrome_open(open);
    }
}

fn toggle_photo_pin(id: &str) {
    let (win, pinned) = {
        let mut photos = wg().photos.borrow_mut();
        let Some(e) = photos.iter_mut().find(|p| p.id == id) else { return };
        e.pinned = !e.pinned;
        e.win.set_pinned(e.pinned);
        (e.win.clone_strong(), e.pinned)
    };
    plat::set_pinned(win.window(), pinned);
    if let Some(rec) = wg().store.borrow_mut().get_mut(id) {
        rec.pinned = pinned;
    }
    save_store_now();
}

fn toggle_photo_collapse(id: &str) {
    let collapsing = wg().photos.borrow().iter().find(|p| p.id == id).map(|p| !p.collapsed);
    let Some(collapsing) = collapsing else { return };
    let dark = g().dark.get();
    let (win, full_rect) = {
        let mut photos = wg().photos.borrow_mut();
        let Some(e) = photos.iter_mut().find(|p| p.id == id) else { return };
        e.collapsed = collapsing;
        e.win.set_collapsed(collapsing);
        e.win.set_chrome_open(false);
        let rect = wg().store.borrow().get(id).map(|r| r.rect).unwrap_or([100, 100, 200, 150]);
        (e.win.clone_strong(), rect)
    };
    let aspect = wg().store.borrow().get(id).map_or(0.0, photo_aspect_of);
    let s = win.window().scale_factor();
    let wa = win::work_area_for_rect(rect4_to_win(full_rect));
    if collapsing {
        plat::set_compact_frame(win.window(), true, dark);
        let (cw, ch) = (px(PHOTO_COLLAPSED_W, s), px(COLLAPSED_H, s));
        let cr = widgets::clamp_widget_rect([full_rect[0], full_rect[1], cw, ch], wa, cw, ch);
        apply_rect(win.window(), cr);
    } else {
        plat::set_compact_frame(win.window(), false, dark);
        let er = photo_rect(full_rect, aspect, s, wa);
        apply_rect(win.window(), er);
    }
    if let Some(rec) = wg().store.borrow_mut().get_mut(id) {
        rec.collapsed = collapsing;
    }
    save_store_now();
}

fn delete_photo(id: &str) {
    let removed = {
        let mut photos = wg().photos.borrow_mut();
        photos.iter().position(|p| p.id == id).map(|i| photos.remove(i))
    };
    wg().store.borrow_mut().remove_widget(&widgets::app_data_dir(), id);
    save_store_now();
    if let Some(entry) = removed {
        let _ = entry.win.hide();
        slint::Timer::single_shot(Duration::ZERO, move || drop(entry));
    }
}

fn on_photo_moved(id: &str, r: RECT) {
    let collapsed = wg().photos.borrow().iter().find(|p| p.id == id).is_some_and(|p| p.collapsed);
    {
        let mut store = wg().store.borrow_mut();
        if let Some(rec) = store.get_mut(id) {
            if collapsed {
                rec.rect[0] = r.left;
                rec.rect[1] = r.top;
            } else {
                rec.rect = [r.left, r.top, r.right - r.left, r.bottom - r.top];
            }
        }
    }
    save_store_now();
}

fn replace_photo_from_file(id: &str, src: &Path) -> bool {
    if !widgets::is_supported_image(src) || !src.is_file() {
        return false;
    }
    let Some((iw, ih, rgba)) = win::load_image_rgba(src, MAX_PHOTO_DIM) else { return false };
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("png").to_ascii_lowercase();
    let base = widgets::app_data_dir();
    let media = widgets::media_dir(&base);
    if std::fs::create_dir_all(&media).is_err() {
        return false;
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let new_file = format!("{id}-{stamp}.{ext}");
    if std::fs::copy(src, media.join(&new_file)).is_err() {
        return false;
    }
    finish_photo_replace(id, new_file, iw, ih, &rgba);
    true
}

fn replace_photo_from_clipboard(id: &str) -> bool {
    let Some((iw, ih, rgba)) = win::clipboard_image_rgba() else { return false };
    let base = widgets::app_data_dir();
    let media = widgets::media_dir(&base);
    if std::fs::create_dir_all(&media).is_err() {
        return false;
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let new_file = format!("{id}-{stamp}.png");
    if plat::save_png(&media.join(&new_file), iw, ih, &rgba).is_err() {
        return false;
    }
    finish_photo_replace(id, new_file, iw, ih, &rgba);
    true
}

fn finish_photo_replace(id: &str, new_file: String, iw: u32, ih: u32, rgba: &[u8]) {
    let aspect = iw as f32 / ih as f32;
    let base = widgets::app_data_dir();
    let (win, collapsed) = {
        let photos = wg().photos.borrow();
        let Some(e) = photos.iter().find(|p| p.id == id) else { return };
        (e.win.clone_strong(), e.collapsed)
    };
    let s = win.window().scale_factor();
    let mut old_file = None;
    let mut new_rect = None;
    {
        let mut store = wg().store.borrow_mut();
        if let Some(rec) = store.get_mut(id) {
            if let widgets::WidgetKind::Photo { image_file, aspect: a } = &mut rec.kind {
                old_file = Some(image_file.clone());
                *image_file = new_file;
                *a = aspect;
            }
            let nr = photo_rect(rec.rect, aspect, s, win::work_area_for_rect(rect4_to_win(rec.rect)));
            rec.rect = nr;
            new_rect = Some(nr);
        }
    }
    if let Some(old) = old_file {
        let _ = std::fs::remove_file(widgets::media_dir(&base).join(old));
    }
    save_store_now();
    win.set_pic(rgba_to_image(iw, ih, rgba));
    if !collapsed {
        if let Some(r) = new_rect {
            apply_rect(win.window(), r);
        }
    }
}

fn open_photo_menu(id: &str) {
    let win = {
        let photos = wg().photos.borrow();
        let Some(e) = photos.iter().find(|p| p.id == id) else { return };
        e.win.clone_strong()
    };
    let Some(hwnd) = plat::hwnd_of(win.window()) else { return };
    let en = g().set.borrow().en();
    let t = |ru: &str, e: &str| if en { e.to_string() } else { ru.to_string() };
    let items = vec![
        (1, t("Заменить фото из файла…", "Replace photo from file…"), true),
        (2, t("Вставить из буфера", "Paste from clipboard"), true),
        (3, t("Открыть файл", "Open file"), true),
        (4, t("Сбросить пропорции", "Reset aspect ratio"), true),
    ];
    g().modal.set(true);
    let pick = plat::take_menu_pick().unwrap_or_else(|| win::popup_menu(hwnd, &items, g().dark.get()));
    match pick {
        1 => {
            if let Some(p) = shell::pick_image_file(hwnd, en) {
                replace_photo_from_file(id, &p);
            }
        }
        2 => {
            replace_photo_from_clipboard(id);
        }
        3 => {
            let file = wg().store.borrow().get(id).and_then(|r| match &r.kind {
                widgets::WidgetKind::Photo { image_file, .. } => Some(widgets::media_dir(&widgets::app_data_dir()).join(image_file)),
                _ => None,
            });
            if let Some(f) = file {
                win::open(&f);
            }
        }
        4 => reset_photo_aspect(id),
        _ => {}
    }
    g().modal.set(false);
}

fn reset_photo_aspect(id: &str) {
    let (win, collapsed) = {
        let photos = wg().photos.borrow();
        let Some(e) = photos.iter().find(|p| p.id == id) else { return };
        (e.win.clone_strong(), e.collapsed)
    };
    let s = win.window().scale_factor();
    let new_rect = {
        let mut store = wg().store.borrow_mut();
        let Some(rec) = store.get_mut(id) else { return };
        let widgets::WidgetKind::Photo { aspect, .. } = rec.kind else { return };
        let nr = photo_rect(rec.rect, aspect, s, win::work_area_for_rect(rect4_to_win(rec.rect)));
        rec.rect = nr;
        nr
    };
    save_store_now();
    if !collapsed {
        apply_rect(win.window(), new_rect);
    }
}

// ---------- Accessors for headless script runner (script_v12.rs) ----------

pub(crate) fn note_count() -> usize {
    wg().notes.borrow().len()
}

pub(crate) fn photo_count() -> usize {
    wg().photos.borrow().len()
}

pub(crate) fn note_window(idx: usize) -> Option<NoteWidget> {
    wg().notes.borrow().get(idx).map(|n| n.win.clone_strong())
}

pub(crate) fn photo_window(idx: usize) -> Option<PhotoWidget> {
    wg().photos.borrow().get(idx).map(|p| p.win.clone_strong())
}

pub(crate) fn toolbar_window() -> Option<NoteToolbar> {
    wg().toolbar.borrow().as_ref().map(|t| t.clone_strong())
}

pub(crate) fn note_id(idx: usize) -> Option<String> {
    wg().notes.borrow().get(idx).map(|n| n.id.clone())
}

pub(crate) fn photo_id(idx: usize) -> Option<String> {
    wg().photos.borrow().get(idx).map(|p| p.id.clone())
}

/// Logical window coords (x, y) of the K-th checkbox or link in note `idx`, failing if missing or scrolled off-screen.
pub(crate) fn note_hit_point(idx: usize, is_link: bool, k: usize) -> Result<(NoteWidget, f32, f32), String> {
    let notes = wg().notes.borrow();
    let entry = notes.get(idx).ok_or_else(|| format!("no note {idx}"))?;
    let hit = entry
        .hits
        .iter()
        .filter(|h| matches!((is_link, &h.kind), (false, HitKind::Checkbox { .. }) | (true, HitKind::Link { .. })))
        .nth(k)
        .ok_or_else(|| format!("note {idx} has no {} {k}", if is_link { "link" } else { "checkbox" }))?;
    let cx = hit.x + hit.w * 0.5;
    let cy = hit.y + hit.h * 0.5;
    let scroll_y = entry.win.get_scroll_y();
    let view_x = entry.win.get_view_x();
    let view_y = entry.win.get_view_y();
    let view_w = entry.win.get_view_w();
    let view_h = entry.win.get_view_h();
    let y_vis = cy + scroll_y;
    if y_vis < 0.0 || y_vis > view_h || cx < 0.0 || cx > view_w {
        return Err(format!(
            "note {idx} {} {k} at ({cx:.1}, {y_vis:.1}) outside viewport 0..{view_w:.1} x 0..{view_h:.1} (scroll_y={scroll_y:.1})",
            if is_link { "link" } else { "checkbox" }
        ));
    }
    Ok((entry.win.clone_strong(), view_x + cx, view_y + y_vis))
}
