// Кратко: виджеты рабочего стола v1.2 (заметки, фото) — данные и хранение в widgets.json, без UI.
//
// Contract: .pipeline/SPEC.md Block A. Tests: widgets_tests.rs.
// All fns take `base` (prod = app_data_dir() = %APPDATA%/glass-folders) so tests use temp dirs.
// Rect format everywhere: [x, y, w, h] physical px (same as folder tile cfg).
// UI wiring (main.rs) comes later -> most items are unused by the binary for now.
#![allow(dead_code)]

use std::fs;
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::RECT;

/// Smallest photo widget side on creation (logical idea of "still grabbable", applied to physical px here).
pub const PHOTO_MIN_SIDE: i32 = 120;
/// Stored aspect below this is treated as corrupt (falls back to the rect's own ratio).
const PHOTO_MIN_ASPECT: f32 = 0.05;
const IMAGE_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "bmp", "gif"];
const NOTE_PREFIX: &str = "note";
const PHOTO_PREFIX: &str = "photo";
const EDGE_PREFIX: &str = "edge";

/// %APPDATA%/glass-folders
pub fn app_data_dir() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("glass-folders")
}

/// base/widgets (note .md files)
pub fn widgets_dir(base: &Path) -> PathBuf {
    base.join("widgets")
}

/// base/widgets/media (photo copies)
pub fn media_dir(base: &Path) -> PathBuf {
    widgets_dir(base).join("media")
}

/// base/widgets.json
pub fn store_path(base: &Path) -> PathBuf {
    base.join("widgets.json")
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct WidgetStore {
    pub version: u32,
    pub widgets: Vec<WidgetRecord>,
    /// v1.3 groundwork: links ("threads / pipes") between widgets and folders
    pub edges: Vec<EdgeRecord>,
}

impl Default for WidgetStore {
    fn default() -> Self {
        WidgetStore { version: 1, widgets: Vec::new(), edges: Vec::new() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct WidgetRecord {
    /// "note-..." / "photo-..."
    pub id: String,
    pub kind: WidgetKind,
    /// [x, y, w, h] physical px
    pub rect: [i32; 4],
    pub pinned: bool,
    pub collapsed: bool,
    pub z: i32,
    /// unix seconds
    pub created_at: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WidgetKind {
    /// md_file = file name inside widgets_dir (e.g. "<id>.md")
    Note { md_file: String, color: Option<String> },
    /// image_file = file name inside media_dir (e.g. "<id>.png"); aspect = w / h
    Photo { image_file: String, aspect: f32 },
}

impl Default for WidgetKind {
    fn default() -> Self {
        WidgetKind::Note { md_file: String::new(), color: None }
    }
}

/// v1.3 groundwork. from / to: "note-*", "photo-*", "folder:<name>".
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct EdgeRecord {
    pub id: String,
    pub from: String,
    pub to: String,
    pub style: String,
    pub color: Option<String>,
}

/// Missing or broken widgets.json -> empty store (version 1), never panics.
pub fn load_store(base: &Path) -> WidgetStore {
    fs::read(store_path(base))
        .ok()
        .and_then(|b| serde_json::from_slice::<WidgetStore>(&b).ok())
        .unwrap_or_default()
}

/// Safe write of widgets.json; creates `base`.
/// Temp file + rename: a crash mid-write leaves the old file intact (rename replaces existing on Windows).
pub fn save_store(base: &Path, store: &WidgetStore) -> std::io::Result<()> {
    fs::create_dir_all(base)?;
    let json = serde_json::to_vec_pretty(store).map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
    let dst = store_path(base);
    let tmp = dst.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, &dst).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Lowercase extension of `path` if it is a supported image.
fn image_ext(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    IMAGE_EXTS.contains(&ext.as_str()).then_some(ext)
}

/// png, jpg, jpeg, webp, bmp, gif (case-insensitive extension).
pub fn is_supported_image(path: &Path) -> bool {
    image_ext(path).is_some()
}

/// File names in widgets.json come from disk: only plain names (no dirs / "..") may be read or deleted,
/// so a tampered store can never point remove_widget at user files.
fn plain_name(name: &str) -> Option<&str> {
    let p = Path::new(name);
    (!name.is_empty() && p.file_name().and_then(|f| f.to_str()) == Some(name)).then_some(name)
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn now_millis() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

impl WidgetStore {
    /// "<prefix>-<ms>" (+ "-<n>" on collision): unique in this store and on disk.
    fn new_id(&self, prefix: &str, taken_on_disk: impl Fn(&str) -> bool) -> String {
        let stamp = now_millis();
        let mut n = 0u32;
        loop {
            let id = if n == 0 { format!("{prefix}-{stamp}") } else { format!("{prefix}-{stamp}-{n}") };
            if self.get(&id).is_none() && !taken_on_disk(&id) {
                return id;
            }
            n += 1;
        }
    }

    fn push_record(&mut self, id: String, kind: WidgetKind, rect: [i32; 4]) -> WidgetRecord {
        let z = self.widgets.iter().map(|w| w.z).max().map_or(0, |z| z + 1);
        let rec = WidgetRecord { id, kind, rect, pinned: false, collapsed: false, z, created_at: now_secs() };
        self.widgets.push(rec.clone());
        rec
    }

    /// New note: unique "note-..." id, writes widgets/<id>.md with `initial_md`, record added.
    pub fn create_note(&mut self, base: &Path, rect: [i32; 4], initial_md: &str) -> std::io::Result<WidgetRecord> {
        let dir = widgets_dir(base);
        fs::create_dir_all(&dir)?;
        let id = self.new_id(NOTE_PREFIX, |id| dir.join(format!("{id}.md")).exists());
        let md_file = format!("{id}.md");
        fs::write(dir.join(&md_file), initial_md)?;
        Ok(self.push_record(id, WidgetKind::Note { md_file, color: None }, rect))
    }

    /// New photo: copies `src` to widgets/media/<id>.<ext>. Unsupported ext -> InvalidInput, missing -> NotFound.
    pub fn create_photo_from_file(&mut self, base: &Path, src: &Path, rect: [i32; 4], aspect: f32) -> std::io::Result<WidgetRecord> {
        let ext = image_ext(src).ok_or_else(|| Error::new(ErrorKind::InvalidInput, "unsupported image type"))?;
        if !src.is_file() {
            return Err(Error::new(ErrorKind::NotFound, "image file not found"));
        }
        let dir = media_dir(base);
        fs::create_dir_all(&dir)?;
        let id = self.new_id(PHOTO_PREFIX, |id| dir.join(format!("{id}.{ext}")).exists());
        let image_file = format!("{id}.{ext}");
        fs::copy(src, dir.join(&image_file))?;
        Ok(self.push_record(id, WidgetKind::Photo { image_file, aspect }, rect))
    }

    /// New photo from straight RGBA: w > 0, h > 0, len == w*h*4 (else InvalidInput); saves widgets/media/<id>.png.
    pub fn create_photo_from_rgba(&mut self, base: &Path, w: u32, h: u32, rgba: &[u8], rect: [i32; 4]) -> std::io::Result<WidgetRecord> {
        let want = (w as u64) * (h as u64) * 4;
        if w == 0 || h == 0 || rgba.len() as u64 != want {
            return Err(Error::new(ErrorKind::InvalidInput, "bad RGBA buffer"));
        }
        let dir = media_dir(base);
        fs::create_dir_all(&dir)?;
        let id = self.new_id(PHOTO_PREFIX, |id| dir.join(format!("{id}.png")).exists());
        let image_file = format!("{id}.png");
        let path = dir.join(&image_file);
        if let Err(e) = write_png(&path, w, h, rgba) {
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        Ok(self.push_record(id, WidgetKind::Photo { image_file, aspect: w as f32 / h as f32 }, rect))
    }

    /// Path of the .md file of note `id`. None = unknown id / not a note / unsafe file name.
    fn note_path(&self, base: &Path, id: &str) -> Option<PathBuf> {
        match &self.get(id)?.kind {
            WidgetKind::Note { md_file, .. } => plain_name(md_file).map(|n| widgets_dir(base).join(n)),
            WidgetKind::Photo { .. } => None,
        }
    }

    /// Markdown of note `id`. None = unknown id / not a note / file missing.
    pub fn read_note_md(&self, base: &Path, id: &str) -> Option<String> {
        fs::read_to_string(self.note_path(base, id)?).ok()
    }

    pub fn write_note_md(&self, base: &Path, id: &str, md: &str) -> std::io::Result<()> {
        let path = self.note_path(base, id).ok_or_else(|| Error::new(ErrorKind::NotFound, "no such note"))?;
        fs::create_dir_all(widgets_dir(base))?;
        fs::write(path, md)
    }

    pub fn get(&self, id: &str) -> Option<&WidgetRecord> {
        self.widgets.iter().find(|w| w.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut WidgetRecord> {
        self.widgets.iter_mut().find(|w| w.id == id)
    }

    /// Drops the record, its .md / media file, and every edge with from == id || to == id. false = unknown id.
    pub fn remove_widget(&mut self, base: &Path, id: &str) -> bool {
        let Some(i) = self.widgets.iter().position(|w| w.id == id) else { return false };
        let rec = self.widgets.remove(i);
        let file = match &rec.kind {
            WidgetKind::Note { md_file, .. } => plain_name(md_file).map(|n| widgets_dir(base).join(n)),
            WidgetKind::Photo { image_file, .. } => plain_name(image_file).map(|n| media_dir(base).join(n)),
        };
        if let Some(f) = file {
            let _ = fs::remove_file(f); // already gone = fine
        }
        self.edges.retain(|e| e.from != id && e.to != id);
        true
    }

    /// Rect of widget `id` (anchor point for future edges).
    pub fn anchor_rect(&self, id: &str) -> Option<[i32; 4]> {
        self.get(id).map(|w| w.rect)
    }

    /// New edge. None for self-loop (from == to) or an existing (from, to) pair.
    pub fn add_edge(&mut self, from: &str, to: &str, style: &str, color: Option<String>) -> Option<EdgeRecord> {
        if from == to || self.edges.iter().any(|e| e.from == from && e.to == to) {
            return None;
        }
        let mut n = self.edges.len() + 1;
        let id = loop {
            let id = format!("{EDGE_PREFIX}-{n}");
            if !self.edges.iter().any(|e| e.id == id) {
                break id;
            }
            n += 1;
        };
        let e = EdgeRecord { id, from: from.into(), to: to.into(), style: style.into(), color };
        self.edges.push(e.clone());
        Some(e)
    }
}

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    let f = fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(Error::other)?;
    wr.write_image_data(rgba).map_err(Error::other)?;
    wr.finish().map_err(Error::other)
}

/// Clamp one axis: size in [min, room] (room wins if smaller), start so [start, start+size] stays in [lo, hi].
fn clamp_axis(start: i32, size: i32, lo: i32, hi: i32, min: i32) -> (i32, i32) {
    let room = (hi - lo).max(1);
    let size = size.max(min).min(room);
    (start.clamp(lo, hi - size), size)
}

/// rect [x, y, w, h] -> w >= min_w, h >= min_h, whole rect inside `wa`.
pub fn clamp_widget_rect(rect: [i32; 4], wa: RECT, min_w: i32, min_h: i32) -> [i32; 4] {
    let (x, w) = clamp_axis(rect[0], rect[2], wa.left, wa.right, min_w);
    let (y, h) = clamp_axis(rect[1], rect[3], wa.top, wa.bottom, min_h);
    [x, y, w, h]
}

/// New photo rect at `origin`: keeps img_w / img_h, larger side <= max_side, min 120 px, inside `wa`.
pub fn photo_fit_rect(origin: [i32; 2], img_w: u32, img_h: u32, max_side: i32, wa: RECT) -> [i32; 4] {
    let (iw, ih) = (img_w.max(1) as f32, img_h.max(1) as f32);
    let big = iw.max(ih);
    let side = big.clamp(PHOTO_MIN_SIDE as f32, (max_side.max(PHOTO_MIN_SIDE)) as f32);
    // never larger than the work area (keeps aspect, unlike a per-axis clamp)
    let room_w = (wa.right - wa.left).max(1) as f32;
    let room_h = (wa.bottom - wa.top).max(1) as f32;
    let k = (side / big).min(room_w / iw).min(room_h / ih);
    let w = ((iw * k).round() as i32).max(1);
    let h = ((ih * k).round() as i32).max(1);
    clamp_widget_rect([origin[0], origin[1], w, h], wa, 1, 1)
}

/// Corner resize keeping `aspect` (w / h): uses the larger of width-driven and height-driven targets from `dx`/`dy`,
/// keeping `aspect` and clamping to `[min_side, max_w/max_h]`.
#[allow(clippy::too_many_arguments)]
pub fn aspect_resize(orig_w: i32, orig_h: i32, dx: i32, dy: i32, aspect: f32, min_side: i32, max_w: i32, max_h: i32) -> (i32, i32) {
    let a = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else if orig_w > 0 && orig_h > 0 {
        orig_w as f32 / orig_h as f32
    } else {
        1.0
    };
    let by_w = (orig_w + dx) as f32;
    let by_h = (orig_h + dy) as f32 * a;
    // limits expressed as width: min side on both axes, max_w / max_h on both axes
    let lo = (min_side as f32).max(min_side as f32 * a);
    let hi = (max_w as f32).min(max_h as f32 * a).max(1.0);
    let w = by_w.max(by_h).max(lo).min(hi); // max wins over min: window must fit
    let h = (w / a).round().max(1.0);
    (w.round().max(1.0) as i32, h as i32)
}

/// "+" menu: 1 Note, 2 Photo from file…, 3 Photo from clipboard (RU / EN).
pub fn widget_menu_items(en: bool) -> Vec<(u32, String)> {
    let t = |ru: &str, e: &str| if en { e.to_string() } else { ru.to_string() };
    vec![
        (1, t("Заметка", "Note")),
        (2, t("Фото из файла…", "Photo from file…")),
        (3, t("Фото из буфера", "Photo from clipboard")),
    ]
}

/// Pure twin of MonitorFromRect(DEFAULTTONEAREST): work area with the biggest overlap with `rect` [x, y, w, h],
/// else the one nearest to its center; `fallback` when no monitors.
pub fn pick_monitor_work_area(rect: [i32; 4], monitors: &[RECT], fallback: RECT) -> RECT {
    let r = RECT {
        left: rect[0],
        top: rect[1],
        right: rect[0].saturating_add(rect[2].max(1)),
        bottom: rect[1].saturating_add(rect[3].max(1)),
    };
    let overlap = |m: &RECT| -> i64 {
        let ix = r.right.min(m.right) as i64 - r.left.max(m.left) as i64;
        let iy = r.bottom.min(m.bottom) as i64 - r.top.max(m.top) as i64;
        if ix > 0 && iy > 0 { ix * iy } else { 0 }
    };
    if let Some(best) = monitors.iter().filter(|m| overlap(m) > 0).max_by_key(|m| overlap(m)) {
        return *best;
    }
    let (cx, cy) = ((r.left as i64 + r.right as i64) / 2, (r.top as i64 + r.bottom as i64) / 2);
    let dist = |m: &RECT| -> i64 {
        let dx = cx - cx.clamp(m.left as i64, m.right as i64);
        let dy = cy - cy.clamp(m.top as i64, m.bottom as i64);
        dx * dx + dy * dy
    };
    monitors.iter().min_by_key(|m| dist(m)).copied().unwrap_or(fallback)
}

/// Photo rect [x, y, w, h] with exact `aspect` (w / h): too small side grows the other one proportionally
/// (4:1 at min 120x90 -> 360x90, no gray bars), whole rect scaled down to fit `wa`, then kept inside it.
pub fn photo_aspect_rect(rect: [i32; 4], aspect: f32, min_w: i32, min_h: i32, wa: RECT) -> [i32; 4] {
    let a = if aspect.is_finite() && aspect > PHOTO_MIN_ASPECT {
        aspect
    } else if rect[3] > 0 {
        rect[2].max(1) as f32 / rect[3] as f32
    } else {
        1.0
    };
    let mut w = rect[2].max(min_w).max(1) as f32;
    let mut h = (w / a).round().max(1.0);
    if h < min_h as f32 {
        h = min_h as f32;
        w = (h * a).round();
    }
    if w < min_w as f32 {
        w = min_w as f32;
        h = (w / a).round();
    }
    let room_w = (wa.right - wa.left).max(1) as f32;
    let room_h = (wa.bottom - wa.top).max(1) as f32;
    if w > room_w || h > room_h {
        let k = (room_w / w).min(room_h / h);
        w *= k;
        h *= k;
    }
    clamp_widget_rect([rect[0], rect[1], (w.round() as i32).max(1), (h.round() as i32).max(1)], wa, 1, 1)
}
