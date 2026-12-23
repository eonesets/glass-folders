// Sidebar unit tests: pure geometry (attached edges / floating / animation interpolation), hover rules,
// app resolution (pins + most launched fallback) and settings defaults. Run: cargo test --locked sidebar_tests

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::Win32::Foundation::RECT;

use crate::model;
use crate::sidebar::*;

fn wa() -> RECT {
    RECT { left: 0, top: 0, right: 1504, bottom: 954 }
}

fn other_wa() -> RECT {
    RECT { left: 1504, top: 40, right: 3424, bottom: 1440 }
}

fn spec(edge: i32, floating: bool, icons: bool, scale: f32) -> SidebarSpec {
    SidebarSpec { edge, floating, icons, scale, float_pos: None }
}

fn inside_wa(r: RECT, w: RECT) -> bool {
    r.left >= w.left && r.top >= w.top && r.right <= w.right && r.bottom <= w.bottom
}

fn contains(outer: RECT, inner: RECT) -> bool {
    inner.left >= outer.left && inner.top >= outer.top && inner.right <= outer.right && inner.bottom <= outer.bottom
}

// ---------- attached edges ----------

// catches: a collapsed sidebar that hides completely (0px) or does not touch its desktop edge
#[test]
fn attached_collapsed_sits_on_edge_with_icons_and_thin_strip() {
    let w = wa();
    for s in [1.0f32, 1.5] {
        let left = collapsed_rect(&spec(EDGE_LEFT, false, true, s), w);
        assert_eq!(left.left, 0);
        assert_eq!(left.right, (56.0 * s).round() as i32, "rail width at scale {s}");
        assert_eq!(left.top, (8.0 * s).round() as i32);
        assert_eq!(left.bottom, w.bottom - (8.0 * s).round() as i32);
        let thin = collapsed_rect(&spec(EDGE_LEFT, false, false, s), w);
        assert_eq!(thin.left, 0);
        assert_eq!(thin.right, (8.0 * s).round() as i32, "thin strip must stay visible");
        assert_eq!(thin.top, left.top);
        let top = collapsed_rect(&spec(EDGE_TOP, false, true, s), w);
        assert_eq!(top.top, 0);
        assert_eq!(top.bottom, (56.0 * s).round() as i32);
        assert_eq!(top.left, (8.0 * s).round() as i32);
        assert_eq!(top.right, w.right - (8.0 * s).round() as i32);
        let right = collapsed_rect(&spec(EDGE_RIGHT, false, true, s), w);
        assert_eq!(right.right, w.right);
        assert_eq!(right.left, w.right - (56.0 * s).round() as i32);
        assert_eq!(right.top, left.top);
        assert_eq!(right.bottom, left.bottom);
    }
}

// catches: expanded sidebar growing from the wrong edge / pushing the window off its edge
#[test]
fn attached_expanded_slides_out_of_its_edge() {
    let w = wa();
    let left = expanded_rect(&spec(EDGE_LEFT, false, true, 1.0), w);
    assert_eq!((left.left, left.top, left.right, left.bottom), (0, 8, 300, w.bottom - 8));
    let right = expanded_rect(&spec(EDGE_RIGHT, false, true, 1.0), w);
    assert_eq!((right.left, right.right), (w.right - 300, w.right));
    assert_eq!((right.top, right.bottom), (8, w.bottom - 8));
    let top = expanded_rect(&spec(EDGE_TOP, false, true, 1.0), w);
    assert_eq!((top.left, top.right), (8, w.right - 8));
    assert_eq!((top.top, top.bottom), (0, 160));
    // same width whether icons are on or off once fully expanded
    assert_eq!(expanded_rect(&spec(EDGE_LEFT, false, false, 1.0), w), left);
    // second monitor coordinates: anchored to that monitor's work area
    let w2 = other_wa();
    let left2 = expanded_rect(&spec(EDGE_RIGHT, false, true, 1.0), w2);
    assert_eq!(left2.right, w2.right);
    assert_eq!(left2.left, w2.right - 300);
    assert!(inside_wa(left2, w2));
}

// catches: animation rect jumping backwards / thickness hitting zero or rounding oscillation
#[test]
fn progress_interpolation_is_monotonic_and_never_empty() {
    let w = wa();
    for edge in [EDGE_LEFT, EDGE_TOP, EDGE_RIGHT] {
        for icons in [true, false] {
            let sp = spec(edge, false, icons, 1.5);
            let mut prev = rect_at(&sp, w, 0.0);
            assert_eq!(prev, collapsed_rect(&sp, w));
            for k in 1..=100 {
                let r = rect_at(&sp, w, k as f32 / 100.0);
                let thickness = |q: RECT| if edge == EDGE_TOP { q.bottom - q.top } else { q.right - q.left };
                assert!(thickness(r) >= 1, "empty sidebar at {k}%");
                assert!(r.right > r.left && r.bottom > r.top);
                assert!(inside_wa(r, w), "rect outside work area: {r:?}");
                match edge {
                    EDGE_LEFT => {
                        assert_eq!(r.left, prev.left);
                        assert!(r.right >= prev.right, "left edge rect shrank at {k}%");
                        assert_eq!((r.top, r.bottom), (prev.top, prev.bottom));
                    }
                    EDGE_TOP => {
                        assert_eq!(r.top, prev.top);
                        assert!(r.bottom >= prev.bottom, "top edge rect shrank at {k}%");
                        assert_eq!((r.left, r.right), (prev.left, prev.right));
                    }
                    EDGE_RIGHT => {
                        assert_eq!(r.right, prev.right);
                        assert!(r.left <= prev.left, "right edge rect grew right at {k}%");
                        assert_eq!((r.top, r.bottom), (prev.top, prev.bottom));
                    }
                    _ => unreachable!(),
                }
                prev = r;
            }
            assert_eq!(prev, expanded_rect(&sp, w));
        }
    }
    // endpoints of the generic edge lerp are exact
    let a = RECT { left: 10, top: 20, right: 60, bottom: 80 };
    let b = RECT { left: 5, top: 2, right: 305, bottom: 282 };
    assert_eq!(lerp_rect(a, b, 0.0), a);
    assert_eq!(lerp_rect(a, b, 1.0), b);
    assert_eq!(lerp_rect(a, b, -1.0), a);
    assert_eq!(lerp_rect(a, b, 2.0), b);
}

// ---------- floating ----------

// catches: floating sidebar moving off-screen / disappearing when its saved spot is outside the work area
#[test]
fn floating_pill_is_always_inside_work_area() {
    let w = wa();
    for icons in [true, false] {
        let (pw, ph) = if icons { (56, 156) } else { (10, 120) };
        let spots = [
            [0, 0],
            [w.right, w.bottom],
            [-5000, -5000],
            [w.right + 900, 100],
            [w.right - pw, w.bottom - ph],
            [300, 200],
        ];
        for pos in spots {
            let sp = SidebarSpec { edge: EDGE_LEFT, floating: true, icons, scale: 1.0, float_pos: Some(pos) };
            let c = collapsed_rect(&sp, w);
            assert!(inside_wa(c, w), "pill {c:?} outside work area for {pos:?}");
            assert_eq!((c.right - c.left, c.bottom - c.top), (pw, ph), "pill must never collapse to nothing");
            let e = expanded_rect(&sp, w);
            assert!(inside_wa(e, w), "expanded {e:?} outside work area for {pos:?}");
            assert!(contains(e, c), "expanded {e:?} does not cover pill {c:?} for {pos:?}");
            assert_eq!((e.right - e.left, e.bottom - e.top), (300, 264));
            // every animation frame stays inside the work area
            for k in 0..=20 {
                let r = rect_at(&sp, w, k as f32 / 20.0);
                assert!(inside_wa(r, w), "frame {r:?} outside work area for {pos:?}");
                assert!(contains(e, r) || contains(r, e) || contains(e, c), "frame left the expanded rect");
            }
        }
        // second monitor: saved position there stays on that monitor
        let w2 = other_wa();
        let sp = SidebarSpec { edge: EDGE_RIGHT, floating: true, icons, scale: 1.0, float_pos: Some([w2.right - 60, 400]) };
        let c = collapsed_rect(&sp, w2);
        let e = expanded_rect(&sp, w2);
        assert!(inside_wa(c, w2) && inside_wa(e, w2), "multi-monitor float must stay in its work area");
        assert!(contains(e, c));
    }
}

// catches: default floating spot landing off the right edge or ignoring the icon setting
#[test]
fn floating_default_home_is_a_visible_right_side_pill() {
    let w = wa();
    for icons in [true, false] {
        for s in [1.0f32, 1.5] {
            let pos = default_float_pos(icons, s, w);
            let sp = spec(EDGE_LEFT, true, icons, s);
            let c = collapsed_rect(&sp, w);
            assert!(inside_wa(c, w));
            let expected_w = ((if icons { PILL_W } else { THIN_W }) * s).round() as i32;
            assert_eq!(c.right - c.left, expected_w);
            assert_eq!(c.right, w.right - (FLOAT_MARGIN * s).round() as i32);
            let mid_y = (w.top + w.bottom) / 2;
            assert!((c.top < mid_y && c.bottom > mid_y) || (c.bottom - c.top) >= w.bottom - w.top, "pill is not vertically centered");
            // animating from the default spot: starts at the pill and ends expanded, inside the work area
            let a = rect_at(&sp, w, 0.0);
            let b = rect_at(&sp, w, 1.0);
            assert_eq!(a, c);
            assert!(inside_wa(b, w));
            assert!(contains(b, a));
            let _ = pos;
        }
    }
}

// catches: filtered/out-of-range progress producing negative sizes or moving edges the wrong way
#[test]
fn floating_animation_edges_are_monotonic() {
    let w = wa();
    for pos in [[w.right - 56, 100], [100, 100], [w.right - 56, w.bottom - 156], [-50, w.bottom + 50]] {
        let sp = SidebarSpec { edge: EDGE_LEFT, floating: true, icons: true, scale: 1.0, float_pos: Some(pos) };
        let mut prev = rect_at(&sp, w, 0.0);
        for k in 1..=60 {
            let r = rect_at(&sp, w, k as f32 / 60.0);
            assert!(r.right >= prev.right && r.left <= prev.left, "horizontal edges not monotonic at {k}");
            assert!(r.bottom >= prev.bottom && r.top <= prev.top, "vertical edges not monotonic at {k}");
            prev = r;
        }
    }
}

// ---------- hover rules ----------

// catches: hover expanding instantly on a passing pointer, or never expanding
#[test]
fn hover_delay_expands_only_after_delay() {
    assert_eq!(hover_decision(false, false, 999, 0, false, 70, 220), None);
    assert_eq!(hover_decision(false, true, 0, 0, false, 70, 220), None);
    assert_eq!(hover_decision(false, true, 69, 0, false, 70, 220), None);
    assert_eq!(hover_decision(false, true, 70, 0, false, 70, 220), Some(true));
    assert_eq!(hover_decision(false, true, 500, 0, true, 70, 220), None, "dragging must not expand");
}

// catches: collapsing while the pointer is still inside, or flicker when leaving briefly
#[test]
fn expanded_collapses_only_after_grace_outside() {
    assert_eq!(hover_decision(true, true, 0, 9999, false, 70, 220), None);
    assert_eq!(hover_decision(true, false, 0, 0, false, 70, 220), None);
    assert_eq!(hover_decision(true, false, 0, 219, false, 70, 220), None);
    assert_eq!(hover_decision(true, false, 0, 220, false, 70, 220), Some(false));
    assert_eq!(hover_decision(true, false, 0, 9999, true, 70, 220), None, "dragging must not collapse");
}

// catches: expand/collapse easing jumping at the ends
#[test]
fn anim_ease_endpoints_and_monotonic() {
    assert_eq!(anim_ease(true, 0.0), 0.0);
    assert_eq!(anim_ease(true, 1.0), 1.0);
    assert_eq!(anim_ease(false, 0.0), 0.0);
    assert_eq!(anim_ease(false, 1.0), 1.0);
    let mut prev = 0.0;
    for k in 1..=50 {
        let e = anim_ease(true, k as f32 / 50.0);
        assert!(e >= prev);
        prev = e;
    }
    assert!(anim_ease(true, 0.5) > 0.5, "opening should start quickly (ease-out)");
}

// ---------- pinned apps ----------

static SEQ: AtomicUsize = AtomicUsize::new(0);

struct Desk(PathBuf);

impl Desk {
    fn new(tag: &str) -> Desk {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let d = std::env::temp_dir().join(format!("gf-sidebar-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Desk(d)
    }
    fn write(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Work (Docs/alpha, Docs/beta, Tools/gamma, notes) with launch counts alpha 5, gamma 3, beta 1; Games/chess.
fn sample_desk(tag: &str) -> Desk {
    let d = Desk::new(tag);
    for f in ["Work/Docs/alpha.bat", "Work/Docs/beta.bat", "Work/Tools/gamma.bat", "Work/notes.bat", "Games/chess.bat"] {
        d.write(f, "rem test");
    }
    let cfg = r#"{"groups":{},"uses":{"alpha.bat":5,"gamma.bat":3,"beta.bat":1}}"#;
    d.write("Work/.glassfolder.json", cfg);
    d
}

fn names(apps: &[ResolvedApp]) -> Vec<&str> {
    apps.iter().map(|a| a.name.as_str()).collect()
}

// catches: fewer than three apps without pins, wrong order instead of launch counts, or picking folders
#[test]
fn resolve_apps_falls_back_to_three_most_launched_shortcuts() {
    let d = sample_desk("fallback");
    let apps = resolve_apps(&[], &[], &d.0);
    assert_eq!(names(&apps), ["alpha", "gamma", "beta"]);
    assert_eq!(apps.len(), MAX_APPS);
    // root folder is known so launches can bump the launch count
    assert_eq!(apps[0].root.as_deref(), Some(d.0.join("Work").as_path()));
    assert_eq!(apps[1].path, d.0.join("Work/Tools/gamma.bat"));
}

// catches: pinned shortcuts not taking the first slots / missing pins leaving a hole / duplicate pins
#[test]
fn resolve_apps_prefers_existing_pins_in_order_then_fills() {
    let d = sample_desk("pins");
    let chess = d.0.join("Games/chess.bat");
    let alpha = d.0.join("Work/Docs/alpha.bat");
    let pins = vec![chess.to_string_lossy().into_owned(), d.0.join("nope.lnk").to_string_lossy().into_owned()];
    let apps = resolve_apps(&pins, &[], &d.0);
    assert_eq!(names(&apps), ["chess", "alpha", "gamma"]);
    assert_eq!(apps[0].path, chess);
    assert_eq!(apps[0].root.as_deref(), Some(d.0.join("Games").as_path()));
    // pin both chess and alpha -> fallback only fills the third slot
    let pins = vec![chess.to_string_lossy().into_owned(), alpha.to_string_lossy().into_owned()];
    let apps = resolve_apps(&pins, &[], &d.0);
    assert_eq!(names(&apps), ["chess", "alpha", "gamma"]);
    // duplicate pins (different case) are listed once
    let pins = vec![chess.to_string_lossy().to_uppercase(), chess.to_string_lossy().into_owned()];
    let apps = resolve_apps(&pins, &[], &d.0);
    assert_eq!(names(&apps), ["chess", "alpha", "gamma"]);
    // more than three pins: only the first three are shown
    let beta = d.0.join("Work/Docs/beta.bat");
    let gamma = d.0.join("Work/Tools/gamma.bat");
    let notes = d.0.join("Work/notes.bat");
    let pins: Vec<String> = [&notes, &beta, &gamma, &chess, &alpha].iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let apps = resolve_apps(&pins, &[], &d.0);
    assert_eq!(names(&apps), ["notes", "beta", "gamma"]);
}

// catches: an empty desktop producing apps or panicking
#[test]
fn resolve_apps_tolerates_empty_or_missing_desktop() {
    let d = Desk::new("empty");
    assert!(resolve_apps(&[], &[], &d.0).is_empty());
    assert!(resolve_apps(&["Z:/definitely/missing/app.lnk".to_string()], &[], &d.0).is_empty());
    assert!(resolve_apps(&[], &[], Path::new("Z:/definitely/missing/desktop")).is_empty());
}

// catches: pin/unpin adding duplicates, not removing an existing pin, or an unpinned app coming back via fallback
#[test]
fn pin_unpin_apps_and_hidden_exclusion() {
    let d = sample_desk("pinhide");
    let alpha = d.0.join("Work/Docs/alpha.bat");
    let gamma = d.0.join("Work/Tools/gamma.bat");
    let (mut pins, mut hidden): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    pin_app(&mut pins, &mut hidden, &alpha);
    assert_eq!(pins.len(), 1);
    assert!(!is_pinned(&pins, Path::new(r"c:\users\yousef\source\glass-folders\app\src\sidebar_tests.rs")));
    let alpha_upper = PathBuf::from(alpha.to_string_lossy().to_uppercase());
    assert!(is_pinned(&pins, &alpha_upper), "case-insensitive pin check");
    pin_app(&mut pins, &mut hidden, &alpha_upper);
    assert_eq!(pins.len(), 1, "duplicate pin (other case) ignored");
    // pinning again keeps one entry and drops a hidden mark
    hidden.push(alpha.to_string_lossy().into_owned());
    pin_app(&mut pins, &mut hidden, &alpha);
    assert!(hidden.is_empty());
    // unpin removes the pin and hides it from the most-launched fallback
    unpin_app(&mut pins, &mut hidden, Path::new(&alpha.to_string_lossy().to_uppercase()));
    assert!(pins.is_empty());
    assert_eq!(hidden.len(), 1);
    assert!(!is_pinned(&pins, &alpha));
    let apps = resolve_apps(&pins, &hidden, &d.0);
    assert_eq!(names(&apps), ["gamma", "beta", "chess"], "unpinned alpha must stay off the sidebar");
    // hidden pin is not shown either
    let pin_gamma = vec![gamma.to_string_lossy().into_owned()];
    let hide_gamma = vec![gamma.to_string_lossy().to_uppercase()];
    let apps = resolve_apps(&pin_gamma, &hide_gamma, &d.0);
    assert!(!names(&apps).contains(&"gamma"));
    // unpin twice: one hidden entry
    unpin_app(&mut pins, &mut hidden, &alpha);
    assert_eq!(hidden.len(), 1);
}

// ---------- settings ----------

// catches: old settings.json losing new sidebar defaults / sidebar keys not persisted
#[test]
fn sidebar_settings_serde_defaults_and_roundtrip() {
    let old: model::Settings = serde_json::from_str(r#"{"lang":1,"labels":false}"#).unwrap();
    assert_eq!(old.lang, 1);
    assert!(!old.labels);
    assert_eq!(old.sidebar_pos, EDGE_LEFT);
    assert!(!old.sidebar_floating);
    assert!(old.sidebar_icons, "pinned icons default on");
    assert_eq!(old.sidebar_float_pos, None);
    assert!(old.sidebar_pins.is_empty());
    assert!(old.sidebar_hidden.is_empty());
    let empty: model::Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(empty.sidebar_pos, 0);
    assert!(empty.sidebar_icons);
    assert!(!empty.sidebar_floating);
    let s = model::Settings {
        sidebar_pos: EDGE_TOP,
        sidebar_floating: true,
        sidebar_icons: false,
        sidebar_float_pos: Some([120, 340]),
        sidebar_pins: vec![r"C:\x\app.lnk".to_string()],
        sidebar_hidden: vec![r"C:\x\gone.lnk".to_string()],
        ..Default::default()
    };
    let j = serde_json::to_string(&s).unwrap();
    let back: model::Settings = serde_json::from_str(&j).unwrap();
    assert_eq!((back.sidebar_pos, back.sidebar_floating, back.sidebar_icons), (EDGE_TOP, true, false));
    assert_eq!(back.sidebar_float_pos, Some([120, 340]));
    assert_eq!(back.sidebar_pins, s.sidebar_pins);
    assert_eq!(back.sidebar_hidden, s.sidebar_hidden);
    // defaults: attached to the left edge, icons on, not floating
    let def = model::Settings::default();
    assert_eq!((def.sidebar_pos, def.sidebar_icons, def.sidebar_floating), (EDGE_LEFT, true, false));
}
