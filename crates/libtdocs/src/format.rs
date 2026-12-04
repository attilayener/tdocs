//! The page format: a header line, a blank line, then text indented by [`IND`]. A heading may carry
//! [`HEADING_MARK`] so that any wording is recognised as a section. Programs other than this one read
//! the format, so it only changes on purpose.

use std::path::Path;

fn visible(cell: &str) -> usize {
    display_width(&crate::style::strip(cell))
}

/// Cells a character takes on a terminal: none for combining marks, two for East Asian wide ones.
pub fn char_width(c: char) -> usize {
    match u32::from(c) {
        0x300..=0x36f | 0x200b..=0x200f | 0xfe00..=0xfe0f => 0,
        0x1100..=0x115f | 0x2e80..=0xa4cf | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xfe30..=0xfe4f => 2,
        0xff00..=0xff60 | 0xffe0..=0xffe6 | 0x1f300..=0x1f64f | 0x1f900..=0x1f9ff | 0x20000..=0x3fffd => 2,
        _ => 1,
    }
}

/// Cells a text takes on a terminal.
pub fn display_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

/// Longest a cell is padded to; layout narrows wider tables again anyway.
const PAD_LIMIT: usize = 300;

/// A table as page lines: columns padded to line up, with a rule under the first row. The lines are
/// indented further than body text, which keeps the page reader from joining them. A table wider than
/// the window is narrowed when the page is laid out ([`crate::render::layout`]).
pub fn table(rows: &[Vec<String>]) -> Vec<String> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![0; columns];
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(visible(cell)).min(PAD_LIMIT);
        }
    }
    let mut out = Vec::new();
    for (n, row) in rows.iter().enumerate() {
        let cells: Vec<String> = (0..columns)
            .map(|i| {
                let cell = row.get(i).map_or("", String::as_str);
                format!("{cell}{}", " ".repeat(widths[i].saturating_sub(visible(cell))))
            })
            .collect();
        out.push(format!("{IND}  {}", cells.join(" │ ").trim_end()));
        if n == 0 && rows.len() > 1 {
            let rule: Vec<String> = widths.iter().map(|&w| "─".repeat(w)).collect();
            out.push(format!("{IND}  {}", rule.join("─┼─")));
        }
    }
    out
}

/// Put before a heading's text so that it is a section whatever its wording.
pub const HEADING_MARK: char = '\u{2}';

/// The indentation of body text.
pub const IND: &str = "       ";

/// Page slug of a file: its path relative to `root`, lowercased, any run of other characters turned into `-`.
pub fn slug(rel: &Path) -> String {
    let s = rel.with_extension("").to_string_lossy().to_lowercase();
    let mut out = String::new();
    for c in s.chars() {
        if c.is_alphanumeric() && c.is_ascii() || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// Inserts a `{title}` heading at the top of `out` when it has none, or when content precedes
/// its first heading (so every note's first line is a heading, no matter what the source has).
pub fn ensure_title_heading(out: &mut Vec<String>, title: &str) {
    let has_heading = out.iter().any(|l| l.contains(HEADING_MARK));
    let starts_with_heading = out.first().map_or(false, |l| l.contains(HEADING_MARK));
    if !has_heading || !starts_with_heading {
        let mut with = vec![format!("{IND}{HEADING_MARK}{title}"), String::new()];
        with.append(out);
        *out = with;
    }
}

/// Collapses runs of 3+ newlines down to 2 (a single blank line between blocks).
pub fn collapse_blanks(text: &str) -> String {
    let mut text = text.to_string();
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    text
}

/// Decodes one HTML entity (named or numeric, e.g. `&amp;`, `&#39;`, `&#x27;`) starting at `s[0]
/// == '&'`; returns the decoded char and how many source chars it consumed, or `None`.
/// Reads one character reference at the start of `s`: the character and how many characters it took.
pub fn decode_entity(s: &[char]) -> Option<(char, usize)> {
    if s.first() != Some(&'&') {
        return None;
    }
    let rest: String = s.iter().take(12).collect();
    // The XML-safe five plus the common HTML5 prose entities real-world pages actually use
    // (smart quotes, dashes, ellipsis); the full 2000+-entry HTML5 table is out of scope here.
    let named = [
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&amp;", '&'),
        ("&nbsp;", ' '),
        ("&quot;", '"'),
        ("&apos;", '\''),
        ("&rsquo;", '\u{2019}'),
        ("&lsquo;", '\u{2018}'),
        ("&rdquo;", '\u{201d}'),
        ("&ldquo;", '\u{201c}'),
        ("&mdash;", '\u{2014}'),
        ("&ndash;", '\u{2013}'),
        ("&hellip;", '\u{2026}'),
        ("&trade;", '\u{2122}'),
        ("&copy;", '\u{a9}'),
        ("&reg;", '\u{ae}'),
        ("&deg;", '\u{b0}'),
    ];
    if let Some((e, r)) = named.iter().find(|(e, _)| rest.starts_with(e)) {
        return Some((*r, e.chars().count()));
    }
    let body = rest.strip_prefix("&#")?;
    let (hex, digits) = if let Some(d) = body.strip_prefix(['x', 'X']) { (true, d) } else { (false, body) };
    let end = digits.find(|c: char| if hex { !c.is_ascii_hexdigit() } else { !c.is_ascii_digit() }).unwrap_or(digits.len());
    if end == 0 || digits.as_bytes().get(end) != Some(&b';') {
        return None;
    }
    let num = u32::from_str_radix(&digits[..end], if hex { 16 } else { 10 }).ok()?;
    let ch = char::from_u32(num)?;
    Some((ch, 2 + usize::from(hex) + end + 1))
}

/// Decodes every HTML entity in `s`.
pub fn decode_entities(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '&' {
            if let Some((ch, n)) = decode_entity(&c[i..]) {
                out.push(ch);
                i += n;
                continue;
            }
        }
        out.push(c[i]);
        i += 1;
    }
    out
}
