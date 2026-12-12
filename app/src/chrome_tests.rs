// Кратко: тесты Блока B (TDD): автосворачивание шапки у закреплённой папки — переходы состояний
// (клик по ярлыку / по пустому месту, потеря фокуса, Esc, булавка, настройки) и геометрия окна без «дёрганья» групп.
//
// Run only this block: cargo test --manifest-path app/Cargo.toml chrome_tests
// Contracts: model::ChromeEvent, model::pinned_chrome_next_state(pinned, chrome_open, page, ev) -> (chrome_open, page),
// model::pinned_chrome_geometry(anchor, grid_w, grid_h, min_w, scale, chrome_open, wa) -> window RECT (physical px).
// Geometry: open = pad 16 / top 48 / bottom 16 (w = max(grid_w + 32, min_w), h = grid_h + 64);
//           closed = thin frame 10 on all sides (w = grid_w + 20, h = grid_h + 20). Groups' top-left stays at `anchor`.

use windows::Win32::Foundation::RECT;

use crate::model::{pinned_chrome_geometry as geo, pinned_chrome_next_state as next, ChromeEvent as Ev};

fn wa() -> RECT {
    RECT { left: 0, top: 0, right: 2560, bottom: 1400 }
}

fn r(l: i32, t: i32, w: i32, h: i32) -> RECT {
    RECT { left: l, top: t, right: l + w, bottom: t + h }
}

fn near(a: RECT, b: RECT, what: &str) {
    let d = [a.left - b.left, a.top - b.top, a.right - b.right, a.bottom - b.bottom];
    assert!(d.iter().all(|v| v.abs() <= 1), "{what}: got {:?} want {:?}", [a.left, a.top, a.right, a.bottom], [b.left, b.top, b.right, b.bottom]);
}

fn inside(a: RECT, w: RECT) -> bool {
    a.left >= w.left && a.top >= w.top && a.right <= w.right && a.bottom <= w.bottom
}

// ---------- state machine: pinned ----------

// catches: clicking a shortcut inside a pinned folder either popping open the hidden header on launch or unexpectedly collapsing an open header
#[test]
fn pinned_click_slot_preserves_chrome_state() {
    assert_eq!(next(true, false, 0, Ev::ClickSlot), (false, 0), "slot click launches, header stays hidden");
    assert_eq!(next(true, true, 0, Ev::ClickSlot), (true, 0), "slot click with open header leaves it open");
}

// catches: clicking empty space/thin frame of a collapsed pinned folder failing to reveal the header controls (or toggling it closed on a second click)
#[test]
fn pinned_click_empty_opens_chrome() {
    assert_eq!(next(true, false, 0, Ev::ClickEmpty), (true, 0));
    assert_eq!(next(true, true, 0, Ev::ClickEmpty), (true, 0), "already open stays open");
}

// catches: focus loss leaving a pinned folder stuck on the settings page (page=1) or failing to collapse its header
#[test]
fn pinned_deactivate_collapses_and_leaves_settings() {
    assert_eq!(next(true, true, 0, Ev::Deactivate), (false, 0));
    assert_eq!(next(true, true, 1, Ev::Deactivate), (false, 0), "settings page -> folder page, chrome closed");
    assert_eq!(next(true, false, 0, Ev::Deactivate), (false, 0));
}

// catches: pressing Escape on settings collapsing the entire header in one step instead of stepping back to groups first
#[test]
fn pinned_escape_steps_back() {
    assert_eq!(next(true, true, 1, Ev::Escape), (true, 0), "Esc on settings -> folder page, header still open");
    assert_eq!(next(true, true, 0, Ev::Escape), (false, 0), "Esc on folder page -> header collapses");
    assert_eq!(next(true, false, 0, Ev::Escape), (false, 0));
}

// catches: opening settings while chrome is closed rendering the settings page without its back/close header controls
#[test]
fn pinned_open_settings_shows_chrome() {
    assert_eq!(next(true, true, 0, Ev::OpenSettings), (true, 1));
    assert_eq!(next(true, false, 0, Ev::OpenSettings), (true, 1), "settings need the header");
}

// catches: pinning a folder immediately hiding the header under the cursor or unpinning a collapsed folder leaving it headless
#[test]
fn toggle_pin_transitions() {
    // pin button is in the open header: pinning keeps it open until focus leaves
    assert_eq!(next(false, true, 0, Ev::TogglePin(true)), (true, 0));
    // unpinned folder always shows its header
    assert_eq!(next(true, true, 0, Ev::TogglePin(false)), (true, 0));
    assert_eq!(next(true, false, 0, Ev::TogglePin(false)), (true, 0));
}

// catches: toggling pin while on the settings page unexpectedly kicking the user back to page 0
#[test]
fn toggle_pin_from_settings_preserves_page() {
    assert_eq!(next(false, true, 1, Ev::TogglePin(true)), (true, 1), "pin button stays usable from settings page");
    assert_eq!(next(true, true, 1, Ev::TogglePin(false)), (true, 1), "unpin from settings keeps header and page");
}

// catches: stale page or chrome state leaking across a multi-step open -> settings -> Escape -> deactivate session
#[test]
fn full_pinned_cycle() {
    // restored pinned folder at start: collapsed
    let mut s = (false, 0);
    s = next(true, s.0, s.1, Ev::ClickSlot);
    assert_eq!(s, (false, 0));
    s = next(true, s.0, s.1, Ev::ClickEmpty);
    assert_eq!(s, (true, 0));
    s = next(true, s.0, s.1, Ev::OpenSettings);
    assert_eq!(s, (true, 1));
    s = next(true, s.0, s.1, Ev::Escape);
    assert_eq!(s, (true, 0));
    s = next(true, s.0, s.1, Ev::Escape);
    assert_eq!(s, (false, 0));
    s = next(true, s.0, s.1, Ev::ClickEmpty);
    s = next(true, s.0, s.1, Ev::OpenSettings);
    s = next(true, s.0, s.1, Ev::Deactivate);
    assert_eq!(s, (false, 0));
}

// ---------- state machine: unpinned ----------

// catches: unpinned folder losing its header or getting stuck in collapsed state if chrome_open=false leaks from a previously pinned state
#[test]
fn unpinned_folder_always_keeps_header_open() {
    for chrome_in in [true, false] {
        for ev in [Ev::ClickEmpty, Ev::ClickSlot, Ev::Deactivate, Ev::Escape, Ev::OpenSettings] {
            for page in [0, 1] {
                let (open, _) = next(false, chrome_in, page, ev);
                assert!(open, "unpinned folder must keep header open (in={chrome_in}, page={page}, ev={ev:?})");
            }
        }
    }
    assert_eq!(next(false, true, 0, Ev::OpenSettings), (true, 1));
}

// catches: unpinned folder leaving page=1 active on Escape or Deactivate so reopening the folder lands on Settings instead of groups
#[test]
fn unpinned_escape_and_deactivate_leave_settings() {
    assert_eq!(next(false, true, 1, Ev::Escape), (true, 0), "unpinned Escape on settings returns to folder page");
    assert_eq!(next(false, true, 1, Ev::Deactivate), (true, 0), "unpinned Deactivate on settings resets page to 0");
    assert_eq!(next(false, false, 1, Ev::Escape), (true, 0));
    assert_eq!(next(false, false, 1, Ev::Deactivate), (true, 0));
}

// ---------- offscreen launch hook (Block B collapsed shortcut launch) ----------

// catches: offscreen shortcut launches failing to record or overwrite the last launched path in thread-local storage
#[test]
fn launch_hook_records_path_offscreen() {
    let p1 = std::path::PathBuf::from(r"C:\demo\Games\chess.bat");
    let p2 = std::path::PathBuf::from(r"C:\demo\Work\Docs\alpha.bat");
    crate::plat::record_launched_path(&p1);
    assert_eq!(crate::plat::last_launched_path(), Some(p1));
    crate::plat::record_launched_path(&p2);
    assert_eq!(crate::plat::last_launched_path(), Some(p2));
}

// ---------- geometry ----------

// catches: collapsed pinned folder leaving an empty 48px top header strip or mis-scaling the 10px thin frame at 150% DPI
#[test]
fn geometry_closed_is_thin_frame() {
    let g = geo([1000, 500], 300.0, 200.0, 168.0, 1.0, false, wa());
    near(g, r(990, 490, 320, 220), "closed scale 1");
    let g = geo([1000, 500], 300.0, 200.0, 168.0, 1.5, false, wa());
    near(g, r(985, 485, 480, 330), "closed scale 1.5");
}

// catches: open pinned folder using wrong top/side padding (48/16) or failing to scale physical window dimensions at 200% DPI
#[test]
fn geometry_open_has_header() {
    let g = geo([1000, 500], 300.0, 200.0, 168.0, 1.0, true, wa());
    near(g, r(984, 452, 332, 264), "open scale 1");
    let g = geo([1000, 500], 300.0, 200.0, 168.0, 2.0, true, wa());
    near(g, r(968, 404, 664, 528), "open scale 2");
}

// catches: groups visually jumping downward/rightward on screen when toggling the pinned header open and closed across DPI scales
#[test]
fn geometry_anchor_stable_when_chrome_toggles() {
    for s in [1.0f32, 1.25, 1.5, 2.0] {
        let c = geo([1200, 700], 420.0, 252.0, 168.0, s, false, wa());
        let o = geo([1200, 700], 420.0, 252.0, 168.0, s, true, wa());
        let up = ((48.0 - 10.0) * s).round() as i32;
        let left = ((16.0 - 10.0) * s).round() as i32;
        assert!((c.top - o.top - up).abs() <= 1, "scale {s}: grows up by {up}: closed {} open {}", c.top, o.top);
        assert!((c.left - o.left - left).abs() <= 1, "scale {s}: grows left by {left}: closed {} open {}", c.left, o.left);
        // groups (anchor) at the same screen spot: content offset matches the frame
        assert!((1200 - c.left - (10.0 * s).round() as i32).abs() <= 1);
        assert!((1200 - o.left - (16.0 * s).round() as i32).abs() <= 1);
        assert!((700 - o.top - (48.0 * s).round() as i32).abs() <= 1);
    }
}

// catches: narrow 1-column folder (like Games) opening its header narrower than 168px, clipping "+" and gear/pin/X buttons
#[test]
fn geometry_open_respects_min_width() {
    let g = geo([1000, 500], 84.0, 126.0, 168.0, 1.0, true, wa());
    assert_eq!(g.right - g.left, 168, "open header needs min-w 168");
    assert_eq!(g.left, 984, "groups stay anchored, extra width goes right");
    let g = geo([1000, 500], 84.0, 126.0, 168.0, 1.5, true, wa());
    assert!((g.right - g.left - 252).abs() <= 1);
}

// catches: applying header min-w=168px when chrome is collapsed, leaving a wide awkward empty strip next to a 1-column pinned folder
#[test]
fn geometry_closed_hugs_small_groups() {
    let g = geo([1000, 500], 84.0, 126.0, 168.0, 1.0, false, wa());
    near(g, r(990, 490, 104, 146), "collapsed frame hugs groups (no header min width)");
}

// catches: expanding the header of a pinned folder placed near the top-left screen edge pushing the header off-screen above y=0
#[test]
fn geometry_open_clamped_to_work_area_top_left() {
    let w = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
    let g = geo([12, 20], 300.0, 200.0, 168.0, 1.0, true, w);
    assert!(inside(g, w), "{:?}", [g.left, g.top, g.right, g.bottom]);
    assert_eq!((g.right - g.left, g.bottom - g.top), (332, 264), "clamp moves, never shrinks");
    assert_eq!((g.left, g.top), (0, 0));
}

// catches: pinned folder near the bottom-right edge or with a top/left taskbar overflowing work_area bounds
#[test]
fn geometry_clamped_bottom_right_and_offset_work_area() {
    let w = RECT { left: 100, top: 40, right: 1380, bottom: 1000 };
    let g = geo([1300, 950], 300.0, 200.0, 168.0, 1.0, true, w);
    assert!(inside(g, w), "{:?}", [g.left, g.top, g.right, g.bottom]);
    assert_eq!((g.right, g.bottom), (1380, 1000));
    let g = geo([1300, 950], 300.0, 200.0, 168.0, 1.0, false, w);
    assert!(inside(g, w));
    assert_eq!((g.right - g.left, g.bottom - g.top), (320, 220));
}
