// Кратко: тесты рендера заметки + Блок E (TDD): страница заметки в RGBA (HiDPI), карта кликов по чекбоксам и
// безопасным ссылкам, таблицы и формулы видны, кириллица/пустой текст; открытие ссылок только безопасных (в тестах —
// запись вместо браузера); текстовый буфер обмена в тестовом режиме изолирован от настоящего; прокрутка колесом мыши.
//
// Run only this block: cargo test --manifest-path app/Cargo.toml note_render_tests
// Contracts: note_render::{render_note, hit_test, HitBox, HitKind, RenderedNote}; win::open_url;
// plat::record_opened_url / last_opened_url; plat::wheel_scroll_delta(wparam);
// slint Platform::set_clipboard_text / clipboard_text on plat::GfPlatform.
// Isolation: offscreen mode and all test hooks are thread_local! => no browser, no system clipboard, no parallel races.

use slint::platform::{Clipboard, Platform};

use crate::note_render::{self as nr, HitBox, HitKind, RenderedNote};
use crate::plat;

// ---------- helpers ----------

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

fn render(md: &str) -> RenderedNote {
    nr::render_note(md, 320.0, 1.0, false, false)
}

fn valid(n: &RenderedNote, logical_w: f32, scale: f32) {
    assert_eq!(n.logical_w, logical_w);
    assert_eq!(n.width, (logical_w * scale).round() as u32, "physical width = logical * scale");
    assert!(n.height >= 1 && n.logical_h > 0.0);
    assert!((n.height as f32 - n.logical_h * scale).abs() <= 1.5, "physical height {} ~ logical {} * {scale}", n.height, n.logical_h);
    assert_eq!(n.rgba.len(), (n.width * n.height * 4) as usize);
    for h in &n.hits {
        assert!(h.w > 0.0 && h.h > 0.0, "hit box non-empty: {h:?}");
        assert!(h.x >= 0.0 && h.y >= 0.0 && h.x + h.w <= n.logical_w + 0.5 && h.y + h.h <= n.logical_h + 0.5, "hit inside page: {h:?}");
    }
}

/// Most common pixel = page background (transparent glass or an opaque fill).
fn background(n: &RenderedNote) -> [u8; 4] {
    let mut m = std::collections::HashMap::new();
    for c in n.rgba.chunks_exact(4) {
        *m.entry([c[0], c[1], c[2], c[3]]).or_insert(0usize) += 1;
    }
    m.into_iter().max_by_key(|(_, k)| *k).map(|(p, _)| p).unwrap_or([0; 4])
}

/// Visible difference after compositing both pixels over mid gray (straight alpha).
fn is_ink(c: &[u8], bg: [u8; 4]) -> bool {
    let over = |p: &[u8], i: usize| p[i] as f32 * p[3] as f32 / 255.0 + 128.0 * (1.0 - p[3] as f32 / 255.0);
    let d: f32 = (0..3).map(|i| (over(c, i) - over(&bg, i)).abs()).sum();
    d > 45.0
}

/// Pixels that clearly differ from the background.
fn ink(n: &RenderedNote) -> usize {
    let bg = background(n);
    n.rgba.chunks_exact(4).filter(|c| is_ink(c, bg)).count()
}

fn checks(n: &RenderedNote) -> Vec<&HitBox> {
    n.hits.iter().filter(|h| matches!(h.kind, HitKind::Checkbox { .. })).collect()
}

fn link_urls(n: &RenderedNote) -> Vec<String> {
    n.hits
        .iter()
        .filter_map(|h| match &h.kind {
            HitKind::Link { url } => Some(url.clone()),
            _ => None,
        })
        .collect()
}

fn center(h: &HitBox) -> (f32, f32) {
    (h.x + h.w / 2.0, h.y + h.h / 2.0)
}

/// Longest run of consecutive ink pixels in any row, as a share of the width.
fn max_run_share(n: &RenderedNote) -> f32 {
    let bg = background(n);
    let w = n.width as usize;
    let mut best = 0usize;
    for y in 0..n.height as usize {
        let mut run = 0usize;
        for x in 0..w {
            let i = (y * w + x) * 4;
            run = if is_ink(&n.rgba[i..i + 4], bg) { run + 1 } else { 0 };
            best = best.max(run);
        }
    }
    best as f32 / w as f32
}

// ---------- render_note: page ----------

// catches: render_note producing a blank transparent buffer, wrong RGBA byte length, or spurious hit boxes on plain text
#[test]
fn render_basic_page_valid() {
    let n = render("# Заголовок\nпросто **текст** и *курсив*");
    valid(&n, 320.0, 1.0);
    assert!(ink(&n) > 100, "text pixels drawn");
    assert!(n.hits.is_empty(), "no checkboxes / links here");
}

// catches: storing HitBox coordinates in physical px instead of logical px at 200% DPI (making checkbox/link clicks miss by 2x on HiDPI monitors)
#[test]
fn render_hidpi_scales_pixels_not_layout() {
    let a = nr::render_note("# Title\n- [ ] one\n- [x] two\n[l](https://a.com)", 300.0, 1.0, false, true);
    let b = nr::render_note("# Title\n- [ ] one\n- [x] two\n[l](https://a.com)", 300.0, 2.0, false, true);
    valid(&a, 300.0, 1.0);
    valid(&b, 300.0, 2.0);
    assert_eq!(b.width, 600);
    assert!((a.logical_h - b.logical_h).abs() <= 2.0, "same logical layout: {} vs {}", a.logical_h, b.logical_h);
    assert_eq!(a.hits.len(), b.hits.len());
    for (x, y) in a.hits.iter().zip(b.hits.iter()) {
        assert_eq!(x.kind, y.kind);
        assert!((x.x - y.x).abs() <= 1.5 && (x.y - y.y).abs() <= 1.5, "hits in logical px: {x:?} vs {y:?}");
    }
}

// catches: clamping rendered page height to the widget window height, cutting off long notes before Flickable can scroll them
#[test]
fn render_longer_note_is_taller() {
    let short = render("one line");
    let long = render(&"строка текста\n\n".repeat(30));
    assert!(long.logical_h > short.logical_h * 5.0, "{} vs {}", long.logical_h, short.logical_h);
}

// catches: returning a 0px-high RGBA image or panicking on empty, whitespace, or half-typed markdown/math notes
#[test]
fn render_empty_and_whitespace_safe() {
    for s in ["", "   ", "\n\n\n", "$$", "\\", "| a |", "- [", "```"] {
        let n = render(s);
        valid(&n, 320.0, 1.0);
    }
}

// catches: rendering dark text onto a dark glass note (invisible text in Windows dark mode)
#[test]
fn render_dark_theme_light_ink() {
    let light = nr::render_note("Тёмная тема **текст**", 320.0, 1.0, false, false);
    let dark = nr::render_note("Тёмная тема **текст**", 320.0, 1.0, true, false);
    let avg_ink = |n: &RenderedNote| {
        let v: Vec<u32> = n.rgba.chunks_exact(4).filter(|c| c[3] > 200).map(|c| (c[0] as u32 + c[1] as u32 + c[2] as u32) / 3).collect();
        assert!(!v.is_empty());
        let min = *v.iter().min().unwrap();
        let max = *v.iter().max().unwrap();
        (min, max)
    };
    let (lmin, _) = avg_ink(&light);
    let (_, dmax) = avg_ink(&dark);
    assert!(lmin < 90, "light theme has dark ink");
    assert!(dmax > 170, "dark theme has light ink");
}

// ---------- hits: checkboxes ----------

// catches: missing or mis-ordered checkbox HitBoxes, or boxes smaller than 8x8px that are impossible to click reliably
#[test]
fn checkbox_hits_in_order() {
    let n = render("# Дела\n- [ ] молоко\n- [x] хлеб\n- обычный пункт\n");
    valid(&n, 320.0, 1.0);
    let c = checks(&n);
    assert_eq!(c.len(), 2);
    assert_eq!(c[0].kind, HitKind::Checkbox { idx: 0, checked: false });
    assert_eq!(c[1].kind, HitKind::Checkbox { idx: 1, checked: true });
    assert!(c[1].y > c[0].y + c[0].h * 0.5, "second box below the first");
    for h in &c {
        let (x, y) = center(h);
        assert_eq!(nr::hit_test(&n.hits, x, y), Some(&h.kind));
        assert!(h.w >= 8.0 && h.h >= 8.0, "clickable size: {h:?}");
    }
}

// catches: vertical cursor/line-height accumulation error causing checkbox HitBoxes in long task lists to overlap each other
#[test]
fn many_checkboxes_do_not_overlap() {
    let src: String = (0..20).map(|i| format!("- [{}] пункт {i}\n", if i % 3 == 0 { "x" } else { " " })).collect();
    let n = render(&src);
    let c = checks(&n);
    assert_eq!(c.len(), 20);
    for (i, h) in c.iter().enumerate() {
        assert_eq!(h.kind, HitKind::Checkbox { idx: i, checked: i % 3 == 0 });
        if i > 0 {
            assert!(h.y >= c[i - 1].y + c[i - 1].h - 0.5, "box {i} overlaps previous");
        }
    }
}

// catches: emitting clickable checkbox HitBoxes for `- [ ]` snippets inside fenced or inline code blocks
#[test]
fn checkboxes_in_code_are_not_hits() {
    let n = render("```\n- [ ] not a task\n```\n`- [ ] inline`\n- [ ] real\n");
    let c = checks(&n);
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].kind, HitKind::Checkbox { idx: 0, checked: false });
}

// ---------- hits: links ----------

// catches: failing to emit clickable HitBoxes for explicit [label](url), bare https://, or mailto: links
#[test]
fn link_hits_explicit_and_auto() {
    let n = render("[сайт](https://example.com) и https://auto.org/x\n\nmail mailto:me@x.com");
    valid(&n, 320.0, 1.0);
    assert_eq!(link_urls(&n), vec!["https://example.com", "https://auto.org/x", "mailto:me@x.com"]);
    for h in n.hits.iter() {
        let (x, y) = center(h);
        assert_eq!(nr::hit_test(&n.hits, x, y), Some(&h.kind));
    }
}

// catches: registering javascript: or file:/// URLs in HitMap so clicking them looks like an interactive link
#[test]
fn unsafe_links_not_clickable() {
    let n = render("[bad](javascript:alert(1)) [file](file:///C:/Windows/System32/cmd.exe) [ok](https://ok.com)");
    assert_eq!(link_urls(&n), vec!["https://ok.com"], "only safe urls become hits");
}

// catches: forgetting to record link HitBoxes (or recording them relative to cell origin instead of page origin) inside GFM tables
#[test]
fn links_inside_table_cells_are_hits() {
    let n = render("| Name | Link |\n|---|---|\n| a | [x](https://x.com) |\n");
    assert_eq!(link_urls(&n), vec!["https://x.com"]);
    valid(&n, 320.0, 1.0);
}

// catches: hit_test matching clicks outside the page or on plain heading text (which would block entering edit mode)
#[test]
fn hit_test_misses() {
    let n = render("# Big heading text\n- [ ] box");
    assert_eq!(nr::hit_test(&n.hits, -5.0, -5.0), None);
    assert_eq!(nr::hit_test(&n.hits, n.logical_w + 10.0, 5.0), None);
    assert_eq!(nr::hit_test(&n.hits, n.logical_w / 2.0, 2.0), None, "heading area is not clickable");
    assert_eq!(nr::hit_test(&[], 10.0, 10.0), None);
}

// catches: off-by-one boundary error (e.g. comparing y against w instead of h, or treating w/h as right/bottom) in hit_test
#[test]
fn hit_test_picks_containing_box() {
    let hits = vec![
        HitBox { x: 10.0, y: 10.0, w: 16.0, h: 16.0, kind: HitKind::Checkbox { idx: 0, checked: false } },
        HitBox { x: 40.0, y: 10.0, w: 60.0, h: 18.0, kind: HitKind::Link { url: "https://a.com".into() } },
    ];
    assert_eq!(nr::hit_test(&hits, 18.0, 18.0), Some(&hits[0].kind));
    assert_eq!(nr::hit_test(&hits, 99.0, 27.0), Some(&hits[1].kind));
    assert_eq!(nr::hit_test(&hits, 30.0, 18.0), None, "gap between boxes");
    assert_eq!(nr::hit_test(&hits, 18.0, 40.0), None);
}

// ---------- tables & math ----------

// catches: dumping GFM table cells as flat unstyled text without horizontal grid/header rules or row stacking
#[test]
fn table_draws_grid_lines() {
    let table = render("| Имя | Кол-во |\n|:---|---:|\n| яблоки | 3 |\n| груши | 5 |\n");
    let para = render("Имя Кол-во яблоки 3 груши 5");
    valid(&table, 320.0, 1.0);
    assert!(table.logical_h > para.logical_h, "table rows stack vertically");
    let t = max_run_share(&table);
    let p = max_run_share(&para);
    assert!(t >= 0.4, "table border / header line spans the table: run share {t}");
    assert!(p < 0.4, "plain text has no long lines: {p}");
}

// catches: rendering $$...$$ block formulas as raw literal TeX text instead of compositing math::render_math_rgba images
#[test]
fn block_math_rendered_not_literal() {
    let frac = render("$$\\frac{a}{b}$$");
    let var = render("$$a$$");
    valid(&frac, 320.0, 1.0);
    assert!(frac.logical_h > var.logical_h + 6.0, "fraction is a 2-level formula: {} vs {}", frac.logical_h, var.logical_h);
    let matrix = render("$$\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\\\ 5 & 6 \\end{pmatrix}$$");
    assert!(matrix.logical_h > var.logical_h + 20.0, "3-row matrix: {} vs {}", matrix.logical_h, var.logical_h);
}

// catches: skipping inline $...$ formula compositing or failing to expand line height for tall inline fractions
#[test]
fn inline_math_rendered() {
    let n = render("Площадь $\\frac{\\pi r^2}{2}$ готово");
    valid(&n, 320.0, 1.0);
    let plain = render("Площадь pi r 2 готово");
    assert!(n.logical_h > plain.logical_h, "inline fraction makes the line taller");
}

// catches: layout/compositing crashes or invisible glyphs when combining Cyrillic, quotes, HR, lists, code, strike, and math at 125% DPI dark mode
#[test]
fn cyrillic_and_mixed_content_render() {
    let src = "# Заметка\n\n> цитата\n\n---\n\n1. раз\n2. два\n\n```\nкод\n```\n\n~~старое~~ **новое** `x`\n\n$$\\sum_{i=1}^{n} i$$";
    let n = nr::render_note(src, 280.0, 1.25, true, false);
    valid(&n, 280.0, 1.25);
    assert!(ink(&n) > 200);
}

// ---------- win::open_url (offscreen) ----------

// catches: offscreen win::open_url launching the user's real browser or rejecting valid Cyrillic/mailto URLs
#[test]
fn open_url_safe_recorded_offscreen() {
    let _o = Offscreen::on();
    assert!(crate::win::open_url("https://example.com/путь?q=1"));
    assert_eq!(plat::last_opened_url().as_deref(), Some("https://example.com/путь?q=1"));
    assert!(crate::win::open_url("mailto:me@x.com"));
    assert_eq!(plat::last_opened_url().as_deref(), Some("mailto:me@x.com"));
}

// catches: win::open_url bypassing is_safe_url and executing javascript:/file:/cmd: links or overwriting last_opened_url on rejection
#[test]
fn open_url_unsafe_rejected() {
    let _o = Offscreen::on();
    plat::record_opened_url("https://before.com");
    for u in ["javascript:alert(1)", "file:///C:/Windows/System32/cmd.exe", "cmd:/c calc", "", "notes.txt"] {
        assert!(!crate::win::open_url(u), "{u:?} must not open");
    }
    assert_eq!(plat::last_opened_url().as_deref(), Some("https://before.com"), "rejected urls are not recorded");
}

// ---------- clipboard text (offscreen) ----------

// catches: Slint Platform clipboard methods clobbering the user's real Windows clipboard during offscreen tests or corrupting UTF-8 Cyrillic text
#[test]
fn clipboard_text_isolated_offscreen() {
    let _o = Offscreen::on();
    let before = clip_seq();
    let p = plat::GfPlatform::new();
    p.set_clipboard_text("**жирный** текст", Clipboard::DefaultClipboard);
    assert_eq!(p.clipboard_text(Clipboard::DefaultClipboard).as_deref(), Some("**жирный** текст"));
    p.set_clipboard_text("второй", Clipboard::DefaultClipboard);
    assert_eq!(p.clipboard_text(Clipboard::DefaultClipboard).as_deref(), Some("второй"));
    assert_eq!(clip_seq(), before, "system clipboard untouched in offscreen mode");
}

// ---------- mouse wheel scroll delta (Block E) ----------

fn wheel_wp(delta: i16, keys: u16) -> usize {
    (((delta as u16) as usize) << 16) | (keys as usize)
}

// catches: unsigned high-word cast turning downward scroll (-120) into +65416px jump, or low-word modifier bits corrupting wheel delta
#[test]
fn wheel_scroll_delta_signed_notches() {
    assert!((plat::wheel_scroll_delta(wheel_wp(120, 0)) - 48.0).abs() < 0.01, "+120 -> +48px (up)");
    assert!((plat::wheel_scroll_delta(wheel_wp(-120, 0)) + 48.0).abs() < 0.01, "-120 -> -48px (down)");
    assert!((plat::wheel_scroll_delta(wheel_wp(240, 0)) - 96.0).abs() < 0.01, "+240 -> +96px");
    assert!((plat::wheel_scroll_delta(wheel_wp(-60, 0)) + 24.0).abs() < 0.01, "-60 -> -24px (smooth wheel)");
    assert_eq!(plat::wheel_scroll_delta(wheel_wp(0, 0)), 0.0, "0 -> 0px");
    // Low-word modifier flags (e.g. MK_CONTROL = 0x0008, MK_SHIFT = 0x0004) must not affect the delta
    assert!((plat::wheel_scroll_delta(wheel_wp(-120, 0x000C)) + 48.0).abs() < 0.01, "low-word flags ignored");
}

// catches: sharing URL/clipboard offscreen hooks in process-wide globals instead of thread_local!, causing cross-thread races in parallel tests
#[test]
fn url_and_clipboard_hooks_are_thread_local() {
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;

    // Exercise on main thread first so Red Phase fails immediately.
    let _o = Offscreen::on();
    plat::record_opened_url("https://init.example");
    let p = plat::GfPlatform::new();
    p.set_clipboard_text("init", Clipboard::DefaultClipboard);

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
        let p = plat::GfPlatform::new();
        plat::record_opened_url("https://thread-1.example");
        p.set_clipboard_text("clip-1", Clipboard::DefaultClipboard);
        sync_point(&g1);
        assert_eq!(plat::last_opened_url().as_deref(), Some("https://thread-1.example"));
        assert_eq!(p.clipboard_text(Clipboard::DefaultClipboard).as_deref(), Some("clip-1"));
    });

    let g2 = Arc::clone(&gate);
    let t2 = std::thread::spawn(move || {
        let _guard = Bump(Arc::clone(&g2));
        let _o = Offscreen::on();
        let p = plat::GfPlatform::new();
        plat::record_opened_url("https://thread-2.example");
        p.set_clipboard_text("clip-2", Clipboard::DefaultClipboard);
        sync_point(&g2);
        assert_eq!(plat::last_opened_url().as_deref(), Some("https://thread-2.example"));
        assert_eq!(p.clipboard_text(Clipboard::DefaultClipboard).as_deref(), Some("clip-2"));
    });

    t1.join().unwrap();
    t2.join().unwrap();
}

// ---------- QA Run 1 regression tests ----------

// catches: inline math inflating line height above 2x plain text and misaligning task-list checkboxes
#[test]
fn inline_math_keeps_compact_line_height_and_checkbox_aligned() {
    let plain = render("buy milk ok");

    let pow = render("buy milk $x^2$ ok");
    assert!(pow.logical_h <= plain.logical_h * 1.5, "pow {} vs plain {}", pow.logical_h, plain.logical_h);

    let sq = render("buy milk $\\sqrt{x}$ ok");
    assert!(sq.logical_h <= plain.logical_h * 1.6, "sqrt {} vs plain {}", sq.logical_h, plain.logical_h);

    let fr = render("buy milk $\\frac{1}{2}$ ok");
    assert!(
        fr.logical_h > plain.logical_h && fr.logical_h <= plain.logical_h * 2.0,
        "frac {} vs plain {}",
        fr.logical_h,
        plain.logical_h
    );

    let task = render("- [ ] buy milk $x^2$ ok");
    valid(&task, 320.0, 1.0);
    assert!(task.logical_h <= 52.0, "task h {}", task.logical_h);

    let cbs = checks(&task);
    assert_eq!(cbs.len(), 1, "expected 1 task checkbox");
    let cb = cbs[0];
    let bg = background(&task);
    let w = task.width as usize;
    let (mut sum_y, mut count) = (0.0f32, 0usize);
    for y in 0..task.height as usize {
        for x in 30..w {
            let i = (y * w + x) * 4;
            if is_ink(&task.rgba[i..i + 4], bg) {
                sum_y += y as f32 + 0.5;
                count += 1;
            }
        }
    }
    assert!(count > 0, "task text pixels must be drawn");
    let text_cy = sum_y / count as f32;
    let cb_cy = cb.y + cb.h * 0.5;
    assert!((cb_cy - text_cy).abs() <= 10.0, "checkbox center {cb_cy} vs text centroid {text_cy}");
}
