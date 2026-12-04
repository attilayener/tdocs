//! HTML -> tdocs page text (hand-rolled, no HTML-parsing crate): used by `tdocs add` for local
//! `.html`/`.htm` files and fetched web pages. Modeled on `tools/htmltext.py`'s `Converter`, but
//! scoped down for generic pages (no site-specific capture predicate or class/id skip-lists):
//! the whole document is scanned, `ALWAYS_SKIP` subtrees and hidden elements are dropped, and
//! block-level content (headings, paragraphs, lists, tables, blockquotes, pre) is emitted in the
//! same man-page-page shape `markdown::convert` produces.

use crate::format::{collapse_blanks, decode_entities, ensure_title_heading, table, HEADING_MARK, IND};
use crate::style::{self, strip, wrap, BOLD, CODE, ITALIC};

/// Separates the cells of a row while its table is still open.
const CELL: &str = "\u{1f}";

const ALWAYS_SKIP: &[&str] = &["script", "style", "head", "title", "nav", "svg", "button", "noscript", "template"];
const VOID_TAGS: &[&str] =
    &["br", "img", "hr", "input", "meta", "link", "area", "base", "col", "embed", "source", "track", "wbr"];

enum Token<'a> {
    Open(String, Vec<(String, String)>),
    Close(String),
    Text(&'a str),
}

/// Converts one HTML document to tdocs page text. `label` is the 40-padded path + pack-name
/// header line (same as `markdown::convert`'s `label`); `title_fallback` titles the page when no
/// heading is found (or content precedes the first one).
pub fn convert(html: &str, label: &str, title_fallback: &str) -> Result<String, String> {
    convert_marked(html, label, title_fallback).map(|page| strip(&page).into_owned())
}

/// [`convert`], keeping the marks of [`crate::style`] for emphasis, code and pictures.
pub fn convert_marked(html: &str, label: &str, title_fallback: &str) -> Result<String, String> {
    let html: String = html.chars().filter(|&ch| !style::is_mark(ch)).collect();
    let html: &str = &html;
    let mut out = scan(main_of(html));
    if out.is_empty() {
        out = scan(html);
    }
    if out.is_empty() {
        return Err("no extractable text".to_string());
    }
    ensure_title_heading(&mut out, title_fallback);
    Ok(collapse_blanks(&format!("{label}\n\n{}\n", out.join("\n"))))
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Transparent,
    Skip,
    Heading,
    Para,
    Pre,
    Li,
    Quote,
    DtDd,
    Cell,
    Row,
    Table,
    ListMarker,
}

struct Frame {
    tag: String,
    kind: Kind,
    text: String,
    cells: Vec<String>,
    depth: usize,
}

/// The element holding a page's content without its menus and pop-ups: `<main>`, an element with
/// `role="main"`, or a lone `<article>`; else everything.
fn main_of(html: &str) -> &str {
    let lower = html.to_ascii_lowercase();
    let opens = |at: usize, name: &str| lower[at + name.len() + 1..].starts_with(|c: char| c == '>' || c.is_ascii_whitespace());

    if let Some(start) = lower.match_indices("<main").map(|m| m.0).find(|&at| opens(at, "main")) {
        return element_at(html, &lower, start, "main");
    }
    for (at, _) in lower.match_indices('<') {
        if let Some((name, attrs, _)) = tag_parts(&lower, at) {
            if name != "main" && role_is_main(&attrs) {
                return element_at(html, &lower, at, &name);
            }
        }
    }
    let articles: Vec<usize> = lower.match_indices("<article").map(|m| m.0).filter(|&at| opens(at, "article")).collect();
    if let [start] = articles[..] {
        return element_at(html, &lower, start, "article");
    }
    html
}

fn element_at<'a>(html: &'a str, lower: &str, start: usize, name: &str) -> &'a str {
    let close = format!("</{name}>");
    let end = lower.rfind(&close).filter(|&end| end > start).unwrap_or(html.len());
    &html[start..end]
}

/// The tag name, its attributes and the index after the opening tag at `at`.
fn tag_parts(lower: &str, at: usize) -> Option<(String, String, usize)> {
    let end = lower.get(at + 1..)?.find('>')? + at + 1;
    let inner = &lower[at + 1..end];
    if inner.starts_with('/') || inner.starts_with('!') {
        return None;
    }
    let name_end = inner.find(|c: char| c.is_ascii_whitespace() || c == '/').unwrap_or(inner.len());
    let name = &inner[..name_end];
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    Some((name.to_string(), inner[name_end..].to_string(), end + 1))
}

fn role_is_main(attrs: &str) -> bool {
    let c: Vec<char> = attrs.chars().collect();
    for i in 0..c.len() {
        if !c[i..].starts_with(&['r', 'o', 'l', 'e']) {
            continue;
        }
        if i > 0 && !c[i - 1].is_ascii_whitespace() {
            continue;
        }
        let mut at = i + 4;
        while c.get(at).is_some_and(|ch| ch.is_ascii_whitespace()) {
            at += 1;
        }
        if c.get(at) != Some(&'=') {
            continue;
        }
        at += 1;
        while c.get(at).is_some_and(|ch| ch.is_ascii_whitespace()) {
            at += 1;
        }
        let quote = c.get(at).copied().filter(|ch| *ch == '"' || *ch == '\'');
        if quote.is_some() {
            at += 1;
        }
        let value: String = c[at..]
            .iter()
            .take_while(|&&ch| quote.is_some_and(|q| ch != q) || (quote.is_none() && !ch.is_ascii_whitespace() && ch != '>'))
            .collect();
        if value.eq_ignore_ascii_case("main") {
            return true;
        }
    }
    false
}

fn scan(html: &str) -> Vec<String> {
    let mut stack = vec![Frame { tag: String::new(), kind: Kind::Transparent, text: String::new(), cells: Vec::new(), depth: 0 }];
    let mut skip_depth = 0usize;
    let mut out: Vec<String> = Vec::new();
    for tok in tokenize(html) {
        match tok {
            Token::Open(tag, attrs) => open(&mut stack, &mut skip_depth, &mut out, tag, attrs),
            Token::Close(tag) => close(&mut stack, &mut skip_depth, &mut out, &tag),
            Token::Text(t) => {
                if skip_depth == 0 {
                    let decoded = decode_entities(t);
                    if let Some(top) = stack.last_mut() {
                        if !matches!(top.kind, Kind::Row | Kind::Table | Kind::ListMarker) {
                            top.text.push_str(&decoded);
                        }
                    }
                }
            }
        }
    }
    while stack.len() > 1 {
        let frame = stack.pop().unwrap();
        close_frame(frame, &mut stack, &mut skip_depth, &mut out);
    }
    let root = stack.pop().unwrap();
    let t = normalize_ws(&root.text);
    if !t.is_empty() {
        flush_line(&mut out, &t);
    }
    while out.last().map_or(false, |l| l.is_empty()) {
        out.pop();
    }
    out
}

fn is_skip(tag: &str, attrs: &[(String, String)]) -> bool {
    if ALWAYS_SKIP.contains(&tag) {
        return true;
    }
    attrs.iter().any(|(k, v)| {
        (k == "aria-hidden" && v.eq_ignore_ascii_case("true"))
            || k == "hidden"
            || (k == "style" && v.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase().contains("display:none"))
    })
}

fn classify(tag: &str) -> Kind {
    match tag {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Kind::Heading,
        "p" => Kind::Para,
        "pre" => Kind::Pre,
        "blockquote" => Kind::Quote,
        "li" => Kind::Li,
        "dt" | "dd" => Kind::DtDd,
        "tr" => Kind::Row,
        "td" | "th" => Kind::Cell,
        "table" => Kind::Table,
        "ul" | "ol" => Kind::ListMarker,
        _ => Kind::Transparent,
    }
}

fn open(stack: &mut Vec<Frame>, skip_depth: &mut usize, out: &mut Vec<String>, tag: String, attrs: Vec<(String, String)>) {
    if *skip_depth > 0 {
        stack.push(Frame { tag, kind: Kind::Transparent, text: String::new(), cells: Vec::new(), depth: 0 });
        return;
    }
    if is_skip(&tag, &attrs) {
        *skip_depth += 1;
        stack.push(Frame { tag, kind: Kind::Skip, text: String::new(), cells: Vec::new(), depth: 0 });
        return;
    }
    if tag == "img" && !stack.iter().any(|f| matches!(f.kind, Kind::Cell | Kind::Pre | Kind::Heading)) {
        let value = |name: &str| attrs.iter().find(|(k, _)| k == name).map(|(_, v)| decode_entities(v));
        if let Some(address) = value("src").filter(|v| !v.is_empty() && !v.starts_with("data:")) {
            flush_pending(stack, out);
            blank(out);
            out.push(crate::markdown::picture(&value("alt").unwrap_or_default(), &address));
            out.push(String::new());
        }
    }
    if tag == "br" {
        if let Some(top) = stack.last_mut() {
            top.text.push(' ');
        }
        stack.push(Frame { tag, kind: Kind::Transparent, text: String::new(), cells: Vec::new(), depth: 0 });
        return;
    }
    let kind = classify(&tag);
    // A real block opening inside a still-accumulating container (a <li>/<p>/div-like wrapper
    // with pending inline text) must flush that text as its own line first, so e.g. a nested
    // <ul> inside "<li>second item<ul>...</ul></li>" doesn't emit before "second item" itself.
    if kind != Kind::Transparent {
        flush_pending(stack, out);
    }
    let depth = match kind {
        Kind::Li => stack.iter().filter(|f| f.kind == Kind::ListMarker).count(),
        Kind::Quote => stack.iter().filter(|f| f.kind == Kind::Quote).count() + 1,
        _ => 0,
    };
    if kind == Kind::ListMarker && !stack.iter().any(|f| f.kind == Kind::ListMarker) {
        blank(out);
    }
    stack.push(Frame { tag, kind, text: String::new(), cells: Vec::new(), depth });
}

/// Emits the current top frame's pending inline text as its own line right now (and clears its
/// buffer), without popping it -- used when a nested block is about to open inside it.
fn flush_pending(stack: &mut [Frame], out: &mut Vec<String>) {
    let Some(top) = stack.last_mut() else { return };
    if matches!(top.kind, Kind::Cell | Kind::Row | Kind::Table | Kind::ListMarker | Kind::Skip | Kind::Pre) {
        return;
    }
    let t = normalize_ws(&top.text);
    if t.is_empty() {
        return;
    }
    let kind = top.kind;
    let depth = top.depth;
    top.text.clear();
    match kind {
        Kind::Heading => heading(out, &t),
        Kind::Li => out.push(format!("{IND}{}* {t}", "  ".repeat(depth))),
        Kind::Quote => {
            out.push(format!("{IND}> {t}"));
            out.push(String::new());
        }
        Kind::DtDd => {
            out.push(format!("{IND}  {t}"));
            out.push(String::new());
        }
        Kind::Para | Kind::Transparent => flush_line(out, &t),
        _ => unreachable!(),
    }
}

fn close(stack: &mut Vec<Frame>, skip_depth: &mut usize, out: &mut Vec<String>, tag: &str) {
    let Some(pos) = stack.iter().rposition(|f| f.tag == tag) else { return };
    while stack.len() > pos {
        let frame = stack.pop().unwrap();
        close_frame(frame, stack, skip_depth, out);
    }
}

fn close_frame(frame: Frame, stack: &mut [Frame], skip_depth: &mut usize, out: &mut Vec<String>) {
    match frame.kind {
        Kind::Skip => *skip_depth = skip_depth.saturating_sub(1),
        Kind::Heading => {
            let t = normalize_ws(&frame.text);
            if !t.is_empty() {
                heading(out, &t);
            }
        }
        Kind::Para => {
            let t = normalize_ws(&frame.text);
            if !t.is_empty() {
                flush_line(out, &t);
            }
        }
        Kind::Pre => emit_pre(out, &frame.text),
        Kind::Li => {
            let t = normalize_ws(&frame.text);
            if !t.is_empty() {
                out.push(format!("{IND}{}* {t}", "  ".repeat(frame.depth)));
            }
        }
        Kind::Quote => {
            let t = normalize_ws(&frame.text);
            if !t.is_empty() {
                out.push(format!("{IND}> {t}"));
                out.push(String::new());
            }
        }
        Kind::DtDd => {
            let t = normalize_ws(&frame.text);
            if !t.is_empty() {
                out.push(format!("{IND}  {t}"));
                out.push(String::new());
            }
        }
        Kind::Cell => {
            let t = normalize_ws(&frame.text);
            if let Some(parent) = stack.last_mut() {
                if parent.kind == Kind::Row {
                    parent.cells.push(t);
                }
            }
        }
        Kind::Row => {
            if frame.cells.iter().all(String::is_empty) {
                return;
            }
            // rows wait in their table until it closes, so that the columns can be measured
            match stack.iter_mut().rev().find(|f| f.kind == Kind::Table) {
                Some(parent) => parent.cells.push(frame.cells.join(CELL)),
                None => out.extend(table(&[frame.cells])),
            }
        }
        Kind::Table => {
            let rows: Vec<Vec<String>> = frame.cells.iter().map(|row| row.split(CELL).map(String::from).collect()).collect();
            if !rows.is_empty() {
                blank(out);
                out.extend(table(&rows));
                blank(out);
            }
        }
        // the outermost list ends: set it apart from what follows
        Kind::ListMarker => {
            if !stack.iter().any(|f| f.kind == Kind::ListMarker) {
                blank(out);
            }
        }
        Kind::Transparent => {
            let marks = match frame.tag.as_str() {
                "b" | "strong" => Some(BOLD),
                "i" | "em" => Some(ITALIC),
                "code" => Some(CODE),
                _ => None,
            };
            // preformatted text is marked line by line when it is written out
            let marks = marks.filter(|_| !stack.iter().any(|f| f.kind == Kind::Pre));
            if let Some(parent) = stack.last_mut() {
                if !matches!(parent.kind, Kind::Row | Kind::Table | Kind::ListMarker | Kind::Skip) {
                    match marks {
                        Some(marks) => parent.text.push_str(&wrap(&frame.text, marks)),
                        None => parent.text.push_str(&frame.text),
                    }
                }
            }
        }
    }
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn blank(out: &mut Vec<String>) {
    if out.last().map_or(false, |l| !l.is_empty()) {
        out.push(String::new());
    }
}

fn heading(out: &mut Vec<String>, text: &str) {
    blank(out);
    out.push(format!("{IND}{HEADING_MARK}{}", strip(text)));
    out.push(String::new());
}

fn flush_line(out: &mut Vec<String>, text: &str) {
    blank(out);
    out.push(format!("{IND}{text}"));
    out.push(String::new());
}

fn emit_pre(out: &mut Vec<String>, raw: &str) {
    let decoded = decode_entities(raw);
    let decoded = decoded.strip_prefix('\n').unwrap_or(&decoded);
    if decoded.trim().is_empty() {
        return;
    }
    blank(out);
    for line in decoded.trim_end_matches('\n').split('\n') {
        out.push(if line.is_empty() { String::new() } else { format!("{IND}  {}", wrap(line, CODE)) });
    }
    blank(out);
}

/// Tiny tag scanner: open/close/void tags and text runs, skipping comments/doctypes. Tolerant of
/// unterminated tags (stops at end of input rather than panicking).
fn tokenize(html: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let n = html.len();
    let bytes = html.as_bytes();
    while i < n {
        if bytes[i] == b'<' {
            if html[i..].starts_with("<!--") {
                i += html[i..].find("-->").map(|p| p + 3).unwrap_or(n - i);
                continue;
            }
            if html[i..].starts_with("<!") || html[i..].starts_with("<?") {
                i += html[i..].find('>').map(|p| p + 1).unwrap_or(n - i);
                continue;
            }
            let mut j = i + 1;
            let mut in_quote: Option<u8> = None;
            while j < n {
                let b = bytes[j];
                if let Some(q) = in_quote {
                    if b == q {
                        in_quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    in_quote = Some(b);
                } else if b == b'>' {
                    break;
                }
                j += 1;
            }
            if j >= n {
                break;
            }
            let raw = &html[i + 1..j];
            i = j + 1;
            if let Some(name) = raw.strip_prefix('/') {
                let name = name.trim().split(char::is_whitespace).next().unwrap_or("").to_ascii_lowercase();
                if !name.is_empty() {
                    out.push(Token::Close(name));
                }
                continue;
            }
            let self_close = raw.trim_end().ends_with('/');
            let raw_trim = raw.trim_end().trim_end_matches('/');
            let mut parts = raw_trim.splitn(2, char::is_whitespace);
            let name = parts.next().unwrap_or("").to_ascii_lowercase();
            if name.is_empty() || !name.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
                continue;
            }
            let attrs = parse_attrs(parts.next().unwrap_or(""));
            out.push(Token::Open(name.clone(), attrs));
            if self_close || VOID_TAGS.contains(&name.as_str()) {
                out.push(Token::Close(name));
            }
            continue;
        }
        let end = html[i..].find('<').map(|p| i + p).unwrap_or(n);
        if end > i {
            out.push(Token::Text(&html[i..end]));
        }
        i = end;
    }
    out
}

fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let c: Vec<char> = s.chars().collect();
    let n = c.len();
    let mut i = 0;
    while i < n {
        while i < n && c[i].is_whitespace() {
            i += 1;
        }
        if i >= n {
            break;
        }
        let start = i;
        while i < n && c[i] != '=' && !c[i].is_whitespace() {
            i += 1;
        }
        let name: String = c[start..i].iter().collect::<String>().to_ascii_lowercase();
        while i < n && c[i].is_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < n && c[i] == '=' {
            i += 1;
            while i < n && c[i].is_whitespace() {
                i += 1;
            }
            if i < n && (c[i] == '"' || c[i] == '\'') {
                let q = c[i];
                i += 1;
                let vstart = i;
                while i < n && c[i] != q {
                    i += 1;
                }
                value = c[vstart..i].iter().collect();
                if i < n {
                    i += 1;
                }
            } else {
                let vstart = i;
                while i < n && !c[i].is_whitespace() {
                    i += 1;
                }
                value = c[vstart..i].iter().collect();
            }
        }
        if !name.is_empty() {
            out.push((name, value));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(html: &str) -> String {
        convert(html, "label", "fallback").unwrap()
    }

    #[test]
    fn heading_and_paragraph() {
        let t = page("<h1>Title</h1><p>body text</p>");
        assert!(t.contains(&format!("{IND}{HEADING_MARK}Title")));
        assert!(t.contains(&format!("{IND}body text")));
    }

    #[test]
    fn skips_script_and_style() {
        let t = page("<script>evil()</script><style>.x{}</style><p>keep</p>");
        assert!(t.contains("keep"));
        assert!(!t.contains("evil"));
    }

    #[test]
    fn skips_nested_nav() {
        let t = page("<nav><ul><li>skip me</li></ul></nav><p>keep</p>");
        assert!(t.contains("keep"));
        assert!(!t.contains("skip me"));
    }

    #[test]
    fn skips_hidden_attrs() {
        let t = page(r#"<div aria-hidden="true"><p>a</p></div><div hidden><p>b</p></div><p>keep</p>"#);
        assert!(t.contains("keep"));
        assert!(!t.contains(&format!("{IND}a")));
        assert!(!t.contains(&format!("{IND}b")));
    }

    #[test]
    fn only_the_content_of_main_is_kept() {
        let t = page(r#"<div><h2>Keyboard shortcuts</h2></div><mainframe></mainframe><main class="x"><h1>Real</h1><p>text</p><p style="display: none">gone</p></main><footer>foot</footer>"#);
        assert!(t.contains("Real") && t.contains("text"), "{t}");
        assert!(!t.contains("Keyboard") && !t.contains("foot") && !t.contains("gone"), "{t}");
    }

    #[test]
    fn role_main_and_a_lone_article_are_used_as_the_content() {
        let t = page(r#"<nav>menu</nav><div role='main'><h1>Real</h1><p>text</p></div><footer>foot</footer>"#);
        assert!(t.contains("Real") && t.contains("text"), "{t}");
        assert!(!t.contains("menu") && !t.contains("foot"), "{t}");

        let t = page(r#"<header>menu</header><article class="post"><h2>Story</h2><p>body</p></article><footer>foot</footer>"#);
        assert!(t.contains("Story") && t.contains("body"), "{t}");
        assert!(!t.contains("menu") && !t.contains("foot"), "{t}");

        // several articles are not one page's content: keep everything
        let t = page(r#"<article>one</article><article>two</article>"#);
        assert!(t.contains("one") && t.contains("two"), "{t}");
    }

    #[test]
    fn table_row_join() {
        let t = page("<table><tr><th>Name</th><th>Size</th></tr><tr><td>large</td><td></td></tr></table>");
        assert!(t.contains("Name  │ Size
"), "{t}");
        assert!(t.contains("──────┼─────
"), "{t}");
        // an empty cell keeps its column
        assert!(t.contains("large │
"), "{t}");
    }

    #[test]
    fn nested_lists_depth() {
        let t = page("<ul><li>a<ul><li>b</li></ul></li></ul>");
        assert!(t.contains("* a"));
        assert!(t.contains("  * b"));
    }

    #[test]
    fn li_text_before_nested_block_keeps_order() {
        // the li's own text must appear before its nested list, not after (regression: a block
        // opening inside a still-accumulating container used to flush out of order)
        let t = page("<ul><li>first</li><li>second<ul><li>nested</li></ul></li></ul>");
        let first = t.find("first").unwrap();
        let second = t.find("second").unwrap();
        let nested = t.find("nested").unwrap();
        assert!(first < second && second < nested, "wrong order: {t:?}");
    }

    #[test]
    fn pre_preserves_whitespace() {
        let t = page("<pre>line1\n  line2</pre>");
        assert!(t.contains("line1"));
        assert!(t.contains("  line2"));
    }

    #[test]
    fn no_heading_synthesizes_title() {
        let t = page("<p>just text</p>");
        assert!(t.starts_with(&format!("label\n\n{IND}{HEADING_MARK}fallback")));
    }

    #[test]
    fn content_before_heading_gets_titled_first() {
        let t = page("<p>intro</p><h1>Real Title</h1>");
        let body = t.split_once("\n\n").unwrap().1;
        assert!(body.starts_with(&format!("{IND}{HEADING_MARK}fallback")));
        assert!(t.contains(&format!("{IND}{HEADING_MARK}Real Title")));
    }

    #[test]
    fn blank_runs_collapse() {
        let t = page("<p>a</p>\n\n\n\n<p>b</p>");
        assert!(!t.contains("\n\n\n"));
    }

    #[test]
    fn malformed_markup_does_not_panic() {
        let _ = page("<p>unclosed<div></p>stray</div>close></tag> <");
    }

    #[test]
    fn entities_decoded() {
        let t = page("<p>&amp; &lt;x&gt; &#39; &nbsp;y</p>");
        assert!(t.contains("& <x> ' y"));
    }

    #[test]
    fn empty_document_errors() {
        assert!(convert("<script>x</script><nav>skip</nav>", "l", "f").is_err());
    }
}
