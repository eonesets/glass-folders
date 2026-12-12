// Кратко: рисует заметку v1.2 (Markdown + таблицы + формулы) в картинку RGBA (HiDPI) и карту кликов (чекбоксы, ссылки).
// Contract: .pipeline/SPEC.md Block D (note_render.rs). Tests: note_render_tests.rs.
#![allow(dead_code)]

use crate::markdown::{self, Align, Cell, MdBlock, MdSpan, Style};
use crate::math::{
    self,
    gdi_text::{measure_text, Canvas, FontFamily, FontSpec},
};

const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 10.0;
const BODY_PX: f32 = 14.0;
const CODE_PX: f32 = 12.5;
const BLOCK_MATH_PX: f32 = 18.0;
const BLOCK_GAP: f32 = 8.0;
const LIST_GAP: f32 = 4.0;
const LINE_EXTRA: f32 = 3.0;
const CB_SIZE: f32 = 14.0;
const CB_GUTTER: f32 = 21.0;
const LIST_INDENT: f32 = 16.0;
const QUOTE_INDENT: f32 = 14.0;
const CODE_PAD_X: f32 = 8.0;
const CODE_PAD_Y: f32 = 6.0;
const CELL_PAD_X: f32 = 6.0;
const CELL_PAD_Y: f32 = 4.0;
const MIN_COL_W: f32 = 24.0;
const MIN_PAGE_H: f32 = 32.0;

#[derive(Debug, Clone, PartialEq)]
pub enum HitKind {
    /// idx = markdown checkbox_idx (toggle_checkbox numbering)
    Checkbox { idx: usize, checked: bool },
    /// safe urls only (markdown::is_safe_url)
    Link { url: String },
}

/// Click area, logical px from the page top-left.
#[derive(Debug, Clone, PartialEq)]
pub struct HitBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub kind: HitKind,
}

/// Page: width x height physical px (= logical * scale), straight RGBA; hits in logical px.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderedNote {
    pub width: u32,
    pub height: u32,
    pub logical_w: f32,
    pub logical_h: f32,
    pub rgba: Vec<u8>,
    pub hits: Vec<HitBox>,
}

#[derive(Clone, Copy)]
struct Palette {
    text: [u8; 4],
    muted: [u8; 4],
    link: [u8; 4],
    accent: [u8; 4],
    check_fg: [u8; 4],
    cb_border: [u8; 4],
    code_bg: [u8; 4],
    pill_bg: [u8; 4],
    quote_bar: [u8; 4],
    hr: [u8; 4],
    table_border: [u8; 4],
    table_head_bg: [u8; 4],
}

impl Palette {
    fn for_theme(dark: bool) -> Self {
        if dark {
            Self {
                text: [238, 240, 246, 255],
                muted: [175, 182, 196, 210],
                link: [105, 182, 255, 255],
                accent: [76, 165, 245, 255],
                check_fg: [255, 255, 255, 255],
                cb_border: [190, 198, 214, 220],
                code_bg: [255, 255, 255, 24],
                pill_bg: [255, 255, 255, 28],
                quote_bar: [96, 180, 255, 200],
                hr: [200, 208, 224, 150],
                table_border: [212, 220, 234, 190],
                table_head_bg: [255, 255, 255, 20],
            }
        } else {
            Self {
                text: [24, 26, 32, 255],
                muted: [92, 98, 110, 210],
                link: [10, 95, 200, 255],
                accent: [0, 120, 212, 255],
                check_fg: [255, 255, 255, 255],
                cb_border: [80, 88, 102, 220],
                code_bg: [0, 0, 0, 20],
                pill_bg: [0, 0, 0, 22],
                quote_bar: [0, 120, 212, 190],
                hr: [60, 68, 82, 150],
                table_border: [45, 52, 64, 190],
                table_head_bg: [0, 0, 0, 16],
            }
        }
    }
}

enum DrawOp {
    Rect { x: f32, y: f32, w: f32, h: f32, color: [u8; 4] },
    RoundRect { x: f32, y: f32, w: f32, h: f32, r: f32, color: [u8; 4] },
    StrokeRoundRect { x: f32, y: f32, w: f32, h: f32, r: f32, thick: f32, color: [u8; 4] },
    Line { x0: f32, y0: f32, x1: f32, y1: f32, thick: f32, color: [u8; 4] },
    Text { x: f32, y: f32, text: String, family: FontFamily, font_px: f32, bold: bool, italic: bool, color: [u8; 4] },
    Math { x: f32, y: f32, tex: String, font_px: f32 },
}

struct PageLayout {
    ops: Vec<DrawOp>,
    hits: Vec<HitBox>,
    pal: Palette,
}

impl PageLayout {
    fn new(dark: bool) -> Self {
        Self { ops: Vec::new(), hits: Vec::new(), pal: Palette::for_theme(dark) }
    }
}

// ---------- Inline flow layout ----------

enum FlowPiece {
    Text {
        text: String,
        family: FontFamily,
        font_px: f32,
        style: Style,
        link: Option<String>,
        w: f32,
        ascent: f32,
        descent: f32,
        is_space: bool,
        is_break: bool,
    },
    Math {
        tex: String,
        font_px: f32,
        w: f32,
        ascent: f32,
        descent: f32,
    },
}

impl FlowPiece {
    fn width(&self) -> f32 {
        match self {
            FlowPiece::Text { w, .. } | FlowPiece::Math { w, .. } => *w,
        }
    }

    fn ascent(&self) -> f32 {
        match self {
            FlowPiece::Text { ascent, .. } | FlowPiece::Math { ascent, .. } => *ascent,
        }
    }

    fn descent(&self) -> f32 {
        match self {
            FlowPiece::Text { descent, .. } | FlowPiece::Math { descent, .. } => *descent,
        }
    }

    fn is_space(&self) -> bool {
        matches!(self, FlowPiece::Text { is_space: true, .. })
    }

    fn is_break(&self) -> bool {
        matches!(self, FlowPiece::Text { is_break: true, .. })
    }
}

fn span_to_pieces(span: &MdSpan, base_px: f32, base_bold: bool, max_w: f32, out: &mut Vec<FlowPiece>) {
    match span {
        MdSpan::InlineMath { tex } => {
            let mpx = base_px * 1.15;
            let (w, h, bl) = math::measure_math_logical(tex, mpx);
            out.push(FlowPiece::Math { tex: tex.clone(), font_px: mpx, w, ascent: bl, descent: (h - bl).max(0.0) });
        }
        MdSpan::Text { text, style } => {
            push_text_pieces(text, *style, None, base_px, base_bold, max_w, out);
        }
        MdSpan::Link { text, url, style } => {
            let safe = markdown::is_safe_url(url).then(|| url.clone());
            push_text_pieces(text, *style, safe, base_px, base_bold, max_w, out);
        }
    }
}

fn push_text_pieces(
    text: &str,
    mut style: Style,
    link: Option<String>,
    base_px: f32,
    base_bold: bool,
    max_w: f32,
    out: &mut Vec<FlowPiece>,
) {
    style.bold = style.bold || base_bold;
    let family = if style.code { FontFamily::Mono } else { FontFamily::Ui };
    let font_px = if style.code { (base_px * 0.92).max(10.0) } else { base_px };
    let spec = FontSpec::new(family, font_px, style.bold, style.italic);
    let pad = if style.code { 5.0 } else { 0.0 };

    for token in split_tokens(text) {
        if token == "\n" {
            let m = measure_text(" ", spec);
            out.push(FlowPiece::Text {
                text: String::new(),
                family,
                font_px,
                style,
                link: None,
                w: 0.0,
                ascent: m.ascent,
                descent: m.descent,
                is_space: false,
                is_break: true,
            });
            continue;
        }
        let m = measure_text(token, spec);
        let is_space = token.chars().all(char::is_whitespace);
        if m.width + pad > max_w && !is_space && token.chars().count() > 1 {
            split_long_word(token, spec, family, font_px, style, &link, max_w, pad, out);
        } else {
            out.push(FlowPiece::Text {
                text: token.to_string(),
                family,
                font_px,
                style,
                link: link.clone(),
                w: m.width + pad,
                ascent: m.ascent,
                descent: m.descent,
                is_space,
                is_break: false,
            });
        }
    }
}

fn split_tokens(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = s.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '\n' {
            if idx > start {
                out.push(&s[start..idx]);
            }
            out.push("\n");
            start = idx + 1;
        } else if ch.is_whitespace() {
            if idx > start {
                out.push(&s[start..idx]);
            }
            let ws_start = idx;
            while let Some(&(_, nc)) = chars.peek() {
                if nc.is_whitespace() && nc != '\n' {
                    chars.next();
                } else {
                    break;
                }
            }
            let end = chars.peek().map_or(s.len(), |&(i, _)| i);
            out.push(&s[ws_start..end]);
            start = end;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn split_long_word(
    word: &str,
    spec: FontSpec,
    family: FontFamily,
    font_px: f32,
    style: Style,
    link: &Option<String>,
    max_w: f32,
    pad: f32,
    out: &mut Vec<FlowPiece>,
) {
    let mut chunk_start = 0;
    let mut last_end = 0;
    for (idx, ch) in word.char_indices() {
        let next_end = idx + ch.len_utf8();
        let candidate = &word[chunk_start..next_end];
        let m = measure_text(candidate, spec);
        if m.width + pad > max_w && last_end > chunk_start {
            let sub = &word[chunk_start..last_end];
            let sm = measure_text(sub, spec);
            out.push(FlowPiece::Text {
                text: sub.to_string(),
                family,
                font_px,
                style,
                link: link.clone(),
                w: sm.width + pad,
                ascent: sm.ascent,
                descent: sm.descent,
                is_space: false,
                is_break: false,
            });
            chunk_start = last_end;
        }
        last_end = next_end;
    }
    if chunk_start < word.len() {
        let sub = &word[chunk_start..];
        let sm = measure_text(sub, spec);
        out.push(FlowPiece::Text {
            text: sub.to_string(),
            family,
            font_px,
            style,
            link: link.clone(),
            w: sm.width + pad,
            ascent: sm.ascent,
            descent: sm.descent,
            is_space: false,
            is_break: false,
        });
    }
}

struct FlowLine {
    pieces: Vec<FlowPiece>,
    width: f32,
    ascent: f32,
    descent: f32,
}

fn wrap_pieces(pieces: Vec<FlowPiece>, max_w: f32, base_px: f32) -> Vec<FlowLine> {
    let base_m = measure_text("Hg", FontSpec::new(FontFamily::Ui, base_px, false, false));
    let mut lines: Vec<FlowLine> = Vec::new();
    let mut cur: Vec<FlowPiece> = Vec::new();
    let mut cur_w = 0.0f32;

    let flush = |cur: &mut Vec<FlowPiece>, lines: &mut Vec<FlowLine>| {
        while cur.last().is_some_and(FlowPiece::is_space) {
            cur.pop();
        }
        let w = cur.iter().map(FlowPiece::width).sum();
        let asc = cur.iter().map(FlowPiece::ascent).fold(base_m.ascent, f32::max);
        let desc = cur.iter().map(FlowPiece::descent).fold(base_m.descent, f32::max);
        lines.push(FlowLine { pieces: std::mem::take(cur), width: w, ascent: asc, descent: desc });
    };

    for p in pieces {
        if p.is_break() {
            flush(&mut cur, &mut lines);
            cur_w = 0.0;
            continue;
        }
        if cur.is_empty() && p.is_space() {
            continue;
        }
        let pw = p.width();
        if !cur.is_empty() && cur_w + pw > max_w {
            flush(&mut cur, &mut lines);
            cur_w = 0.0;
            if p.is_space() {
                continue;
            }
        }
        cur_w += pw;
        cur.push(p);
    }
    if !cur.is_empty() {
        flush(&mut cur, &mut lines);
    }
    lines
}

/// Returns (flow height, first line ascent). List markers align to the first baseline.
fn emit_flow(
    page: &mut PageLayout,
    spans: &[MdSpan],
    x: f32,
    y: f32,
    max_w: f32,
    base_px: f32,
    base_bold: bool,
    align: Align,
) -> (f32, f32) {
    let mut pieces = Vec::new();
    for sp in spans {
        span_to_pieces(sp, base_px, base_bold, max_w, &mut pieces);
    }
    let lines = wrap_pieces(pieces, max_w, base_px);
    if lines.is_empty() {
        let m = measure_text("Hg", FontSpec::new(FontFamily::Ui, base_px, base_bold, false));
        return (m.ascent + m.descent + LINE_EXTRA, m.ascent);
    }
    let mut cy = y;
    let first_ascent = lines[0].ascent;
    for line in lines {
        let line_h = line.ascent + line.descent + LINE_EXTRA;
        let offset_x = match align {
            Align::Center => ((max_w - line.width) * 0.5).max(0.0),
            Align::Right => (max_w - line.width).max(0.0),
            Align::None | Align::Left => 0.0,
        };
        let baseline = cy + line.ascent;
        emit_flow_line(page, line.pieces, x + offset_x, cy, baseline, line_h);
        cy += line_h;
    }
    (cy - y, first_ascent)
}

fn emit_flow_line(page: &mut PageLayout, pieces: Vec<FlowPiece>, start_x: f32, line_y: f32, baseline: f32, line_h: f32) {
    let mut cx = start_x;
    let mut active_link: Option<(String, f32, f32)> = None;
    let flush_link = |active: &mut Option<(String, f32, f32)>, hits: &mut Vec<HitBox>| {
        if let Some((url, lx, lw)) = active.take() {
            if lw > 0.5 {
                hits.push(HitBox { x: lx, y: line_y, w: lw, h: line_h, kind: HitKind::Link { url } });
            }
        }
    };

    for p in pieces {
        match p {
            FlowPiece::Math { tex, font_px, w, ascent, .. } => {
                flush_link(&mut active_link, &mut page.hits);
                page.ops.push(DrawOp::Math { x: cx, y: baseline - ascent, tex, font_px });
                cx += w;
            }
            FlowPiece::Text { text, family, font_px, style, link, w, ascent, descent, .. } => {
                if style.code {
                    page.ops.push(DrawOp::RoundRect {
                        x: cx,
                        y: baseline - ascent - 1.0,
                        w,
                        h: ascent + descent + 2.0,
                        r: 3.0,
                        color: page.pal.pill_bg,
                    });
                }
                let color = if link.is_some() { page.pal.link } else { page.pal.text };
                let tx = cx + if style.code { 2.5 } else { 0.0 };
                if !text.is_empty() {
                    page.ops.push(DrawOp::Text {
                        x: tx,
                        y: baseline - ascent,
                        text,
                        family,
                        font_px,
                        bold: style.bold,
                        italic: style.italic,
                        color,
                    });
                }
                if style.strike {
                    let sy = baseline - ascent * 0.34;
                    page.ops.push(DrawOp::Rect { x: cx, y: sy, w, h: 1.2, color });
                }
                if let Some(url) = link {
                    let uy = baseline + (descent * 0.35).max(1.0);
                    page.ops.push(DrawOp::Rect { x: cx, y: uy, w, h: 1.0, color: page.pal.link });
                    match &mut active_link {
                        Some((u, _, lw)) if *u == url => *lw += w,
                        _ => {
                            flush_link(&mut active_link, &mut page.hits);
                            active_link = Some((url, cx, w));
                        }
                    }
                } else {
                    flush_link(&mut active_link, &mut page.hits);
                }
                cx += w;
            }
        }
    }
    flush_link(&mut active_link, &mut page.hits);
}

// ---------- Block layout ----------

fn heading_font_px(level: u8) -> f32 {
    match level {
        1 => 22.0,
        2 => 19.0,
        3 => 16.5,
        4 => 15.0,
        5 => 14.0,
        _ => 13.0,
    }
}

fn layout_blocks(page: &mut PageLayout, blocks: &[MdBlock], x: f32, mut y: f32, max_w: f32) -> f32 {
    for (idx, block) in blocks.iter().enumerate() {
        let prev_is_list = idx > 0 && matches!(blocks[idx - 1], MdBlock::ListItem { .. });
        if idx > 0 {
            y += if prev_is_list && matches!(block, MdBlock::ListItem { .. }) { LIST_GAP } else { BLOCK_GAP };
        }
        y = layout_block(page, block, x, y, max_w);
    }
    y
}

fn layout_block(page: &mut PageLayout, block: &MdBlock, x: f32, y: f32, max_w: f32) -> f32 {
    match block {
        MdBlock::Heading { level, spans } => {
            let px = heading_font_px(*level);
            let (h, _) = emit_flow(page, spans, x, y, max_w, px, true, Align::Left);
            y + h
        }
        MdBlock::Paragraph { spans } => {
            let (h, _) = emit_flow(page, spans, x, y, max_w, BODY_PX, false, Align::Left);
            y + h
        }
        MdBlock::ListItem { depth, ordered, checked, checkbox_idx, spans } => {
            layout_list_item(page, *depth, *ordered, *checked, *checkbox_idx, spans, x, y, max_w)
        }
        MdBlock::Blockquote { blocks } => {
            let inner_x = x + QUOTE_INDENT;
            let inner_w = (max_w - QUOTE_INDENT).max(20.0);
            let end_y = layout_blocks(page, blocks, inner_x, y, inner_w);
            let h = (end_y - y).max(16.0);
            page.ops.push(DrawOp::RoundRect { x: x + 2.0, y, w: 3.0, h, r: 1.5, color: page.pal.quote_bar });
            y + h
        }
        MdBlock::CodeBlock { code, .. } => layout_code_block(page, code, x, y, max_w),
        MdBlock::HorizontalRule => {
            page.ops.push(DrawOp::Rect { x, y: y + 4.0, w: max_w, h: 1.5, color: page.pal.hr });
            y + 10.0
        }
        MdBlock::MathBlock { tex } => layout_math_block(page, tex, x, y, max_w),
        MdBlock::Table { align, header, rows } => layout_table(page, align, header, rows, x, y, max_w),
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_list_item(
    page: &mut PageLayout,
    depth: usize,
    ordered: Option<u64>,
    checked: Option<bool>,
    checkbox_idx: Option<usize>,
    spans: &[MdSpan],
    x: f32,
    y: f32,
    max_w: f32,
) -> f32 {
    let indent = (depth as f32 * LIST_INDENT).min(max_w * 0.4);
    let mx = x + indent;
    let gutter = if checkbox_idx.is_some() {
        CB_GUTTER
    } else if let Some(n) = ordered {
        let label = format!("{n}. ");
        measure_text(&label, FontSpec::new(FontFamily::Ui, BODY_PX, false, false)).width.max(18.0)
    } else {
        16.0
    };
    let text_x = mx + gutter;
    let text_w = (max_w - indent - gutter).max(20.0);
    let (flow_h, first_ascent) = emit_flow(page, spans, text_x, y, text_w, BODY_PX, false, Align::Left);

    // Markers follow the first baseline, not the line box: inline math can make the line tall.
    if let (Some(is_checked), Some(idx)) = (checked, checkbox_idx) {
        let cb_y = (y + first_ascent - CB_SIZE + 2.0).max(y);
        emit_checkbox(page, mx, cb_y, is_checked);
        page.hits.push(HitBox {
            x: mx,
            y: cb_y,
            w: CB_SIZE,
            h: CB_SIZE,
            kind: HitKind::Checkbox { idx, checked: is_checked },
        });
        return y + flow_h.max(CB_SIZE + 2.0);
    }
    if let Some(n) = ordered {
        let body_asc = measure_text("0", FontSpec::new(FontFamily::Ui, BODY_PX, false, false)).ascent;
        page.ops.push(DrawOp::Text {
            x: mx,
            y: (y + first_ascent - body_asc).max(y),
            text: format!("{n}."),
            family: FontFamily::Ui,
            font_px: BODY_PX,
            bold: false,
            italic: false,
            color: page.pal.muted,
        });
    } else {
        let cy = (y + first_ascent - BODY_PX * 0.34).max(y + 4.0);
        page.ops.push(DrawOp::RoundRect { x: mx + 4.0, y: cy - 2.2, w: 4.5, h: 4.5, r: 2.25, color: page.pal.text });
    }
    y + flow_h
}

fn emit_checkbox(page: &mut PageLayout, x: f32, y: f32, checked: bool) {
    if checked {
        page.ops.push(DrawOp::RoundRect { x, y, w: CB_SIZE, h: CB_SIZE, r: 3.0, color: page.pal.accent });
        let p0 = (x + CB_SIZE * 0.22, y + CB_SIZE * 0.52);
        let p1 = (x + CB_SIZE * 0.44, y + CB_SIZE * 0.74);
        let p2 = (x + CB_SIZE * 0.78, y + CB_SIZE * 0.28);
        page.ops.push(DrawOp::Line { x0: p0.0, y0: p0.1, x1: p1.0, y1: p1.1, thick: 1.8, color: page.pal.check_fg });
        page.ops.push(DrawOp::Line { x0: p1.0, y0: p1.1, x1: p2.0, y1: p2.1, thick: 1.8, color: page.pal.check_fg });
    } else {
        page.ops.push(DrawOp::StrokeRoundRect {
            x,
            y,
            w: CB_SIZE,
            h: CB_SIZE,
            r: 3.0,
            thick: 1.4,
            color: page.pal.cb_border,
        });
    }
}

fn layout_code_block(page: &mut PageLayout, code: &str, x: f32, y: f32, max_w: f32) -> f32 {
    let spec = FontSpec::new(FontFamily::Mono, CODE_PX, false, false);
    let m = measure_text("M", spec);
    let line_h = m.height + 2.0;
    let inner_w = (max_w - 2.0 * CODE_PAD_X).max(20.0);
    let mut wrapped: Vec<String> = Vec::new();
    let trimmed = code.trim_end_matches('\n');
    for raw_line in trimmed.split('\n') {
        wrap_mono_line(raw_line, spec, inner_w, &mut wrapped);
    }
    if wrapped.is_empty() {
        wrapped.push(String::new());
    }
    let total_h = wrapped.len() as f32 * line_h + 2.0 * CODE_PAD_Y;
    page.ops.push(DrawOp::RoundRect { x, y, w: max_w, h: total_h, r: 5.0, color: page.pal.code_bg });
    for (i, line) in wrapped.into_iter().enumerate() {
        if !line.is_empty() {
            page.ops.push(DrawOp::Text {
                x: x + CODE_PAD_X,
                y: y + CODE_PAD_Y + i as f32 * line_h,
                text: line,
                family: FontFamily::Mono,
                font_px: CODE_PX,
                bold: false,
                italic: false,
                color: page.pal.text,
            });
        }
    }
    y + total_h
}

fn wrap_mono_line(line: &str, spec: FontSpec, max_w: f32, out: &mut Vec<String>) {
    if line.is_empty() || measure_text(line, spec).width <= max_w {
        out.push(line.to_string());
        return;
    }
    let mut start = 0;
    let mut last = 0;
    for (idx, ch) in line.char_indices() {
        let next = idx + ch.len_utf8();
        if measure_text(&line[start..next], spec).width > max_w && last > start {
            out.push(line[start..last].to_string());
            start = last;
        }
        last = next;
    }
    if start < line.len() {
        out.push(line[start..].to_string());
    }
}

fn layout_math_block(page: &mut PageLayout, tex: &str, x: f32, y: f32, max_w: f32) -> f32 {
    let (mut w, mut h, _) = math::measure_math_logical(tex, BLOCK_MATH_PX);
    let mut eff_px = BLOCK_MATH_PX;
    if w > max_w && w > 1.0 {
        let shrink = (max_w / w).clamp(0.45, 1.0);
        eff_px = (BLOCK_MATH_PX * shrink).max(9.0);
        let (nw, nh, _) = math::measure_math_logical(tex, eff_px);
        w = nw;
        h = nh;
    }
    let mx = x + ((max_w - w) * 0.5).max(0.0);
    page.ops.push(DrawOp::Math { x: mx, y: y + 2.0, tex: tex.to_string(), font_px: eff_px });
    y + h + 4.0
}

fn compute_col_widths(ncols: usize, header: &[Cell], rows: &[Vec<Cell>], max_w: f32) -> Vec<f32> {
    let mut nat = vec![MIN_COL_W; ncols];
    let measure_cell = |cell: &Cell, bold: bool| -> f32 {
        let mut w = 0.0f32;
        for sp in cell {
            match sp {
                MdSpan::Text { text, style } | MdSpan::Link { text, style, .. } => {
                    let fam = if style.code { FontFamily::Mono } else { FontFamily::Ui };
                    let spec = FontSpec::new(fam, BODY_PX, style.bold || bold, style.italic);
                    w += measure_text(text, spec).width + if style.code { 5.0 } else { 0.0 };
                }
                MdSpan::InlineMath { tex } => {
                    w += math::measure_math_logical(tex, BODY_PX * 1.15).0;
                }
            }
        }
        w + 2.0 * CELL_PAD_X
    };
    for (c, cell) in header.iter().enumerate().take(ncols) {
        nat[c] = nat[c].max(measure_cell(cell, true));
    }
    for row in rows {
        for (c, cell) in row.iter().enumerate().take(ncols) {
            nat[c] = nat[c].max(measure_cell(cell, false));
        }
    }
    let sum: f32 = nat.iter().sum::<f32>().max(1.0);
    let min_share = (max_w / ncols as f32).min(MIN_COL_W);
    let mut widths: Vec<f32> = nat.iter().map(|&w| (w / sum * max_w).max(min_share)).collect();
    let total: f32 = widths.iter().sum::<f32>().max(1.0);
    let scale = max_w / total;
    for w in &mut widths {
        *w *= scale;
    }
    widths
}

fn layout_table(
    page: &mut PageLayout,
    align: &[Align],
    header: &[Cell],
    rows: &[Vec<Cell>],
    x: f32,
    y: f32,
    max_w: f32,
) -> f32 {
    let ncols = align.len().max(header.len()).max(1);
    let col_ws = compute_col_widths(ncols, header, rows, max_w);
    let table_w: f32 = col_ws.iter().sum();

    // Reserve header background op index so we can fill its exact height once laid out.
    let head_bg_idx = page.ops.len();
    page.ops.push(DrawOp::Rect { x, y, w: table_w, h: 0.0, color: page.pal.table_head_bg });

    let mut row_ys = vec![y];
    let mut cy = y;
    let head_h = layout_table_row(page, header, align, &col_ws, x, cy, true);
    if let DrawOp::Rect { ref mut h, .. } = page.ops[head_bg_idx] {
        *h = head_h;
    }
    cy += head_h;
    row_ys.push(cy);

    for row in rows {
        let rh = layout_table_row(page, row, align, &col_ws, x, cy, false);
        cy += rh;
        row_ys.push(cy);
    }

    let total_h = cy - y;
    let border = page.pal.table_border;
    for (idx, &ry) in row_ys.iter().enumerate() {
        let thick = if idx == 1 { 1.5 } else { 1.0 };
        page.ops.push(DrawOp::Rect { x, y: ry, w: table_w, h: thick, color: border });
    }
    let mut vx = x;
    for i in 0..=ncols {
        page.ops.push(DrawOp::Rect { x: vx, y, w: 1.0, h: total_h, color: border });
        if i < ncols {
            vx += col_ws[i];
        }
    }
    cy + 1.0
}

fn layout_table_row(
    page: &mut PageLayout,
    cells: &[Cell],
    align: &[Align],
    col_ws: &[f32],
    x: f32,
    y: f32,
    is_header: bool,
) -> f32 {
    let mut cx = x;
    let mut row_h = 0.0f32;
    for (c, &cw) in col_ws.iter().enumerate() {
        let inner_w = (cw - 2.0 * CELL_PAD_X).max(8.0);
        let cell = cells.get(c).map_or(&[][..], Vec::as_slice);
        let al = align.get(c).copied().unwrap_or(Align::None);
        let (h, _) = emit_flow(page, cell, cx + CELL_PAD_X, y + CELL_PAD_Y, inner_w, BODY_PX, is_header, al);
        row_h = row_h.max(h + 2.0 * CELL_PAD_Y);
        cx += cw;
    }
    row_h.max(BODY_PX + 2.0 * CELL_PAD_Y)
}

// ---------- Rasterization ----------

fn execute_ops(canvas: &mut Canvas, ops: &[DrawOp], scale: f32, dark: bool) {
    for op in ops {
        match op {
            DrawOp::Rect { x, y, w, h, color } => {
                canvas.fill_rect(x * scale, y * scale, w * scale, h * scale, *color);
            }
            DrawOp::RoundRect { x, y, w, h, r, color } => {
                canvas.fill_rounded_rect(x * scale, y * scale, w * scale, h * scale, r * scale, *color);
            }
            DrawOp::StrokeRoundRect { x, y, w, h, r, thick, color } => {
                canvas.stroke_rounded_rect(x * scale, y * scale, w * scale, h * scale, r * scale, (thick * scale).max(1.0), *color);
            }
            DrawOp::Line { x0, y0, x1, y1, thick, color } => {
                canvas.draw_line_aa(x0 * scale, y0 * scale, x1 * scale, y1 * scale, (thick * scale).max(1.0), *color);
            }
            DrawOp::Text { x, y, text, family, font_px, bold, italic, color } => {
                let spec = FontSpec::new(*family, font_px * scale, *bold, *italic);
                canvas.draw_text(text, x * scale, y * scale, spec, *color);
            }
            DrawOp::Math { x, y, tex, font_px } => {
                let img = math::render_math_rgba(tex, font_px * scale, dark);
                canvas.blit_rgba((x * scale).round() as i32, (y * scale).round() as i32, img.width, img.height, &img.rgba);
            }
        }
    }
}

fn clamp_hits(hits: &mut Vec<HitBox>, max_w: f32, max_h: f32) {
    hits.retain_mut(|h| {
        let x0 = h.x.clamp(0.0, max_w);
        let y0 = h.y.clamp(0.0, max_h);
        let x1 = (h.x + h.w).clamp(x0, max_w);
        let y1 = (h.y + h.h).clamp(y0, max_h);
        h.x = x0;
        h.y = y0;
        h.w = x1 - x0;
        h.h = y1 - y0;
        h.w > 0.0 && h.h > 0.0
    });
}

pub fn render_note(md: &str, logical_w: f32, scale: f32, dark: bool, en: bool) -> RenderedNote {
    let lw = logical_w.max(1.0);
    let sc = scale.clamp(0.5, 4.0);
    let doc = markdown::parse_markdown(md);
    let mut page = PageLayout::new(dark);
    let content_w = (lw - 2.0 * PAD_X).max(16.0);

    let end_y = if doc.blocks.is_empty() {
        let hint = if en { "Click to write…" } else { "Нажмите, чтобы написать…" };
        page.ops.push(DrawOp::Text {
            x: PAD_X,
            y: PAD_Y,
            text: hint.into(),
            family: FontFamily::Ui,
            font_px: BODY_PX,
            bold: false,
            italic: true,
            color: page.pal.muted,
        });
        PAD_Y + BODY_PX + 6.0
    } else {
        layout_blocks(&mut page, &doc.blocks, PAD_X, PAD_Y, content_w)
    };

    let logical_h = (end_y + PAD_Y).max(MIN_PAGE_H);
    let width = (lw * sc).round().max(1.0) as u32;
    let height = (logical_h * sc).round().max(1.0) as u32;
    clamp_hits(&mut page.hits, lw, logical_h);

    let mut canvas = Canvas::new(width, height);
    execute_ops(&mut canvas, &page.ops, sc, dark);

    RenderedNote {
        width: canvas.width,
        height: canvas.height,
        logical_w: lw,
        logical_h,
        rgba: canvas.rgba,
        hits: page.hits,
    }
}

/// Hit under logical point (x, y), if any.
pub fn hit_test(hits: &[HitBox], x: f32, y: f32) -> Option<&HitKind> {
    hits.iter()
        .find(|h| x >= h.x && x < h.x + h.w && y >= h.y && y < h.y + h.h)
        .map(|h| &h.kind)
}
