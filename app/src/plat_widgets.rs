// Кратко: платформенные помощники виджетов v1.2 (часть plat): тестовые подмены (буфер, выбор файла, ссылки, запуск),
// текстовый буфер обмена Windows, колесо мыши, ресайз окна виджета за уголок. Вынесено из plat.rs (он > 1500 строк).
//
// Child module of plat (`#[path] mod plat_widgets` + `pub use plat_widgets::*`): sees plat's private items
// (GfWindow, Drag, find, ALL). Contract: .pipeline/SPEC.md Blocks B/C/E.
// THREAD-SAFETY: every test hook here is thread_local! (like plat::OFFSCREEN) -> parallel cargo tests never race.
// UI wiring (main.rs / script.rs) comes later -> some items are unused by the binary for now.
#![allow(dead_code)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use slint::platform::WindowEvent;
use slint::LogicalPosition;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, ScreenToClient, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::Foundation::GlobalFree;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, GetWindowRect, SetWindowLongPtrW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, WS_CAPTION, WS_THICKFRAME,
};

use super::{cursor_pos, find, offscreen, Drag, GfWindow, Kind, ALL};

thread_local! {
    static CLIP_TEXT: RefCell<Option<String>> = const { RefCell::new(None) };
    static CLIP_IMAGE: RefCell<Option<(u32, u32, Vec<u8>)>> = const { RefCell::new(None) };
    static FILE_PICK: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static OPENED_URL: RefCell<Option<String>> = const { RefCell::new(None) };
    static LAUNCHED: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

// ---------- test hooks ----------

/// Offscreen/test slot for win::clipboard_image_rgba (straight RGBA). None = empty clipboard.
pub fn set_test_clipboard_image(img: Option<(u32, u32, Vec<u8>)>) {
    CLIP_IMAGE.with(|v| *v.borrow_mut() = img);
}

/// Offscreen clipboard image; reading does not consume it (like a real clipboard).
pub fn take_test_clipboard_image() -> Option<(u32, u32, Vec<u8>)> {
    CLIP_IMAGE.with(|v| v.borrow().clone())
}

/// Script `pickfile`: path the next shell::pick_image_file returns in offscreen mode. None clears the queue.
pub fn set_file_pick(path: Option<PathBuf>) {
    FILE_PICK.with(|v| *v.borrow_mut() = path);
}

/// Taken once. Offscreen mode with nothing queued = None (dialog cancelled, never shown).
pub fn take_file_pick() -> Option<PathBuf> {
    FILE_PICK.with(|v| v.borrow_mut().take())
}

/// win::open_url in offscreen mode records here instead of launching a browser.
pub fn record_opened_url(url: &str) {
    OPENED_URL.with(|v| *v.borrow_mut() = Some(url.to_string()));
}

/// Last URL accepted by win::open_url in offscreen mode (script `lasturl`).
pub fn last_opened_url() -> Option<String> {
    OPENED_URL.with(|v| v.borrow().clone())
}

/// win::open in offscreen mode records here instead of spawning a process via ShellExecuteW.
pub fn record_launched_path(path: &Path) {
    LAUNCHED.with(|v| *v.borrow_mut() = Some(path.to_path_buf()));
}

/// Last path launched by win::open in offscreen mode (script `lastlaunch`).
pub fn last_launched_path() -> Option<PathBuf> {
    LAUNCHED.with(|v| v.borrow().clone())
}

/// Script `cliptext set`: offscreen virtual clipboard text (same slot GfPlatform uses offscreen).
pub fn set_test_clipboard_text(text: &str) {
    CLIP_TEXT.with(|v| *v.borrow_mut() = Some(text.to_string()));
}

/// Script `cliptext is`: offscreen virtual clipboard text.
pub fn test_clipboard_text() -> Option<String> {
    CLIP_TEXT.with(|v| v.borrow().clone())
}

// ---------- clipboard text (GfPlatform) ----------

/// Clipboard may be held for a moment by another app (clipboard managers): a few quick tries.
const CLIP_OPEN_TRIES: u32 = 5;
const CLIP_OPEN_WAIT: std::time::Duration = std::time::Duration::from_millis(10);

/// Clipboard owner: SetClipboardData fails after EmptyClipboard if OpenClipboard got a null owner.
fn clipboard_owner() -> Option<HWND> {
    ALL.with(|v| v.borrow().iter().filter_map(|w| w.upgrade()).map(|g| g.hwnd.get()).find(|h| !h.is_invalid()))
}

/// Open + always close (RAII). None = clipboard busy.
struct ClipGuard;

impl ClipGuard {
    fn open(owner: Option<HWND>) -> Option<ClipGuard> {
        for i in 0..CLIP_OPEN_TRIES {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Some(ClipGuard);
            }
            if i + 1 < CLIP_OPEN_TRIES {
                std::thread::sleep(CLIP_OPEN_WAIT);
            }
        }
        None
    }
}

impl Drop for ClipGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Raw bytes of clipboard format `fmt` (clipboard must be open).
pub(crate) unsafe fn clipboard_bytes(fmt: u32) -> Option<Vec<u8>> {
    let h = GetClipboardData(fmt).ok()?;
    let mem = windows::Win32::Foundation::HGLOBAL(h.0);
    let n = GlobalSize(mem);
    let p = GlobalLock(mem) as *const u8;
    if p.is_null() || n == 0 {
        return None;
    }
    let v = std::slice::from_raw_parts(p, n).to_vec();
    let _ = GlobalUnlock(mem);
    Some(v)
}

/// Run `f` with the clipboard open (read side; no owner needed).
pub(crate) fn with_clipboard<R>(f: impl FnOnce() -> Option<R>) -> Option<R> {
    let _g = ClipGuard::open(None)?;
    f()
}

fn read_clipboard_text() -> Option<String> {
    with_clipboard(|| unsafe {
        let bytes = clipboard_bytes(CF_UNICODETEXT.0 as u32)?;
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        Some(String::from_utf16_lossy(&units))
    })
}

fn write_clipboard_text(text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let Some(_g) = ClipGuard::open(clipboard_owner()) else { return };
    unsafe {
        if EmptyClipboard().is_err() {
            return;
        }
        let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) else { return };
        let p = GlobalLock(mem) as *mut u16;
        if p.is_null() {
            let _ = GlobalFree(Some(mem));
            return;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
        let _ = GlobalUnlock(mem);
        // success: the system owns `mem` now; failure: still ours
        if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(mem.0))).is_err() {
            let _ = GlobalFree(Some(mem));
        }
    }
}

/// GfPlatform::set_clipboard_text. Offscreen (tests / GF_SCRIPT): virtual slot, user clipboard untouched.
pub(super) fn platform_set_clipboard_text(text: &str) {
    if offscreen() {
        set_test_clipboard_text(text);
    } else {
        write_clipboard_text(text);
    }
}

/// GfPlatform::clipboard_text. Offscreen: virtual slot only.
pub(super) fn platform_clipboard_text() -> Option<String> {
    if offscreen() {
        test_clipboard_text()
    } else {
        read_clipboard_text()
    }
}

// ---------- window kinds ----------

/// Folder panels and widgets activate on click; tiles, hints and the note toolbar never steal focus.
pub(super) fn takes_focus(kind: Kind) -> bool {
    matches!(kind, Kind::Panel | Kind::Widget)
}

/// WM_CLOSE to a tile / hint = taskkill / "End task" -> quit cleanly. Panels, widgets, toolbar ignore it.
pub(super) fn close_quits_app(kind: Kind) -> bool {
    matches!(kind, Kind::Tile | Kind::Hint)
}

/// Toolbar shows like a hint: topmost, never activated.
pub(super) fn shows_topmost_noactivate(kind: Kind) -> bool {
    matches!(kind, Kind::Hint | Kind::Toolbar)
}

// ---------- mouse wheel ----------

/// Logical px scrolled per wheel notch.
const WHEEL_STEP_PX: f32 = 48.0;
/// Win32 WHEEL_DELTA: one notch.
const WHEEL_DELTA: f32 = 120.0;

/// Win32 `WM_MOUSEWHEEL` `wparam` high-word signed delta -> logical scroll px (positive = up, negative = down).
pub fn wheel_scroll_delta(wparam: usize) -> f32 {
    let delta = ((wparam >> 16) & 0xffff) as u16 as i16;
    (delta as f32 / WHEEL_DELTA) * WHEEL_STEP_PX
}

/// WM_MOUSEWHEEL: lParam is in screen coords (unlike other mouse messages) -> content logical px.
pub(super) fn dispatch_wheel(g: &GfWindow, wp: WPARAM, lp: LPARAM) {
    let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
    unsafe {
        let _ = ScreenToClient(g.hwnd.get(), &mut pt);
    }
    let (x, y) = g.unzoom(pt.x as f32, pt.y as f32);
    let s = g.scale.get();
    g.window.dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(x / s, y / s),
        delta_x: 0.0,
        delta_y: wheel_scroll_delta(wp.0),
    });
}

// ---------- widget corner resize ----------

/// Widget resize limits (physical px), fixed when the drag starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ResizeLimits {
    pub min_w: i32,
    pub min_h: i32,
    pub max_w: i32,
    pub max_h: i32,
    /// Some = keep w / h (photo)
    pub aspect: Option<f32>,
}

/// New window size for a widget corner drag by (dx, dy) from `rect` (pure).
pub(super) fn widget_resize(rect: RECT, dx: i32, dy: i32, l: ResizeLimits) -> (i32, i32) {
    let (w0, h0) = (rect.right - rect.left, rect.bottom - rect.top);
    match l.aspect {
        Some(a) => crate::widgets::aspect_resize(w0, h0, dx, dy, a, l.min_w.min(l.min_h), l.max_w, l.max_h),
        None => ((w0 + dx).clamp(l.min_w, l.max_w.max(l.min_w)), (h0 + dy).clamp(l.min_h, l.max_h.max(l.min_h))),
    }
}

/// Work area of the window's monitor (physical px).
fn monitor_work_area(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(mon, &mut mi).as_bool().then_some(mi.rcWork)
    }
}

/// Widget: bottom-right grip pressed -> following mouse moves resize the window (min_w / min_h = logical px,
/// `aspect` = keep w / h). Window stays inside its monitor's work area; on_moved gets the final rect on release.
pub fn start_resize(window: &slint::Window, min_w: i32, min_h: i32, aspect: Option<f32>) {
    let Some(g) = find(window) else { return };
    let hwnd = g.hwnd.get();
    let mut rect = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut rect);
    }
    let s = g.scale.get();
    let px = |v: i32| (v as f32 * s).round() as i32;
    let wa = monitor_work_area(hwnd).unwrap_or(RECT { left: rect.left, top: rect.top, right: i32::MAX / 2, bottom: i32::MAX / 2 });
    let limits = ResizeLimits {
        min_w: px(min_w).max(1),
        min_h: px(min_h).max(1),
        max_w: (wa.right - rect.left).max(1),
        max_h: (wa.bottom - rect.top).max(1),
        aspect: aspect.filter(|a| a.is_finite() && *a > 0.0),
    };
    g.drag.set(Some(Drag { resize: true, cursor: cursor_pos(), rect, moved: false, limits: Some(limits) }));
}

// ---------- v1.2 UI & script helpers ----------

/// Current clipboard text (offscreen = isolated virtual slot, real = Win32 CF_UNICODETEXT).
pub fn clipboard_text_now() -> Option<String> {
    platform_clipboard_text()
}

/// Write clipboard text (offscreen = isolated virtual slot, real = Win32 CF_UNICODETEXT).
pub fn set_clipboard_text_now(text: &str) {
    platform_set_clipboard_text(text);
}

/// Restore saved clipboard text (None in offscreen clears the virtual slot).
pub fn restore_clipboard_text(prev: Option<String>) {
    match prev {
        Some(t) => platform_set_clipboard_text(&t),
        None if offscreen() => CLIP_TEXT.with(|v| *v.borrow_mut() = None),
        None => {}
    }
}

/// Strip or restore WS_CAPTION|WS_THICKFRAME so short windows (36px collapsed widgets, 40px toolbar)
/// are not clamped to Windows' ~39px min-track height while keeping full acrylic when expanded.
pub fn set_compact_frame(window: &slint::Window, compact: bool, dark: bool) {
    let Some(g) = find(window) else { return };
    let hwnd = g.hwnd.get();
    let frame_bits = (WS_CAPTION.0 | WS_THICKFRAME.0) as isize;
    unsafe {
        let cur = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let next = if compact { cur & !frame_bits } else { cur | frame_bits };
        if next != cur {
            SetWindowLongPtrW(hwnd, GWL_STYLE, next);
            let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
    }
    if compact {
        crate::win::clear(hwnd);
    } else {
        crate::win::glass(hwnd, dark);
    }
}

/// Script `deactivate TARGET`: emulate focus loss on `window` via its real `on_deactivate` callback.
pub fn trigger_deactivate(window: &slint::Window) -> bool {
    let Some(g) = find(window) else { return false };
    g.window.dispatch_event(WindowEvent::WindowActiveChanged(false));
    if let Some(f) = g.on_deactivate.borrow().clone() {
        slint::Timer::single_shot(std::time::Duration::ZERO, move || f());
    }
    true
}

/// Script `wheel TARGET DELTA`: dispatch PointerScrolled (delta in Win32 wheel units, e.g. -120) at window center.
pub fn inject_wheel(window: &slint::Window, delta: i16) -> bool {
    let Some(g) = find(window) else { return false };
    let s = g.scale.get();
    let sz = g.size.get();
    let pos = LogicalPosition::new(sz.width as f32 / (2.0 * s), sz.height as f32 / (2.0 * s));
    let wp = ((delta as u16) as usize) << 16;
    g.window.dispatch_event(WindowEvent::PointerMoved { position: pos });
    g.window.dispatch_event(WindowEvent::PointerScrolled { position: pos, delta_x: 0.0, delta_y: wheel_scroll_delta(wp) });
    true
}

