//! HTML -> tdocs page text (hand-rolled, no HTML-parsing crate): used by `tdocs add` for local
//! `.html`/`.htm` files and fetched web pages. Modeled on `tools/htmltext.py`'s `Converter`, but
//! scoped down for generic pages (no site-specific capture predicate or class/id skip-lists):
//! the whole document is scanned, `ALWAYS_SKIP` subtrees and hidden elements are dropped, and
//! block-level content (headings, paragraphs, lists, tables, blockquotes, pre) is emitted in the
//! same man-page-page shape `md::convert` produces.

use crate::md::{collapse_blanks, decode_entities, ensure_title_heading, HEADING_MARK, IND};

const ALWAYS_SKIP: &[&str] = &["script", "style", "head", "title", "nav", "svg", "button", "noscript", "template"];
const VOID_TAGS: &[&str] =
    &["br", "img", "hr", "input", "meta", "link", "area", "base", "col", "embed", "source", "track", "wbr"];

enum Token<'a> {
    Open(String, Vec<(String, String)>),
    Close(String),
    Text(&'a str),
}

/// Converts one HTML document to tdocs page text. `label` is the 40-padded path + pack-name
/// header line (same as `md::convert`'s `label`); `title_fallback` titles the page when no
/// heading is found (or content precedes the first one).
pub fn convert(html: &str, label: &str, title_fallback: &str) -> Result<String, String> {
    let out = scan(html);
    if out.is_empty() {
        return Err("no extractable text".to_string());
    }
    let mut out = out;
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
    attrs.iter().any(|(k, v)| (k == "aria-hidden" && v.eq_ignore_ascii_case("true")) || k == "hidden")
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
        Kind::Li => {
            out.push(format!("{IND}{}* {t}", "  ".repeat(depth)));
            out.push(String::new());
        }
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
                out.push(String::new());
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
            let row: Vec<String> = frame.cells.into_iter().filter(|c| !c.is_empty()).collect();
            if !row.is_empty() {
                out.push(format!("{IND}  {}", row.join(" | ")));
                out.push(String::new());
            }
        }
        Kind::Table | Kind::ListMarker => {}
        Kind::Transparent => {
            if let Some(parent) = stack.last_mut() {
                if !matches!(parent.kind, Kind::Row | Kind::Table | Kind::ListMarker | Kind::Skip) {
                    parent.text.push_str(&frame.text);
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
    out.push(format!("{IND}{HEADING_MARK}{text}"));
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
        out.push(if line.is_empty() { String::new() } else { format!("{IND}  {line}") });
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
    fn table_row_join() {
        let t = page("<table><tr><td>a</td><td>b</td></tr></table>");
        assert!(t.contains("a | b"));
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
