// Кратко: тесты Блока C (TDD): порядок окон виджетов при Win+D, загрузка картинок в RGBA (PNG/BMP/JPEG/GIF/WEBP,
// сжатие с пропорциями, битые файлы), потокобезопасные (thread_local!) тестовые подмены буфера обмена и диалога файла.
//
// Run only this block: cargo test --manifest-path app/Cargo.toml photo_tests
// Contracts: plat::Kind::{Widget, Toolbar}; plat::z_place / z_layer; win::load_image_rgba(path, max_dim);
// win::clipboard_image_rgba(); plat::set_test_clipboard_image(Option<(w, h, rgba)>);
// shell::pick_image_file(owner, en); plat::set_file_pick(Option<PathBuf>) / plat::take_file_pick().
// load_image_rgba is called on plain test threads: it must init COM itself if needed (no win::com_init here).
// Isolation: offscreen mode and all test hooks are thread_local!; real clipboard sequence number must not change.

use std::fs;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;

use crate::plat::{self, Kind, ZPlace};

// ---------- helpers ----------

struct Tmp(PathBuf);

impl Tmp {
    fn new(name: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!("gf_photo_{}_{}", std::process::id(), name));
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

/// Offscreen on for this test thread, off again on drop.
struct Offscreen;

impl Offscreen {
    fn on() -> Offscreen {
        plat::set_offscreen(true);
        Offscreen
    }
}

impl Drop for Offscreen {
    fn drop(&mut self) {
        plat::set_offscreen(false);
    }
}

#[link(name = "user32")]
extern "system" {
    fn GetClipboardSequenceNumber() -> u32;
}

fn clip_seq() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) {
    let f = fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().unwrap();
    wr.write_image_data(rgba).unwrap();
}

/// 24-bit bottom-up BMP from RGB rows (top row first).
fn write_bmp24(path: &Path, w: u32, h: u32, rgb: &[[u8; 3]]) {
    let row = ((w * 3 + 3) / 4 * 4) as usize;
    let data_len = row * h as usize;
    let mut b = Vec::new();
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&((54 + data_len) as u32).to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&(w as i32).to_le_bytes());
    b.extend_from_slice(&(h as i32).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    b.extend_from_slice(&(data_len as u32).to_le_bytes());
    b.extend_from_slice(&2835i32.to_le_bytes());
    b.extend_from_slice(&2835i32.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    for y in (0..h).rev() {
        let mut line = Vec::with_capacity(row);
        for x in 0..w {
            let [r, g, bl] = rgb[(y * w + x) as usize];
            line.extend_from_slice(&[bl, g, r]);
        }
        line.resize(row, 0);
        b.extend_from_slice(&line);
    }
    fs::write(path, b).unwrap();
}

fn px(buf: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

fn close(a: [u8; 4], b: [u8; 4], tol: i32) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (*x as i32 - *y as i32).abs() <= tol)
}

// ---------- Z-order policy ----------

// catches: pinned photo/note widgets disappearing behind Explorer on Win+D because z_place omits Bottom/AboveHost for Kind::Widget
#[test]
fn widget_pinned_is_win_d_protected() {
    assert_eq!(plat::z_place(Kind::Widget, true, false), Some(ZPlace::Bottom));
    assert_eq!(plat::z_place(Kind::Widget, true, true), Some(ZPlace::AboveHost));
}

// catches: applying HWND_BOTTOM desktop z-management to unpinned widgets or floating toolbar, making newly created notes/toolbars sink behind Explorer or active windows
#[test]
fn unpinned_widgets_and_toolbar_never_sink_to_desktop() {
    for sd in [false, true] {
        assert_eq!(plat::z_place(Kind::Widget, false, sd), None);
        assert_eq!(plat::z_place(Kind::Toolbar, false, sd), None);
        assert_eq!(plat::z_place(Kind::Toolbar, true, sd), None);
    }
    assert_eq!(plat::z_layer(Kind::Toolbar, false), None);
    assert_eq!(plat::z_layer(Kind::Toolbar, true), None);
}

// catches: pinned widgets sorting underneath desktop folder tiles during WM_TILES_DOWN / desktop reconcile
#[test]
fn widget_layer_above_tiles() {
    assert_eq!(plat::z_layer(Kind::Widget, true), Some(2));
    let tile = plat::z_layer(Kind::Tile, false).unwrap();
    assert!(plat::z_layer(Kind::Widget, true).unwrap() > tile);
}

// catches: regressing existing Tile or Panel Win+D z-order rules when extending Kind with Widget and Toolbar
#[test]
fn v11_z_policy_unchanged() {
    assert_eq!(plat::z_place(Kind::Tile, false, false), Some(ZPlace::Bottom));
    assert_eq!(plat::z_place(Kind::Panel, true, true), Some(ZPlace::AboveHost));
    assert_eq!(plat::z_place(Kind::Panel, false, false), None);
    assert_eq!(plat::z_layer(Kind::Tile, false), Some(1));
    assert_eq!(plat::z_layer(Kind::Panel, true), Some(2));
    // and the new kinds exist with their policy
    assert_eq!(plat::z_layer(Kind::Widget, true), Some(2));
}

// ---------- load_image_rgba ----------

// catches: WIC decoder returning BGRA instead of RGBA or premultiplied alpha instead of straight RGBA (red/blue swap or dark fringes in Slint)
#[test]
fn load_png_exact_straight_rgba() {
    let t = Tmp::new("png_exact");
    let f = t.p("four.png");
    let src = [255u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 0, 0, 128];
    write_png(&f, 2, 2, &src);
    let (w, h, buf) = crate::win::load_image_rgba(&f, 1024).expect("png decodes");
    assert_eq!((w, h), (2, 2));
    assert_eq!(buf.len(), 16);
    assert_eq!(px(&buf, 2, 0, 0), [255, 0, 0, 255]);
    assert_eq!(px(&buf, 2, 1, 0), [0, 255, 0, 255]);
    assert_eq!(px(&buf, 2, 0, 1), [0, 0, 255, 255]);
    let semi = px(&buf, 2, 1, 1);
    assert!((semi[3] as i32 - 128).abs() <= 1, "alpha kept: {semi:?}");
    assert!(semi[0] >= 250 && semi[1] <= 5 && semi[2] <= 5, "straight (not premultiplied) RGB: {semi:?}");
}

// catches: failing to decode 24-bit BMP images (alpha left as 0 making image invisible, upside-down rows, or BGR swap)
#[test]
fn load_bmp_opaque() {
    let t = Tmp::new("bmp");
    let f = t.p("pic.BMP");
    let rgb = [[10u8, 20, 30], [200, 100, 50], [0, 0, 0], [255, 255, 255], [1, 2, 3], [90, 180, 45]];
    write_bmp24(&f, 3, 2, &rgb);
    let (w, h, buf) = crate::win::load_image_rgba(&f, 512).expect("bmp decodes");
    assert_eq!((w, h), (3, 2));
    for y in 0..2 {
        for x in 0..3 {
            let [r, g, b] = rgb[(y * 3 + x) as usize];
            assert!(close(px(&buf, 3, x, y), [r, g, b, 255], 1), "pixel {x},{y}: {:?}", px(&buf, 3, x, y));
        }
    }
}

/// Valid 4x2 baseline JFIF JPEG, solid red ~(220, 40, 40).
const JPEG_4X2_RED: &[u8] = &[
    255, 216, 255, 224, 0, 16, 74, 70, 73, 70, 0, 1, 1, 1, 0, 96, 0, 96, 0, 0, 255, 219, 0, 67, 0, 3, 2, 2, 3, 2, 2, 3,
    3, 3, 3, 4, 3, 3, 4, 5, 8, 5, 5, 4, 4, 5, 10, 7, 7, 6, 8, 12, 10, 12, 12, 11, 10, 11, 11, 13, 14, 18, 16, 13, 14,
    17, 14, 11, 11, 16, 22, 16, 17, 19, 20, 21, 21, 21, 12, 15, 23, 24, 22, 20, 24, 18, 20, 21, 20, 255, 219, 0, 67, 1,
    3, 4, 4, 5, 4, 5, 9, 5, 5, 9, 20, 13, 11, 13, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20,
    20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20,
    20, 20, 20, 20, 255, 192, 0, 17, 8, 0, 2, 0, 4, 3, 1, 34, 0, 2, 17, 1, 3, 17, 1, 255, 196, 0, 31, 0, 0, 1, 5, 1, 1,
    1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 255, 196, 0, 181, 16, 0, 2, 1, 3, 3, 2, 4,
    3, 5, 5, 4, 4, 0, 0, 1, 125, 1, 2, 3, 0, 4, 17, 5, 18, 33, 49, 65, 6, 19, 81, 97, 7, 34, 113, 20, 50, 129, 145,
    161, 8, 35, 66, 177, 193, 21, 82, 209, 240, 36, 51, 98, 114, 130, 9, 10, 22, 23, 24, 25, 26, 37, 38, 39, 40, 41,
    42, 52, 53, 54, 55, 56, 57, 58, 67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89, 90, 99, 100, 101, 102,
    103, 104, 105, 106, 115, 116, 117, 118, 119, 120, 121, 122, 131, 132, 133, 134, 135, 136, 137, 138, 146, 147, 148,
    149, 150, 151, 152, 153, 154, 162, 163, 164, 165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185,
    186, 194, 195, 196, 197, 198, 199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 225, 226, 227, 228,
    229, 230, 231, 232, 233, 234, 241, 242, 243, 244, 245, 246, 247, 248, 249, 250, 255, 196, 0, 31, 1, 0, 3, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 255, 196, 0, 181, 17, 0, 2, 1, 2, 4, 4, 3,
    4, 7, 5, 4, 4, 0, 1, 2, 119, 0, 1, 2, 3, 17, 4, 5, 33, 49, 6, 18, 65, 81, 7, 97, 113, 19, 34, 50, 129, 8, 20, 66,
    145, 161, 177, 193, 9, 35, 51, 82, 240, 21, 98, 114, 209, 10, 22, 36, 52, 225, 37, 241, 23, 24, 25, 26, 38, 39, 40,
    41, 42, 53, 54, 55, 56, 57, 58, 67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89, 90, 99, 100, 101, 102,
    103, 104, 105, 106, 115, 116, 117, 118, 119, 120, 121, 122, 130, 131, 132, 133, 134, 135, 136, 137, 138, 146, 147,
    148, 149, 150, 151, 152, 153, 154, 162, 163, 164, 165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184,
    185, 186, 194, 195, 196, 197, 198, 199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 226, 227, 228,
    229, 230, 231, 232, 233, 234, 242, 243, 244, 245, 246, 247, 248, 249, 250, 255, 218, 0, 12, 3, 1, 0, 2, 17, 3, 17,
    0, 63, 0, 242, 74, 40, 162, 191, 47, 63, 188, 15, 255, 217,
];

/// Valid 2x2 GIF89a: col 0 = (220, 40, 40), col 1 = (40, 180, 60).
const GIF_2X2_STRIPE: &[u8] = &[
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x02, 0x00, 0x02, 0x00, 0x80, 0x00, 0x00, 220, 40, 40, 40, 180, 60, 0x2C, 0x00,
    0x00, 0x00, 0x00, 0x02, 0x00, 0x02, 0x00, 0x00, 0x02, 0x02, 0x44, 0x5C, 0x00, 0x3B,
];

/// Valid 2x2 lossless VP8L WEBP, solid red ~(220, 40, 40).
const WEBP_2X2_RED: &[u8] = &[
    82, 73, 70, 70, 26, 0, 0, 0, 87, 69, 66, 80, 86, 80, 56, 76, 13, 0, 0, 0, 47, 1, 64, 0, 0, 40, 74, 185, 139, 210,
    255, 2, 0, 0,
];

fn wic_has_webp_codec() -> bool {
    use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, GUID_ContainerFormatWebp, IWICImagingFactory};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(f): windows::core::Result<IWICImagingFactory> =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
        else {
            return false;
        };
        f.CreateDecoder(&GUID_ContainerFormatWebp, std::ptr::null()).is_ok()
    }
}

// catches: PNG-only decoder or broken WIC format conversion rejecting real JPEG photos (the most common moodboard format)
#[test]
fn load_jpeg_rgba() {
    let t = Tmp::new("jpeg");
    let f = t.p("photo.jpg");
    fs::write(&f, JPEG_4X2_RED).unwrap();
    let (w, h, buf) = crate::win::load_image_rgba(&f, 512).expect("jpeg decodes");
    assert_eq!((w, h), (4, 2));
    assert_eq!(buf.len(), 4 * 2 * 4);
    for y in 0..2 {
        for x in 0..4 {
            assert!(close(px(&buf, 4, x, y), [220, 40, 40, 255], 6), "jpeg pixel {x},{y}: {:?}", px(&buf, 4, x, y));
        }
    }
}

// catches: palette-indexed GIF89a failing to convert to 32-bit RGBA or corrupting palette colors/stride
#[test]
fn load_gif_rgba() {
    let t = Tmp::new("gif");
    let f = t.p("anim.gif");
    fs::write(&f, GIF_2X2_STRIPE).unwrap();
    let (w, h, buf) = crate::win::load_image_rgba(&f, 512).expect("gif decodes");
    assert_eq!((w, h), (2, 2));
    assert_eq!(buf.len(), 2 * 2 * 4);
    assert!(close(px(&buf, 2, 0, 0), [220, 40, 40, 255], 1), "gif (0,0): {:?}", px(&buf, 2, 0, 0));
    assert!(close(px(&buf, 2, 1, 0), [40, 180, 60, 255], 1), "gif (1,0): {:?}", px(&buf, 2, 1, 0));
    assert!(close(px(&buf, 2, 0, 1), [220, 40, 40, 255], 1), "gif (0,1): {:?}", px(&buf, 2, 0, 1));
    assert!(close(px(&buf, 2, 1, 1), [40, 180, 60, 255], 1), "gif (1,1): {:?}", px(&buf, 2, 1, 1));
}

// catches: WIC decoder refusing WebP images when the Windows WebP codec is installed, or panicking when it is absent
#[test]
fn load_webp_rgba() {
    let t = Tmp::new("webp");
    let f = t.p("card.webp");
    fs::write(&f, WEBP_2X2_RED).unwrap();
    let res = crate::win::load_image_rgba(&f, 512);
    if wic_has_webp_codec() {
        let (w, h, buf) = res.expect("webp decodes when WIC WebP codec is installed");
        assert_eq!((w, h), (2, 2));
        assert_eq!(buf.len(), 2 * 2 * 4);
        for y in 0..2 {
            for x in 0..2 {
                assert!(close(px(&buf, 2, x, y), [220, 40, 40, 255], 5), "webp pixel {x},{y}: {:?}", px(&buf, 2, x, y));
            }
        }
    } else if let Some((w, h, buf)) = res {
        assert_eq!((w, h), (2, 2));
        assert_eq!(buf.len(), 2 * 2 * 4);
    }
}

// catches: ignoring max_dim (blowing up RAM on 4K photos) or scaling width and height to a square instead of preserving aspect ratio
#[test]
fn load_downscales_keeping_aspect() {
    let t = Tmp::new("down");
    let f = t.p("wide.png");
    let src: Vec<u8> = (0..400 * 100).flat_map(|_| [10u8, 200, 30, 255]).collect();
    write_png(&f, 400, 100, &src);
    let (w, h, buf) = crate::win::load_image_rgba(&f, 100).expect("decodes");
    assert_eq!((w, h), (100, 25));
    assert_eq!(buf.len(), 100 * 25 * 4);
    assert!(buf.chunks_exact(4).all(|c| close([c[0], c[1], c[2], c[3]], [10, 200, 30, 255], 3)), "solid color survives scaling");

    let f2 = t.p("tall.png");
    let src: Vec<u8> = (0..100 * 400).flat_map(|_| [0u8, 0, 0, 255]).collect();
    write_png(&f2, 100, 400, &src);
    let (w, h, _) = crate::win::load_image_rgba(&f2, 50).expect("decodes");
    assert_eq!(h, 50);
    assert!((12..=13).contains(&w), "w {w}");
}

// catches: unnecessarily upscaling small images up to max_dim, wasting memory and blurring pixel art/icons
#[test]
fn load_small_image_not_upscaled() {
    let t = Tmp::new("small");
    let f = t.p("s.png");
    write_png(&f, 7, 3, &[128u8; 7 * 3 * 4]);
    let (w, h, buf) = crate::win::load_image_rgba(&f, 4096).expect("decodes");
    assert_eq!((w, h), (7, 3));
    assert_eq!(buf.len(), 7 * 3 * 4);
}

// catches: panicking or returning garbage pixels on fake-extension text files, 0-byte files, or missing paths
#[test]
fn load_invalid_files_none() {
    let t = Tmp::new("invalid");
    let fake = t.p("fake.png");
    fs::write(&fake, "rem test").unwrap();
    assert_eq!(crate::win::load_image_rgba(&fake, 512), None, "text with .png name");
    let empty = t.p("empty.jpg");
    fs::write(&empty, b"").unwrap();
    assert_eq!(crate::win::load_image_rgba(&empty, 512), None, "empty file");
    assert_eq!(crate::win::load_image_rgba(&t.p("missing.png"), 512), None, "missing file");
}

// ---------- clipboard image (test slot) ----------

// catches: offscreen clipboard_image_rgba touching the user's real Windows clipboard or consuming the image on first read
#[test]
fn clipboard_image_offscreen_uses_test_slot() {
    let _o = Offscreen::on();
    let before = clip_seq();
    let img = (2u32, 1u32, vec![1u8, 2, 3, 255, 4, 5, 6, 128]);
    plat::set_test_clipboard_image(Some(img.clone()));
    assert_eq!(crate::win::clipboard_image_rgba(), Some(img.clone()));
    assert_eq!(crate::win::clipboard_image_rgba(), Some(img), "reading does not consume the clipboard");
    plat::set_test_clipboard_image(None);
    assert_eq!(crate::win::clipboard_image_rgba(), None, "empty test clipboard -> None (user clipboard never read)");
    assert_eq!(clip_seq(), before, "real clipboard untouched");
}

// ---------- image file picker (test hook) ----------

// catches: pick_image_file hanging headless tests by opening a modal Win32 IFileOpenDialog instead of reading the queued offscreen path
#[test]
fn pick_image_file_offscreen_uses_queued_path() {
    let _o = Offscreen::on();
    let t = Tmp::new("pick");
    let p = t.p("mood board.png");
    write_png(&p, 1, 1, &[0, 0, 0, 255]);
    plat::set_file_pick(Some(p.clone()));
    assert_eq!(crate::shell::pick_image_file(HWND::default(), true), Some(p));
    assert_eq!(crate::shell::pick_image_file(HWND::default(), false), None, "nothing queued -> cancelled, no dialog");
}

// catches: take_file_pick cloning instead of taking (re-selecting the same image forever on subsequent picker calls)
#[test]
fn take_file_pick_is_one_shot() {
    let _o = Offscreen::on();
    let p = PathBuf::from(r"C:\x\y.png");
    plat::set_file_pick(Some(p.clone()));
    assert_eq!(plat::take_file_pick(), Some(p));
    assert_eq!(plat::take_file_pick(), None);
    plat::set_file_pick(Some(PathBuf::from("a.png")));
    plat::set_file_pick(None);
    assert_eq!(plat::take_file_pick(), None, "None clears the queue");
}

// catches: storing test hooks in global Mutex/OnceLock instead of thread_local!, causing flaky cross-thread contamination during parallel cargo test
#[test]
fn test_hooks_are_thread_local() {
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;

    // Exercise hooks on this thread first so Red Phase fails immediately without waiting.
    let _o = Offscreen::on();
    plat::set_file_pick(None);
    plat::set_test_clipboard_image(None);
    plat::record_launched_path(Path::new("init.bat"));

    // Panic-safe two-thread rendezvous: both threads set distinct values simultaneously
    // and must read back only their own thread-local values.
    let gate = Arc::new((Mutex::new(0usize), Condvar::new()));
    struct Bump(Arc<(Mutex<usize>, Condvar)>);
    impl Drop for Bump {
        fn drop(&mut self) {
            let mut n = self.0 .0.lock().unwrap();
            *n += 1;
            self.0 .1.notify_all();
        }
    }
    let sync_point = |g: &Arc<(Mutex<usize>, Condvar)>| {
        let mut n = g.0.lock().unwrap();
        *n += 1;
        g.1.notify_all();
        let _ = g.1.wait_timeout_while(n, Duration::from_secs(2), |v| *v < 2).unwrap();
    };

    let g1 = Arc::clone(&gate);
    let t1 = std::thread::spawn(move || {
        let _guard = Bump(Arc::clone(&g1));
        let _o = Offscreen::on();
        plat::set_file_pick(Some(PathBuf::from("thread_a.png")));
        plat::set_test_clipboard_image(Some((1, 1, vec![10, 20, 30, 255])));
        plat::record_launched_path(Path::new("a.bat"));
        sync_point(&g1);
        assert_eq!(plat::take_file_pick(), Some(PathBuf::from("thread_a.png")));
        assert_eq!(crate::win::clipboard_image_rgba(), Some((1, 1, vec![10, 20, 30, 255])));
        assert_eq!(plat::last_launched_path(), Some(PathBuf::from("a.bat")));
        plat::set_test_clipboard_image(None);
    });

    let g2 = Arc::clone(&gate);
    let t2 = std::thread::spawn(move || {
        let _guard = Bump(Arc::clone(&g2));
        let _o = Offscreen::on();
        plat::set_file_pick(Some(PathBuf::from("thread_b.png")));
        plat::set_test_clipboard_image(Some((1, 1, vec![90, 80, 70, 255])));
        plat::record_launched_path(Path::new("b.bat"));
        sync_point(&g2);
        assert_eq!(plat::take_file_pick(), Some(PathBuf::from("thread_b.png")));
        assert_eq!(crate::win::clipboard_image_rgba(), Some((1, 1, vec![90, 80, 70, 255])));
        assert_eq!(plat::last_launched_path(), Some(PathBuf::from("b.bat")));
        plat::set_test_clipboard_image(None);
    });

    t1.join().unwrap();
    t2.join().unwrap();
}
