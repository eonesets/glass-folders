// Кратко: разбор Markdown заметок v1.2 (GFM: таблицы, чекбоксы, ссылки, формулы) + правки текста кнопками панели.
// Contract: .pipeline/SPEC.md Block D. Tests: markdown_math_tests.rs.
// All text offsets (sel_start / sel_end) are BYTE offsets into UTF-8 (Slint TextEdit); clamped to char boundary.
#![allow(dead_code)]

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// Table column alignment: `---` None, `:---` Left, `:---:` Center, `---:` Right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

/// Inline style of a text run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    /// inline `code`
    pub code: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MdSpan {
    Text { text: String, style: Style },
    /// explicit [text](url), <url> or bare autolink (http://, https://, mailto:) outside code
    Link { text: String, url: String, style: Style },
    /// $...$ (TeX without the dollars)
    InlineMath { tex: String },
}

/// One table cell = its inline spans.
pub type Cell = Vec<MdSpan>;

#[derive(Debug, Clone, PartialEq)]
pub enum MdBlock {
    /// level 1..=6
    Heading { level: u8, spans: Vec<MdSpan> },
    Paragraph { spans: Vec<MdSpan> },
    /// depth 0 = top level. ordered = Some(number) for "1." lists.
    /// Task item: checked = Some(state), checkbox_idx = Some(n) (0-based, document order, same numbering as toggle_checkbox).
    ListItem { depth: usize, ordered: Option<u64>, checked: Option<bool>, checkbox_idx: Option<usize>, spans: Vec<MdSpan> },
    Blockquote { blocks: Vec<MdBlock> },
    /// fenced / indented code: literal text, nothing parsed inside
    CodeBlock { lang: String, code: String },
    /// align.len() == header.len() == every row's len
    Table { align: Vec<Align>, header: Vec<Cell>, rows: Vec<Vec<Cell>> },
    /// $$...$$ (one or many lines; TeX trimmed, without the dollars)
    MathBlock { tex: String },
    HorizontalRule,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MdDocument {
    pub blocks: Vec<MdBlock>,
}

/// Note toolbar buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatOp {
    Bold,
    Italic,
    Strike,
    Heading,
    BulletList,
    Checkbox,
    Code,
    Link,
    Table,
    Formula,
}

fn cmark_options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS
}

// ---------- Math pre-pass (protects TeX from CommonMark escaping & emphasis) ----------

struct MathVault {
    s_open: char,
    s_close: char,
    blocks: Vec<String>,
    inlines: Vec<String>,
}

impl MathVault {
    fn new(input: &str) -> Self {
        let mut base = 0xE000u32;
        while base + 1 <= 0xF8FF {
            let a = char::from_u32(base).unwrap();
            let b = char::from_u32(base + 1).unwrap();
            if !input.contains(a) && !input.contains(b) {
                return Self { s_open: a, s_close: b, blocks: Vec::new(), inlines: Vec::new() };
            }
            base += 2;
        }
        Self { s_open: '\u{E000}', s_close: '\u{E001}', blocks: Vec::new(), inlines: Vec::new() }
    }

    fn push_block(&mut self, tex: String) -> String {
        let id = self.blocks.len();
        self.blocks.push(tex);
        format!("{}B{}{}", self.s_open, id, self.s_close)
    }

    fn push_inline(&mut self, tex: String) -> String {
        let id = self.inlines.len();
        self.inlines.push(tex);
        format!("{}I{}{}", self.s_open, id, self.s_close)
    }
}

fn detect_fence(line: &str) -> Option<(char, usize)> {
    let stripped = strip_up_to_3_spaces(line);
    let ch = stripped.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = stripped.chars().take_while(|&c| c == ch).count();
    (count >= 3).then_some((ch, count))
}

fn is_closing_fence(line: &str, ch: char, min_len: usize) -> bool {
    let stripped = strip_up_to_3_spaces(line);
    let count = stripped.chars().take_while(|&c| c == ch).count();
    count >= min_len && stripped[count..].trim().is_empty()
}

fn strip_up_to_3_spaces(s: &str) -> &str {
    let b = s.as_bytes();
    let mut i = 0;
    while i < 3 && i < b.len() && b[i] == b' ' {
        i += 1;
    }
    &s[i..]
}

fn preprocess_math(input: &str) -> (String, MathVault) {
    let mut vault = MathVault::new(input);
    let lines: Vec<&str> = input.split('\n').collect();
    let mut out = String::with_capacity(input.len());
    let mut fence: Option<(char, usize)> = None;
    let mut prev_blank = true;
    let mut i = 0;

    while i < lines.len() {
        let raw = lines[i].trim_end_matches('\r');
        if let Some((fch, flen)) = fence {
            out.push_str(raw);
            out.push('\n');
            if is_closing_fence(raw, fch, flen) {
                fence = None;
            }
            prev_blank = false;
            i += 1;
            continue;
        }
        if let Some(f) = detect_fence(raw) {
            fence = Some(f);
            out.push_str(raw);
            out.push('\n');
            prev_blank = false;
            i += 1;
            continue;
        }
        let is_indented_code = prev_blank && (raw.starts_with("    ") || raw.starts_with('\t'));
        if is_indented_code {
            out.push_str(raw);
            out.push('\n');
            i += 1;
            continue;
        }
        if let Some((next_i, marker)) = try_consume_block_math(&lines, i, &mut vault) {
            out.push_str("\n\n");
            out.push_str(&marker);
            out.push_str("\n\n");
            prev_blank = true;
            i = next_i;
            continue;
        }
        scan_inline_math_line(raw, &mut vault, &mut out);
        out.push('\n');
        prev_blank = raw.trim().is_empty();
        i += 1;
    }
    (out, vault)
}

fn try_consume_block_math(lines: &[&str], start: usize, vault: &mut MathVault) -> Option<(usize, String)> {
    let stripped = strip_up_to_3_spaces(lines[start].trim_end_matches('\r'));
    let trimmed = stripped.trim_end();
    if !trimmed.starts_with("$$") {
        return None;
    }
    if trimmed.len() > 4 && trimmed.ends_with("$$") {
        let inner = trimmed[2..trimmed.len() - 2].trim();
        if !inner.is_empty() {
            return Some((start + 1, vault.push_block(inner.to_string())));
        }
        return None;
    }
    if trimmed != "$$" && trimmed.ends_with("$$") {
        return None;
    }
    let mut body = String::new();
    let rest = trimmed[2..].trim();
    if !rest.is_empty() {
        body.push_str(rest);
    }
    let mut j = start + 1;
    while j < lines.len() {
        let cur = lines[j].trim_end_matches('\r');
        let ct = cur.trim();
        if ct == "$$" {
            let tex = body.trim().to_string();
            return (!tex.is_empty()).then(|| (j + 1, vault.push_block(tex)));
        }
        if ct.ends_with("$$") && !ct.ends_with("\\$$") {
            let before = ct[..ct.len() - 2].trim_end();
            if !body.is_empty() && !before.is_empty() {
                body.push('\n');
            }
            body.push_str(before);
            let tex = body.trim().to_string();
            return (!tex.is_empty()).then(|| (j + 1, vault.push_block(tex)));
        }
        if !body.is_empty() {
            body.push('\n');
        }
        body.push_str(cur);
        j += 1;
    }
    None
}

fn scan_inline_math_line(line: &str, vault: &mut MathVault, out: &mut String) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => {
                let next_len = line[i + 1..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&line[i..i + 1 + next_len]);
                i += 1 + next_len;
            }
            b'`' => {
                let ticks = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                if let Some(end) = find_closing_ticks(bytes, i + ticks, ticks) {
                    out.push_str(&line[i..end]);
                    i = end;
                } else {
                    out.push_str(&line[i..i + ticks]);
                    i += ticks;
                }
            }
            b'$' if bytes.get(i + 1) != Some(&b'$') => {
                if let Some((close, tex)) = find_inline_math_end(line, i) {
                    out.push_str(&vault.push_inline(tex));
                    i = close + 1;
                } else {
                    out.push('$');
                    i += 1;
                }
            }
            _ => {
                let ch = line[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
}

fn find_closing_ticks(bytes: &[u8], mut j: usize, ticks: usize) -> Option<usize> {
    while j < bytes.len() {
        if bytes[j] == b'`' {
            let run = bytes[j..].iter().take_while(|&&b| b == b'`').count();
            if run == ticks {
                return Some(j + run);
            }
            j += run;
        } else {
            j += 1;
        }
    }
    None
}

fn find_inline_math_end(line: &str, open: usize) -> Option<(usize, String)> {
    let bytes = line.as_bytes();
    let after = *bytes.get(open + 1)?;
    if after.is_ascii_whitespace() || after == b'$' {
        return None;
    }
    let mut j = open + 1;
    while j < bytes.len() {
        if bytes[j] == b'\\' && j + 1 < bytes.len() {
            j += 2;
            continue;
        }
        if bytes[j] == b'$' {
            if bytes.get(j + 1) == Some(&b'$') {
                return None;
            }
            let prev = bytes[j - 1];
            let next_is_digit = bytes.get(j + 1).is_some_and(|b| b.is_ascii_digit());
            if !prev.is_ascii_whitespace() && !next_is_digit && j > open + 1 {
                return Some((j, line[open + 1..j].to_string()));
            }
        }
        j += 1;
    }
    None
}

// ---------- Span expansion (inline math + bare autolinks) ----------

fn push_text_span(spans: &mut Vec<MdSpan>, text: &str, style: Style) {
    if text.is_empty() {
        return;
    }
    if let Some(MdSpan::Text { text: prev, style: ps }) = spans.last_mut() {
        if *ps == style {
            prev.push_str(text);
            return;
        }
    }
    spans.push(MdSpan::Text { text: text.to_string(), style });
}

fn push_link_span(spans: &mut Vec<MdSpan>, text: &str, url: &str, style: Style) {
    if text.is_empty() {
        return;
    }
    if let Some(MdSpan::Link { text: pt, url: pu, style: ps }) = spans.last_mut() {
        if pu == url && *ps == style {
            pt.push_str(text);
            return;
        }
    }
    spans.push(MdSpan::Link { text: text.to_string(), url: url.to_string(), style });
}

fn expand_raw_text(raw: &str, style: Style, link_url: Option<&str>, vault: &MathVault, out: &mut Vec<MdSpan>) {
    let mut rest = raw;
    while let Some(pos) = rest.find(vault.s_open) {
        let before = &rest[..pos];
        emit_plain_or_autolink(before, style, link_url, out);
        let after_open = &rest[pos + vault.s_open.len_utf8()..];
        if let Some(end) = after_open.find(vault.s_close) {
            let tag = &after_open[..end];
            if let Some(id_str) = tag.strip_prefix('I') {
                if let Ok(id) = id_str.parse::<usize>() {
                    if let Some(tex) = vault.inlines.get(id) {
                        out.push(MdSpan::InlineMath { tex: tex.clone() });
                    }
                }
            } else {
                emit_plain_or_autolink(&rest[pos..pos + vault.s_open.len_utf8() + end + vault.s_close.len_utf8()], style, link_url, out);
            }
            rest = &after_open[end + vault.s_close.len_utf8()..];
        } else {
            emit_plain_or_autolink(&rest[pos..], style, link_url, out);
            return;
        }
    }
    emit_plain_or_autolink(rest, style, link_url, out);
}

fn emit_plain_or_autolink(text: &str, style: Style, link_url: Option<&str>, out: &mut Vec<MdSpan>) {
    if text.is_empty() {
        return;
    }
    if let Some(url) = link_url {
        push_link_span(out, text, url, style);
        return;
    }
    let mut cursor = 0;
    while cursor < text.len() {
        if let Some((start, end)) = find_next_bare_url(text, cursor) {
            push_text_span(out, &text[cursor..start], style);
            let url = &text[start..end];
            push_link_span(out, url, url, style);
            cursor = end;
        } else {
            push_text_span(out, &text[cursor..], style);
            break;
        }
    }
}

fn find_next_bare_url(text: &str, from: usize) -> Option<(usize, usize)> {
    let mut i = from;
    while i < text.len() {
        let slice = &text[i..];
        let scheme_len = match_url_scheme_prefix(slice);
        let ok_boundary = i == 0 || text[..i].chars().next_back().is_some_and(is_url_boundary_before);
        if ok_boundary {
            if let Some(slen) = scheme_len {
                let raw_end = i + scan_url_body(slice);
                let end = trim_url_trailing_punct(&text[i..raw_end]) + i;
                let candidate = &text[i..end];
                let valid = if slen == 7 && candidate[..7].eq_ignore_ascii_case("mailto:") {
                    let body = &candidate[7..];
                    body.find('@').is_some_and(|at| at > 0 && at + 1 < body.len())
                } else {
                    candidate.len() > slen
                };
                if valid {
                    return Some((i, end));
                }
            }
        }
        i += slice.chars().next().map_or(1, char::len_utf8);
    }
    None
}

fn match_url_scheme_prefix(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.len() >= 8 && b[..8].eq_ignore_ascii_case(b"https://") {
        Some(8)
    } else if b.len() >= 7 && b[..7].eq_ignore_ascii_case(b"http://") {
        Some(7)
    } else if b.len() >= 7 && b[..7].eq_ignore_ascii_case(b"mailto:") {
        Some(7)
    } else {
        None
    }
}

fn is_url_boundary_before(c: char) -> bool {
    c.is_whitespace() || matches!(c, '(' | '[' | '<' | '"' | '\'' | '«' | ',' | ';' | ':')
}

fn scan_url_body(s: &str) -> usize {
    let mut end = 0;
    for ch in s.chars() {
        if ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>' | '"' | '\'') {
            break;
        }
        end += ch.len_utf8();
    }
    end
}

fn trim_url_trailing_punct(url: &str) -> usize {
    let mut end = url.len();
    while end > 0 {
        let last = url[..end].chars().next_back().unwrap();
        let strip = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '»' => true,
            ')' => count_char(&url[..end], ')') > count_char(&url[..end], '('),
            ']' => count_char(&url[..end], ']') > count_char(&url[..end], '['),
            '}' => count_char(&url[..end], '}') > count_char(&url[..end], '{'),
            _ => false,
        };
        if strip {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn count_char(s: &str, needle: char) -> usize {
    s.chars().filter(|&c| c == needle).count()
}

// ---------- Markdown AST builder ----------

struct ListCtx {
    next_num: Option<u64>,
}

struct PendingItem {
    depth: usize,
    ordered: Option<u64>,
    checked: Option<bool>,
    checkbox_idx: Option<usize>,
    spans: Vec<MdSpan>,
    flushed: bool,
}

struct TableBuilder {
    align: Vec<Align>,
    header: Vec<Cell>,
    rows: Vec<Vec<Cell>>,
    cur_row: Vec<Cell>,
    in_head: bool,
}

struct DocBuilder<'a> {
    vault: &'a MathVault,
    containers: Vec<Vec<MdBlock>>,
    lists: Vec<ListCtx>,
    item_stack: Vec<PendingItem>,
    table: Option<TableBuilder>,
    in_cell: bool,
    cell_spans: Vec<MdSpan>,
    heading_level: Option<u8>,
    para_spans: Vec<MdSpan>,
    in_para: bool,
    code_block: Option<(String, String)>,
    bold: usize,
    italic: usize,
    strike: usize,
    link_url: Option<String>,
    pending_text: String,
    next_checkbox: usize,
}

impl<'a> DocBuilder<'a> {
    fn new(vault: &'a MathVault) -> Self {
        Self {
            vault,
            containers: vec![Vec::new()],
            lists: Vec::new(),
            item_stack: Vec::new(),
            table: None,
            in_cell: false,
            cell_spans: Vec::new(),
            heading_level: None,
            para_spans: Vec::new(),
            in_para: false,
            code_block: None,
            bold: 0,
            italic: 0,
            strike: 0,
            link_url: None,
            pending_text: String::new(),
            next_checkbox: 0,
        }
    }

    fn style(&self) -> Style {
        Style { bold: self.bold > 0, italic: self.italic > 0, strike: self.strike > 0, code: false }
    }

    fn active_spans(&mut self) -> Option<&mut Vec<MdSpan>> {
        if self.in_cell {
            Some(&mut self.cell_spans)
        } else if self.heading_level.is_some() || self.in_para {
            Some(&mut self.para_spans)
        } else if let Some(item) = self.item_stack.last_mut() {
            Some(&mut item.spans)
        } else {
            None
        }
    }

    fn flush_text(&mut self) {
        if self.pending_text.is_empty() {
            return;
        }
        let raw = std::mem::take(&mut self.pending_text);
        let style = self.style();
        let link = self.link_url.clone();
        let vault = self.vault;
        if let Some(target) = self.active_spans() {
            expand_raw_text(&raw, style, link.as_deref(), vault, target);
        }
    }

    fn push_block(&mut self, block: MdBlock) {
        if let Some(top) = self.containers.last_mut() {
            top.push(block);
        }
    }

    fn flush_current_item_if_open(&mut self) {
        self.flush_text();
        if let Some(item) = self.item_stack.last_mut() {
            if !item.flushed && (!item.spans.is_empty() || item.checked.is_some()) {
                item.flushed = true;
                let block = MdBlock::ListItem {
                    depth: item.depth,
                    ordered: item.ordered,
                    checked: item.checked,
                    checkbox_idx: item.checkbox_idx,
                    spans: std::mem::take(&mut item.spans),
                };
                self.push_block(block);
            }
        }
    }

    fn feed(&mut self, ev: Event<'_>) {
        match ev {
            Event::Start(tag) => self.on_start(tag),
            Event::End(tag) => self.on_end(tag),
            Event::Text(s) => {
                if let Some((_, ref mut code)) = self.code_block {
                    code.push_str(&s);
                } else {
                    self.pending_text.push_str(&s);
                }
            }
            Event::Code(s) => {
                self.flush_text();
                let mut st = self.style();
                st.code = true;
                let link = self.link_url.clone();
                if let Some(target) = self.active_spans() {
                    if let Some(url) = link {
                        push_link_span(target, &s, &url, st);
                    } else {
                        push_text_span(target, &s, st);
                    }
                }
            }
            Event::SoftBreak => {
                if self.code_block.is_none() {
                    self.pending_text.push(' ');
                }
            }
            Event::HardBreak => {
                if self.code_block.is_none() {
                    self.pending_text.push('\n');
                }
            }
            Event::Rule => {
                self.flush_text();
                self.push_block(MdBlock::HorizontalRule);
            }
            Event::TaskListMarker(checked) => {
                if let Some(item) = self.item_stack.last_mut() {
                    item.checked = Some(checked);
                    item.checkbox_idx = Some(self.next_checkbox);
                    self.next_checkbox += 1;
                }
            }
            _ => {}
        }
    }

    fn start_list_item(&mut self) {
        let depth = self.lists.len().saturating_sub(1);
        let ordered = self.lists.last_mut().and_then(|l| {
            let cur = l.next_num;
            if let Some(ref mut n) = l.next_num {
                *n += 1;
            }
            cur
        });
        self.item_stack.push(PendingItem {
            depth,
            ordered,
            checked: None,
            checkbox_idx: None,
            spans: Vec::new(),
            flushed: false,
        });
    }

    fn on_start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => {
                if self.item_stack.is_empty() {
                    self.in_para = true;
                    self.para_spans.clear();
                } else if self.item_stack.last().is_some_and(|i| !i.spans.is_empty()) || !self.pending_text.is_empty() {
                    self.pending_text.push(' ');
                }
            }
            Tag::Heading { level, .. } => {
                self.heading_level = Some(heading_num(level));
                self.para_spans.clear();
            }
            Tag::BlockQuote(_) => {
                self.flush_current_item_if_open();
                self.containers.push(Vec::new());
            }
            Tag::CodeBlock(kind) => {
                self.flush_current_item_if_open();
                let lang = match kind {
                    CodeBlockKind::Fenced(l) => l.split_whitespace().next().unwrap_or("").to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code_block = Some((lang, String::new()));
            }
            Tag::List(first) => {
                self.flush_current_item_if_open();
                self.lists.push(ListCtx { next_num: first });
            }
            Tag::Item => self.start_list_item(),
            Tag::Table(aligns) => {
                self.flush_current_item_if_open();
                let align = aligns.into_iter().map(map_align).collect();
                self.table = Some(TableBuilder { align, header: Vec::new(), rows: Vec::new(), cur_row: Vec::new(), in_head: false });
            }
            Tag::TableHead => if let Some(t) = self.table.as_mut() { t.in_head = true; t.cur_row.clear(); },
            Tag::TableRow => if let Some(t) = self.table.as_mut() { t.cur_row.clear(); },
            Tag::TableCell => { self.in_cell = true; self.cell_spans.clear(); }
            Tag::Strong => { self.flush_text(); self.bold += 1; }
            Tag::Emphasis => { self.flush_text(); self.italic += 1; }
            Tag::Strikethrough => { self.flush_text(); self.strike += 1; }
            Tag::Link { dest_url, .. } => { self.flush_text(); self.link_url = Some(dest_url.to_string()); }
            _ => {}
        }
    }

    fn end_table(&mut self) {
        if let Some(t) = self.table.take() {
            let cols = t.align.len().max(t.header.len());
            let mut align = t.align;
            align.resize(cols, Align::None);
            let header = normalize_row(t.header, cols);
            let rows = t.rows.into_iter().map(|r| normalize_row(r, cols)).collect();
            self.push_block(MdBlock::Table { align, header, rows });
        }
    }

    fn on_end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                self.flush_text();
                if self.in_para {
                    self.in_para = false;
                    let spans = std::mem::take(&mut self.para_spans);
                    self.emit_paragraph_or_math(spans);
                }
            }
            TagEnd::Heading(_) => {
                self.flush_text();
                if let Some(level) = self.heading_level.take() {
                    let spans = std::mem::take(&mut self.para_spans);
                    self.push_block(MdBlock::Heading { level, spans });
                }
            }
            TagEnd::BlockQuote(_) => {
                self.flush_text();
                if self.containers.len() > 1 {
                    let blocks = self.containers.pop().unwrap();
                    self.push_block(MdBlock::Blockquote { blocks });
                }
            }
            TagEnd::CodeBlock => if let Some((lang, code)) = self.code_block.take() {
                self.push_block(MdBlock::CodeBlock { lang, code });
            },
            TagEnd::List(_) => { self.lists.pop(); }
            TagEnd::Item => { self.flush_current_item_if_open(); self.item_stack.pop(); }
            TagEnd::TableCell => {
                self.flush_text();
                self.in_cell = false;
                let cell = std::mem::take(&mut self.cell_spans);
                if let Some(t) = self.table.as_mut() { t.cur_row.push(cell); }
            }
            TagEnd::TableHead => if let Some(t) = self.table.as_mut() {
                t.header = normalize_row(std::mem::take(&mut t.cur_row), t.align.len());
                t.in_head = false;
            },
            TagEnd::TableRow => if let Some(t) = self.table.as_mut() {
                let row = normalize_row(std::mem::take(&mut t.cur_row), t.align.len());
                t.rows.push(row);
            },
            TagEnd::Table => self.end_table(),
            TagEnd::Strong => { self.flush_text(); self.bold = self.bold.saturating_sub(1); }
            TagEnd::Emphasis => { self.flush_text(); self.italic = self.italic.saturating_sub(1); }
            TagEnd::Strikethrough => { self.flush_text(); self.strike = self.strike.saturating_sub(1); }
            TagEnd::Link => { self.flush_text(); self.link_url = None; }
            _ => {}
        }
    }

    fn emit_paragraph_or_math(&mut self, spans: Vec<MdSpan>) {
        if spans.is_empty() {
            return;
        }
        if spans.len() == 1 {
            if let MdSpan::Text { ref text, .. } = spans[0] {
                if let Some(tex) = self.extract_block_math_marker(text.trim()) {
                    self.push_block(MdBlock::MathBlock { tex });
                    return;
                }
            }
        }
        let mut cur: Vec<MdSpan> = Vec::new();
        for sp in spans {
            if let MdSpan::Text { ref text, style } = sp {
                if text.contains(self.vault.s_open) {
                    self.split_span_block_math(text, style, &mut cur);
                    continue;
                }
            }
            cur.push(sp);
        }
        if !cur.is_empty() {
            self.push_block(MdBlock::Paragraph { spans: cur });
        }
    }

    fn split_span_block_math(&mut self, text: &str, style: Style, cur: &mut Vec<MdSpan>) {
        let mut rest = text;
        while let Some(pos) = rest.find(self.vault.s_open) {
            let before = &rest[..pos];
            if !before.trim().is_empty() {
                push_text_span(cur, before, style);
            }
            let after_open = &rest[pos + self.vault.s_open.len_utf8()..];
            if let Some(end) = after_open.find(self.vault.s_close) {
                let whole = &rest[pos..pos + self.vault.s_open.len_utf8() + end + self.vault.s_close.len_utf8()];
                if let Some(tex) = self.extract_block_math_marker(whole) {
                    if !cur.is_empty() {
                        let p = std::mem::take(cur);
                        self.push_block(MdBlock::Paragraph { spans: p });
                    }
                    self.push_block(MdBlock::MathBlock { tex });
                } else {
                    push_text_span(cur, whole, style);
                }
                rest = &after_open[end + self.vault.s_close.len_utf8()..];
            } else {
                push_text_span(cur, &rest[pos..], style);
                return;
            }
        }
        if !rest.trim().is_empty() {
            push_text_span(cur, rest, style);
        }
    }

    fn extract_block_math_marker(&self, s: &str) -> Option<String> {
        let inner = s.strip_prefix(self.vault.s_open)?.strip_suffix(self.vault.s_close)?;
        let id = inner.strip_prefix('B')?.parse::<usize>().ok()?;
        self.vault.blocks.get(id).cloned()
    }
}

fn heading_num(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn map_align(a: Alignment) -> Align {
    match a {
        Alignment::None => Align::None,
        Alignment::Left => Align::Left,
        Alignment::Center => Align::Center,
        Alignment::Right => Align::Right,
    }
}

fn normalize_row(mut row: Vec<Cell>, cols: usize) -> Vec<Cell> {
    row.truncate(cols);
    while row.len() < cols {
        row.push(Vec::new());
    }
    row
}

pub fn parse_markdown(input: &str) -> MdDocument {
    if input.trim().is_empty() {
        return MdDocument::default();
    }
    let (pre, vault) = preprocess_math(input);
    let mut builder = DocBuilder::new(&vault);
    for ev in Parser::new_ext(&pre, cmark_options()) {
        builder.feed(ev);
    }
    builder.flush_text();
    MdDocument { blocks: builder.containers.into_iter().next().unwrap_or_default() }
}

// ---------- Checkbox toggle (byte-exact) ----------

/// Flips the checkbox_idx-th task box `[ ]` <-> `[x]` (`[X]` -> `[ ]`); code blocks skipped; rest byte-exact.
/// Out of range -> input unchanged.
pub fn toggle_checkbox(input: &str, checkbox_idx: usize) -> String {
    let mut seen = 0usize;
    for (ev, range) in Parser::new_ext(input, cmark_options()).into_offset_iter() {
        if let Event::TaskListMarker(_) = ev {
            if seen == checkbox_idx {
                if let Some(rel) = input[range.clone()].find('[') {
                    let ch_pos = range.start + rel + 1;
                    let bytes = input.as_bytes();
                    if ch_pos + 1 < bytes.len() && bytes[ch_pos + 1] == b']' {
                        let replacement = match bytes[ch_pos] {
                            b' ' => b'x',
                            b'x' | b'X' => b' ',
                            _ => return input.to_string(),
                        };
                        let mut out = input.as_bytes().to_vec();
                        out[ch_pos] = replacement;
                        return String::from_utf8(out).unwrap_or_else(|_| input.to_string());
                    }
                }
                return input.to_string();
            }
            seen += 1;
        }
    }
    input.to_string()
}

// ---------- URL safety ----------

/// true only for http://, https://, mailto: (case-insensitive, no control chars).
pub fn is_safe_url(url: &str) -> bool {
    if url.is_empty() || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let b = url.as_bytes();
    if b.len() > 8 && b[..8].eq_ignore_ascii_case(b"https://") {
        true
    } else if b.len() > 7 && b[..7].eq_ignore_ascii_case(b"http://") {
        true
    } else {
        b.len() > 7 && b[..7].eq_ignore_ascii_case(b"mailto:")
    }
}

// ---------- Toolbar formatting ----------

fn clamp_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn wrap_toggle(text: &str, start: usize, end: usize, marker: &str) -> (String, usize, usize) {
    let m = marker.len();
    let before = &text[..start];
    let sel = &text[start..end];
    let after = &text[end..];
    let outer_match = before.ends_with(marker)
        && after.starts_with(marker)
        && !(marker == "*" && before.ends_with("**") && !before.ends_with("***") && after.starts_with("**") && !after.starts_with("***"));
    if outer_match {
        let new_text = format!("{}{}{}", &before[..before.len() - m], sel, &after[m..]);
        return (new_text, start - m, end - m);
    }
    if sel.len() >= 2 * m && sel.starts_with(marker) && sel.ends_with(marker) {
        let inner = &sel[m..sel.len() - m];
        let new_text = format!("{before}{inner}{after}");
        return (new_text, start, start + inner.len());
    }
    let new_text = format!("{before}{marker}{sel}{marker}{after}");
    (new_text, start + m, end + m)
}

fn apply_line_prefix(text: &str, start: usize, end: usize, op: FormatOp) -> (String, usize, usize) {
    let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let line_rest = &text[line_start..];
    let (remove, insert): (usize, &str) = match op {
        FormatOp::Heading => {
            if line_rest.starts_with("### ") {
                (4, "")
            } else if line_rest.starts_with("## ") {
                (3, "### ")
            } else if line_rest.starts_with("# ") {
                (2, "## ")
            } else {
                (0, "# ")
            }
        }
        FormatOp::BulletList => {
            if line_rest.starts_with("- ") { (2, "") } else { (0, "- ") }
        }
        FormatOp::Checkbox => {
            if line_rest.starts_with("- [ ] ") || line_rest.starts_with("- [x] ") || line_rest.starts_with("- [X] ") {
                (6, "")
            } else {
                (0, "- [ ] ")
            }
        }
        _ => (0, ""),
    };
    let mut out = String::with_capacity(text.len() + insert.len());
    out.push_str(&text[..line_start]);
    out.push_str(insert);
    out.push_str(&text[line_start + remove..]);
    let shift = |pos: usize| -> usize {
        if pos <= line_start {
            pos
        } else {
            let shifted = (pos as isize - remove as isize + insert.len() as isize).max(line_start as isize) as usize;
            clamp_boundary(&out, shifted)
        }
    };
    let ns = shift(start);
    let ne = shift(end).max(ns);
    (out, ns, ne)
}

/// 2x2 GFM table inserted by the toolbar. Trailing blank line ends the table, so text typed right after it is a new paragraph.
const TABLE_SNIPPET: &str = "| Col 1 | Col 2 |\n| --- | --- |\n| A | B |\n| C | D |\n\n";

/// Applies toolbar op to text with selection [sel_start, sel_end) (byte offsets) -> (new text, new sel_start, new sel_end).
pub fn apply_format(text: &str, sel_start: usize, sel_end: usize, op: FormatOp) -> (String, usize, usize) {
    let a = clamp_boundary(text, sel_start);
    let b = clamp_boundary(text, sel_end);
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    let before = &text[..start];
    let sel = &text[start..end];
    let after = &text[end..];

    match op {
        FormatOp::Bold => wrap_toggle(text, start, end, "**"),
        FormatOp::Italic => wrap_toggle(text, start, end, "*"),
        FormatOp::Strike => wrap_toggle(text, start, end, "~~"),
        FormatOp::Heading | FormatOp::BulletList | FormatOp::Checkbox => apply_line_prefix(text, start, end, op),
        FormatOp::Code => {
            if sel.contains('\n') {
                let open = "```\n";
                let close = "\n```";
                let new_text = format!("{before}{open}{sel}{close}{after}");
                (new_text, start + open.len(), end + open.len())
            } else {
                wrap_toggle(text, start, end, "`")
            }
        }
        FormatOp::Link => {
            let label = if sel.is_empty() { "link" } else { sel };
            let inserted = format!("[{label}](https://)");
            let url_end = start + 1 + label.len() + 2 + "https://".len();
            (format!("{before}{inserted}{after}"), url_end, url_end)
        }
        FormatOp::Table => {
            let upto = &text[..end];
            let lead = if upto.is_empty() || upto.ends_with("\n\n") {
                ""
            } else if upto.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            let pos = end + lead.len() + TABLE_SNIPPET.len();
            (format!("{upto}{lead}{TABLE_SNIPPET}{after}"), pos, pos)
        }
        FormatOp::Formula => {
            if sel.contains('\n') {
                let lead = if before.is_empty() || before.ends_with('\n') { "" } else { "\n" };
                let trail = if after.is_empty() || after.starts_with('\n') { "" } else { "\n" };
                let open = format!("{lead}$$\n");
                let close = format!("\n$${trail}");
                let new_text = format!("{before}{open}{sel}{close}{after}");
                (new_text, start + open.len(), end + open.len())
            } else {
                wrap_toggle(text, start, end, "$")
            }
        }
    }
}

/// Text that replaces `selected` in the Slint TextEdit for `op`.
pub fn format_snippet_for_selection(selected: &str, op: FormatOp) -> String {
    match op {
        FormatOp::Bold => format!("**{selected}**"),
        FormatOp::Italic => format!("*{selected}*"),
        FormatOp::Strike => format!("~~{selected}~~"),
        FormatOp::Heading => if selected.is_empty() { "# ".into() } else { format!("# {selected}") },
        FormatOp::BulletList => if selected.is_empty() { "- ".into() } else { format!("- {selected}") },
        FormatOp::Checkbox => if selected.is_empty() { "- [ ] ".into() } else { format!("- [ ] {selected}") },
        FormatOp::Code => {
            if selected.contains('\n') { format!("```\n{selected}\n```") } else { format!("`{selected}`") }
        }
        FormatOp::Link => {
            let label = if selected.is_empty() { "link" } else { selected };
            format!("[{label}](https://)")
        }
        FormatOp::Table => {
            if selected.is_empty() {
                return TABLE_SNIPPET.into();
            }
            let lead = if selected.ends_with("\n\n") {
                ""
            } else if selected.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            format!("{selected}{lead}{TABLE_SNIPPET}")
        }
        FormatOp::Formula => {
            if selected.contains('\n') {
                format!("$$\n{selected}\n$$")
            } else if selected.is_empty() {
                "$$".into()
            } else {
                format!("${selected}$")
            }
        }
    }
}

// ---------- Preview title ----------

fn strip_line_block_markers(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if let Some(r) = s.strip_prefix('>') {
            s = r;
            continue;
        }
        if s.starts_with('#') {
            let hashes = s.bytes().take_while(|&b| b == b'#').count();
            if hashes <= 6 && s.as_bytes().get(hashes).is_none_or(|&b| b == b' ' || b == b'\t') {
                s = &s[hashes..];
                continue;
            }
        }
        if let Some(r) = strip_list_marker(s) {
            s = r;
            continue;
        }
        break;
    }
    s.trim()
}

fn strip_list_marker(s: &str) -> Option<&str> {
    for p in ["- [ ] ", "- [x] ", "- [X] ", "* [ ] ", "* [x] ", "* [X] ", "+ [ ] ", "+ [x] ", "+ [X] "] {
        if let Some(r) = s.strip_prefix(p) {
            return Some(r);
        }
    }
    for p in ["- ", "* ", "+ "] {
        if let Some(r) = s.strip_prefix(p) {
            return Some(r);
        }
    }
    let digits = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &s[digits..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some(r);
        }
    }
    None
}

fn strip_inline_markers(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while !rest.is_empty() {
        if rest.starts_with('[') {
            if let Some(mid) = rest.find("](") {
                if let Some(end) = rest[mid + 2..].find(')') {
                    out.push_str(&strip_inline_markers(&rest[1..mid]));
                    rest = &rest[mid + 2 + end + 1..];
                    continue;
                }
            }
        }
        let ch = rest.chars().next().unwrap();
        if !matches!(ch, '*' | '_' | '~' | '`' | '$') {
            out.push(ch);
        }
        rest = &rest[ch.len_utf8()..];
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// First non-empty line without Markdown markers; fallback "Заметка" / "Note".
pub fn note_preview_title(md: &str, en: bool) -> String {
    for line in md.lines() {
        let stripped = strip_line_block_markers(line);
        if stripped.is_empty() || stripped.starts_with("```") || stripped == "$$" || stripped == "---" {
            continue;
        }
        let cleaned = strip_inline_markers(stripped);
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    if en { "Note".into() } else { "Заметка".into() }
}
