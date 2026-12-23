// Sidebar v1.2: desktop sidebar geometry, hover rules and pinned app resolution (no window/UI here).
//
// The Slint window lives in sidebar_ui.rs. Everything here is pure so it is unit-tested in sidebar_tests.rs:
//   - attached to the left / top / right work-area edge, or floating at a saved top-left position
//   - collapsed = icon rail (56px) or thin strip (8px) with icons off; never 0px, always inside the work area
//   - expanded slides out of the same edge (or out of the floating pill); `rect_at(progress)` interpolates
//   - `hover_decision` = hover / leave state machine (expand delay, leave grace, ignored while dragging)
//   - `resolve_apps` = three sidebar apps: explicit pins first, then the most launched shortcuts

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{POINT, RECT};

use crate::model;

/// Sidebar settings: edge 0 left, 1 top, 2 right.
pub const EDGE_LEFT: i32 = 0;
pub const EDGE_TOP: i32 = 1;
pub const EDGE_RIGHT: i32 = 2;

// Logical px sizes (multiplied by the window scale factor in the geometry helpers).
pub const STRIP_T: f32 = 8.0; // collapsed thickness without icons
pub const RAIL_T: f32 = 56.0; // collapsed thickness with the three pinned app icons
pub const EXPANDED_W: f32 = 300.0; // expanded thickness (left / right) and floating expanded width
pub const TOP_EXPANDED_H: f32 = 160.0; // top edge expanded thickness
pub const FLOAT_EXPANDED_H: f32 = 264.0; // floating expanded height
pub const EDGE_MARGIN: f32 = 8.0; // attached: inset along the edge
pub const PILL_W: f32 = 56.0; // floating collapsed pill with icons
pub const PILL_H: f32 = 156.0;
pub const THIN_W: f32 = 10.0; // floating collapsed thin strip (icons off)
pub const THIN_H: f32 = 120.0;
pub const FLOAT_MARGIN: f32 = 24.0; // default floating spot: this far from the right edge
pub const MAX_APPS: usize = 3;

/// Hover expands after a short delay; leaving collapses after a grace period (no flicker at the edge).
pub const HOVER_DELAY_MS: u64 = 70;
pub const LEAVE_GRACE_MS: u64 = 220;
pub const EXPAND_MS: f32 = 170.0;
pub const COLLAPSE_MS: f32 = 150.0;

/// Geometry inputs of the sidebar window (all physical px once computed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidebarSpec {
    pub edge: i32,
    pub floating: bool,
    pub icons: bool,
    pub scale: f32,
    /// Floating home (top-left of the collapsed pill), stored in settings. None = default spot.
    pub float_pos: Option<[i32; 2]>,
}

fn px(logical: f32, scale: f32) -> i32 {
    (logical * scale).round() as i32
}

fn lerp_i(a: i32, b: i32, p: f32) -> i32 {
    (a as f64 + (b - a) as f64 * p.clamp(0.0, 1.0) as f64).round() as i32
}

/// Per-edge interpolation (same monotonic rounding idea as the panel zoom animation).
pub fn lerp_rect(a: RECT, b: RECT, p: f32) -> RECT {
    let p = p.clamp(0.0, 1.0);
    let left = lerp_i(a.left, b.left, p);
    let top = lerp_i(a.top, b.top, p);
    let right = lerp_i(a.right, b.right, p).max(left + 1);
    let bottom = lerp_i(a.bottom, b.bottom, p).max(top + 1);
    RECT { left, top, right, bottom }
}

fn pill_size(icons: bool, scale: f32) -> (i32, i32) {
    if icons {
        (px(PILL_W, scale).max(1), px(PILL_H, scale).max(1))
    } else {
        (px(THIN_W, scale).max(1), px(THIN_H, scale).max(1))
    }
}

/// Default floating home: right side of the work area, vertically centered.
pub fn default_float_pos(icons: bool, scale: f32, wa: RECT) -> [i32; 2] {
    let (w, h) = pill_size(icons, scale);
    let margin = px(FLOAT_MARGIN, scale);
    let x = wa.right - w - margin;
    let y = wa.top + (wa.bottom - wa.top - h) / 2;
    clamp_float_pos([x, y], icons, scale, wa)
}

/// Clamp a floating home so the collapsed pill is always completely inside the work area
/// (the sidebar can move freely but never leave the desktop / disappear).
pub fn clamp_float_pos(pos: [i32; 2], icons: bool, scale: f32, wa: RECT) -> [i32; 2] {
    let (w, h) = pill_size(icons, scale);
    let x = pos[0].clamp(wa.left, (wa.right - w).max(wa.left));
    let y = pos[1].clamp(wa.top, (wa.bottom - h).max(wa.top));
    [x, y]
}

/// Home of the floating sidebar after clamping (None -> default spot).
fn float_home(spec: &SidebarSpec, wa: RECT) -> [i32; 2] {
    let pos = spec.float_pos.unwrap_or_else(|| default_float_pos(spec.icons, spec.scale, wa));
    clamp_float_pos(pos, spec.icons, spec.scale, wa)
}

/// Collapsed floating pill rect.
pub fn float_collapsed_rect(pos: [i32; 2], icons: bool, scale: f32, wa: RECT) -> RECT {
    let [x, y] = clamp_float_pos(pos, icons, scale, wa);
    let (w, h) = pill_size(icons, scale);
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

/// Expanded floating rect: grows toward the roomier side of the work area, clamped inside it.
/// Always contains the collapsed pill of the same home.
pub fn float_expanded_rect(pos: [i32; 2], icons: bool, scale: f32, wa: RECT) -> RECT {
    let [px0, py0] = clamp_float_pos(pos, icons, scale, wa);
    let (pw, ph) = pill_size(icons, scale);
    let (wa_w, wa_h) = ((wa.right - wa.left).max(1), (wa.bottom - wa.top).max(1));
    let w = px(EXPANDED_W, scale).clamp(1, wa_w);
    let h = px(FLOAT_EXPANDED_H, scale).clamp(1, wa_h);
    // overflow past the right / bottom edge: slide the expanded panel back, so it grows toward the
    // interior (and its outer edge lines up with the pill's outer edge when the pill is near an edge)
    let mut x = if px0 + w > wa.right { px0 + pw - w } else { px0 };
    let mut y = if py0 + h > wa.bottom { py0 + ph - h } else { py0 };
    x = x.clamp(wa.left, (wa.right - w).max(wa.left));
    y = y.clamp(wa.top, (wa.bottom - h).max(wa.top));
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

/// Attached rect for a thickness in physical px (clamped inside the work area on every axis).
fn attached_rect(edge: i32, thickness: i32, margin: i32, wa: RECT) -> RECT {
    debug_assert!(matches!(edge, EDGE_LEFT | EDGE_TOP | EDGE_RIGHT));
    let wa_w = (wa.right - wa.left).max(1);
    let wa_h = (wa.bottom - wa.top).max(1);
    match edge {
        EDGE_TOP => {
            let t = thickness.clamp(1, wa_h);
            let m = margin.clamp(0, (wa_w - 1) / 2).max(0);
            RECT { left: wa.left + m, top: wa.top, right: wa.right - m, bottom: wa.top + t }
        }
        EDGE_RIGHT => {
            let t = thickness.clamp(1, wa_w);
            let m = margin.clamp(0, (wa_h - 1) / 2).max(0);
            RECT { left: wa.right - t, top: wa.top + m, right: wa.right, bottom: wa.bottom - m }
        }
        _ => {
            let t = thickness.clamp(1, wa_w);
            let m = margin.clamp(0, (wa_h - 1) / 2).max(0);
            RECT { left: wa.left, top: wa.top + m, right: wa.left + t, bottom: wa.bottom - m }
        }
    }
}

fn attached_thickness(spec: &SidebarSpec, expanded: bool) -> i32 {
    if expanded {
        px(if spec.edge == EDGE_TOP { TOP_EXPANDED_H } else { EXPANDED_W }, spec.scale)
    } else {
        px(if spec.icons { RAIL_T } else { STRIP_T }, spec.scale)
    }
}

/// Window rect at openness `progress` (0 = collapsed, 1 = expanded); strictly monotonic per edge.
pub fn rect_at(spec: &SidebarSpec, wa: RECT, progress: f32) -> RECT {
    if spec.floating {
        let pos = float_home(spec, wa);
        let a = float_collapsed_rect(pos, spec.icons, spec.scale, wa);
        let b = float_expanded_rect(pos, spec.icons, spec.scale, wa);
        return lerp_rect(a, b, progress);
    }
    let t0 = attached_thickness(spec, false);
    let t1 = attached_thickness(spec, true);
    let t = lerp_i(t0, t1, progress);
    let m = px(EDGE_MARGIN, spec.scale);
    attached_rect(spec.edge, t, m, wa)
}

/// Collapsed rect for a new settings combination (floating home = saved pos or default). Test helper.
#[cfg(test)]
pub fn collapsed_rect(spec: &SidebarSpec, wa: RECT) -> RECT {
    rect_at(spec, wa, 0.0)
}

/// Expanded rect for a settings combination. Test helper.
#[cfg(test)]
pub fn expanded_rect(spec: &SidebarSpec, wa: RECT) -> RECT {
    rect_at(spec, wa, 1.0)
}

/// Cursor inside a window rect (half-open: right / bottom edges excluded, like Windows hit testing).
pub fn inside(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

/// Hover / leave decision: Some(true) = expand, Some(false) = collapse, None = keep state.
/// `inside_ms` / `outside_ms` = how long the cursor has been inside (while collapsed) / outside (while
/// expanded). Dragging never changes the state; thresholds give the expand delay and the leave grace.
pub fn hover_decision(
    expanded: bool,
    inside: bool,
    inside_ms: u64,
    outside_ms: u64,
    dragging: bool,
    hover_delay_ms: u64,
    grace_ms: u64,
) -> Option<bool> {
    if dragging {
        return None;
    }
    if expanded {
        (!inside && outside_ms >= grace_ms).then_some(false)
    } else {
        (inside && inside_ms >= hover_delay_ms).then_some(true)
    }
}

/// Easing of the open / close animation for `k` 0..1.
pub fn anim_ease(expanding: bool, k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    if expanding {
        1.0 - (1.0 - k).powi(3)
    } else {
        k * k * (3.0 - 2.0 * k)
    }
}

/// One sidebar app entry (resolved on disk).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedApp {
    pub path: PathBuf,
    pub name: String,
    /// Desktop folder the shortcut belongs to (launch count bump); None for shortcuts outside folders.
    pub root: Option<PathBuf>,
}

/// Three sidebar apps: existing pinned shortcuts first (in pin order), then the most launched shortcuts
/// of the desktop folders (ties keep desktop scan order). Never more than `MAX_APPS`. `hidden` lists
/// shortcuts the user removed from the sidebar (never shown, pinned or fallback).
pub fn resolve_apps(pins: &[String], hidden: &[String], desktop: &Path) -> Vec<ResolvedApp> {
    let folders = model::list_folders(desktop);
    let root_of = |p: &Path| folders.iter().find(|d| p.starts_with(d)).cloned();
    let mut seen: HashSet<String> = hidden.iter().map(|p| norm_key(p)).collect();
    let mut out: Vec<ResolvedApp> = Vec::new();
    for s in pins {
        if out.len() >= MAX_APPS {
            break;
        }
        // real on-disk casing (a pinned string may differ in case from the file name)
        let p = real_path(Path::new(s));
        if !p.exists() || !seen.insert(key_of(&p)) {
            continue;
        }
        let root = root_of(&p);
        out.push(ResolvedApp { name: model::name_of(&p), path: p, root });
    }
    if out.len() < MAX_APPS {
        // most launched first; stable by scan order (folders alphabetically, groups, items)
        let mut cand: Vec<(u32, usize, PathBuf)> = Vec::new();
        let mut order = 0usize;
        for d in &folders {
            let f = model::scan(d);
            for g in &f.groups {
                for it in &g.items {
                    if !it.exists() {
                        continue;
                    }
                    let name = model::file_name(it).unwrap_or_default();
                    let n = f.cfg.uses.get(&name).copied().unwrap_or(0);
                    if !seen.contains(&key_of(it)) {
                        cand.push((n, order, it.clone()));
                        order += 1;
                    }
                }
            }
        }
        cand.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, _, p) in cand {
            if out.len() >= MAX_APPS {
                break;
            }
            if seen.insert(key_of(&p)) {
                let root = root_of(&p);
                out.push(ResolvedApp { name: model::name_of(&p), path: p, root });
            }
        }
    }
    out
}

/// Existing file with the real on-disk name casing for `p` (case-insensitive parent lookup).
fn real_path(p: &Path) -> PathBuf {
    let (Some(parent), Some(name)) = (p.parent(), p.file_name().and_then(|n| n.to_str())) else {
        return p.to_path_buf();
    };
    let key = name.to_lowercase();
    if let Ok(rd) = std::fs::read_dir(parent) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().to_lowercase() == key {
                return e.path();
            }
        }
    }
    p.to_path_buf()
}

/// Path comparison key: case-insensitive, '/' and '\' treated the same (pinned strings vs scanned paths).
fn norm_key(s: &str) -> String {
    s.to_lowercase().replace('/', "\\")
}

fn key_of(path: &Path) -> String {
    norm_key(&path.to_string_lossy())
}

/// Whether `path` is explicitly pinned to the sidebar.
pub fn is_pinned(pins: &[String], path: &Path) -> bool {
    let key = key_of(path);
    pins.iter().any(|p| norm_key(p) == key)
}

/// Pin `path` to the sidebar (keeps pin order, drops any older "removed" mark).
pub fn pin_app(pins: &mut Vec<String>, hidden: &mut Vec<String>, path: &Path) {
    let key = key_of(path);
    hidden.retain(|p| norm_key(p) != key);
    if !pins.iter().any(|p| norm_key(p) == key) {
        pins.push(path.to_string_lossy().into_owned());
    }
}

/// Remove `path` from the sidebar for good (drops the pin and hides it from the most-launched fallback).
pub fn unpin_app(pins: &mut Vec<String>, hidden: &mut Vec<String>, path: &Path) {
    let key = key_of(path);
    pins.retain(|p| norm_key(p) != key);
    if !hidden.iter().any(|p| norm_key(p) == key) {
        hidden.push(path.to_string_lossy().into_owned());
    }
}
