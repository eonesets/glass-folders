// Кратко: тесты Блока A (TDD, пишутся до кода): хранилище виджетов widgets.json, заметки/фото на диске,
// удаление с чисткой связей, геометрия окон виджетов, меню «+» и трей, настройка note_toolbar. Спека: docs/dev/STATUS.md.
//
// Run only this block: cargo test --manifest-path app/Cargo.toml widgets_tests
// Isolation: every test uses its own temp `base` dir (never real %APPDATA%), removed on drop.
// Rect format: [x, y, w, h].

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::RECT;

use crate::model;
use crate::widgets::{self, EdgeRecord, WidgetKind, WidgetRecord, WidgetStore};

// ---------- helpers ----------

struct Tmp(PathBuf);

impl Tmp {
    fn new(name: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!("gf_widgets_{}_{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wa() -> RECT {
    RECT { left: 0, top: 0, right: 1920, bottom: 1040 }
}

fn inside(r: [i32; 4], wa: RECT) -> bool {
    r[0] >= wa.left && r[1] >= wa.top && r[0] + r[2] <= wa.right && r[1] + r[3] <= wa.bottom
}

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d).unwrap();
    }
    let f = fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().unwrap();
    wr.write_image_data(rgba).unwrap();
}

fn read_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let bytes = fs::read(path).unwrap();
    let dec = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut rd = dec.read_info().unwrap();
    let mut buf = vec![0u8; rd.output_buffer_size().unwrap()];
    let info = rd.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}

fn note_file(base: &Path, rec: &WidgetRecord) -> PathBuf {
    match &rec.kind {
        WidgetKind::Note { md_file, .. } => widgets::widgets_dir(base).join(md_file),
        k => panic!("expected note kind, got {k:?}"),
    }
}

fn photo_file(base: &Path, rec: &WidgetRecord) -> PathBuf {
    match &rec.kind {
        WidgetKind::Photo { image_file, .. } => widgets::media_dir(base).join(image_file),
        k => panic!("expected photo kind, got {k:?}"),
    }
}

fn red_px(w: u32, h: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for i in 0..w * h {
        v.extend_from_slice(&[255, (i % 256) as u8, 0, 255]);
    }
    v
}

// ---------- paths ----------

// catches: mismatch between widgets.json / widgets/ / widgets/media/ paths causing saved notes or photos to be lost on restart
#[test]
fn store_paths_layout() {
    let base = Path::new(r"C:\gf_base_test");
    assert_eq!(widgets::widgets_dir(base), base.join("widgets"));
    assert_eq!(widgets::media_dir(base), base.join("widgets").join("media"));
    assert_eq!(widgets::store_path(base), base.join("widgets.json"));
}

// catches: hardcoding a wrong app data directory or ignoring %APPDATA% override in headless test runs
#[test]
fn app_data_dir_is_glass_folders_under_appdata() {
    let appdata = PathBuf::from(std::env::var("APPDATA").unwrap_or_default());
    assert_eq!(widgets::app_data_dir(), appdata.join("glass-folders"));
}

// ---------- load / save ----------

// catches: panicking or initializing version=0 on a clean install where widgets.json does not exist yet
#[test]
fn load_store_missing_file_is_empty_v1() {
    let t = Tmp::new("load_missing");
    let s = widgets::load_store(&t.0);
    assert_eq!(s.version, 1);
    assert!(s.widgets.is_empty());
    assert!(s.edges.is_empty());
}

// catches: app crashing at startup when widgets.json is truncated or corrupted by an abrupt power loss
#[test]
fn load_store_corrupt_json_falls_back_to_empty() {
    let t = Tmp::new("load_corrupt");
    fs::write(widgets::store_path(&t.0), "{ this is not json ]]]").unwrap();
    let s = widgets::load_store(&t.0);
    assert_eq!(s, WidgetStore::default());
    assert_eq!(s.version, 1);
    // also binary garbage
    fs::write(widgets::store_path(&t.0), [0xffu8, 0x00, 0xfe, 0x12]).unwrap();
    assert_eq!(widgets::load_store(&t.0), WidgetStore::default());
}

// catches: missing #[serde(default)] rejecting older or partial widgets.json files and wiping all user widgets
#[test]
fn load_store_partial_json_fills_defaults() {
    let t = Tmp::new("load_partial");
    fs::write(
        widgets::store_path(&t.0),
        r#"{"widgets":[{"id":"note-1","kind":{"type":"note","md_file":"note-1.md"}}]}"#,
    )
    .unwrap();
    let s = widgets::load_store(&t.0);
    assert_eq!(s.version, 1, "missing version -> 1");
    assert!(s.edges.is_empty());
    assert_eq!(s.widgets.len(), 1);
    let w = &s.widgets[0];
    assert_eq!(w.id, "note-1");
    assert_eq!(w.kind, WidgetKind::Note { md_file: "note-1.md".into(), color: None });
    assert_eq!(w.rect, [0, 0, 0, 0]);
    assert!(!w.pinned && !w.collapsed);
}

// catches: failing to create missing parent dirs on first save, wrong serde tag format for WidgetKind, or dropping edges/fields on roundtrip
#[test]
fn save_store_creates_base_and_roundtrips() {
    let t = Tmp::new("save_rt");
    let base = t.p("nested/deeper"); // does not exist yet
    let store = WidgetStore {
        version: 1,
        widgets: vec![
            WidgetRecord {
                id: "note-a".into(),
                kind: WidgetKind::Note { md_file: "note-a.md".into(), color: Some("#ff8800".into()) },
                rect: [10, 20, 300, 200],
                pinned: true,
                collapsed: false,
                z: 3,
                created_at: 1_700_000_000,
            },
            WidgetRecord {
                id: "photo-b".into(),
                kind: WidgetKind::Photo { image_file: "photo-b.png".into(), aspect: 1.5 },
                rect: [400, 50, 300, 200],
                pinned: false,
                collapsed: true,
                z: 1,
                created_at: 1_700_000_100,
            },
        ],
        edges: vec![EdgeRecord { id: "edge-1".into(), from: "note-a".into(), to: "folder:Work".into(), style: "thread".into(), color: None }],
    };
    widgets::save_store(&base, &store).expect("save_store must create base dir and write");
    assert!(widgets::store_path(&base).is_file());
    let json = fs::read_to_string(widgets::store_path(&base)).unwrap();
    assert!(json.contains(r#""type":"note""#) || json.contains(r#""type": "note""#), "kind tag snake_case: {json}");
    assert!(json.contains(r#""type":"photo""#) || json.contains(r#""type": "photo""#), "kind tag snake_case: {json}");
    assert_eq!(widgets::load_store(&base), store);
}

// catches: atomic save using fs::rename failing on Windows when widgets.json already exists, leaving stale deleted widgets behind
#[test]
fn save_store_overwrites_previous_content() {
    let t = Tmp::new("save_over");
    let mut s = WidgetStore::default();
    s.create_note(&t.0, [0, 0, 200, 150], "one").unwrap();
    s.create_note(&t.0, [10, 10, 200, 150], "two").unwrap();
    widgets::save_store(&t.0, &s).unwrap();
    let first = s.widgets[0].id.clone();
    assert!(s.remove_widget(&t.0, &first));
    widgets::save_store(&t.0, &s).unwrap();
    let back = widgets::load_store(&t.0);
    assert_eq!(back.widgets.len(), 1);
    assert_eq!(back, s);
}

// ---------- images ----------

// catches: case-sensitive extension check rejecting .PNG/.JPG photos or accepting dangerous double-extension files like foo.png.exe
#[test]
fn supported_image_extensions() {
    for ok in ["a.png", "b.jpg", "c.jpeg", "d.webp", "e.bmp", "f.gif", "G.PNG", "h.JpG", "фото.JPEG", r"C:\x y\z.Webp"] {
        assert!(widgets::is_supported_image(Path::new(ok)), "{ok} must be supported");
    }
    for bad in ["a.txt", "b.lnk", "c", "png", "d.png.exe", "e.tiff", "f.svg", ".png.bak", ""] {
        assert!(!widgets::is_supported_image(Path::new(bad)), "{bad} must be rejected");
    }
}

// ---------- notes ----------

// catches: creating a note without writing its UTF-8 .md file to widgets/<id>.md or leaving created_at=0/missing record
#[test]
fn create_note_writes_md_and_record() {
    let t = Tmp::new("note_create");
    let mut s = WidgetStore::default();
    let rec = s.create_note(&t.0, [100, 120, 260, 180], "# Покупки\n- [ ] молоко\n").unwrap();
    assert!(rec.id.starts_with("note-"), "id {}", rec.id);
    assert_eq!(rec.rect, [100, 120, 260, 180]);
    assert!(rec.created_at > 1_600_000_000, "created_at = unix seconds, got {}", rec.created_at);
    let f = note_file(&t.0, &rec);
    assert_eq!(f, widgets::widgets_dir(&t.0).join(format!("{}.md", rec.id)), "note lives at widgets/<id>.md");
    assert_eq!(fs::read_to_string(&f).unwrap(), "# Покупки\n- [ ] молоко\n");
    assert_eq!(s.widgets.len(), 1);
    assert_eq!(s.get(&rec.id), Some(&rec));
    assert_eq!(s.read_note_md(&t.0, &rec.id).as_deref(), Some("# Покупки\n- [ ] молоко\n"));
}

// catches: timestamp-only note IDs colliding when two notes are created within the same second, overwriting each other's .md file
#[test]
fn create_note_ids_unique() {
    let t = Tmp::new("note_unique");
    let mut s = WidgetStore::default();
    let mut ids = Vec::new();
    for i in 0..20 {
        ids.push(s.create_note(&t.0, [i, i, 200, 150], "").unwrap().id);
    }
    let mut d = ids.clone();
    d.sort();
    d.dedup();
    assert_eq!(d.len(), 20, "ids must be unique even when created in the same second: {ids:?}");
    assert_eq!(files_in(&widgets::widgets_dir(&t.0)).iter().filter(|p| p.extension().is_some_and(|e| e == "md")).count(), 20);
}

// catches: write_note_md truncating UTF-8/Cyrillic content or failing to overwrite the .md file on disk
#[test]
fn write_then_read_note_md() {
    let t = Tmp::new("note_rw");
    let mut s = WidgetStore::default();
    let rec = s.create_note(&t.0, [0, 0, 200, 150], "old").unwrap();
    s.write_note_md(&t.0, &rec.id, "| A | B |\n|---|---|\n| 1 | 2 |\nпривет $x^2$").unwrap();
    assert_eq!(s.read_note_md(&t.0, &rec.id).as_deref(), Some("| A | B |\n|---|---|\n| 1 | 2 |\nпривет $x^2$"));
    assert_eq!(fs::read_to_string(note_file(&t.0, &rec)).unwrap(), "| A | B |\n|---|---|\n| 1 | 2 |\nпривет $x^2$");
}

// catches: read_note_md panicking or trying to read binary PNG bytes as UTF-8 when given a photo widget id or unknown id
#[test]
fn read_note_md_unknown_or_photo_is_none() {
    let t = Tmp::new("note_read_none");
    let mut s = WidgetStore::default();
    let ph = s.create_photo_from_rgba(&t.0, 2, 2, &red_px(2, 2), [0, 0, 150, 150]).unwrap();
    assert_eq!(s.read_note_md(&t.0, "note-nope"), None);
    assert_eq!(s.read_note_md(&t.0, &ph.id), None, "photo has no markdown");
}

// catches: write_note_md creating orphan .md files on disk for a deleted or nonexistent widget id
#[test]
fn write_note_md_unknown_id_creates_nothing() {
    let t = Tmp::new("note_write_unknown");
    let s = WidgetStore::default();
    let r = s.write_note_md(&t.0, "note-ghost", "boo");
    assert!(r.is_err(), "writing an unknown note must be an error");
    assert!(!widgets::widgets_dir(&t.0).join("note-ghost.md").exists());
}

// catches: get_mut mutating a cloned copy instead of the stored record, causing rect/pinned/collapsed updates to vanish
#[test]
fn get_mut_changes_record() {
    let t = Tmp::new("get_mut");
    let mut s = WidgetStore::default();
    let rec = s.create_note(&t.0, [0, 0, 200, 150], "").unwrap();
    {
        let r = s.get_mut(&rec.id).expect("get_mut");
        r.rect = [5, 6, 300, 400];
        r.pinned = true;
        r.collapsed = true;
    }
    let r = s.get(&rec.id).unwrap();
    assert_eq!(r.rect, [5, 6, 300, 400]);
    assert!(r.pinned && r.collapsed);
    assert!(s.get("note-missing").is_none());
    assert!(s.get_mut("note-missing").is_none());
}

// ---------- photos ----------

// catches: referencing the original photo path instead of copying into widgets/media/, breaking the widget when the user deletes the source file
#[test]
fn create_photo_from_file_copies_into_media() {
    let t = Tmp::new("photo_file");
    let src = t.p("src/моё фото.png");
    write_png(&src, 3, 2, &red_px(3, 2));
    let src_bytes = fs::read(&src).unwrap();
    let mut s = WidgetStore::default();
    let rec = s.create_photo_from_file(&t.0, &src, [50, 60, 300, 200], 1.5).unwrap();
    assert!(rec.id.starts_with("photo-"), "id {}", rec.id);
    assert_eq!(rec.rect, [50, 60, 300, 200]);
    let copy = photo_file(&t.0, &rec);
    assert_eq!(copy, widgets::media_dir(&t.0).join(format!("{}.png", rec.id)), "copy at widgets/media/<id>.<ext>");
    assert_eq!(fs::read(&copy).unwrap(), src_bytes, "byte-exact copy");
    match &rec.kind {
        WidgetKind::Photo { aspect, .. } => assert!((aspect - 1.5).abs() < 1e-4),
        _ => unreachable!(),
    }
    // widget must not depend on the original
    fs::remove_file(&src).unwrap();
    assert!(copy.is_file(), "copy survives removal of the source");
    assert_eq!(s.get(&rec.id), Some(&rec));
}

// catches: copying arbitrary non-image files (e.g. .txt/.bat) into widgets/media/ and adding broken photo records to widgets.json
#[test]
fn create_photo_from_file_rejects_unsupported_ext() {
    let t = Tmp::new("photo_badext");
    let src = t.p("src/doc.txt");
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    fs::write(&src, "not an image").unwrap();
    let mut s = WidgetStore::default();
    let e = s.create_photo_from_file(&t.0, &src, [0, 0, 200, 200], 1.0).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidInput);
    assert!(s.widgets.is_empty(), "no record on error");
    assert!(files_in(&widgets::media_dir(&t.0)).is_empty(), "nothing copied on error");
}

// catches: creating a dangling widgets.json record when the picked image file no longer exists on disk
#[test]
fn create_photo_from_file_rejects_missing_file() {
    let t = Tmp::new("photo_missing");
    let mut s = WidgetStore::default();
    let e = s.create_photo_from_file(&t.0, &t.p("nope/ghost.png"), [0, 0, 200, 200], 1.0).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    assert!(s.widgets.is_empty());
    assert!(files_in(&widgets::media_dir(&t.0)).is_empty());
}

// catches: corrupt PNG encoding, swapped RGBA channels, or wrong aspect ratio (h/w instead of w/h) when saving a clipboard photo
#[test]
fn create_photo_from_rgba_saves_png() {
    let t = Tmp::new("photo_rgba");
    let px = red_px(4, 2);
    let mut s = WidgetStore::default();
    let rec = s.create_photo_from_rgba(&t.0, 4, 2, &px, [10, 10, 200, 100]).unwrap();
    assert!(rec.id.starts_with("photo-"));
    let f = photo_file(&t.0, &rec);
    assert_eq!(f, widgets::media_dir(&t.0).join(format!("{}.png", rec.id)));
    let (w, h, back) = read_png(&f);
    assert_eq!((w, h), (4, 2));
    assert_eq!(back, px, "pixels saved losslessly");
    match &rec.kind {
        WidgetKind::Photo { aspect, .. } => assert!((aspect - 2.0).abs() < 1e-4, "aspect = w / h"),
        _ => unreachable!(),
    }
}

// catches: panicking on 0xN / mismatched-length RGBA buffers or leaving empty corrupt PNGs on disk on invalid input
#[test]
fn create_photo_from_rgba_validates_input() {
    let t = Tmp::new("photo_rgba_bad");
    let mut s = WidgetStore::default();
    for (w, h, len) in [(0u32, 2u32, 0usize), (2, 0, 0), (2, 2, 15), (2, 2, 17), (2, 2, 0)] {
        let e = s.create_photo_from_rgba(&t.0, w, h, &vec![0u8; len], [0, 0, 100, 100]).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidInput, "w={w} h={h} len={len}");
    }
    assert!(s.widgets.is_empty());
    assert!(files_in(&widgets::media_dir(&t.0)).is_empty());
}

// ---------- remove + edges ----------

// catches: deleting a note leaving orphan .md files on disk or dangling edges pointing to/from the deleted widget id
#[test]
fn remove_note_deletes_md_and_edges() {
    let t = Tmp::new("rm_note");
    let mut s = WidgetStore::default();
    let a = s.create_note(&t.0, [0, 0, 200, 150], "a").unwrap();
    let b = s.create_note(&t.0, [300, 0, 200, 150], "b").unwrap();
    let c = s.create_photo_from_rgba(&t.0, 2, 2, &red_px(2, 2), [600, 0, 150, 150]).unwrap();
    s.add_edge(&a.id, &b.id, "thread", None).unwrap();
    s.add_edge(&c.id, &a.id, "pipe", Some("#00ff00".into())).unwrap();
    s.add_edge(&b.id, &c.id, "thread", None).unwrap();
    s.add_edge(&a.id, "folder:Work", "thread", None).unwrap();
    let a_md = note_file(&t.0, &a);
    assert!(a_md.is_file());

    assert!(s.remove_widget(&t.0, &a.id));
    assert!(s.get(&a.id).is_none());
    assert!(!a_md.exists(), "note .md removed");
    assert!(s.edges.iter().all(|e| e.from != a.id && e.to != a.id), "edges with the removed widget dropped: {:?}", s.edges);
    assert_eq!(s.edges.len(), 1, "unrelated edge b->c kept");
    assert_eq!((s.edges[0].from.as_str(), s.edges[0].to.as_str()), (b.id.as_str(), c.id.as_str()));
    assert!(note_file(&t.0, &b).is_file(), "other note untouched");
    assert!(photo_file(&t.0, &c).is_file(), "other photo untouched");
}

// catches: deleting a photo widget leaking copied image files forever in %APPDATA%/glass-folders/widgets/media/
#[test]
fn remove_photo_deletes_media() {
    let t = Tmp::new("rm_photo");
    let mut s = WidgetStore::default();
    let p = s.create_photo_from_rgba(&t.0, 2, 2, &red_px(2, 2), [0, 0, 150, 150]).unwrap();
    let f = photo_file(&t.0, &p);
    assert!(f.is_file());
    assert!(s.remove_widget(&t.0, &p.id));
    assert!(!f.exists(), "media file removed");
    assert!(s.widgets.is_empty());
}

// catches: remove_widget returning true or corrupting existing notes when called with a stale/already-deleted id
#[test]
fn remove_unknown_widget_is_false() {
    let t = Tmp::new("rm_unknown");
    let mut s = WidgetStore::default();
    let a = s.create_note(&t.0, [0, 0, 200, 150], "a").unwrap();
    assert!(!s.remove_widget(&t.0, "note-unknown"));
    assert_eq!(s.widgets.len(), 1);
    assert!(note_file(&t.0, &a).is_file());
}

// catches: allowing self-loop edges, duplicate (from, to) edges, or colliding edge IDs in the v1.3 links foundation
#[test]
fn add_edge_rules() {
    let t = Tmp::new("edges");
    let mut s = WidgetStore::default();
    let a = s.create_note(&t.0, [0, 0, 200, 150], "a").unwrap();
    let b = s.create_note(&t.0, [300, 0, 200, 150], "b").unwrap();

    assert!(s.add_edge(&a.id, &a.id, "thread", None).is_none(), "self-loop forbidden");
    let e = s.add_edge(&a.id, &b.id, "thread", Some("#123456".into())).expect("first edge");
    assert_eq!((e.from.as_str(), e.to.as_str(), e.style.as_str()), (a.id.as_str(), b.id.as_str(), "thread"));
    assert_eq!(e.color.as_deref(), Some("#123456"));
    assert!(!e.id.is_empty());
    assert!(s.add_edge(&a.id, &b.id, "pipe", None).is_none(), "duplicate (from, to) pair forbidden");
    assert_eq!(s.edges.len(), 1);
    let back = s.add_edge(&b.id, &a.id, "thread", None).expect("reverse direction is another pair");
    let f = s.add_edge(&a.id, "folder:Work", "thread", None).expect("edge to folder");
    let ids = [e.id.clone(), back.id.clone(), f.id.clone()];
    assert!(ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2], "edge ids unique: {ids:?}");
    assert_eq!(s.edges.len(), 3);
    assert!(s.edges.contains(&e));
}

// catches: anchor_rect returning stale initial coordinates after a widget is moved/resized instead of its current rect
#[test]
fn anchor_rect_of_widget() {
    let t = Tmp::new("anchor");
    let mut s = WidgetStore::default();
    let a = s.create_note(&t.0, [11, 22, 333, 244], "a").unwrap();
    assert_eq!(s.anchor_rect(&a.id), Some([11, 22, 333, 244]));
    s.get_mut(&a.id).unwrap().rect = [1, 2, 3, 4];
    assert_eq!(s.anchor_rect(&a.id), Some([1, 2, 3, 4]), "follows the record");
    assert_eq!(s.anchor_rect("photo-none"), None);
}

// ---------- geometry ----------

// catches: clamp_widget_rect unnecessarily shifting widgets that already fit cleanly inside the work area
#[test]
fn clamp_widget_rect_inside_is_unchanged() {
    assert_eq!(widgets::clamp_widget_rect([100, 100, 300, 200], wa(), 120, 80), [100, 100, 300, 200]);
}

// catches: widgets restored from a disconnected secondary monitor getting stuck off-screen or shrinking instead of sliding inside work_area
#[test]
fn clamp_widget_rect_pulls_back_from_edges() {
    let r = widgets::clamp_widget_rect([1800, 1000, 300, 200], wa(), 120, 80);
    assert_eq!((r[2], r[3]), (300, 200), "size kept");
    assert!(inside(r, wa()), "{r:?}");
    assert_eq!((r[0], r[1]), (1620, 840));
    let r = widgets::clamp_widget_rect([-50, -70, 300, 200], wa(), 120, 80);
    assert_eq!(r, [0, 0, 300, 200]);
}

// catches: corrupt tiny rect in widgets.json producing an unclickable 5px-tall invisible widget
#[test]
fn clamp_widget_rect_grows_to_min() {
    let r = widgets::clamp_widget_rect([10, 10, 20, 5], wa(), 120, 80);
    assert!(r[2] >= 120 && r[3] >= 80, "{r:?}");
    assert!(inside(r, wa()));
}

// catches: oversized saved rect overflowing an offset work_area (e.g. top/left taskbar) or underflowing clamp bounds
#[test]
fn clamp_widget_rect_bigger_than_work_area() {
    let w = RECT { left: 100, top: 50, right: 900, bottom: 650 };
    let r = widgets::clamp_widget_rect([0, 0, 5000, 4000], w, 120, 80);
    assert!(inside(r, w), "{r:?} must fit {w:?}");
    assert!(r[2] >= 120 && r[3] >= 80);
}

fn ratio(r: [i32; 4]) -> f32 {
    r[2] as f32 / r[3] as f32
}

// catches: stretching landscape or portrait photos into a square or capping the wrong axis against max_side
#[test]
fn photo_fit_rect_landscape_and_portrait() {
    let r = widgets::photo_fit_rect([200, 100], 800, 400, 300, wa());
    assert_eq!(r, [200, 100, 300, 150]);
    let r = widgets::photo_fit_rect([200, 100], 400, 800, 300, wa());
    assert_eq!(r, [200, 100, 150, 300]);
    let r = widgets::photo_fit_rect([0, 0], 1920, 1080, 320, wa());
    assert_eq!(r[2], 320);
    assert!((ratio(r) - 1920.0 / 1080.0).abs() < 0.02, "{r:?}");
}

// catches: tiny icon/sticker images creating a microscopic photo widget too small to grab or show the 4 header buttons
#[test]
fn photo_fit_rect_small_image_min_120() {
    let r = widgets::photo_fit_rect([10, 10], 50, 25, 300, wa());
    assert!(r[2].max(r[3]) >= 120, "tiny image still >= 120 px: {r:?}");
    assert!(r[2].max(r[3]) <= 300);
    assert!((ratio(r) - 2.0).abs() < 0.05, "aspect kept: {r:?}");
}

// catches: creating a photo widget from a folder near the bottom-right screen edge spawning half off-screen
#[test]
fn photo_fit_rect_stays_in_work_area() {
    let r = widgets::photo_fit_rect([1900, 1030], 800, 400, 300, wa());
    assert_eq!((r[2], r[3]), (300, 150));
    assert!(inside(r, wa()), "{r:?}");
}

// catches: dragging the photo resize grip vertically doing nothing or distorting the image aspect ratio
#[test]
fn aspect_resize_keeps_ratio() {
    let (w, h) = widgets::aspect_resize(200, 100, 100, 0, 2.0, 60, 2000, 2000);
    assert_eq!((w, h), (300, 150));
    let (w, h) = widgets::aspect_resize(200, 100, 0, 50, 2.0, 60, 2000, 2000);
    assert_eq!((w, h), (300, 150), "vertical drag drives the size too");
    let (w, h) = widgets::aspect_resize(300, 200, 37, 11, 1.5, 60, 2000, 2000);
    assert!(w > 300 && h > 200);
    assert!(((w as f32 / h as f32) - 1.5).abs() < 0.02, "({w}, {h})");
}

// catches: clamping width and height independently at min/max bounds, squashing the photo's aspect ratio when dragged past limits
#[test]
fn aspect_resize_min_and_max() {
    let (w, h) = widgets::aspect_resize(200, 100, -1000, -1000, 2.0, 60, 2000, 2000);
    assert!(w.min(h) >= 60, "min side: ({w}, {h})");
    assert!(((w as f32 / h as f32) - 2.0).abs() < 0.05, "({w}, {h})");
    let (w, h) = widgets::aspect_resize(200, 100, 5000, 5000, 2.0, 60, 800, 600);
    assert!(w <= 800 && h <= 600, "max: ({w}, {h})");
    assert!(((w as f32 / h as f32) - 2.0).abs() < 0.05, "({w}, {h})");
}

// ---------- menus ----------

// catches: swapped RU/EN labels or wrong action IDs in the "+" widget creation menu
#[test]
fn widget_menu_items_localized() {
    let ru = widgets::widget_menu_items(false);
    let en = widgets::widget_menu_items(true);
    assert_eq!(
        ru,
        vec![(1, "Заметка".to_string()), (2, "Фото из файла…".to_string()), (3, "Фото из буфера".to_string())]
    );
    assert_eq!(
        en,
        vec![(1, "Note".to_string()), (2, "Photo from file…".to_string()), (3, "Photo from clipboard".to_string())]
    );
}

// catches: missing widget creation entries in the tray menu, wrong separator placement, or accidentally marking widget items checked
#[test]
fn tray_menu_has_widget_items_first() {
    for en in [false, true] {
        for auto in [false, true] {
            let m = crate::win::tray_menu_items(en, auto);
            let ids: Vec<u32> = m.iter().map(|(id, _, _, _)| *id).collect();
            assert_eq!(ids, vec![10, 11, 12, 0, 1, 2, 0, 3], "en={en} auto={auto}");
            for (id, text, enabled, checked) in &m {
                if *id >= 10 {
                    assert!(*enabled && !*checked && !text.is_empty(), "widget item {id}");
                }
            }
            let checked: Vec<u32> = m.iter().filter(|(_, _, _, c)| *c).map(|(id, _, _, _)| *id).collect();
            assert_eq!(checked, if auto { vec![1] } else { vec![] }, "only autostart can be checked");
        }
    }
    let label = |en: bool, id: u32| crate::win::tray_menu_items(en, false).into_iter().find(|i| i.0 == id).unwrap().1;
    assert_eq!(label(false, 10), "Новая заметка");
    assert_eq!(label(false, 11), "Добавить фото…");
    assert_eq!(label(false, 12), "Фото из буфера");
    assert_eq!(label(true, 10), "New note");
    assert_eq!(label(true, 11), "Add photo…");
    assert_eq!(label(true, 12), "Photo from clipboard");
    // v1.1 items keep their meaning
    assert_eq!(label(false, 1), "Запуск с Windows");
    assert_eq!(label(true, 3), "Quit");
}

// ---------- settings ----------

// catches: upgrading from v1.1 settings.json defaulting note_toolbar to false (via bool::default) or failing to persist note_toolbar=false
#[test]
fn settings_note_toolbar_default_on_and_persisted() {
    assert!(model::Settings::default().note_toolbar, "default on");
    let old: model::Settings = serde_json::from_str(r#"{"lang":0}"#).unwrap();
    assert!(old.note_toolbar, "v1.1 settings.json without the key -> on");
    let off: model::Settings = serde_json::from_str(r#"{"lang":1,"note_toolbar":false}"#).unwrap();
    assert!(!off.note_toolbar);
    let json = serde_json::to_string(&off).unwrap();
    assert!(json.contains(r#""note_toolbar":false"#), "{json}");
    let back: model::Settings = serde_json::from_str(&json).unwrap();
    assert!(!back.note_toolbar);
    assert_eq!(back.lang, 1);
}

// ---------- QA Run 1 regression tests ----------

// catches: clamping widgets against primary-only work_area instead of nearest monitor, snapping negative-X secondary-monitor widgets onto primary [0, y]
#[test]
fn multi_monitor_pick_preserves_secondary_negative_x() {
    let left = RECT { left: -1920, top: 0, right: 0, bottom: 1040 };
    let prim = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
    let mons = [left, prim];

    let r_left = [-1500, 400, 280, 220];
    let wa_left = widgets::pick_monitor_work_area(r_left, &mons, prim);
    assert_eq!(wa_left, left);
    assert_eq!(widgets::clamp_widget_rect(r_left, wa_left, 200, 160), r_left);

    let r_prim = [200, 200, 280, 220];
    assert_eq!(widgets::pick_monitor_work_area(r_prim, &mons, prim), prim);

    let r_far = [5000, 400, 280, 220];
    let wa_far = widgets::pick_monitor_work_area(r_far, &mons, prim);
    assert_eq!(wa_far, prim);
    let clamped = widgets::clamp_widget_rect(r_far, wa_far, 200, 160);
    assert!(inside(clamped, prim));

    assert_eq!(widgets::pick_monitor_work_area(r_left, &[], prim), prim);
}

// catches: broken MonitorFromRect/GetMonitorInfoW wrapper returning empty RECT or ignoring rcWork
#[test]
fn work_area_for_rect_matches_primary() {
    let prim = crate::win::work_area();
    let got = crate::win::work_area_for_rect(prim);
    assert!(got.right > got.left && got.bottom > got.top);
    assert_eq!(got, prim);
}

// catches: clamping extreme 4:1 wide or 1:4 tall photos independently at min_w/min_h (160x90 gray bars) instead of growing the other axis proportionally
#[test]
fn photo_aspect_rect_grows_other_axis_for_wide_and_tall() {
    let r = widgets::photo_aspect_rect([100, 100, 160, 120], 4.0, 120, 90, wa());
    assert!(r[2] >= 120 && r[3] >= 90, "{r:?}");
    assert!((ratio(r) - 4.0).abs() < 0.05, "{r:?}");
    assert!(inside(r, wa()), "{r:?}");

    let r = widgets::photo_aspect_rect([100, 100, 200, 150], 0.25, 120, 90, wa());
    assert!(r[2] >= 120 && r[3] >= 90, "{r:?}");
    assert!((ratio(r) - 0.25).abs() < 0.05, "{r:?}");
    assert!(inside(r, wa()), "{r:?}");

    let r = widgets::photo_aspect_rect([200, 200, 200, 150], 4.0 / 3.0, 120, 90, wa());
    assert_eq!(r, [200, 200, 200, 150]);
}
