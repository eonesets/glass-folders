// Кратко: тесты Блока D (TDD): разбор Markdown (заголовки, стили, списки, чекбоксы, таблицы, ссылки, формулы),
// переключение чекбокса в тексте, безопасные ссылки, кнопки форматирования (кириллица), заголовок-превью,
// разбор TeX и рисование формул в RGBA (пропорции, тема, битый TeX без паники).
//
// Run only this block: cargo test --manifest-path app/Cargo.toml markdown_math_tests
// Contracts: crate::markdown (MdDocument / MdBlock / MdSpan / Style / Align / FormatOp, parse_markdown, toggle_checkbox,
// is_safe_url, apply_format, format_snippet_for_selection, note_preview_title); crate::math (MathNode, parse_tex,
// MathImage, render_math_rgba). apply_format offsets = UTF-8 byte offsets.

use crate::markdown::{self as md, Align, FormatOp, MdBlock, MdDocument, MdSpan};
use crate::math::{self, MathNode};

// ---------- markdown helpers ----------

fn spans_of(b: &MdBlock) -> Vec<&MdSpan> {
    match b {
        MdBlock::Heading { spans, .. } | MdBlock::Paragraph { spans } | MdBlock::ListItem { spans, .. } => spans.iter().collect(),
        MdBlock::Blockquote { blocks } => blocks.iter().flat_map(spans_of).collect(),
        MdBlock::Table { header, rows, .. } => header.iter().flatten().chain(rows.iter().flatten().flatten()).collect(),
        MdBlock::CodeBlock { .. } | MdBlock::MathBlock { .. } | MdBlock::HorizontalRule => Vec::new(),
    }
}

fn all_spans(d: &MdDocument) -> Vec<&MdSpan> {
    d.blocks.iter().flat_map(spans_of).collect()
}

fn span_text(s: &MdSpan) -> String {
    match s {
        MdSpan::Text { text, .. } | MdSpan::Link { text, .. } => text.clone(),
        MdSpan::InlineMath { tex } => format!("${tex}$"),
    }
}

fn plain(spans: &[MdSpan]) -> String {
    spans.iter().map(span_text).collect()
}

fn doc_text(d: &MdDocument) -> String {
    all_spans(d).into_iter().map(span_text).collect::<Vec<_>>().join("")
}

fn links(d: &MdDocument) -> Vec<(String, String)> {
    all_spans(d)
        .into_iter()
        .filter_map(|s| match s {
            MdSpan::Link { text, url, .. } => Some((text.clone(), url.clone())),
            _ => None,
        })
        .collect()
}

fn maths(d: &MdDocument) -> Vec<String> {
    all_spans(d)
        .into_iter()
        .filter_map(|s| match s {
            MdSpan::InlineMath { tex } => Some(tex.clone()),
            _ => None,
        })
        .collect()
}

fn items(d: &MdDocument) -> Vec<(usize, Option<u64>, Option<bool>, Option<usize>, String)> {
    d.blocks
        .iter()
        .filter_map(|b| match b {
            MdBlock::ListItem { depth, ordered, checked, checkbox_idx, spans } => Some((*depth, *ordered, *checked, *checkbox_idx, plain(spans))),
            _ => None,
        })
        .collect()
}

fn checkboxes(d: &MdDocument) -> usize {
    items(d).iter().filter(|i| i.3.is_some()).count()
}

// ---------- parse: blocks ----------

// catches: emitting phantom empty paragraphs for blank/whitespace notes, breaking empty-note placeholder detection
#[test]
fn parse_empty_is_empty() {
    assert!(md::parse_markdown("").blocks.is_empty());
    assert!(md::parse_markdown("\n\n   \n").blocks.is_empty());
}

// catches: off-by-one heading levels (0-based vs 1-based) or treating 7+ hashes as a heading instead of literal text
#[test]
fn parse_headings_1_to_6() {
    let d = md::parse_markdown("# One\n## Two\n### Three\n#### Four\n##### Five\n###### Six\n####### Seven");
    let hs: Vec<(u8, String)> = d
        .blocks
        .iter()
        .filter_map(|b| match b {
            MdBlock::Heading { level, spans } => Some((*level, plain(spans))),
            _ => None,
        })
        .collect();
    assert_eq!(
        hs,
        vec![(1, "One".into()), (2, "Two".into()), (3, "Three".into()), (4, "Four".into()), (5, "Five".into()), (6, "Six".into())]
    );
    assert!(doc_text(&d).contains("####### Seven"), "7 hashes is a paragraph");
}

// catches: UTF-8/Cyrillic slicing bugs mangling Russian headings in markdown block parsing
#[test]
fn parse_cyrillic_heading() {
    let d = md::parse_markdown("# Список покупок");
    assert_eq!(d.blocks.len(), 1);
    match &d.blocks[0] {
        MdBlock::Heading { level: 1, spans } => assert_eq!(plain(spans), "Список покупок"),
        b => panic!("{b:?}"),
    }
}

// catches: missing ENABLE_STRIKETHROUGH or style flags leaking across sibling bold/italic/strike/code spans
#[test]
fn parse_inline_styles() {
    let d = md::parse_markdown("**жирный** *курсив* ~~зачёркнутый~~ `код`");
    let st = |want: &str| {
        all_spans(&d)
            .into_iter()
            .find_map(|s| match s {
                MdSpan::Text { text, style } if text == want => Some(*style),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no span {want:?} in {:?}", d))
    };
    let b = st("жирный");
    assert!(b.bold && !b.italic && !b.strike && !b.code);
    let i = st("курсив");
    assert!(i.italic && !i.bold);
    let s = st("зачёркнутый");
    assert!(s.strike && !s.bold);
    let c = st("код");
    assert!(c.code && !c.bold);
}

// catches: overwriting style flags instead of stacking/combining them for nested ***bold+italic*** spans
#[test]
fn parse_nested_bold_italic() {
    let d = md::parse_markdown("***both***");
    let s = all_spans(&d)
        .into_iter()
        .find_map(|s| match s {
            MdSpan::Text { text, style } if text == "both" => Some(*style),
            _ => None,
        })
        .expect("span");
    assert!(s.bold && s.italic);
}

// catches: dropping blockquote inner blocks or losing horizontal rules (---) between paragraphs
#[test]
fn parse_blockquote_and_hr() {
    let d = md::parse_markdown("> цитата тут\n\n---\n\nпосле");
    assert!(matches!(&d.blocks[0], MdBlock::Blockquote { blocks } if blocks.iter().any(|b| plain(&spans_of(b).into_iter().cloned().collect::<Vec<_>>()) == "цитата тут")));
    assert!(d.blocks.iter().any(|b| *b == MdBlock::HorizontalRule));
    assert!(matches!(d.blocks.last().unwrap(), MdBlock::Paragraph { spans } if plain(spans) == "после"));
}

// catches: discarding language tag or code contents in fenced ```rust blocks
#[test]
fn parse_fenced_code_block() {
    let d = md::parse_markdown("```rust\nlet x = 1;\n```\n");
    assert_eq!(d.blocks.len(), 1);
    match &d.blocks[0] {
        MdBlock::CodeBlock { lang, code } => {
            assert_eq!(lang, "rust");
            assert_eq!(code.trim_end(), "let x = 1;");
        }
        b => panic!("{b:?}"),
    }
}

// catches: flattening nested list depth or failing to increment ordered list numbering (1., 2.)
#[test]
fn parse_lists_bullet_ordered_nested() {
    let d = md::parse_markdown("- one\n- two\n  - inner\n\n1. first\n2. second\n");
    let it = items(&d);
    assert_eq!(it.len(), 5, "{it:?}");
    assert_eq!((it[0].0, it[0].1, it[0].4.as_str()), (0, None, "one"));
    assert_eq!((it[1].0, it[1].1, it[1].4.as_str()), (0, None, "two"));
    assert_eq!((it[2].0, it[2].1, it[2].4.as_str()), (1, None, "inner"));
    assert_eq!((it[3].0, it[3].1, it[3].4.as_str()), (0, Some(1), "first"));
    assert_eq!((it[4].0, it[4].1, it[4].4.as_str()), (0, Some(2), "second"));
    assert!(it.iter().all(|i| i.2.is_none() && i.3.is_none()), "no checkboxes here");
}

// catches: incrementing checkbox_idx on non-task list items or ignoring uppercase [X], desyncing clicked checkboxes from toggle_checkbox
#[test]
fn parse_task_list_sequential_indices() {
    let d = md::parse_markdown("- [ ] молоко\n- [x] хлеб\n- plain\n- [X] сыр\n");
    let it = items(&d);
    assert_eq!(it.len(), 4);
    assert_eq!((it[0].2, it[0].3, it[0].4.as_str()), (Some(false), Some(0), "молоко"));
    assert_eq!((it[1].2, it[1].3, it[1].4.as_str()), (Some(true), Some(1), "хлеб"));
    assert_eq!((it[2].2, it[2].3), (None, None));
    assert_eq!((it[3].2, it[3].3, it[3].4.as_str()), (Some(true), Some(2), "сыр"));
}

// catches: missing ENABLE_TABLES, dropping column alignments, or skipping inline styles/links/math inside table cells
#[test]
fn parse_table_with_align_and_inline() {
    let src = "| H1 | Ссылка | Формула |\n|:---|:---:|---:|\n| **b** | [site](https://x.com) | $x^2$ |\n| 1 | 2 | 3 |\n";
    let d = md::parse_markdown(src);
    let t = d.blocks.iter().find(|b| matches!(b, MdBlock::Table { .. })).expect("table block");
    let MdBlock::Table { align, header, rows } = t else { unreachable!() };
    assert_eq!(align, &vec![Align::Left, Align::Center, Align::Right]);
    assert_eq!(header.iter().map(|c| plain(c)).collect::<Vec<_>>(), vec!["H1", "Ссылка", "Формула"]);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.len() == 3));
    assert!(matches!(&rows[0][0][..], [MdSpan::Text { text, style }] if text == "b" && style.bold));
    assert!(rows[0][1].iter().any(|s| matches!(s, MdSpan::Link { text, url, .. } if text == "site" && url == "https://x.com")));
    assert!(rows[0][2].iter().any(|s| matches!(s, MdSpan::InlineMath { tex } if tex == "x^2")));
    assert_eq!(rows[1].iter().map(|c| plain(c)).collect::<Vec<_>>(), vec!["1", "2", "3"]);
}

// catches: mapping plain `|---|` table columns to Align::Left instead of Align::None
#[test]
fn parse_table_default_align() {
    let d = md::parse_markdown("| a | b |\n|---|---|\n| 1 | 2 |");
    match d.blocks.iter().find(|b| matches!(b, MdBlock::Table { .. })) {
        Some(MdBlock::Table { align, .. }) => assert_eq!(align, &vec![Align::None, Align::None]),
        _ => panic!("table expected: {d:?}"),
    }
}

// ---------- parse: links ----------

// catches: corrupting query parameters or Cyrillic link labels in explicit [label](url) markdown links
#[test]
fn parse_explicit_link() {
    let d = md::parse_markdown("см. [документацию](https://example.com/docs?a=1) тут");
    assert_eq!(links(&d), vec![("документацию".to_string(), "https://example.com/docs?a=1".to_string())]);
}

// catches: failing to detect bare http://, https://, mailto: or <angle> autolinks in plain note text
#[test]
fn parse_autolinks() {
    let d = md::parse_markdown("go https://example.com/a?b=1 now, mail mailto:me@x.com or http://plain.org and <https://angle.com>");
    let urls: Vec<String> = links(&d).into_iter().map(|(_, u)| u).collect();
    assert_eq!(urls, vec!["https://example.com/a?b=1", "mailto:me@x.com", "http://plain.org", "https://angle.com"]);
}

// catches: greedy autolink regex swallowing a trailing sentence period into the URL (breaking navigation to https://example.com.)
#[test]
fn parse_autolink_trailing_period_not_in_url() {
    let d = md::parse_markdown("Visit https://example.com.");
    let urls: Vec<String> = links(&d).into_iter().map(|(_, u)| u).collect();
    assert_eq!(urls, vec!["https://example.com"]);
}

// catches: autolink post-pass running on inline `code` or fenced code blocks and turning example URLs into clickable links
#[test]
fn no_autolinks_inside_code() {
    let d = md::parse_markdown("`https://incode.com`\n\n```\nhttp://block.org\n```\n");
    assert!(links(&d).is_empty(), "{:?}", links(&d));
}

// ---------- parse: math ----------

// catches: pulldown-cmark escaping backslashes inside $...$ or failing to extract inline math spans
#[test]
fn parse_inline_math() {
    let d = md::parse_markdown("Euler $e^{i\\pi}+1=0$ done");
    assert_eq!(maths(&d), vec!["e^{i\\pi}+1=0"]);
    assert!(doc_text(&d).starts_with("Euler "));
}

// catches: failing to distinguish multiline and single-line $$...$$ display math blocks from inline math
#[test]
fn parse_block_math_multiline_and_single_line() {
    let d = md::parse_markdown("$$\n\\frac{a}{b}\n$$\n\ntext\n\n$$x+y$$\n");
    let blocks: Vec<String> = d
        .blocks
        .iter()
        .filter_map(|b| match b {
            MdBlock::MathBlock { tex } => Some(tex.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(blocks, vec!["\\frac{a}{b}", "x+y"]);
}

// catches: naive $...$ matching turning ordinary currency text ("costs $5 and $10") into a mangled math formula
#[test]
fn currency_is_not_math() {
    let d = md::parse_markdown("costs $5 and $10 today");
    assert!(maths(&d).is_empty(), "{:?}", maths(&d));
    assert!(doc_text(&d).contains("$5 and $10"));
}

// catches: treating escaped \$ as a math delimiter or leaving the raw backslash visible in rendered text
#[test]
fn escaped_dollar_is_literal() {
    let d = md::parse_markdown("price \\$100 and \\$200");
    assert!(maths(&d).is_empty());
    let t = doc_text(&d);
    assert!(t.contains("$100") && t.contains("$200") && !t.contains('\\'), "{t:?}");
}

// catches: parsing $x$, $$z$$, or `- [ ]` inside inline code / fenced code blocks as live formulas or clickable checkboxes
#[test]
fn math_and_tasks_inside_code_stay_literal() {
    let d = md::parse_markdown("`$x$` and `- [ ] no`\n\n```\n$y$\n- [ ] not a task\n$$z$$\n```\n");
    assert!(maths(&d).is_empty(), "{:?}", maths(&d));
    assert_eq!(checkboxes(&d), 0);
    assert!(!d.blocks.iter().any(|b| matches!(b, MdBlock::MathBlock { .. })));
    assert!(all_spans(&d).iter().any(|s| matches!(s, MdSpan::Text { text, style } if text == "$x$" && style.code)));
    assert!(d.blocks.iter().any(|b| matches!(b, MdBlock::CodeBlock { code, .. } if code.contains("$y$") && code.contains("- [ ] not a task"))));
}

// catches: panicking (slice out-of-bounds or infinite loop) while the user is mid-typing incomplete markdown/math syntax
#[test]
fn broken_markdown_never_panics() {
    for s in ["$$", "$", "$$$", "\\", "| a |", "|---|", "[", "[x](", "**", "~~", "```", "- [", "> ", "# ", "$\\frac{1$", "\u{0}", "a\r\nb\r\n"] {
        let _ = md::parse_markdown(s);
    }
}

// ---------- toggle_checkbox ----------

// catches: flipping the wrong checkbox index, failing to toggle `[x]`/`[X]` back to `[ ]`, or breaking `* [X]` bullet markers
#[test]
fn toggle_checkbox_flips_nth() {
    let s = "- [ ] a\n- [x] b\n";
    assert_eq!(md::toggle_checkbox(s, 0), "- [x] a\n- [x] b\n");
    assert_eq!(md::toggle_checkbox(s, 1), "- [ ] a\n- [ ] b\n");
    assert_eq!(md::toggle_checkbox("* [X] big\n", 0), "* [ ] big\n");
}

// catches: panicking or modifying the last checkbox when toggle_checkbox receives a stale/out-of-range index
#[test]
fn toggle_checkbox_out_of_range_unchanged() {
    let s = "- [ ] a\n- [x] b\n";
    assert_eq!(md::toggle_checkbox(s, 2), s);
    assert_eq!(md::toggle_checkbox(s, usize::MAX), s);
    assert_eq!(md::toggle_checkbox("", 0), "");
}

// catches: naive regex/substring checkbox toggler mutating `[ ]` inside fenced code blocks, prose, or inline code
#[test]
fn toggle_checkbox_skips_code_and_inline_brackets() {
    let s = "```\n- [ ] code\n```\nsee [ ] here and `- [ ] x`\n- [ ] real\n";
    assert_eq!(md::toggle_checkbox(s, 0), "```\n- [ ] code\n```\nsee [ ] here and `- [ ] x`\n- [x] real\n");
    assert_eq!(md::toggle_checkbox(s, 1), s);
}

// catches: corrupting Windows CRLF line endings or multi-byte UTF-8/emoji offsets when toggling a checkbox
#[test]
fn toggle_checkbox_byte_exact_crlf_cyrillic() {
    let s = "# Дела\r\n- [ ] купить молоко 🥛\r\n- [ ] позвонить\r\n\r\nконец";
    assert_eq!(md::toggle_checkbox(s, 1), "# Дела\r\n- [ ] купить молоко 🥛\r\n- [x] позвонить\r\n\r\nконец");
}

// catches: numbering drift between parse_markdown's checkbox_idx and toggle_checkbox across code blocks, ordered tasks, and nested lists
#[test]
fn toggle_checkbox_matches_parser_numbering() {
    let s = "- [ ] a\n```\n- [ ] no\n```\n1. [x] b\n- c\n  - [ ] d\n";
    let d = md::parse_markdown(s);
    let it: Vec<_> = items(&d).into_iter().filter(|i| i.3.is_some()).collect();
    assert_eq!(it.len(), 3);
    for (n, i) in it.iter().enumerate() {
        assert_eq!(i.3, Some(n));
        let toggled = md::toggle_checkbox(s, n);
        let d2 = md::parse_markdown(&toggled);
        let after = items(&d2).into_iter().find(|j| j.3 == Some(n)).unwrap();
        assert_eq!(after.2, i.2.map(|c| !c), "checkbox {n} flipped in parser view");
        assert_eq!(after.4, i.4, "same item text");
    }
}

// ---------- is_safe_url ----------

// catches: overly strict URL filter rejecting valid uppercase HTTP(S)/MAILTO schemes or IDN Cyrillic domains
#[test]
fn safe_urls_allowed() {
    for u in ["https://example.com", "http://x.y/path?q=1#f", "HTTPS://EXAMPLE.COM", "mailto:a@b.c", "MailTo:a@b.c", "https://пример.рф/путь"] {
        assert!(md::is_safe_url(u), "{u} must be safe");
    }
}

// catches: command/script execution vulnerability letting javascript:, file:, cmd:, ms-settings:, or control-char URLs reach ShellExecute
#[test]
fn unsafe_urls_rejected() {
    for u in [
        "javascript:alert(1)",
        "JavaScript:alert(1)",
        "file:///C:/Windows/System32/cmd.exe",
        "cmd:/c calc",
        "data:text/html,<script>alert(1)</script>",
        "vbscript:msgbox",
        "/relative",
        "relative/path",
        "C:\\Windows\\System32\\cmd.exe",
        "",
        "https://exa\nmple.com",
        "https://example.com\u{0}",
        "https:/\t/x.com",
        "ms-settings:privacy",
    ] {
        assert!(!md::is_safe_url(u), "{u:?} must be rejected");
    }
}

// ---------- apply_format ----------

fn sel(out: &(String, usize, usize)) -> &str {
    &out.0[out.1..out.2]
}

// catches: clicking Bold twice producing ****hello**** instead of toggling bold off, or losing the inner selection range
#[test]
fn bold_wraps_and_unwraps() {
    let r = md::apply_format("hello world", 0, 5, FormatOp::Bold);
    assert_eq!(r.0, "**hello** world");
    assert_eq!(sel(&r), "hello", "selection still on the word");
    let back = md::apply_format(&r.0, r.1, r.2, FormatOp::Bold);
    assert_eq!(back.0, "hello world", "Bold toggles off");
}

// catches: wrong delimiters or broken unwrap toggle for Italic (*), Strike (~~), and inline Code (`)
#[test]
fn italic_strike_code_wrap() {
    assert_eq!(md::apply_format("a b", 2, 3, FormatOp::Italic).0, "a *b*");
    assert_eq!(md::apply_format("a b", 2, 3, FormatOp::Strike).0, "a ~~b~~");
    assert_eq!(md::apply_format("a b", 2, 3, FormatOp::Code).0, "a `b`");
    let un = md::apply_format("a ~~b~~", 4, 5, FormatOp::Strike);
    assert_eq!(un.0, "a b");
}

// catches: wrapping a multi-line code selection in single backticks instead of a fenced ``` code block
#[test]
fn code_multiline_selection_is_fenced() {
    let r = md::apply_format("x\ny", 0, 3, FormatOp::Code);
    assert!(r.0.contains("```\nx\ny\n```"), "{:?}", r.0);
}

// catches: treating Slint UTF-8 byte offsets as char indices and corrupting/splitting Cyrillic words on Bold
#[test]
fn bold_cyrillic_byte_offsets() {
    let t = "привет мир";
    let r = md::apply_format(t, 0, "привет".len(), FormatOp::Bold);
    assert_eq!(r.0, "**привет** мир");
    assert_eq!(sel(&r), "привет");
}

// catches: panicking on mid-codepoint, reversed (start > end), or out-of-bounds selection offsets from TextEdit
#[test]
fn apply_format_never_panics_on_bad_offsets() {
    let t = "привет мир";
    for (a, b) in [(1usize, 3usize), (3, 1), (0, 999), (999, 999), (5, 5), (13, 2)] {
        for op in [FormatOp::Bold, FormatOp::Italic, FormatOp::Strike, FormatOp::Heading, FormatOp::BulletList, FormatOp::Checkbox, FormatOp::Code, FormatOp::Link, FormatOp::Table, FormatOp::Formula] {
            let (s, x, y) = md::apply_format(t, a, b, op);
            assert!(x <= y && y <= s.len(), "{op:?} ({a},{b}) -> ({x},{y}) len {}", s.len());
            assert!(s.is_char_boundary(x) && s.is_char_boundary(y), "{op:?} ({a},{b}): offsets on char boundary");
            assert!(s.contains("ми") || s.contains("мир") || s.contains("ривет"), "text kept: {s:?}");
        }
    }
}

// catches: inserting **|** with an empty selection leaving the cursor outside the asterisks instead of centered between them
#[test]
fn empty_selection_bold_puts_cursor_inside() {
    let r = md::apply_format("ab", 1, 1, FormatOp::Bold);
    assert_eq!(r, ("a****b".to_string(), 3, 3));
    let r = md::apply_format("", 0, 0, FormatOp::Bold);
    assert_eq!(r, ("****".to_string(), 2, 2));
}

// catches: Heading button modifying line 0 instead of the cursor's line, or failing to cycle # -> ## -> ### -> plain
#[test]
fn heading_cycles() {
    let r1 = md::apply_format("intro\ntitle\nrest", 8, 8, FormatOp::Heading);
    assert_eq!(r1.0, "intro\n# title\nrest", "only the cursor's line");
    let r2 = md::apply_format(&r1.0, r1.1, r1.2, FormatOp::Heading);
    assert_eq!(r2.0, "intro\n## title\nrest");
    let r3 = md::apply_format(&r2.0, r2.1, r2.2, FormatOp::Heading);
    assert_eq!(r3.0, "intro\n### title\nrest");
    let r4 = md::apply_format(&r3.0, r3.1, r3.2, FormatOp::Heading);
    assert_eq!(r4.0, "intro\ntitle\nrest");
}

// catches: BulletList/Checkbox duplicating `- ` / `- [ ] ` prefixes instead of toggling them off on lines that already have them
#[test]
fn bullet_and_checkbox_toggle() {
    assert_eq!(md::apply_format("item", 0, 0, FormatOp::BulletList).0, "- item");
    assert_eq!(md::apply_format("- item", 3, 3, FormatOp::BulletList).0, "item");
    assert_eq!(md::apply_format("задача", 0, 0, FormatOp::Checkbox).0, "- [ ] задача");
    assert_eq!(md::apply_format("- [ ] задача", 8, 8, FormatOp::Checkbox).0, "задача");
}

// catches: Link button dropping the selected label text or generating malformed markdown without `](https://)`
#[test]
fn link_wraps_selection() {
    let r = md::apply_format("see site now", 4, 8, FormatOp::Link);
    assert_eq!(r.0, "see [site](https://) now");
    let e = md::apply_format("x", 1, 1, FormatOp::Link);
    assert!(e.0.starts_with('x') && e.0.contains("](https://)"), "{:?}", e.0);
}

// catches: Table toolbar button inserting broken pipe syntax that fails to parse back as a valid 2x2 GFM table
#[test]
fn table_snippet_is_valid_gfm_2x2() {
    let r = md::apply_format("before\n", 7, 7, FormatOp::Table);
    assert!(r.0.starts_with("before\n"));
    let d = md::parse_markdown(&r.0);
    match d.blocks.iter().find(|b| matches!(b, MdBlock::Table { .. })) {
        Some(MdBlock::Table { header, rows, align }) => {
            assert_eq!(header.len(), 2);
            assert_eq!(align.len(), 2);
            assert!(!rows.is_empty());
            assert!(rows.iter().all(|r| r.len() == 2));
        }
        _ => panic!("inserted table must parse as a GFM table: {:?}", r.0),
    }
}

// catches: Formula button wrapping single-line math in $$ or wrapping multi-line math in single $ (which fails to parse as MathBlock)
#[test]
fn formula_inline_and_block() {
    let r = md::apply_format("area x^2 m", 5, 8, FormatOp::Formula);
    assert_eq!(r.0, "area $x^2$ m");
    let b = md::apply_format("a\nb", 0, 3, FormatOp::Formula);
    assert!(b.0.contains("$$"), "multiline selection -> block formula: {:?}", b.0);
    assert!(md::parse_markdown(&b.0).blocks.iter().any(|x| matches!(x, MdBlock::MathBlock { .. })));
}

// catches: toolbar paste-snippet helper generating wrong markdown syntax when replacing a Slint TextEdit selection
#[test]
fn snippet_for_selection() {
    assert_eq!(md::format_snippet_for_selection("hi", FormatOp::Bold), "**hi**");
    assert_eq!(md::format_snippet_for_selection("hi", FormatOp::Italic), "*hi*");
    assert_eq!(md::format_snippet_for_selection("hi", FormatOp::Strike), "~~hi~~");
    assert_eq!(md::format_snippet_for_selection("сайт", FormatOp::Link), "[сайт](https://)");
    assert_eq!(md::format_snippet_for_selection("a+b", FormatOp::Formula), "$a+b$");
    assert!(md::format_snippet_for_selection("", FormatOp::Table).contains('|'));
}

// ---------- note_preview_title ----------

// catches: collapsed note strip displaying raw markdown punctuation (`#`, `**`, `- [ ]`, `>`) or leading blank lines instead of clean title text
#[test]
fn preview_title_strips_markers() {
    assert_eq!(md::note_preview_title("# Покупки\n- молоко", false), "Покупки");
    assert_eq!(md::note_preview_title("\n\n**Bold** text", true), "Bold text");
    assert_eq!(md::note_preview_title("- [ ] task one\n", true), "task one");
    assert_eq!(md::note_preview_title("> quote", true), "quote");
}

// catches: collapsed empty/whitespace note showing a blank title instead of localized fallback ("Заметка" / "Note")
#[test]
fn preview_title_fallback() {
    assert_eq!(md::note_preview_title("", false), "یادداشت");
    assert_eq!(md::note_preview_title("", true), "Note");
    assert_eq!(md::note_preview_title("  \n \t\n", true), "Note");
}

// ---------- math: parse_tex ----------

fn opt(x: &Option<Box<MathNode>>) -> Vec<&MathNode> {
    x.as_deref().into_iter().collect()
}

fn kids(n: &MathNode) -> Vec<&MathNode> {
    let o = opt;
    match n {
        MathNode::Row(v) => v.iter().collect(),
        MathNode::Sym(_) | MathNode::Num(_) | MathNode::Text(_) | MathNode::Func(_) => vec![],
        MathNode::Frac(a, b) => vec![a.as_ref(), b.as_ref()],
        MathNode::Sqrt { index, body } => o(index).into_iter().chain([body.as_ref()]).collect(),
        MathNode::Scripts { base, sub, sup } => [base.as_ref()].into_iter().chain(o(sub)).chain(o(sup)).collect(),
        MathNode::BigOp { sub, sup, .. } => o(sub).into_iter().chain(o(sup)).collect(),
        MathNode::Fenced { body, .. } | MathNode::Accent { body, .. } => vec![body.as_ref()],
        MathNode::Matrix { rows, .. } => rows.iter().flatten().collect(),
    }
}

fn find<'a>(n: &'a MathNode, f: &dyn Fn(&MathNode) -> bool) -> Option<&'a MathNode> {
    if f(n) {
        return Some(n);
    }
    kids(n).into_iter().find_map(|k| find(k, f))
}

fn has(n: &MathNode, f: &dyn Fn(&MathNode) -> bool) -> bool {
    find(n, f).is_some()
}

fn sym(s: &'static str) -> impl Fn(&MathNode) -> bool {
    move |n| matches!(n, MathNode::Sym(x) if x == s)
}

fn num(s: &'static str) -> impl Fn(&MathNode) -> bool {
    move |n| matches!(n, MathNode::Num(x) if x == s)
}

// catches: swapping numerator/denominator or failing to parse two braced arguments of \frac{a}{b}
#[test]
fn tex_fraction() {
    let n = math::parse_tex("\\frac{a}{b}");
    let f = find(&n, &|n| matches!(n, MathNode::Frac(..))).expect("Frac");
    let MathNode::Frac(a, b) = f else { unreachable!() };
    assert!(has(a, &sym("a")) && has(b, &sym("b")));
}

// catches: ignoring optional [n] root index in \sqrt[3]{y} or misparsing plain \sqrt{x}
#[test]
fn tex_roots() {
    let n = math::parse_tex("\\sqrt{x}");
    assert!(has(&n, &|n| matches!(n, MathNode::Sqrt { index: None, body } if has(body, &sym("x")))));
    let n = math::parse_tex("\\sqrt[3]{y}");
    assert!(has(&n, &|n| matches!(n, MathNode::Sqrt { index: Some(i), body } if has(i, &num("3")) && has(body, &sym("y")))));
}

// catches: dropping second script on combined x_1^2 or failing to group multi-token subscripts like a_{i,j}
#[test]
fn tex_scripts() {
    let n = math::parse_tex("x^2");
    assert!(has(&n, &|n| matches!(n, MathNode::Scripts { base, sub: None, sup: Some(s) } if has(base, &sym("x")) && has(s, &num("2")))));
    let n = math::parse_tex("a_{i,j}");
    assert!(has(&n, &|n| matches!(n, MathNode::Scripts { sub: Some(s), sup: None, .. } if has(s, &sym("i")) && has(s, &sym("j")))));
    let n = math::parse_tex("x_1^2");
    assert!(has(&n, &|n| matches!(n, MathNode::Scripts { sub: Some(_), sup: Some(_), .. })));
}

// catches: parsing \sum/\prod/\int/\lim as ordinary symbols instead of BigOp with attached lower/upper limits
#[test]
fn tex_big_operators() {
    let n = math::parse_tex("\\sum_{i=1}^{n} i");
    assert!(has(&n, &|n| matches!(n, MathNode::BigOp { op, sub: Some(s), sup: Some(p) } if op == "∑" && has(s, &num("1")) && has(p, &sym("n")))));
    assert!(has(&math::parse_tex("\\prod_{k} k"), &|n| matches!(n, MathNode::BigOp { op, .. } if op == "∏")));
    assert!(has(&math::parse_tex("\\int_0^1 x dx"), &|n| matches!(n, MathNode::BigOp { op, sub: Some(_), sup: Some(_) } if op == "∫")));
    let n = math::parse_tex("\\lim_{x \\to 0} f");
    assert!(has(&n, &|n| matches!(n, MathNode::BigOp { op, sub: Some(s), .. } if op == "lim" && has(s, &sym("→")))));
}

// catches: missing Greek letters or mathematical operator command mappings (e.g. case-sensitive \omega vs \Omega or \le/\ge/\to)
#[test]
fn tex_symbols() {
    let table = [
        ("\\alpha", "α"),
        ("\\beta", "β"),
        ("\\pi", "π"),
        ("\\omega", "ω"),
        ("\\Omega", "Ω"),
        ("\\Alpha", "Α"),
        ("\\infty", "∞"),
        ("\\pm", "±"),
        ("\\mp", "∓"),
        ("\\times", "×"),
        ("\\div", "÷"),
        ("\\le", "≤"),
        ("\\ge", "≥"),
        ("\\ne", "≠"),
        ("\\approx", "≈"),
        ("\\equiv", "≡"),
        ("\\to", "→"),
        ("\\Rightarrow", "⇒"),
        ("\\leftrightarrow", "↔"),
        ("\\in", "∈"),
        ("\\notin", "∉"),
        ("\\subset", "⊂"),
        ("\\cup", "∪"),
        ("\\cap", "∩"),
        ("\\forall", "∀"),
        ("\\exists", "∃"),
        ("\\partial", "∂"),
        ("\\nabla", "∇"),
    ];
    for (cmd, ch) in table {
        let n = math::parse_tex(cmd);
        assert!(has(&n, &|n| matches!(n, MathNode::Sym(x) if x == ch)), "{cmd} -> {ch}: {n:?}");
    }
    assert!(has(&math::parse_tex("a \\cdot b"), &|n| matches!(n, MathNode::Sym(x) if x == "⋅" || x == "·")));
}

// catches: rendering \sin/\cos/\tan/\log/\ln as italicized variable products instead of upright Func nodes
#[test]
fn tex_functions() {
    for f in ["sin", "cos", "tan", "log", "ln"] {
        let n = math::parse_tex(&format!("\\{f} x"));
        assert!(has(&n, &|n| matches!(n, MathNode::Func(x) if x == f)), "{f}: {n:?}");
    }
}

// catches: broken parsing of \left/\right fences, pmatrix/bmatrix rows & columns, \hat/\bar/\vec accents, or Cyrillic inside \text{...}
#[test]
fn tex_fences_matrices_accents_text() {
    let n = math::parse_tex("\\left( \\frac{1}{2} \\right)");
    assert!(has(&n, &|n| matches!(n, MathNode::Fenced { open, close, body } if open == "(" && close == ")" && has(body, &|b| matches!(b, MathNode::Frac(..))))));
    let n = math::parse_tex("\\left[ x \\right]");
    assert!(has(&n, &|n| matches!(n, MathNode::Fenced { open, close, .. } if open == "[" && close == "]")));
    let n = math::parse_tex("\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}");
    let m = find(&n, &|n| matches!(n, MathNode::Matrix { .. })).expect("matrix");
    let MathNode::Matrix { open, close, rows } = m else { unreachable!() };
    assert_eq!((open.as_str(), close.as_str()), ("(", ")"));
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.len() == 2));
    assert!(has(&rows[1][1], &num("4")));
    let n = math::parse_tex("\\begin{bmatrix} a & b \\end{bmatrix}");
    assert!(has(&n, &|n| matches!(n, MathNode::Matrix { open, close, rows } if open == "[" && close == "]" && rows.len() == 1)));
    for a in ["hat", "bar", "vec"] {
        let n = math::parse_tex(&format!("\\{a}{{x}}"));
        assert!(has(&n, &|n| matches!(n, MathNode::Accent { accent, body } if accent == a && has(body, &sym("x")))), "{a}");
    }
    let n = math::parse_tex("\\text{если } x > 0");
    assert!(has(&n, &|n| matches!(n, MathNode::Text(t) if t == "если ")));
}

// catches: infinite recursion, panic, or zero-sized/mismatched RGBA buffer when user types incomplete/broken TeX
#[test]
fn tex_malformed_never_panics() {
    for s in ["\\frac{1", "\\sqrt{", "$$", "\\", "}{", "x^", "_", "\\left( x", "\\right)", "\\begin{pmatrix} 1 &", "\\end{bmatrix}", "\\unknowncmd{x}", "{{{{", "}}}}", "\\frac", "\\sqrt[", "", "   ", "\\text{", "a^^b", "\u{0}"] {
        let _ = math::parse_tex(s);
        let img = math::render_math_rgba(s, 20.0, false);
        assert!(img.width >= 1 && img.height >= 1, "{s:?}");
        assert_eq!(img.rgba.len(), (img.width * img.height * 4) as usize, "{s:?}");
    }
}

// ---------- math: render ----------

fn ink(img: &math::MathImage) -> usize {
    img.rgba.chunks_exact(4).filter(|c| c[3] > 64).count()
}

fn valid(img: &math::MathImage) {
    assert!(img.width >= 1 && img.height >= 1);
    assert_eq!(img.rgba.len(), (img.width * img.height * 4) as usize);
    assert!(img.baseline <= img.height);
}

// catches: GDI text rasterizer drawing a blank transparent image (missing alpha channel extraction) or zero baseline
#[test]
fn render_simple_var_visible() {
    let img = math::render_math_rgba("x", 24.0, false);
    valid(&img);
    assert!(ink(&img) > 10, "glyph pixels drawn");
    assert!(img.baseline > 0, "baseline below the top for a letter");
}

// catches: unreadable dark-on-dark formulas in dark theme, or premultiplied alpha edges producing dark halos around light glyphs
#[test]
fn render_ink_color_follows_theme_straight_alpha() {
    let light = math::render_math_rgba("x+y=z", 32.0, false);
    let dark = math::render_math_rgba("x+y=z", 32.0, true);
    valid(&light);
    valid(&dark);
    let avg = |img: &math::MathImage| {
        let v: Vec<u32> = img.rgba.chunks_exact(4).filter(|c| c[3] > 200).map(|c| (c[0] as u32 + c[1] as u32 + c[2] as u32) / 3).collect();
        assert!(!v.is_empty(), "opaque ink exists");
        v.iter().sum::<u32>() / v.len() as u32
    };
    assert!(avg(&light) < 110, "dark ink on light theme");
    assert!(avg(&dark) > 150, "light ink on dark theme");
    // straight alpha: antialiased edge pixels keep the ink color (not darkened by alpha)
    let edges: Vec<&[u8]> = dark.rgba.chunks_exact(4).filter(|c| c[3] > 20 && c[3] < 180).collect();
    assert!(!edges.is_empty(), "antialiased edges exist");
    let bright = edges.iter().filter(|c| c[0].max(c[1]).max(c[2]) > 150).count();
    assert!(bright * 10 >= edges.len() * 8, "edge pixels must be straight (not premultiplied): {bright}/{}", edges.len());
}

// catches: rendering \frac{a}{b} flat on one line or forgetting to draw the horizontal fraction bar
#[test]
fn render_fraction_taller_with_bar() {
    let a = math::render_math_rgba("a", 24.0, false);
    let f = math::render_math_rgba("\\frac{a}{b}", 24.0, false);
    valid(&f);
    assert!(f.height as f32 > a.height as f32 * 1.5, "fraction {} vs var {}", f.height, a.height);
    let w = f.width as usize;
    let has_bar = (0..f.height as usize).any(|y| (0..w).filter(|x| f.rgba[(y * w + x) * 4 + 3] > 128).count() * 10 >= w * 6);
    assert!(has_bar, "fraction bar = a row with ink across most of the width");
}

// catches: radical hook overlapping the radicand instead of reserving horizontal width for the √ symbol
#[test]
fn render_root_wider_than_radicand() {
    let x = math::render_math_rgba("x", 24.0, false);
    let r = math::render_math_rgba("\\sqrt{x}", 24.0, false);
    valid(&r);
    assert!(r.width > x.width + 4, "radical sign adds width: {} vs {}", r.width, x.width);
}

// catches: collapsing BigOp limits or multi-row matrix rows onto a single baseline height
#[test]
fn render_big_op_and_matrix_are_tall() {
    let x = math::render_math_rgba("x", 24.0, false);
    let s = math::render_math_rgba("\\sum_{i=1}^{n} i", 24.0, false);
    let m1 = math::render_math_rgba("\\begin{pmatrix} 1 & 2 \\end{pmatrix}", 24.0, false);
    let m2 = math::render_math_rgba("\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}", 24.0, false);
    assert!(s.height > x.height * 3 / 2, "limits above/below");
    assert!(m2.height > m1.height + 8, "two rows taller than one");
}

// catches: hardcoded GDI font height ignoring the font_px parameter (breaking HiDPI scaling of formulas)
#[test]
fn render_scales_with_font() {
    let a = math::render_math_rgba("x^2", 16.0, false);
    let b = math::render_math_rgba("x^2", 48.0, false);
    assert!(b.height > a.height * 2 && b.width > a.width * 2);
}

// catches: ANSI/ASCII-only font selection failing to draw Cyrillic inside \text{...} or returning 0x0 image on empty formula
#[test]
fn render_cyrillic_text_and_empty() {
    let t = math::render_math_rgba("\\text{привет} = 1", 20.0, true);
    valid(&t);
    assert!(ink(&t) > 20);
    let e = math::render_math_rgba("", 20.0, false);
    valid(&e);
}

// ---------- QA Run 1 regression tests ----------

// catches: Cambria Math OpenType vertical metrics inflating glyph boxes 4-5x and making formulas unreadable or clipping integral limits
#[test]
fn render_math_compact_heights() {
    let fr = math::render_math_rgba("\\frac{1}{2}", 16.0, true);
    valid(&fr);
    assert!(fr.height <= 48, "frac height {} must be <= 48", fr.height);

    let sum = math::render_math_rgba("\\sum_{i=1}^{n} i", 16.0, true);
    valid(&sum);
    assert!(sum.height <= 64, "sum height {} must be <= 64", sum.height);

    let sq = math::render_math_rgba("\\sqrt{x}", 16.0, true);
    valid(&sq);
    assert!(sq.height <= 40, "sqrt height {} must be <= 40", sq.height);

    let intg = math::render_math_rgba("\\int_0^1 x", 16.0, true);
    valid(&intg);
    assert!(intg.height <= 64, "int height {} must be <= 64", intg.height);
    let w = intg.width as usize;
    let h = intg.height as usize;
    let upper_ink = (0..h / 3).any(|y| (0..w).any(|x| intg.rgba[(y * w + x) * 4 + 3] > 64));
    let lower_ink = (h * 2 / 3..h).any(|y| (0..w).any(|x| intg.rgba[(y * w + x) * 4 + 3] > 64));
    assert!(upper_ink, "integral upper third must have visible ink (upper limit/end not clipped)");
    assert!(lower_ink, "integral lower third must have visible ink (lower limit/end not clipped)");
}

// catches: Table toolbar button deleting selected text or omitting a trailing blank line so subsequent typed text gets swallowed into the GFM table
#[test]
fn table_preserves_selection_and_trailing_blank_line() {
    let assert_after_table = |src: &str, label: &str| {
        let doc = md::parse_markdown(src);
        let ti = doc
            .blocks
            .iter()
            .position(|b| matches!(b, MdBlock::Table { header, rows, .. } if header.len() == 2 && !rows.is_empty()))
            .unwrap_or_else(|| panic!("{label}: expected 2-column GFM table in {doc:?} from {src:?}"));
        match doc.blocks.get(ti + 1) {
            Some(MdBlock::Paragraph { spans }) if plain(spans).contains("after") => {}
            other => panic!("{label}: expected Paragraph containing 'after' after table, got {other:?} in {doc:?} from {src:?}"),
        }
    };

    let snip = md::format_snippet_for_selection("hello", FormatOp::Table);
    assert!(snip.contains("hello"), "Table snippet must preserve selection: {snip:?}");
    let d = md::parse_markdown(&snip);
    assert!(
        d.blocks.iter().any(|b| matches!(b, MdBlock::Table { header, rows, .. } if header.len() == 2 && !rows.is_empty())),
        "Table snippet must parse as 2-column GFM table: {d:?}"
    );
    let with_after = format!("{snip}after");
    assert_after_table(&with_after, "selection snippet");

    let empty_snip = md::format_snippet_for_selection("", FormatOp::Table);
    assert_after_table(&format!("{empty_snip}after"), "empty snippet");

    let (out, s, e) = md::apply_format("hello", 0, 5, FormatOp::Table);
    assert!(out.contains("hello"), "apply_format Table must preserve selection: {out:?}");
    assert_eq!(s, e, "cursor must collapse after Table insertion: ({s}, {e})");
    let inserted = format!("{}{}{}", &out[..s], "after", &out[e..]);
    assert_after_table(&inserted, "apply_format");
}

// catches: empty-selection Formula toolbar insertion inserting "$x$" instead of cursor-ready "$$"
#[test]
fn formula_empty_snippet_is_cursor_ready() {
    assert_eq!(md::format_snippet_for_selection("", FormatOp::Formula), "$$");
}
