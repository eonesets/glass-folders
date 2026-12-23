// Кратко: команды v1.2 для headless UI-сценариев (v1.2). Вынесено из script.rs.

use std::path::Path;

use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::ComponentHandle;

use crate::plat::{self, Ptr};
use crate::{model, widgets, widgets_ui, Panel};

#[derive(Clone, Debug)]
pub(super) enum CmdV12 {
    Deactivate(String),
    PickFile(String),
    ClipImg(u32, u32),
    ClipTextSet(String),
    ClipTextIs(String),
    Chrome(String, bool),
    Collapsed(String, bool),
    NoteCount(usize),
    PhotoCount(usize),
    NoteText(usize, String),
    NoteEdit(usize, bool),
    ClickHit { note: usize, is_link: bool, k: usize },
    WidgetJson { id: String, field: String, value: String },
    RectSaved(String),
    LastUrl(Option<String>),
    LastLaunch(Option<String>),
    Wheel(String, i16),
    WidgetFile(String, bool),
    NoteToolbar(bool),
    AddWidget(String),
    SidebarExpanded(bool),
    SidebarApps(usize),
    SidebarApp(usize, String),
    SidebarFloatPos(i32, i32),
    SidebarOpt(String, i32),
    SidebarEdge(i32),
    SidebarFloating(bool),
}

fn parse_bool_word(s: &str, on: &str, off: &str) -> Result<bool, String> {
    if s == on {
        Ok(true)
    } else if s == off {
        Ok(false)
    } else {
        Err(format!("expected '{on}' or '{off}', got '{s}'"))
    }
}

fn parse_usize(s: Option<&str>) -> Result<usize, String> {
    s.ok_or_else(|| "missing index".to_string())?.parse::<usize>().map_err(|e| e.to_string())
}

/// Parse a v1.2 command line (`word`, `rest`). Returns `Ok(None)` if `word` is not a v1.2 command.
pub(super) fn parse_v12(word: &str, rest: &str) -> Result<Option<CmdV12>, String> {
    let mut a = rest.split_whitespace();
    let cmd = match word {
        "deactivate" => CmdV12::Deactivate(rest.into()),
        "pickfile" => CmdV12::PickFile(rest.into()),
        "clipimg" => {
            let w = a.next().ok_or("missing width")?.parse::<u32>().map_err(|e| e.to_string())?;
            let h = a.next().ok_or("missing height")?.parse::<u32>().map_err(|e| e.to_string())?;
            CmdV12::ClipImg(w, h)
        }
        "cliptext" => {
            let (sub, val) = rest.split_once(char::is_whitespace).ok_or("expected: cliptext set|is TEXT")?;
            match sub {
                "set" => CmdV12::ClipTextSet(val.trim().into()),
                "is" => CmdV12::ClipTextIs(val.trim().into()),
                _ => return Err(format!("expected 'set' or 'is', got '{sub}'")),
            }
        }
        "chrome" => {
            let (t, st) = rest.rsplit_once(char::is_whitespace).ok_or("expected: chrome TARGET open|closed")?;
            CmdV12::Chrome(t.trim().into(), parse_bool_word(st.trim(), "open", "closed")?)
        }
        "collapsed" => {
            let (t, st) = rest.rsplit_once(char::is_whitespace).ok_or("expected: collapsed TARGET on|off")?;
            CmdV12::Collapsed(t.trim().into(), parse_bool_word(st.trim(), "on", "off")?)
        }
        "notecount" => CmdV12::NoteCount(parse_usize(Some(rest))?),
        "photocount" => CmdV12::PhotoCount(parse_usize(Some(rest))?),
        "notetext" => {
            let (idx_s, needle) = rest.split_once(char::is_whitespace).ok_or("expected: notetext N CONTAINS")?;
            CmdV12::NoteText(parse_usize(Some(idx_s))?, needle.trim().into())
        }
        "noteedit" => {
            let idx = parse_usize(a.next())?;
            let st = a.next().ok_or("expected: noteedit N on|off")?;
            CmdV12::NoteEdit(idx, parse_bool_word(st, "on", "off")?)
        }
        "clickhit" => parse_clickhit(&mut a)?,
        "widgetjson" => {
            let id = a.next().ok_or("missing widget id")?.to_string();
            let field = a.next().ok_or("missing field")?.to_string();
            let value = a.next().ok_or("missing value")?.to_string();
            CmdV12::WidgetJson { id, field, value }
        }
        "rectsaved" => CmdV12::RectSaved(rest.into()),
        "lasturl" => CmdV12::LastUrl((rest != "none").then(|| rest.into())),
        "lastlaunch" => CmdV12::LastLaunch((rest != "none").then(|| rest.into())),
        "wheel" => {
            let (t, d) = rest.rsplit_once(char::is_whitespace).ok_or("expected: wheel TARGET DELTA")?;
            let delta = d.trim().parse::<i16>().map_err(|e| e.to_string())?;
            CmdV12::Wheel(t.trim().into(), delta)
        }
        "widgetfile" => {
            let (sub, rel) = rest.split_once(char::is_whitespace).ok_or("expected: widgetfile exists|missing REL")?;
            CmdV12::WidgetFile(rel.trim().into(), parse_bool_word(sub, "exists", "missing")?)
        }
        "notetoolbar" => CmdV12::NoteToolbar(parse_bool_word(rest, "on", "off")?),
        "addwidget" => CmdV12::AddWidget(rest.trim().into()),
        "sidebarexpanded" => CmdV12::SidebarExpanded(parse_bool_word(rest, "on", "off")?),
        "sidebarapps" => CmdV12::SidebarApps(parse_usize(Some(rest))?),
        "sidebarapp" => {
            let idx = parse_usize(a.next())?;
            let name = a.next().ok_or("expected: sidebarapp INDEX NAME")?;
            CmdV12::SidebarApp(idx, name.to_string())
        }
        "sidebarfloatpos" => {
            let x = a.next().ok_or("missing x")?.parse::<i32>().map_err(|e| e.to_string())?;
            let y = a.next().ok_or("missing y")?.parse::<i32>().map_err(|e| e.to_string())?;
            CmdV12::SidebarFloatPos(x, y)
        }
        "sidebaropt" => {
            let key = a.next().ok_or("expected: sidebaropt KEY VALUE")?.to_string();
            let v = a.next().ok_or("expected: sidebaropt KEY VALUE")?.parse::<i32>().map_err(|e| e.to_string())?;
            CmdV12::SidebarOpt(key, v)
        }
        "sidebaredge" => {
            CmdV12::SidebarEdge(rest.trim().parse::<i32>().map_err(|e| e.to_string())?)
        }
        "sidebarfloating" => CmdV12::SidebarFloating(parse_bool_word(rest, "on", "off")?),
        _ => return Ok(None),
    };
    Ok(Some(cmd))
}

fn parse_clickhit<'a>(a: &mut impl Iterator<Item = &'a str>) -> Result<CmdV12, String> {
    if a.next() != Some("note") {
        return Err("expected: clickhit note N checkbox|link K".into());
    }
    let note = parse_usize(a.next())?;
    let is_link = match a.next() {
        Some("checkbox") => false,
        Some("link") => true,
        other => return Err(format!("expected 'checkbox' or 'link', got {other:?}")),
    };
    let k = parse_usize(a.next())?;
    Ok(CmdV12::ClickHit { note, is_link, k })
}

/// Find a pinned folder panel by folder name.
pub(super) fn pinned_panel(name: &str) -> Option<Panel> {
    crate::all_panels().into_iter().find_map(|(p, a)| {
        let st = a.borrow();
        let hit = st.pinned && st.folder.as_ref().is_some_and(|f| f.dir.file_name().is_some_and(|n| n.to_string_lossy() == name));
        hit.then_some(p)
    })
}

/// Resolve v1.2 window targets (`pinned NAME`, `note N`, `photo N`, `toolbar`).
pub(super) fn with_window_v12<R>(head: &str, tail: &str, f: impl FnOnce(&slint::Window) -> R) -> Option<Result<R, String>> {
    match head {
        "pinned" => Some(pinned_panel(tail).map(|p| f(p.window())).ok_or_else(|| format!("no pinned panel {tail}"))),
        "note" => Some(
            tail.parse::<usize>()
                .map_err(|e| e.to_string())
                .and_then(|i| widgets_ui::note_window(i).ok_or_else(|| format!("no note {i}")))
                .map(|w| f(w.window())),
        ),
        "photo" => Some(
            tail.parse::<usize>()
                .map_err(|e| e.to_string())
                .and_then(|i| widgets_ui::photo_window(i).ok_or_else(|| format!("no photo {i}")))
                .map(|w| f(w.window())),
        ),
        "toolbar" => Some(widgets_ui::toolbar_window().map(|t| f(t.window())).ok_or_else(|| "no toolbar".into())),
        "sidebar" => Some(crate::sidebar_ui::with_window(f).ok_or_else(|| "no sidebar".into())),
        _ => None,
    }
}

/// Dispatch `Ctrl+<ch>` (e.g. `Ctrl+a`) on `w`; returns true if handled.
pub(super) fn dispatch_combo_key(w: &slint::Window, name: &str) -> bool {
    let Some(rest) = name.strip_prefix("Ctrl+") else { return false };
    if rest.chars().count() != 1 {
        return false;
    }
    let ch: slint::SharedString = rest.to_ascii_lowercase().into();
    w.dispatch_event(WindowEvent::KeyPressed { text: Key::Control.into() });
    w.dispatch_event(WindowEvent::KeyPressed { text: ch.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text: ch });
    w.dispatch_event(WindowEvent::KeyReleased { text: Key::Control.into() });
    true
}

/// Execute one v1.2 command.
pub(super) fn exec_v12(
    cmd: &CmdV12,
    desktop: &Path,
    with_win: &dyn Fn(&str, &mut dyn FnMut(&slint::Window)) -> Result<(), String>,
) -> Result<(), String> {
    match cmd {
        CmdV12::Deactivate(t) => exec_window_op(t, "deactivate", with_win, plat::trigger_deactivate),
        CmdV12::Wheel(t, delta) => exec_window_op(t, "wheel", with_win, |w| plat::inject_wheel(w, *delta)),
        CmdV12::PickFile(rel) => Ok(plat::set_file_pick(Some(desktop.join(rel)))),
        CmdV12::ClipImg(w, h) => Ok(set_synthetic_clip_img(*w, *h)),
        CmdV12::ClipTextSet(t) => Ok(plat::set_test_clipboard_text(t)),
        CmdV12::ClipTextIs(want) => check_eq("clipboard text", plat::test_clipboard_text().as_deref(), Some(want.as_str())),
        CmdV12::Chrome(t, want) => check_chrome(t, *want),
        CmdV12::Collapsed(t, want) => check_collapsed(t, *want),
        CmdV12::NoteCount(want) => check_eq("notecount", widgets_ui::note_count(), *want),
        CmdV12::PhotoCount(want) => check_eq("photocount", widgets_ui::photo_count(), *want),
        CmdV12::NoteText(idx, needle) => check_note_text(*idx, needle),
        CmdV12::NoteEdit(idx, want) => check_note_edit(*idx, *want),
        CmdV12::ClickHit { note, is_link, k } => exec_clickhit(*note, *is_link, *k),
        CmdV12::WidgetJson { id, field, value } => check_widget_json(id, field, value),
        CmdV12::RectSaved(t) => check_rect_saved(t),
        CmdV12::LastUrl(want) => check_eq("lasturl", plat::last_opened_url().as_deref(), want.as_deref()),
        CmdV12::LastLaunch(want) => check_last_launch(want.as_deref()),
        CmdV12::WidgetFile(rel, want) => check_widget_file(rel, *want),
        CmdV12::NoteToolbar(want) => check_note_toolbar(*want),
        CmdV12::AddWidget(kind) => {
            if !matches!(kind.as_str(), "note" | "photo_file" | "photo_clip") {
                return Err(format!("addwidget: expected note|photo_file|photo_clip, got {kind:?}"));
            }
            widgets_ui::handle_create_widget(kind, None, None);
            Ok(())
        }
        CmdV12::SidebarExpanded(want) => {
            if !crate::sidebar_ui::exists() {
                return Err("no sidebar".into());
            }
            check_eq("sidebar expanded", crate::sidebar_ui::is_expanded(), *want)
        }
        CmdV12::SidebarApps(want) => check_eq("sidebar apps", crate::sidebar_ui::app_count(), *want),
        CmdV12::SidebarApp(idx, name) => {
            let paths = crate::sidebar_ui::app_paths();
            let got = paths.get(*idx).map(|p| Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
            check_eq(&format!("sidebar app {idx}"), got.as_deref(), Some(name.as_str()))
        }
        CmdV12::SidebarFloatPos(x, y) => {
            let got = model::load_settings().sidebar_float_pos.ok_or("sidebar_float_pos is not saved")?;
            if (got[0] - x).abs() > 2 || (got[1] - y).abs() > 2 {
                return Err(format!("sidebar_float_pos = {got:?}, expected near [{x}, {y}]"));
            }
            Ok(())
        }
        CmdV12::SidebarOpt(key, want) => {
            let s = crate::g().set.borrow();
            let got = match key.as_str() {
                "sidebar_pos" => s.sidebar_pos,
                "sidebar_floating" => s.sidebar_floating as i32,
                "sidebar_icons" => s.sidebar_icons as i32,
                _ => return Err(format!("sidebaropt: unknown key {key:?}")),
            };
            check_eq(&format!("setting {key}"), got, *want)
        }
        CmdV12::SidebarEdge(want) => check_eq("sidebar edge", crate::sidebar_ui::edge(), *want),
        CmdV12::SidebarFloating(want) => {
            check_eq("sidebar floating", crate::sidebar_ui::is_floating(), *want)
        }
    }
}

fn check_eq<T: PartialEq + std::fmt::Debug>(label: &str, got: T, want: T) -> Result<(), String> {
    if got != want {
        return Err(format!("{label} = {got:?}, expected {want:?}"));
    }
    Ok(())
}

fn exec_window_op(
    t: &str,
    label: &str,
    with_win: &dyn Fn(&str, &mut dyn FnMut(&slint::Window)) -> Result<(), String>,
    op: impl Fn(&slint::Window) -> bool,
) -> Result<(), String> {
    let mut ok = false;
    with_win(t, &mut |w| ok = op(w))?;
    ok.then_some(()).ok_or_else(|| format!("{label} failed on {t}"))
}

fn set_synthetic_clip_img(w: u32, h: u32) {
    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for _ in 0..(w as usize) * (h as usize) {
        rgba.extend_from_slice(&[64, 150, 230, 255]);
    }
    plat::set_test_clipboard_image(Some((w, h, rgba)));
}

fn check_note_text(idx: usize, needle: &str) -> Result<(), String> {
    let w = widgets_ui::note_window(idx).ok_or_else(|| format!("no note {idx}"))?;
    let txt = w.get_text();
    txt.contains(needle).then_some(()).ok_or_else(|| format!("note {idx} text {txt:?} does not contain {needle:?}"))
}

fn check_note_edit(idx: usize, want: bool) -> Result<(), String> {
    let w = widgets_ui::note_window(idx).ok_or_else(|| format!("no note {idx}"))?;
    check_eq(&format!("note {idx} editing"), w.get_editing(), want)
}

fn exec_clickhit(note: usize, is_link: bool, k: usize) -> Result<(), String> {
    let (win, x, y) = widgets_ui::note_hit_point(note, is_link, k)?;
    let w = win.window();
    plat::inject(w, Ptr::Move, x, y);
    plat::inject(w, Ptr::Down(PointerEventButton::Left), x, y);
    plat::inject(w, Ptr::Up(PointerEventButton::Left), x, y);
    Ok(())
}

fn check_widget_file(rel: &str, want: bool) -> Result<(), String> {
    let on = widgets::app_data_dir().join(rel).exists();
    (on == want)
        .then_some(())
        .ok_or_else(|| format!("widgetfile {rel} {}", if on { "exists" } else { "missing" }))
}

fn check_note_toolbar(want: bool) -> Result<(), String> {
    check_eq("settings.json note_toolbar", model::load_settings().note_toolbar, want)?;
    let (p, _) = crate::main_panel().ok_or("no panel")?;
    check_eq("panel note_toolbar", p.get_note_toolbar(), want)
}

fn check_chrome(t: &str, want: bool) -> Result<(), String> {
    let (head, tail) = t.split_once(' ').map_or((t, ""), |(a, b)| (a, b.trim()));
    let got = match head {
        "pinned" => pinned_panel(tail).ok_or_else(|| format!("no pinned panel {tail}"))?.get_chrome_open(),
        "note" => {
            let i = tail.parse::<usize>().map_err(|e| e.to_string())?;
            widgets_ui::note_window(i).ok_or_else(|| format!("no note {i}"))?.get_chrome_open()
        }
        "photo" => {
            let i = tail.parse::<usize>().map_err(|e| e.to_string())?;
            widgets_ui::photo_window(i).ok_or_else(|| format!("no photo {i}"))?.get_chrome_open()
        }
        _ => return Err(format!("chrome not supported for '{t}'")),
    };
    if got != want {
        return Err(format!("chrome {t} = {got}, expected {want}"));
    }
    Ok(())
}

fn check_collapsed(t: &str, want: bool) -> Result<(), String> {
    let (head, tail) = t.split_once(' ').map_or((t, ""), |(a, b)| (a, b.trim()));
    let got = match head {
        "note" => {
            let i = tail.parse::<usize>().map_err(|e| e.to_string())?;
            widgets_ui::note_window(i).ok_or_else(|| format!("no note {i}"))?.get_collapsed()
        }
        "photo" => {
            let i = tail.parse::<usize>().map_err(|e| e.to_string())?;
            widgets_ui::photo_window(i).ok_or_else(|| format!("no photo {i}"))?.get_collapsed()
        }
        _ => return Err(format!("collapsed not supported for '{t}'")),
    };
    if got != want {
        return Err(format!("collapsed {t} = {got}, expected {want}"));
    }
    Ok(())
}

fn check_widget_json(id: &str, field: &str, value: &str) -> Result<(), String> {
    let store = widgets::load_store(&widgets::app_data_dir());
    let resolved = if let Some(n) = id.strip_prefix("note:") {
        let i = n.parse::<usize>().map_err(|e| e.to_string())?;
        widgets_ui::note_id(i).ok_or_else(|| format!("no live note:{i}"))?
    } else if let Some(n) = id.strip_prefix("photo:") {
        let i = n.parse::<usize>().map_err(|e| e.to_string())?;
        widgets_ui::photo_id(i).ok_or_else(|| format!("no live photo:{i}"))?
    } else {
        id.to_string()
    };
    let rec = store.get(&resolved).ok_or_else(|| format!("widget {resolved} not in widgets.json"))?;
    match field {
        "color" => {
            let widgets::WidgetKind::Note { color, .. } = &rec.kind else {
                return Err(format!("{resolved} is not a note"));
            };
            let got = color.as_deref().unwrap_or("none");
            if !got.eq_ignore_ascii_case(value) {
                return Err(format!("widget {resolved} color = {got}, expected {value}"));
            }
        }
        "pinned" => {
            let want = parse_bool_word(value, "true", "false")?;
            if rec.pinned != want {
                return Err(format!("widget {resolved} pinned = {}, expected {want}", rec.pinned));
            }
        }
        "collapsed" => {
            let want = parse_bool_word(value, "true", "false")?;
            if rec.collapsed != want {
                return Err(format!("widget {resolved} collapsed = {}, expected {want}", rec.collapsed));
            }
        }
        "aspect" => {
            let widgets::WidgetKind::Photo { aspect, .. } = &rec.kind else {
                return Err(format!("{resolved} is not a photo"));
            };
            let want = value.parse::<f32>().map_err(|e| e.to_string())?;
            if (*aspect - want).abs() > 0.02 {
                return Err(format!("widget {resolved} aspect = {aspect:.4}, expected {want:.4} +-0.02"));
            }
        }
        _ => return Err(format!("unknown widgetjson field '{field}'")),
    }
    Ok(())
}

fn check_rect_saved(t: &str) -> Result<(), String> {
    let (head, tail) = t.split_once(' ').map_or((t, ""), |(a, b)| (a, b.trim()));
    let idx = tail.parse::<usize>().map_err(|e| e.to_string())?;
    let (id, real) = match head {
        "note" => {
            let id = widgets_ui::note_id(idx).ok_or_else(|| format!("no note {idx}"))?;
            let w = widgets_ui::note_window(idx).ok_or_else(|| format!("no note {idx}"))?;
            (id, plat::rect_of(w.window()).ok_or("no window rect")?)
        }
        "photo" => {
            let id = widgets_ui::photo_id(idx).ok_or_else(|| format!("no photo {idx}"))?;
            let w = widgets_ui::photo_window(idx).ok_or_else(|| format!("no photo {idx}"))?;
            (id, plat::rect_of(w.window()).ok_or("no window rect")?)
        }
        _ => return Err(format!("rectsaved not supported for '{t}'")),
    };
    let store = widgets::load_store(&widgets::app_data_dir());
    let rec = store.get(&id).ok_or_else(|| format!("widget {id} missing from widgets.json"))?;
    let [sx, sy, sw, sh] = rec.rect;
    let saved = [sx, sy, sx + sw, sy + sh];
    let got = [real.left, real.top, real.right, real.bottom];
    if (0..4).any(|i| (got[i] - saved[i]).abs() > 1) {
        return Err(format!("rectsaved {t}: OS {got:?} != saved {saved:?}"));
    }
    Ok(())
}

fn check_last_launch(want: Option<&str>) -> Result<(), String> {
    let got = plat::last_launched_path();
    match (want, got) {
        (None, None) => Ok(()),
        (None, Some(p)) => Err(format!("lastlaunch = {}, expected none", p.display())),
        (Some(w), None) => Err(format!("lastlaunch = none, expected {w}")),
        (Some(w), Some(p)) => {
            let ok = p.file_name().is_some_and(|n| n.to_string_lossy() == w)
                || p.file_stem().is_some_and(|n| n.to_string_lossy() == w);
            if !ok {
                return Err(format!("lastlaunch = {}, expected {w}", p.display()));
            }
            Ok(())
        }
    }
}
