// Кратко: формулы TeX для заметок v1.2 — разбор в дерево и рисование в картинку RGBA (GDI alpha-mask + векторы).
// Contract: .pipeline/SPEC.md Block D (math.rs). Tests: markdown_math_tests.rs.
// Never panics on broken TeX (unclosed groups, lone '\', unknown commands).
#![allow(dead_code)]

#[path = "gdi_text.rs"]
pub(crate) mod gdi_text;

use gdi_text::{measure_math_glyph, Canvas, FontFamily, FontSpec};

const MAX_PARSE_DEPTH: usize = 64;
const INK_DARK_THEME: [u8; 4] = [240, 242, 248, 255];
const INK_LIGHT_THEME: [u8; 4] = [28, 30, 36, 255];

/// TeX AST.
#[derive(Debug, Clone, PartialEq)]
pub enum MathNode {
    /// sequence / {group}
    Row(Vec<MathNode>),
    /// variable, operator or command symbol as display text: "x", "+", "α", "∞", "≤", "→" ...
    Sym(String),
    /// number literal "42", "3.14"
    Num(String),
    /// \text{...}
    Text(String),
    /// \frac{num}{den}
    Frac(Box<MathNode>, Box<MathNode>),
    /// \sqrt{body}, \sqrt[index]{body}
    Sqrt { index: Option<Box<MathNode>>, body: Box<MathNode> },
    /// base_sub^sup
    Scripts { base: Box<MathNode>, sub: Option<Box<MathNode>>, sup: Option<Box<MathNode>> },
    /// big operator with limits: op = "∑", "∏", "∫", "lim"
    BigOp { op: String, sub: Option<Box<MathNode>>, sup: Option<Box<MathNode>> },
    /// upright function name: "sin", "cos", "tan", "log", "ln"
    Func(String),
    /// \left( ... \right): open / close = "(", ")", "[", "]", ...
    Fenced { open: String, close: String, body: Box<MathNode> },
    /// pmatrix: "(" ")"; bmatrix: "[" "]". rows[r][c]
    Matrix { open: String, close: String, rows: Vec<Vec<MathNode>> },
    /// accent = "hat" | "bar" | "vec"
    Accent { accent: String, body: Box<MathNode> },
}

/// Rendered formula: straight (not premultiplied) RGBA, row-major, width * height * 4 bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct MathImage {
    pub width: u32,
    pub height: u32,
    /// text baseline, px from the top (0..=height)
    pub baseline: u32,
    pub rgba: Vec<u8>,
}

// ---------- TeX Recursive-Descent Parser ----------

#[derive(Clone, Copy, PartialEq, Eq)]
enum StopAt {
    Eof,
    Brace,
    Bracket,
    Right,
    MatrixCell,
}

struct TexParser {
    chars: Vec<char>,
    pos: usize,
    depth: usize,
}

impl TexParser {
    fn new(input: &str) -> Self {
        Self { chars: input.chars().collect(), pos: 0, depth: 0 }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied()?;
        self.pos += 1;
        Some(ch)
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(|c| c.is_whitespace() || c == '\0') {
            self.pos += 1;
        }
    }

    fn peek_cmd(&self) -> Option<String> {
        if self.chars.get(self.pos) != Some(&'\\') {
            return None;
        }
        let mut j = self.pos + 1;
        let first = *self.chars.get(j)?;
        if first.is_ascii_alphabetic() {
            while self.chars.get(j).is_some_and(char::is_ascii_alphabetic) {
                j += 1;
            }
            Some(self.chars[self.pos + 1..j].iter().collect())
        } else {
            Some(first.to_string())
        }
    }

    fn parse_seq(&mut self, stop: StopAt) -> MathNode {
        if self.depth >= MAX_PARSE_DEPTH {
            return MathNode::Row(Vec::new());
        }
        self.depth += 1;
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            let Some(ch) = self.peek() else { break };
            if self.at_stop(ch, stop) {
                break;
            }
            if ch == '}' {
                self.pos += 1;
                continue;
            }
            let before = self.pos;
            if let Some(node) = self.parse_scripted_atom() {
                items.push(node);
            } else if self.pos == before {
                self.pos += 1;
            }
        }
        self.depth -= 1;
        if items.len() == 1 { items.pop().unwrap() } else { MathNode::Row(items) }
    }

    fn at_stop(&self, ch: char, stop: StopAt) -> bool {
        match stop {
            StopAt::Eof => false,
            StopAt::Brace => ch == '}',
            StopAt::Bracket => ch == ']',
            StopAt::Right => self.peek_cmd().as_deref() == Some("right"),
            StopAt::MatrixCell => {
                ch == '&' || matches!(self.peek_cmd().as_deref(), Some("\\") | Some("end"))
            }
        }
    }

    fn parse_scripted_atom(&mut self) -> Option<MathNode> {
        self.skip_ws();
        let ch = self.peek()?;
        if ch == '_' || ch == '^' {
            let (sub, sup) = self.parse_scripts();
            return Some(MathNode::Scripts { base: Box::new(MathNode::Row(Vec::new())), sub, sup });
        }
        let base = self.parse_atom()?;
        if matches!(base, MathNode::BigOp { .. }) {
            return Some(base);
        }
        let (sub, sup) = self.parse_scripts();
        if sub.is_some() || sup.is_some() {
            Some(MathNode::Scripts { base: Box::new(base), sub, sup })
        } else {
            Some(base)
        }
    }

    fn parse_scripts(&mut self) -> (Option<Box<MathNode>>, Option<Box<MathNode>>) {
        let mut sub = None;
        let mut sup = None;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('_') => {
                    self.pos += 1;
                    let arg = self.parse_atom().unwrap_or_else(|| MathNode::Row(Vec::new()));
                    sub = Some(Box::new(arg));
                }
                Some('^') => {
                    self.pos += 1;
                    let arg = self.parse_atom().unwrap_or_else(|| MathNode::Row(Vec::new()));
                    sup = Some(Box::new(arg));
                }
                _ => break,
            }
        }
        (sub, sup)
    }

    fn parse_atom(&mut self) -> Option<MathNode> {
        self.skip_ws();
        let ch = self.peek()?;
        if ch == '{' {
            self.pos += 1;
            let inner = self.parse_seq(StopAt::Brace);
            if self.peek() == Some('}') {
                self.pos += 1;
            }
            return Some(inner);
        }
        if ch == '}' {
            return None;
        }
        if ch == '\\' {
            return Some(self.parse_command());
        }
        if ch.is_ascii_digit() {
            return Some(self.parse_number());
        }
        self.pos += 1;
        Some(MathNode::Sym(ch.to_string()))
    }

    fn parse_number(&mut self) -> MathNode {
        let mut s = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                s.push(c);
                self.pos += 1;
            } else if c == '.' && !s.contains('.') && self.chars.get(self.pos + 1).is_some_and(char::is_ascii_digit) {
                s.push(c);
                self.pos += 1;
            } else {
                break;
            }
        }
        MathNode::Num(s)
    }

    fn read_cmd_name(&mut self) -> String {
        self.pos += 1; // skip '\'
        let Some(first) = self.peek() else { return String::new() };
        if first.is_ascii_alphabetic() {
            let mut name = String::new();
            while let Some(c) = self.peek() {
                if c.is_ascii_alphabetic() {
                    name.push(c);
                    self.pos += 1;
                } else {
                    break;
                }
            }
            name
        } else {
            self.pos += 1;
            first.to_string()
        }
    }

    fn parse_command(&mut self) -> MathNode {
        let cmd = self.read_cmd_name();
        match cmd.as_str() {
            "" => MathNode::Row(Vec::new()),
            "frac" | "dfrac" | "tfrac" => {
                let a = self.parse_atom().unwrap_or_else(|| MathNode::Row(Vec::new()));
                let b = self.parse_atom().unwrap_or_else(|| MathNode::Row(Vec::new()));
                MathNode::Frac(Box::new(a), Box::new(b))
            }
            "sqrt" => self.parse_sqrt(),
            "text" | "mathrm" | "textrm" => MathNode::Text(self.read_raw_braced()),
            "hat" | "bar" | "vec" | "tilde" | "overline" => {
                let body = self.parse_atom().unwrap_or_else(|| MathNode::Row(Vec::new()));
                MathNode::Accent { accent: cmd, body: Box::new(body) }
            }
            "left" => self.parse_fenced(),
            "right" => {
                let delim = self.read_delim();
                if delim.is_empty() { MathNode::Row(Vec::new()) } else { MathNode::Sym(delim) }
            }
            "begin" => self.parse_begin_env(),
            "end" => {
                let _ = self.read_raw_braced();
                MathNode::Row(Vec::new())
            }
            "sum" => self.parse_bigop("∑"),
            "prod" => self.parse_bigop("∏"),
            "int" | "oint" => self.parse_bigop("∫"),
            "lim" => self.parse_bigop("lim"),
            _ if is_func_cmd(&cmd) => MathNode::Func(cmd),
            _ => {
                if let Some(sym) = lookup_symbol(&cmd) {
                    MathNode::Sym(sym.to_string())
                } else {
                    MathNode::Sym(cmd)
                }
            }
        }
    }

    fn parse_sqrt(&mut self) -> MathNode {
        self.skip_ws();
        let index = if self.peek() == Some('[') {
            self.pos += 1;
            let idx = self.parse_seq(StopAt::Bracket);
            if self.peek() == Some(']') {
                self.pos += 1;
            }
            Some(Box::new(idx))
        } else {
            None
        };
        let body = self.parse_atom().unwrap_or_else(|| MathNode::Row(Vec::new()));
        MathNode::Sqrt { index, body: Box::new(body) }
    }

    fn parse_bigop(&mut self, op: &str) -> MathNode {
        let (sub, sup) = self.parse_scripts();
        MathNode::BigOp { op: op.to_string(), sub, sup }
    }

    fn read_delim(&mut self) -> String {
        self.skip_ws();
        let Some(ch) = self.peek() else { return String::new() };
        if ch == '.' {
            self.pos += 1;
            return String::new();
        }
        if ch == '\\' {
            let cmd = self.read_cmd_name();
            return match cmd.as_str() {
                "{" | "lbrace" => "{".into(),
                "}" | "rbrace" => "}".into(),
                "|" | "Vert" => "‖".into(),
                "langle" => "⟨".into(),
                "rangle" => "⟩".into(),
                _ => cmd,
            };
        }
        self.pos += 1;
        ch.to_string()
    }

    fn parse_fenced(&mut self) -> MathNode {
        let open = self.read_delim();
        let body = self.parse_seq(StopAt::Right);
        let close = if self.peek_cmd().as_deref() == Some("right") {
            let _ = self.read_cmd_name();
            self.read_delim()
        } else {
            String::new()
        };
        MathNode::Fenced { open, close, body: Box::new(body) }
    }

    fn read_raw_braced(&mut self) -> String {
        self.skip_ws();
        if self.peek() != Some('{') {
            return self.next().map_or_else(String::new, |c| c.to_string());
        }
        self.pos += 1;
        let mut depth = 1usize;
        let mut out = String::new();
        while let Some(ch) = self.next() {
            if ch == '{' {
                depth += 1;
                out.push(ch);
            } else if ch == '}' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                out.push(ch);
            } else {
                out.push(ch);
            }
        }
        out
    }

    fn parse_begin_env(&mut self) -> MathNode {
        let env = self.read_raw_braced();
        let (open, close) = match env.trim() {
            "pmatrix" => ("(", ")"),
            "bmatrix" => ("[", "]"),
            "vmatrix" => ("|", "|"),
            "Bmatrix" => ("{", "}"),
            "cases" => ("{", ""),
            _ => ("", ""),
        };
        let mut rows: Vec<Vec<MathNode>> = Vec::new();
        let mut cur_row: Vec<MathNode> = Vec::new();
        loop {
            let cell = self.parse_seq(StopAt::MatrixCell);
            cur_row.push(cell);
            self.skip_ws();
            if self.peek() == Some('&') {
                self.pos += 1;
                continue;
            }
            if self.peek_cmd().as_deref() == Some("\\") {
                let _ = self.read_cmd_name();
                rows.push(std::mem::take(&mut cur_row));
                continue;
            }
            if self.peek_cmd().as_deref() == Some("end") {
                let _ = self.read_cmd_name();
                let _ = self.read_raw_braced();
                break;
            }
            break;
        }
        if !cur_row.is_empty() {
            rows.push(cur_row);
        }
        MathNode::Matrix { open: open.into(), close: close.into(), rows }
    }
}

fn is_func_cmd(cmd: &str) -> bool {
    matches!(
        cmd,
        "sin" | "cos" | "tan" | "cot" | "sec" | "csc"
            | "arcsin" | "arccos" | "arctan" | "sinh" | "cosh" | "tanh"
            | "log" | "ln" | "exp" | "det" | "max" | "min" | "sup" | "inf" | "gcd"
    )
}

fn lookup_symbol(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        // Greek lowercase
        "alpha" => "α", "beta" => "β", "gamma" => "γ", "delta" => "δ",
        "epsilon" | "varepsilon" => "ε", "zeta" => "ζ", "eta" => "η",
        "theta" | "vartheta" => "θ", "iota" => "ι", "kappa" => "κ", "lambda" => "λ",
        "mu" => "μ", "nu" => "ν", "xi" => "ξ", "omicron" => "ο",
        "pi" | "varpi" => "π", "rho" | "varrho" => "ρ", "sigma" | "varsigma" => "σ",
        "tau" => "τ", "upsilon" => "υ", "phi" | "varphi" => "φ", "chi" => "χ",
        "psi" => "ψ", "omega" => "ω",
        // Greek uppercase
        "Alpha" => "Α", "Beta" => "Β", "Gamma" => "Γ", "Delta" => "Δ",
        "Epsilon" => "Ε", "Zeta" => "Ζ", "Eta" => "Η", "Theta" => "Θ",
        "Iota" => "Ι", "Kappa" => "Κ", "Lambda" => "Λ", "Mu" => "Μ",
        "Nu" => "Ν", "Xi" => "Ξ", "Omicron" => "Ο", "Pi" => "Π",
        "Rho" => "Ρ", "Sigma" => "Σ", "Tau" => "Τ", "Upsilon" => "Υ",
        "Phi" => "Φ", "Chi" => "Χ", "Psi" => "Ψ", "Omega" => "Ω",
        // Math operators & relations
        "infty" => "∞", "pm" => "±", "mp" => "∓", "times" => "×",
        "cdot" => "⋅", "div" => "÷", "le" | "leq" => "≤", "ge" | "geq" => "≥",
        "ne" | "neq" => "≠", "approx" => "≈", "equiv" => "≡", "sim" => "∼",
        "simeq" => "≃", "cong" => "≅", "propto" => "∝",
        "to" | "rightarrow" => "→", "leftarrow" => "←",
        "Rightarrow" => "⇒", "Leftarrow" => "⇐",
        "leftrightarrow" => "↔", "Leftrightarrow" => "⇔", "mapsto" => "↦",
        "in" => "∈", "notin" => "∉", "ni" => "∋",
        "subset" => "⊂", "supset" => "⊃", "subseteq" => "⊆", "supseteq" => "⊇",
        "cup" => "∪", "cap" => "∩", "emptyset" | "varnothing" => "∅",
        "forall" => "∀", "exists" => "∃", "neg" | "lnot" => "¬",
        "land" => "∧", "lor" => "∨", "partial" => "∂", "nabla" => "∇",
        "ldots" | "dots" => "…", "cdots" => "⋯", "circ" | "degree" => "∘",
        "angle" => "∠", "perp" => "⊥", "parallel" => "∥", "prime" => "′",
        "oplus" => "⊕", "otimes" => "⊗", "hbar" => "ℏ", "ell" => "ℓ",
        "{" => "{", "}" => "}", "%" => "%", "&" => "&", "#" => "#", "_" => "_",
        "," | ";" | ":" | " " => " ", "quad" => "  ", "qquad" => "    ",
        _ => return None,
    })
}

pub fn parse_tex(input: &str) -> MathNode {
    let mut p = TexParser::new(input);
    p.parse_seq(StopAt::Eof)
}

// ---------- TeX Box Layout & 2D Renderer ----------

enum LayoutKind {
    Empty,
    Glyph { text: String, spec: FontSpec, pad_l: f32 },
    Row(Vec<MathBox>),
    Frac { num: Box<MathBox>, den: Box<MathBox>, bar_y_rel: f32, bar_thick: f32, gap: f32, pad_x: f32 },
    Sqrt { index: Option<Box<MathBox>>, body: Box<MathBox>, hook_w: f32, bar_thick: f32, top_gap: f32 },
    Scripts {
        base: Box<MathBox>,
        sub: Option<(Box<MathBox>, f32)>,
        sup: Option<(Box<MathBox>, f32)>,
    },
    BigOp {
        op: Box<MathBox>,
        sub: Option<Box<MathBox>>,
        sup: Option<Box<MathBox>>,
        gap: f32,
    },
    Fenced { open: String, close: String, body: Box<MathBox>, delim_w: f32, thick: f32 },
    Matrix {
        open: String,
        close: String,
        rows: Vec<Vec<MathBox>>,
        col_ws: Vec<f32>,
        row_asc: Vec<f32>,
        row_desc: Vec<f32>,
        col_gap: f32,
        row_gap: f32,
        delim_w: f32,
        thick: f32,
    },
    Accent { accent: String, body: Box<MathBox>, accent_h: f32, thick: f32 },
}

struct MathBox {
    w: f32,
    ascent: f32,
    descent: f32,
    kind: LayoutKind,
}

impl MathBox {
    fn height(&self) -> f32 {
        self.ascent + self.descent
    }
}

fn is_spaced_op(s: &str) -> bool {
    matches!(
        s,
        "+" | "-" | "=" | "<" | ">" | "±" | "∓" | "×" | "⋅" | "÷"
            | "≤" | "≥" | "≠" | "≈" | "≡" | "→" | "←" | "⇒" | "⇐" | "↔" | "⇔"
            | "∈" | "∉" | "⊂" | "⊃" | "⊆" | "⊇" | "∪" | "∩"
    )
}

fn layout_node(node: &MathNode, px: f32) -> MathBox {
    let px = px.clamp(6.0, 240.0);
    match node {
        MathNode::Row(items) => layout_row(items, px),
        MathNode::Sym(s) => layout_sym(s, px),
        MathNode::Num(s) => layout_glyph(s, FontSpec::new(FontFamily::Math, px, false, false), 0.0, 0.0),
        MathNode::Text(s) => layout_glyph(s, FontSpec::new(FontFamily::Ui, px * 0.92, false, false), 0.0, 0.0),
        MathNode::Func(s) => layout_glyph(s, FontSpec::new(FontFamily::Math, px, false, false), 0.0, px * 0.14),
        MathNode::Frac(a, b) => layout_frac(a, b, px),
        MathNode::Sqrt { index, body } => layout_sqrt(index.as_deref(), body, px),
        MathNode::Scripts { base, sub, sup } => layout_scripts(base, sub.as_deref(), sup.as_deref(), px),
        MathNode::BigOp { op, sub, sup } => layout_bigop(op, sub.as_deref(), sup.as_deref(), px),
        MathNode::Fenced { open, close, body } => layout_fenced(open, close, body, px),
        MathNode::Matrix { open, close, rows } => layout_matrix(open, close, rows, px),
        MathNode::Accent { accent, body } => layout_accent(accent, body, px),
    }
}

fn layout_glyph(text: &str, spec: FontSpec, pad_l: f32, pad_r: f32) -> MathBox {
    let m = measure_math_glyph(text, spec);
    MathBox {
        w: (m.width + pad_l + pad_r).max(1.0),
        ascent: m.ascent,
        descent: m.descent,
        kind: LayoutKind::Glyph { text: text.to_string(), spec, pad_l },
    }
}

fn layout_sym(s: &str, px: f32) -> MathBox {
    if s.is_empty() {
        return MathBox { w: 0.0, ascent: px * 0.75, descent: px * 0.25, kind: LayoutKind::Empty };
    }
    let single_ascii_letter = s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic();
    let (family, italic) = if single_ascii_letter {
        (FontFamily::MathSerif, true)
    } else {
        (FontFamily::Math, false)
    };
    let pad = if is_spaced_op(s) { px * 0.16 } else { 0.0 };
    let extra_r = if italic { px * 0.06 } else { 0.0 };
    layout_glyph(s, FontSpec::new(family, px, false, italic), pad, pad + extra_r)
}

fn layout_row(items: &[MathNode], px: f32) -> MathBox {
    if items.is_empty() {
        let m = measure_math_glyph("x", FontSpec::new(FontFamily::Math, px, false, false));
        return MathBox { w: 0.0, ascent: m.ascent, descent: m.descent, kind: LayoutKind::Empty };
    }
    let boxes: Vec<MathBox> = items.iter().map(|n| layout_node(n, px)).collect();
    let w = boxes.iter().map(|b| b.w).sum();
    let ascent = boxes.iter().map(|b| b.ascent).fold(0.0f32, f32::max);
    let descent = boxes.iter().map(|b| b.descent).fold(0.0f32, f32::max);
    MathBox { w, ascent, descent, kind: LayoutKind::Row(boxes) }
}

fn layout_frac(num: &MathNode, den: &MathNode, px: f32) -> MathBox {
    let child_px = (px * 0.78).max(7.0);
    let nb = layout_node(num, child_px);
    let db = layout_node(den, child_px);
    let bar_thick = (px * 0.075).max(1.4);
    let gap = (px * 0.14).max(2.0);
    let pad_x = (px * 0.14).max(2.0);
    let inner_w = nb.w.max(db.w).max(px * 0.55);
    let axis = px * 0.28;
    let bar_y_rel = nb.height() + gap;
    let ascent = bar_y_rel + bar_thick * 0.5 + axis;
    let descent = (db.height() + gap + bar_thick * 0.5 - axis).max(db.height() * 0.45);
    MathBox {
        w: inner_w + 2.0 * pad_x,
        ascent,
        descent,
        kind: LayoutKind::Frac { num: Box::new(nb), den: Box::new(db), bar_y_rel, bar_thick, gap, pad_x },
    }
}

fn layout_sqrt(index: Option<&MathNode>, body: &MathNode, px: f32) -> MathBox {
    let bb = layout_node(body, px);
    let ib = index.map(|n| Box::new(layout_node(n, (px * 0.55).max(7.0))));
    let base_hook = (px * 0.52).max(8.0);
    let hook_w = ib.as_ref().map_or(base_hook, |i| base_hook.max(i.w + px * 0.25));
    let bar_thick = (px * 0.07).max(1.3);
    let top_gap = (px * 0.16).max(2.5);
    let pad_r = (px * 0.12).max(2.0);
    MathBox {
        w: hook_w + bb.w + pad_r,
        ascent: bb.ascent + top_gap + bar_thick,
        descent: bb.descent,
        kind: LayoutKind::Sqrt { index: ib, body: Box::new(bb), hook_w, bar_thick, top_gap },
    }
}

fn layout_scripts(base: &MathNode, sub: Option<&MathNode>, sup: Option<&MathNode>, px: f32) -> MathBox {
    let bb = layout_node(base, px);
    let script_px = (px * 0.66).max(7.0);
    let mut ascent = bb.ascent;
    let mut descent = bb.descent;
    let mut extra_w = 0.0f32;
    let sup_box = sup.map(|n| {
        let sb = layout_node(n, script_px);
        let shift = (bb.ascent * 0.48).max(px * 0.34);
        ascent = ascent.max(shift + sb.ascent);
        extra_w = extra_w.max(sb.w);
        (Box::new(sb), shift)
    });
    let sub_box = sub.map(|n| {
        let sb = layout_node(n, script_px);
        let shift = (bb.descent * 0.5 + px * 0.24).max(px * 0.22);
        descent = descent.max(shift + sb.descent);
        extra_w = extra_w.max(sb.w);
        (Box::new(sb), shift)
    });
    MathBox {
        w: bb.w + extra_w + (px * 0.04).max(1.0),
        ascent,
        descent,
        kind: LayoutKind::Scripts { base: Box::new(bb), sub: sub_box, sup: sup_box },
    }
}

fn layout_bigop(op: &str, sub: Option<&MathNode>, sup: Option<&MathNode>, px: f32) -> MathBox {
    let op_px = if op == "lim" { px } else { px * 1.45 };
    let ob = layout_glyph(op, FontSpec::new(FontFamily::Math, op_px, false, false), px * 0.08, px * 0.14);
    let lim_px = (px * 0.64).max(7.0);
    let sb = sub.map(|n| Box::new(layout_node(n, lim_px)));
    let pb = sup.map(|n| Box::new(layout_node(n, lim_px)));
    let gap = (px * 0.10).max(2.0);
    let w = ob.w.max(sb.as_ref().map_or(0.0, |b| b.w)).max(pb.as_ref().map_or(0.0, |b| b.w));
    let ascent = ob.ascent + pb.as_ref().map_or(0.0, |b| b.height() + gap);
    let descent = ob.descent + sb.as_ref().map_or(0.0, |b| b.height() + gap);
    MathBox { w, ascent, descent, kind: LayoutKind::BigOp { op: Box::new(ob), sub: sb, sup: pb, gap } }
}

fn layout_fenced(open: &str, close: &str, body: &MathNode, px: f32) -> MathBox {
    let bb = layout_node(body, px);
    let delim_w = (px * 0.38).max(6.0);
    let thick = (px * 0.07).max(1.3);
    let ow = if open.is_empty() { 0.0 } else { delim_w };
    let cw = if close.is_empty() { 0.0 } else { delim_w };
    MathBox {
        w: ow + bb.w + cw,
        ascent: bb.ascent + px * 0.06,
        descent: bb.descent + px * 0.06,
        kind: LayoutKind::Fenced { open: open.into(), close: close.into(), body: Box::new(bb), delim_w, thick },
    }
}

fn layout_matrix(open: &str, close: &str, rows: &[Vec<MathNode>], px: f32) -> MathBox {
    let cell_px = (px * 0.88).max(7.0);
    let lrows: Vec<Vec<MathBox>> = rows.iter().map(|r| r.iter().map(|c| layout_node(c, cell_px)).collect()).collect();
    let ncols = lrows.iter().map(Vec::len).max().unwrap_or(0);
    let mut col_ws = vec![px * 0.4; ncols];
    let mut row_asc = Vec::with_capacity(lrows.len());
    let mut row_desc = Vec::with_capacity(lrows.len());
    for r in &lrows {
        let mut a = cell_px * 0.7;
        let mut d = cell_px * 0.25;
        for (c, cell) in r.iter().enumerate() {
            col_ws[c] = col_ws[c].max(cell.w);
            a = a.max(cell.ascent);
            d = d.max(cell.descent);
        }
        row_asc.push(a);
        row_desc.push(d);
    }
    let col_gap = (px * 0.55).max(6.0);
    let row_gap = (px * 0.28).max(4.0);
    let delim_w = (px * 0.42).max(6.5);
    let thick = (px * 0.07).max(1.3);
    let inner_w: f32 = col_ws.iter().sum::<f32>() + col_gap * ncols.saturating_sub(1) as f32;
    let total_h: f32 = row_asc.iter().zip(&row_desc).map(|(a, d)| a + d).sum::<f32>()
        + row_gap * lrows.len().saturating_sub(1) as f32;
    let ow = if open.is_empty() { 0.0 } else { delim_w };
    let cw = if close.is_empty() { 0.0 } else { delim_w };
    let axis = px * 0.28;
    MathBox {
        w: ow + inner_w + cw + px * 0.16,
        ascent: total_h * 0.5 + axis,
        descent: (total_h * 0.5 - axis).max(px * 0.25),
        kind: LayoutKind::Matrix {
            open: open.into(),
            close: close.into(),
            rows: lrows,
            col_ws,
            row_asc,
            row_desc,
            col_gap,
            row_gap,
            delim_w,
            thick,
        },
    }
}

fn layout_accent(accent: &str, body: &MathNode, px: f32) -> MathBox {
    let bb = layout_node(body, px);
    let accent_h = (px * 0.28).max(4.0);
    let thick = (px * 0.07).max(1.2);
    MathBox {
        w: bb.w.max(px * 0.4),
        ascent: bb.ascent + accent_h,
        descent: bb.descent,
        kind: LayoutKind::Accent { accent: accent.into(), body: Box::new(bb), accent_h, thick },
    }
}

// ---------- Drawing laid-out MathBox onto Canvas ----------

fn draw_box(canvas: &mut Canvas, b: &MathBox, x: f32, baseline_y: f32, ink: [u8; 4]) {
    match &b.kind {
        LayoutKind::Empty => {}
        LayoutKind::Glyph { text, spec, pad_l } => {
            canvas.draw_text_baseline(text, x + pad_l, baseline_y, *spec, ink);
        }
        LayoutKind::Row(items) => {
            let mut cx = x;
            for item in items {
                draw_box(canvas, item, cx, baseline_y, ink);
                cx += item.w;
            }
        }
        LayoutKind::Frac { .. } => draw_frac(canvas, b, x, baseline_y, ink),
        LayoutKind::Sqrt { .. } => draw_sqrt(canvas, b, x, baseline_y, ink),
        LayoutKind::Scripts { base, sub, sup } => {
            draw_box(canvas, base, x, baseline_y, ink);
            let sx = x + base.w;
            if let Some((sb, shift)) = sup {
                draw_box(canvas, sb, sx, baseline_y - shift, ink);
            }
            if let Some((sb, shift)) = sub {
                draw_box(canvas, sb, sx, baseline_y + shift, ink);
            }
        }
        LayoutKind::BigOp { op, sub, sup, gap } => {
            let ox = x + (b.w - op.w) * 0.5;
            draw_box(canvas, op, ox, baseline_y, ink);
            if let Some(pb) = sup {
                let px = x + (b.w - pb.w) * 0.5;
                draw_box(canvas, pb, px, baseline_y - op.ascent - gap - pb.descent, ink);
            }
            if let Some(sb) = sub {
                let sx = x + (b.w - sb.w) * 0.5;
                draw_box(canvas, sb, sx, baseline_y + op.descent + gap + sb.ascent, ink);
            }
        }
        LayoutKind::Fenced { open, close, body, delim_w, thick } => {
            let top = baseline_y - b.ascent;
            let h = b.height();
            let mut cx = x;
            if !open.is_empty() {
                draw_delim(canvas, open, cx, top, *delim_w, h, *thick, ink);
                cx += delim_w;
            }
            draw_box(canvas, body, cx, baseline_y, ink);
            cx += body.w;
            if !close.is_empty() {
                draw_delim(canvas, close, cx, top, *delim_w, h, *thick, ink);
            }
        }
        LayoutKind::Matrix { open, close, rows, col_ws, row_asc, row_desc, col_gap, row_gap, delim_w, thick } => {
            draw_matrix_box(canvas, b, x, baseline_y, ink, open, close, rows, col_ws, row_asc, row_desc, *col_gap, *row_gap, *delim_w, *thick);
        }
        LayoutKind::Accent { accent, body, accent_h, thick } => {
            draw_box(canvas, body, x, baseline_y, ink);
            draw_accent_mark(canvas, accent, x, baseline_y - body.ascent, body.w, *accent_h, *thick, ink);
        }
    }
}

fn draw_frac(canvas: &mut Canvas, b: &MathBox, x: f32, baseline_y: f32, ink: [u8; 4]) {
    let LayoutKind::Frac { num, den, bar_y_rel, bar_thick, gap, pad_x } = &b.kind else { return };
    let top = baseline_y - b.ascent;
    let nx = x + (b.w - num.w) * 0.5;
    draw_box(canvas, num, nx, top + num.ascent, ink);
    let bar_y = top + bar_y_rel;
    let bar_x = x + pad_x * 0.25;
    let bar_w = (b.w - pad_x * 0.5).max(1.0);
    canvas.fill_rect(bar_x, bar_y, bar_w, *bar_thick, ink);
    let dx = x + (b.w - den.w) * 0.5;
    // Same gap as numerator -> symmetric around the bar (spare descent stays below).
    let den_top = bar_y + bar_thick + gap;
    draw_box(canvas, den, dx, den_top + den.ascent, ink);
}

fn draw_sqrt(canvas: &mut Canvas, b: &MathBox, x: f32, baseline_y: f32, ink: [u8; 4]) {
    let LayoutKind::Sqrt { index, body, hook_w, bar_thick, top_gap } = &b.kind else { return };
    let top = baseline_y - b.ascent;
    let bottom = baseline_y + b.descent;
    let vy = top + bar_thick * 0.5;
    let bx = x + hook_w;
    // Radical hook: tick up-right, steep down to bottom, diagonal up to vinculum start
    let x0 = x + hook_w * 0.10;
    let y0 = top + b.height() * 0.56;
    let x1 = x + hook_w * 0.34;
    let y1 = y0 - b.height() * 0.08;
    let x2 = x + hook_w * 0.58;
    let y2 = bottom - bar_thick;
    canvas.draw_line_aa(x0, y0, x1, y1, *bar_thick, ink);
    canvas.draw_line_aa(x1, y1, x2, y2, *bar_thick * 1.15, ink);
    canvas.draw_line_aa(x2, y2, bx, vy, *bar_thick, ink);
    canvas.fill_rect(bx, top, body.w + top_gap * 0.5, *bar_thick, ink);
    if let Some(idx) = index {
        let ix = x + (hook_w * 0.5 - idx.w).max(0.0);
        let iy = (y1 - idx.descent - 1.0).max(top + idx.ascent);
        draw_box(canvas, idx, ix, iy, ink);
    }
    draw_box(canvas, body, bx, baseline_y, ink);
}

#[allow(clippy::too_many_arguments)]
fn draw_matrix_box(
    canvas: &mut Canvas,
    b: &MathBox,
    x: f32,
    baseline_y: f32,
    ink: [u8; 4],
    open: &str,
    close: &str,
    rows: &[Vec<MathBox>],
    col_ws: &[f32],
    row_asc: &[f32],
    row_desc: &[f32],
    col_gap: f32,
    row_gap: f32,
    delim_w: f32,
    thick: f32,
) {
    let top = baseline_y - b.ascent;
    let h = b.height();
    let pad_in = delim_w * 0.18;
    let mut cx = x;
    if !open.is_empty() {
        draw_delim(canvas, open, cx, top, delim_w, h, thick, ink);
        cx += delim_w;
    }
    cx += pad_in;
    let mut ry = top;
    for (r_idx, row) in rows.iter().enumerate() {
        let asc = row_asc[r_idx];
        let desc = row_desc[r_idx];
        let mut cell_x = cx;
        for (c_idx, cell) in row.iter().enumerate() {
            let cw = col_ws[c_idx];
            draw_box(canvas, cell, cell_x + (cw - cell.w) * 0.5, ry + asc, ink);
            cell_x += cw + col_gap;
        }
        ry += asc + desc + row_gap;
    }
    if !close.is_empty() {
        draw_delim(canvas, close, x + b.w - delim_w, top, delim_w, h, thick, ink);
    }
}

fn draw_delim(canvas: &mut Canvas, ch: &str, x: f32, y: f32, w: f32, h: f32, thick: f32, ink: [u8; 4]) {
    match ch {
        "(" => canvas.draw_arc_paren(x, y, w, h, true, thick, ink),
        ")" => canvas.draw_arc_paren(x, y, w, h, false, thick, ink),
        "[" => {
            let vx = x + w * 0.25;
            canvas.fill_rect(vx, y, thick, h, ink);
            canvas.fill_rect(vx, y, w * 0.65, thick, ink);
            canvas.fill_rect(vx, y + h - thick, w * 0.65, thick, ink);
        }
        "]" => {
            let vx = x + w * 0.75 - thick;
            canvas.fill_rect(vx, y, thick, h, ink);
            canvas.fill_rect(x + w * 0.1, y, w * 0.65, thick, ink);
            canvas.fill_rect(x + w * 0.1, y + h - thick, w * 0.65, thick, ink);
        }
        "|" => canvas.fill_rect(x + (w - thick) * 0.5, y, thick, h, ink),
        "{" => {
            canvas.draw_arc_paren(x, y, w, h * 0.5, true, thick, ink);
            canvas.draw_arc_paren(x, y + h * 0.5, w, h * 0.5, true, thick, ink);
        }
        "}" => {
            canvas.draw_arc_paren(x, y, w, h * 0.5, false, thick, ink);
            canvas.draw_arc_paren(x, y + h * 0.5, w, h * 0.5, false, thick, ink);
        }
        _ => {
            let spec = FontSpec::new(FontFamily::Math, h.clamp(10.0, 96.0), false, false);
            // Ink metrics: baseline ~80% down the delimiter box.
            canvas.draw_text_baseline(ch, x, y + h * 0.8, spec, ink);
        }
    }
}

fn draw_accent_mark(canvas: &mut Canvas, accent: &str, x: f32, body_top: f32, w: f32, accent_h: f32, thick: f32, ink: [u8; 4]) {
    let mid_y = body_top - accent_h * 0.45;
    let x0 = x + w * 0.08;
    let x1 = x + w * 0.92;
    match accent {
        "hat" => {
            let xm = (x0 + x1) * 0.5;
            let peak = body_top - accent_h * 0.85;
            canvas.draw_line_aa(x0, mid_y, xm, peak, thick, ink);
            canvas.draw_line_aa(xm, peak, x1, mid_y, thick, ink);
        }
        "vec" => {
            let tip = (accent_h * 0.45).max(2.5);
            canvas.draw_line_aa(x0, mid_y, x1, mid_y, thick, ink);
            canvas.draw_line_aa(x1 - tip, mid_y - tip * 0.7, x1, mid_y, thick, ink);
            canvas.draw_line_aa(x1 - tip, mid_y + tip * 0.7, x1, mid_y, thick, ink);
        }
        _ => {
            canvas.fill_rect(x0, mid_y - thick * 0.5, (x1 - x0).max(2.0), thick, ink);
        }
    }
}

/// Measure formula logical (width, height, baseline) at a given logical font size.
pub(crate) fn measure_math_logical(tex: &str, font_px: f32) -> (f32, f32, f32) {
    let px = font_px.clamp(6.0, 240.0);
    let ast = parse_tex(tex);
    let mbox = layout_node(&ast, px);
    let pad = (px * 0.14).ceil().max(2.0);
    let w = (mbox.w + 2.0 * pad).ceil().max(1.0);
    let h = (mbox.height() + 2.0 * pad).ceil().max(1.0);
    let bl = (mbox.ascent + pad).round().clamp(0.0, h);
    (w, h, bl)
}

/// dark = light ink for a dark theme; else dark ink.
pub fn render_math_rgba(tex: &str, font_px: f32, dark: bool) -> MathImage {
    let px = font_px.clamp(6.0, 240.0);
    let ast = parse_tex(tex);
    let mbox = layout_node(&ast, px);
    let pad = (px * 0.14).ceil().max(2.0);
    let width = (mbox.w + 2.0 * pad).ceil().max(1.0) as u32;
    let height = (mbox.height() + 2.0 * pad).ceil().max(1.0) as u32;
    let baseline = ((mbox.ascent + pad).round() as u32).min(height);
    let ink = if dark { INK_DARK_THEME } else { INK_LIGHT_THEME };
    let mut canvas = Canvas::new(width, height);
    draw_box(&mut canvas, &mbox, pad, pad + mbox.ascent, ink);
    MathImage { width: canvas.width, height: canvas.height, baseline, rgba: canvas.rgba }
}
