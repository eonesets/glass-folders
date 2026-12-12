// Кратко: общий слой GDI-текста (антиалиасные альфа-маски с кириллицей и юникодом) и 2D-холст в straight RGBA
// для math.rs и note_render.rs. Потокобезопасный (thread_local GDI DC и кэш шрифтов).
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;

use windows::Win32::Foundation::{COLORREF, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontIndirectW, DeleteDC, DeleteObject,
    GetTextExtentPoint32W, GetTextMetricsW, SelectObject, SetBkMode, SetTextColor, TextOutW,
    ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DEFAULT_CHARSET, DIB_RGB_COLORS,
    FW_BOLD, FW_NORMAL, HFONT, LOGFONTW, OUT_TT_PRECIS, TEXTMETRICW, TRANSPARENT,
};

/// Font family category for notes and math.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontFamily {
    Ui,
    Mono,
    Math,
    MathSerif,
}

impl FontFamily {
    fn face_name(self) -> &'static str {
        match self {
            FontFamily::Ui => "Segoe UI",
            FontFamily::Mono => "Consolas",
            FontFamily::Math => "Cambria Math",
            FontFamily::MathSerif => "Cambria",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontSpec {
    pub family: FontFamily,
    /// Height in integer pixels (clamped >= 6).
    pub px: u16,
    pub bold: bool,
    pub italic: bool,
}

impl FontSpec {
    pub fn new(family: FontFamily, px: f32, bold: bool, italic: bool) -> Self {
        Self { family, px: px.round().clamp(6.0, 400.0) as u16, bold, italic }
    }
}

/// Text measurements in pixels.
#[derive(Debug, Clone, Copy, Default)]
pub struct TextMetrics {
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
    pub descent: f32,
}

/// Rasterized 8-bit alpha mask for a text run.
pub struct TextMask {
    pub width: u32,
    pub height: u32,
    /// Horizontal offset to subtract from target X so italic overhang isn't clipped.
    pub pad_x: i32,
    /// Baseline row inside the mask (TextOutW draws TA_TOP at y=0 -> baseline = tmAscent).
    pub baseline_y: i32,
    pub alpha: Vec<u8>,
}

/// Max cached math glyph metrics; cache is cleared when full (bounded memory).
const MATH_CACHE_MAX: usize = 512;
/// Minimum math glyph ascent / descent as a fraction of font px (keeps tiny ink like "-" or "." from collapsing the row).
const MATH_MIN_ASCENT: f32 = 0.45;
const MATH_MIN_DESCENT: f32 = 0.08;
/// Fallback math metrics for glyphs without ink (spaces).
const MATH_BLANK_ASCENT: f32 = 0.65;
const MATH_BLANK_DESCENT: f32 = 0.15;

struct GdiCtx {
    hdc: windows::Win32::Graphics::Gdi::HDC,
    fonts: HashMap<FontSpec, HFONT>,
    math_cache: HashMap<(FontSpec, String), TextMetrics>,
}

impl GdiCtx {
    fn new() -> Self {
        let hdc = unsafe { CreateCompatibleDC(None) };
        Self { hdc, fonts: HashMap::new(), math_cache: HashMap::new() }
    }

    fn font(&mut self, spec: FontSpec) -> HFONT {
        if let Some(&f) = self.fonts.get(&spec) {
            return f;
        }
        let mut lf = LOGFONTW {
            lfHeight: -(spec.px as i32),
            lfWeight: if spec.bold { FW_BOLD.0 as i32 } else { FW_NORMAL.0 as i32 },
            lfItalic: u8::from(spec.italic),
            lfCharSet: DEFAULT_CHARSET,
            lfOutPrecision: OUT_TT_PRECIS,
            lfQuality: ANTIALIASED_QUALITY,
            ..Default::default()
        };
        for (dst, u) in lf.lfFaceName.iter_mut().zip(spec.family.face_name().encode_utf16()) {
            *dst = u;
        }
        let hfont = unsafe { CreateFontIndirectW(&lf) };
        self.fonts.insert(spec, hfont);
        hfont
    }
}

impl Drop for GdiCtx {
    fn drop(&mut self) {
        unsafe {
            for (_, f) in self.fonts.drain() {
                if !f.is_invalid() {
                    let _ = DeleteObject(f.into());
                }
            }
            if !self.hdc.is_invalid() {
                let _ = DeleteDC(self.hdc);
            }
        }
    }
}

thread_local! {
    static GDI: RefCell<GdiCtx> = RefCell::new(GdiCtx::new());
}

/// Measure text in pixels using GDI (thread-safe via thread_local DC).
pub fn measure_text(text: &str, spec: FontSpec) -> TextMetrics {
    GDI.with(|cell| {
        let mut ctx = cell.borrow_mut();
        let hdc = ctx.hdc;
        let hfont = ctx.font(spec);
        unsafe {
            let old = SelectObject(hdc, hfont.into());
            let mut tm = TEXTMETRICW::default();
            let _ = GetTextMetricsW(hdc, &mut tm);
            let mut sz = SIZE::default();
            if !text.is_empty() {
                let wide: Vec<u16> = text.encode_utf16().collect();
                let _ = GetTextExtentPoint32W(hdc, &wide, &mut sz);
            }
            SelectObject(hdc, old);
            let ascent = tm.tmAscent.max(1) as f32;
            let descent = tm.tmDescent.max(0) as f32;
            let height = (tm.tmHeight.max(1) as f32).max(sz.cy as f32);
            TextMetrics { width: sz.cx.max(0) as f32, height, ascent, descent }
        }
    })
}

/// Ink-tight metrics for math glyphs. Cambria Math has huge tmAscent/tmDescent (room for stacked
/// operators), so font-box metrics would blow up every formula row; measure real ink instead.
pub fn measure_math_glyph(text: &str, spec: FontSpec) -> TextMetrics {
    let key = (spec, text.to_string());
    if let Some(m) = GDI.with(|cell| cell.borrow().math_cache.get(&key).copied()) {
        return m;
    }
    let m = measure_text(text, spec);
    let px = spec.px as f32;
    let (ascent, descent) = match rasterize_text(text, spec).and_then(|mask| ink_extent(&mask)) {
        Some((ink_asc, ink_desc)) => (ink_asc.max(px * MATH_MIN_ASCENT), ink_desc.max(px * MATH_MIN_DESCENT)),
        None => (px * MATH_BLANK_ASCENT, px * MATH_BLANK_DESCENT),
    };
    let out = TextMetrics { width: m.width, height: ascent + descent, ascent, descent };
    GDI.with(|cell| {
        let mut ctx = cell.borrow_mut();
        if ctx.math_cache.len() >= MATH_CACHE_MAX {
            ctx.math_cache.clear();
        }
        ctx.math_cache.insert(key, out);
    });
    out
}

/// (ascent, descent) of visible ink relative to the mask baseline, +1 px AA margin each; None if no ink.
fn ink_extent(mask: &TextMask) -> Option<(f32, f32)> {
    let w = mask.width as usize;
    if w == 0 {
        return None;
    }
    let mut rows = mask.alpha.chunks(w).enumerate().filter(|(_, r)| r.iter().any(|&a| a > 0)).map(|(y, _)| y);
    let min_y = rows.next()?;
    let max_y = rows.last().unwrap_or(min_y);
    let ink_asc = (mask.baseline_y - min_y as i32).max(0) as f32 + 1.0;
    let ink_desc = (max_y as i32 + 1 - mask.baseline_y).max(0) as f32 + 1.0;
    Some((ink_asc, ink_desc))
}

/// Rasterize text into an 8-bit antialiased alpha mask using GDI DIBSection.
pub fn rasterize_text(text: &str, spec: FontSpec) -> Option<TextMask> {
    if text.is_empty() {
        return None;
    }
    let metrics = measure_text(text, spec);
    let pad_l = ((spec.px as f32) * 0.25).ceil().max(2.0) as i32;
    let pad_r = ((spec.px as f32) * 0.40).ceil().max(3.0) as i32;
    let w = (metrics.width.ceil() as i32 + pad_l + pad_r).max(1) as u32;
    let h = (metrics.height.ceil() as i32 + 2).max(1) as u32;
    let wide: Vec<u16> = text.encode_utf16().collect();

    GDI.with(|cell| {
        let mut ctx = cell.borrow_mut();
        let hdc = ctx.hdc;
        let hfont = ctx.font(spec);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbmp = unsafe { CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
        if bits.is_null() {
            unsafe { let _ = DeleteObject(hbmp.into()); }
            return None;
        }
        let len = (w as usize) * (h as usize);
        let alpha = unsafe {
            std::ptr::write_bytes(bits as *mut u8, 0, len * 4);
            let old_bmp = SelectObject(hdc, hbmp.into());
            let old_font = SelectObject(hdc, hfont.into());
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(0x00FF_FFFF));
            let _ = TextOutW(hdc, pad_l, 0, &wide);
            SelectObject(hdc, old_font);
            SelectObject(hdc, old_bmp);
            let px = std::slice::from_raw_parts(bits as *const u8, len * 4);
            let mut out = vec![0u8; len];
            for i in 0..len {
                let b = px[i * 4];
                let g = px[i * 4 + 1];
                let r = px[i * 4 + 2];
                out[i] = r.max(g).max(b);
            }
            let _ = DeleteObject(hbmp.into());
            out
        };
        Some(TextMask { width: w, height: h, pad_x: pad_l, baseline_y: metrics.ascent.round() as i32, alpha })
    })
}

/// Straight-alpha RGBA 2D canvas.
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        Self { width: w, height: h, rgba: vec![0u8; (w as usize) * (h as usize) * 4] }
    }

    #[inline]
    pub fn blend_px(&mut self, x: i32, y: i32, color: [u8; 4], cov: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let sa = (color[3] as f32 / 255.0) * cov.clamp(0.0, 1.0);
        if sa <= 0.001 {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        let dst = &mut self.rgba[idx..idx + 4];
        if dst[3] == 0 {
            dst[0] = color[0];
            dst[1] = color[1];
            dst[2] = color[2];
            dst[3] = (sa * 255.0).round().clamp(0.0, 255.0) as u8;
            return;
        }
        let da = dst[3] as f32 / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a <= 0.001 {
            return;
        }
        let inv = 1.0 - sa;
        for c in 0..3 {
            let v = (color[c] as f32 * sa + dst[c] as f32 * da * inv) / out_a;
            dst[c] = v.round().clamp(0.0, 255.0) as u8;
        }
        dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [u8; 4]) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let x0 = x.floor().max(0.0) as i32;
        let y0 = y.floor().max(0.0) as i32;
        let x1 = (x + w).ceil().min(self.width as f32) as i32;
        let y1 = (y + h).ceil().min(self.height as f32) as i32;
        for py in y0..y1 {
            let cy = ((py as f32 + 1.0).min(y + h) - (py as f32).max(y)).clamp(0.0, 1.0);
            for px in x0..x1 {
                let cx = ((px as f32 + 1.0).min(x + w) - (px as f32).max(x)).clamp(0.0, 1.0);
                self.blend_px(px, py, color, cx * cy);
            }
        }
    }

    pub fn fill_rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, color: [u8; 4]) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let hw = w * 0.5;
        let hh = h * 0.5;
        let x0 = (x - 1.0).floor().max(0.0) as i32;
        let y0 = (y - 1.0).floor().max(0.0) as i32;
        let x1 = (x + w + 1.0).ceil().min(self.width as f32) as i32;
        let y1 = (y + h + 1.0).ceil().min(self.height as f32) as i32;
        for py in y0..y1 {
            for px in x0..x1 {
                let d = round_box_sdf(px as f32 + 0.5, py as f32 + 0.5, cx, cy, hw, hh, rad);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(px, py, color, cov);
                }
            }
        }
    }

    pub fn stroke_rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, thick: f32, color: [u8; 4]) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let hw = w * 0.5 - thick * 0.5;
        let hh = h * 0.5 - thick * 0.5;
        let half_t = thick * 0.5;
        let x0 = (x - 1.0).floor().max(0.0) as i32;
        let y0 = (y - 1.0).floor().max(0.0) as i32;
        let x1 = (x + w + 1.0).ceil().min(self.width as f32) as i32;
        let y1 = (y + h + 1.0).ceil().min(self.height as f32) as i32;
        for py in y0..y1 {
            for px in x0..x1 {
                let d = round_box_sdf(px as f32 + 0.5, py as f32 + 0.5, cx, cy, hw.max(0.5), hh.max(0.5), rad).abs();
                let cov = (half_t + 0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(px, py, color, cov);
                }
            }
        }
    }

    pub fn draw_line_aa(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thick: f32, color: [u8; 4]) {
        let half = (thick * 0.5).max(0.5);
        let min_x = (x0.min(x1) - half - 1.5).floor().max(0.0) as i32;
        let max_x = (x0.max(x1) + half + 1.5).ceil().min(self.width as f32) as i32;
        let min_y = (y0.min(y1) - half - 1.5).floor().max(0.0) as i32;
        let max_y = (y0.max(y1) + half + 1.5).ceil().min(self.height as f32) as i32;
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len_sq = dx * dx + dy * dy;
        for py in min_y..max_y {
            let fy = py as f32 + 0.5;
            for px in min_x..max_x {
                let fx = px as f32 + 0.5;
                let t = if len_sq > 1e-6 { (((fx - x0) * dx + (fy - y0) * dy) / len_sq).clamp(0.0, 1.0) } else { 0.0 };
                let dist = ((fx - (x0 + t * dx)).powi(2) + (fy - (y0 + t * dy)).powi(2)).sqrt();
                let cov = (half + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(px, py, color, cov);
                }
            }
        }
    }

    pub fn draw_arc_paren(&mut self, x: f32, y: f32, w: f32, h: f32, open: bool, thick: f32, color: [u8; 4]) {
        let steps = (h.ceil() as usize).clamp(8, 64);
        let mut prev: Option<(f32, f32)> = None;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let py = y + t * h;
            let curve = (2.0 * t - 1.0).powi(2); // 0 at mid, 1 at ends
            let px = if open { x + w * (0.25 + 0.65 * curve) } else { x + w * (0.75 - 0.65 * curve) };
            if let Some((lx, ly)) = prev {
                self.draw_line_aa(lx, ly, px, py, thick, color);
            }
            prev = Some((px, py));
        }
    }

    pub fn draw_text(&mut self, text: &str, x: f32, y: f32, spec: FontSpec, color: [u8; 4]) {
        let Some(mask) = rasterize_text(text, spec) else { return };
        self.blit_mask(&mask, x.round() as i32 - mask.pad_x, y.round() as i32, color);
    }

    /// Draw text so its baseline lands on `baseline_y` (math glyphs use ink metrics, not the font box).
    pub fn draw_text_baseline(&mut self, text: &str, x: f32, baseline_y: f32, spec: FontSpec, color: [u8; 4]) {
        let Some(mask) = rasterize_text(text, spec) else { return };
        self.blit_mask(&mask, x.round() as i32 - mask.pad_x, baseline_y.round() as i32 - mask.baseline_y, color);
    }

    fn blit_mask(&mut self, mask: &TextMask, ox: i32, oy: i32, color: [u8; 4]) {
        for my in 0..mask.height as i32 {
            let dy = oy + my;
            if dy < 0 || dy >= self.height as i32 {
                continue;
            }
            let row = (my as usize) * (mask.width as usize);
            for mx in 0..mask.width as i32 {
                let a = mask.alpha[row + mx as usize];
                if a > 0 {
                    self.blend_px(ox + mx, dy, color, a as f32 / 255.0);
                }
            }
        }
    }

    pub fn blit_rgba(&mut self, dst_x: i32, dst_y: i32, src_w: u32, src_h: u32, src: &[u8]) {
        for sy in 0..src_h as i32 {
            let dy = dst_y + sy;
            if dy < 0 || dy >= self.height as i32 {
                continue;
            }
            for sx in 0..src_w as i32 {
                let dx = dst_x + sx;
                if dx < 0 || dx >= self.width as i32 {
                    continue;
                }
                let si = ((sy as usize) * (src_w as usize) + (sx as usize)) * 4;
                let a = src[si + 3];
                if a > 0 {
                    self.blend_px(dx, dy, [src[si], src[si + 1], src[si + 2], a], 1.0);
                }
            }
        }
    }
}

fn round_box_sdf(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let dx = (x - cx).abs() - (hw - r);
    let dy = (y - cy).abs() - (hh - r);
    (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0) - r
}
