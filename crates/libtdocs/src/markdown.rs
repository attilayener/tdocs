//! Markdown to page text.

use crate::format::{collapse_blanks, decode_entity, ensure_title_heading, table, HEADING_MARK, IND};
use crate::style::{self, strip, wrap, BOLD, CODE, ITALIC, LINK_LABEL, LINK_TARGET, PICTURE};


/// Converts one markdown source. `label` goes in the header line; `stem` titles notes without a heading.
pub fn convert(src: &str, label: &str, stem: &str) -> String {
    strip(&convert_marked(src, label, stem)).into_owned()
}

/// [`convert`], keeping the marks of [`crate::style`] for emphasis, code and pictures. Give this to
/// [`crate::index::build_bundle`], which stores them beside the text.
pub fn convert_marked(src: &str, label: &str, stem: &str) -> String {
    let src: String = src.chars().filter(|&c| !style::is_mark(c)).collect();
    let (fm_title, body) = front_matter(&src);
    let (body, footnotes) = extract_footnotes(&body);
    let body = number_footnote_refs(&body, &footnotes);
    let mut out: Vec<String> = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let mut in_code = false;
    let mut in_comment = false;
    let mut have_heading = false;
    let mut kind = 0u8; // block type of the last line: 1 list, 2 table, 3 quote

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
    fn flush(out: &mut Vec<String>, para: &mut Vec<String>) {
        if !para.is_empty() {
            out.push(format!("{IND}{}", inline_marked(&para.join(" "))));
            out.push(String::new());
            para.clear();
        }
    }

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut diagram: Option<Vec<String>> = None;
    let mut callout = false;

    let lines: Vec<&str> = body.lines().collect();
    for raw in lines.iter() {
        let line = raw.trim_end().replace('\t', "    ");
        let t = line.trim();
        if !t.starts_with('|') {
            draw_table(&mut out, &mut rows);
        }
        if !t.starts_with('>') {
            callout = false;
        }
        if let Some(source) = diagram.as_mut() {
            if t.starts_with("```") || t.starts_with("~~~") {
                draw_diagram(&mut out, source);
                diagram = None;
            } else {
                source.push(line.clone());
            }
            continue;
        }
        if !in_code && (t.starts_with("```mermaid") || t.starts_with("~~~mermaid")) {
            flush(&mut out, &mut para);
            blank(&mut out);
            diagram = Some(Vec::new());
            continue;
        }
        if in_comment {
            if t.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if t.starts_with("<!--") {
            if !t.contains("-->") {
                in_comment = true;
            }
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            flush(&mut out, &mut para);
            blank(&mut out);
            in_code = !in_code;
            if !in_code {
                blank(&mut out);
            }
            continue;
        }
        if in_code {
            out.push(if t.is_empty() { String::new() } else { format!("{IND}  {}", wrap(&line, CODE)) });
            continue;
        }
        if t.is_empty() {
            flush(&mut out, &mut para);
            kind = 0;
            continue;
        }
        // ATX heading
        let hashes = t.chars().take_while(|&c| c == '#').count();
        if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
            flush(&mut out, &mut para);
            let text = inline(t[hashes..].trim().trim_end_matches('#').trim());
            if !text.is_empty() {
                if !have_heading {
                    have_heading = true;
                }
                heading(&mut out, &text);
            }
            continue;
        }
        // setext heading: the paragraph so far is the title
        if !para.is_empty() && t.len() >= 2 && (t.chars().all(|c| c == '=') || t.chars().all(|c| c == '-')) {
            let text = inline(&para.join(" "));
            para.clear();
            have_heading = true;
            heading(&mut out, &text);
            continue;
        }
        // horizontal rule
        if t.len() >= 3 && (t.chars().all(|c| c == '-') || t.chars().all(|c| c == '*') || t.chars().all(|c| c == '_')) {
            flush(&mut out, &mut para);
            continue;
        }
        let this = if list_item(&line).is_some() { 1 } else if t.starts_with('|') { 2 } else if t.starts_with('>') { 3 } else { 0 };
        if this != kind && this != 0 {
            blank(&mut out);
        }
        kind = this;
        if let Some((depth, marker, rest)) = list_item(&line) {
            flush(&mut out, &mut para);
            let task = rest.strip_prefix("[ ] ").map(|r| format!("[ ] {r}"))
                .or_else(|| rest.strip_prefix("[x] ").or_else(|| rest.strip_prefix("[X] ")).map(|r| format!("[x] {r}")))
                .unwrap_or_else(|| rest.to_string());
            let pad = "  ".repeat(depth);
            if marker == "*" {
                out.push(format!("{IND}{pad}* {}", inline_marked(&task)));
            } else {
                out.push(format!("{IND} {pad}{marker} {}", inline_marked(&task)));
            }
            continue;
        }
        if t.starts_with('|') {
            flush(&mut out, &mut para);
            let cells: Vec<String> = split_cells(t).iter().map(|c| inline_marked(c.trim())).collect();
            let rule = cells.iter().all(|c| c.is_empty() || c.chars().all(|ch| ch == '-' || ch == ':' || ch == ' '));
            if !rule {
                rows.push(cells);
            }
            continue;
        }
        if t.starts_with('>') {
            flush(&mut out, &mut para);
            let quoted = t.trim_start_matches(|c| c == '>' || c == ' ');
            if let Some((kind, title)) = callout_head(quoted) {
                callout = true;
                let title = inline(title);
                let colon = if title.is_empty() { "" } else { ": " };
                out.push(format!("{IND}  ▌ {}{colon}{title}", wrap(&kind.to_uppercase(), BOLD)));
                continue;
            }
            // what follows the markers, with its indentation, which gives the depth of a list item
            let mut inside = t;
            while let Some(rest) = inside.strip_prefix('>') {
                inside = rest.strip_prefix(' ').unwrap_or(rest);
            }
            let q = match list_item(inside) {
                Some((depth, marker, item)) => format!("{}{marker} {}", "  ".repeat(depth), inline_marked(item)),
                None => inline_marked(quoted),
            };
            if !q.is_empty() {
                if callout {
                    out.push(format!("{IND}  ▌ {q}"));
                } else {
                    out.push(format!("{IND}> {q}"));
                }
            } else if callout {
                out.push(format!("{IND}  ▌"));
            }
            continue;
        }
        if let Some((alt, address)) = picture_line(t) {
            flush(&mut out, &mut para);
            blank(&mut out);
            out.push(picture(&alt, &address));
            out.push(String::new());
            continue;
        }
        // lines that are only a html tag or a continuation of a list item
        if t.starts_with('<') && t.ends_with('>') && !t.contains(' ') && inline(t).is_empty() {
            continue;
        }
        if para.is_empty() && !have_heading && out.is_empty() {
            // first content is plain text: give the note a title
            have_heading = true;
            let title = fm_title.clone().unwrap_or_else(|| stem.to_string());
            heading(&mut out, &title);
        }
        para.push(t.to_string());
    }
    if let Some(source) = diagram {
        draw_diagram(&mut out, &source);
    }
    draw_table(&mut out, &mut rows);
    flush(&mut out, &mut para);
    if !footnotes.is_empty() {
        heading(&mut out, "Footnotes");
        for (i, (_, note)) in footnotes.iter().enumerate() {
            out.push(format!("{IND}[{}]: {}", i + 1, inline_marked(note)));
            out.push(String::new());
        }
    }
    while out.last().map_or(false, |l| l.is_empty()) {
        out.pop();
    }
    let title = fm_title.unwrap_or_else(|| stem.to_string());
    ensure_title_heading(&mut out, &title);
    collapse_blanks(&format!("{label}\n\n{}\n", out.join("\n")))
}

/// True for a line that opens or closes a fenced code block.
fn is_fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

/// Removes `[^label]: note` definitions from the body and returns them in order, with any
/// indented continuation lines joined to the note. Code blocks are left alone.
fn extract_footnotes(body: &str) -> (String, Vec<(String, String)>) {
    let mut notes = Vec::new();
    let mut kept = Vec::new();
    let mut fenced = false;
    let mut lines = body.lines().peekable();
    while let Some(line) = lines.next() {
        if is_fence(line) {
            fenced = !fenced;
        }
        let definition = line.trim().strip_prefix("[^").and_then(|rest| rest.split_once("]:")).filter(|(label, _)| !fenced && !label.trim().is_empty());
        let Some((label, note)) = definition else {
            kept.push(line);
            continue;
        };
        let mut note = note.trim().to_string();
        while let Some(next) = lines.peek().filter(|next| (next.starts_with("   ") || next.starts_with('\t')) && !is_fence(next)) {
            note.push(' ');
            note.push_str(next.trim());
            lines.next();
        }
        notes.push((label.trim().to_string(), note));
    }
    (kept.join("\n"), notes)
}

/// Replaces `[^label]` in the text with its number, leaving unknown labels and code as they were.
fn number_footnote_refs(body: &str, notes: &[(String, String)]) -> String {
    if notes.is_empty() {
        return body.to_string();
    }
    let mut fenced = false;
    let lines: Vec<String> = body
        .lines()
        .map(|line| {
            if is_fence(line) {
                fenced = !fenced;
                return line.to_string();
            }
            if fenced {
                return line.to_string();
            }
            // every other stretch between backticks is code, unless the last backtick has no partner
            let parts: Vec<&str> = line.split('`').collect();
            let numbered: Vec<String> = parts
                .iter()
                .enumerate()
                .map(|(i, part)| if i % 2 == 1 && i + 1 < parts.len() { part.to_string() } else { number_in(part, notes) })
                .collect();
            numbered.join("`")
        })
        .collect();
    lines.join("\n")
}

fn number_in(text: &str, notes: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("[^") {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let found = rest[2..].find(']').and_then(|end| Some((end, notes.iter().position(|(name, _)| name == &rest[2..2 + end])?)));
        match found {
            Some((end, number)) => {
                if out.chars().last().is_some_and(|c| c.is_alphanumeric()) {
                    out.push(' ');
                }
                out.push_str(&format!("[{}]", number + 1));
                rest = &rest[end + 3..];
            }
            None => {
                out.push_str("[^");
                rest = &rest[2..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The cells of a table row; `\|` does not separate them.
fn split_cells(row: &str) -> Vec<String> {
    let row = row.strip_prefix('|').unwrap_or(row);
    let row = row.strip_suffix('|').filter(|r| !r.ends_with('\\')).unwrap_or(row);
    let mut cells = vec![String::new()];
    let mut escaped = false;
    for c in row.chars() {
        if c == '|' && !escaped {
            cells.push(String::new());
        } else if let Some(cell) = cells.last_mut() {
            cell.push(c);
        }
        escaped = c == '\\' && !escaped;
    }
    cells
}

/// The page line standing for a picture.
pub(crate) fn picture(alt: &str, address: &str) -> String {
    let alt = alt.trim();
    let name = if alt.is_empty() { address.rsplit(['/', '\\']).next().unwrap_or(address) } else { alt };
    format!("{IND}  {}{address}{}[image: {name}]", PICTURE.0, PICTURE.1)
}

/// `(alt text, address)` of a line holding only a picture: `![alt](address)` or `![[address|alt]]`.
fn picture_line(t: &str) -> Option<(String, String)> {
    if let Some(inner) = t.strip_prefix("![[").and_then(|r| r.strip_suffix("]]")) {
        let (address, alt) = inner.split_once('|').unwrap_or((inner, ""));
        return (!inner.contains("]]")).then(|| (alt.to_string(), address.trim().to_string()));
    }
    let inner = t.strip_prefix("![")?.strip_suffix(')')?;
    let (alt, target) = inner.split_once("](")?;
    let target = target.trim();
    let address = match target.strip_prefix('<') {
        Some(rest) => rest.split_once('>')?.0,
        None => target.split(" \"").next()?,
    };
    (!alt.contains(']') && !target.contains("![") && !address.is_empty()).then(|| (alt.to_string(), address.to_string()))
}

fn draw_table(out: &mut Vec<String>, rows: &mut Vec<Vec<String>>) {
    if !rows.is_empty() {
        out.extend(table(rows));
        out.push(String::new());
        rows.clear();
    }
}

/// A Mermaid block: drawn when it is a simple flowchart, else shown as its source.
fn draw_diagram(out: &mut Vec<String>, source: &[String]) {
    let joined = source.join("\n");
    let lines = if joined.trim_start().starts_with("sequenceDiagram") {
        crate::diagram::sequence(&joined)
    } else {
        crate::diagram::flowchart(&joined)
    }
    .unwrap_or_else(|| source.to_vec());
    for line in lines {
        out.push(if line.trim().is_empty() { String::new() } else { format!("{IND}  {line}") });
    }
    out.push(String::new());
}

/// `[!kind] title` at the start of a quote, as Obsidian and GitHub write callouts.
fn callout_head(quoted: &str) -> Option<(&str, &str)> {
    let (kind, rest) = quoted.strip_prefix("[!")?.split_once(']')?;
    let plain = !kind.is_empty() && kind.chars().all(|c| c.is_ascii_alphabetic());
    plain.then(|| (kind, rest.trim_start_matches(|c| c == '+' || c == '-').trim()))
}

/// `(depth, marker, text)` of a list item line: `-`/`*`/`+` become `*`, `1.`/`1)` stay numbered.
fn list_item(line: &str) -> Option<(usize, String, &str)> {
    let indent = line.len() - line.trim_start().len();
    let t = line.trim_start();
    let b = t.as_bytes();
    if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        return Some((indent / 2, "*".into(), t[2..].trim()));
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits <= 3 && t.len() > digits + 1 {
        let sep = t.as_bytes()[digits];
        if (sep == b'.' || sep == b')') && t.as_bytes()[digits + 1] == b' ' {
            return Some((indent / 2, format!("{}.", &t[..digits]), t[digits + 2..].trim()));
        }
    }
    None
}

/// Drops a leading `---` YAML block; returns its `title:` value and the rest.
fn front_matter(src: &str) -> (Option<String>, String) {
    let src = src.trim_start_matches('\u{feff}');
    if !(src.starts_with("---\n") || src.starts_with("---\r\n")) {
        return (None, src.to_string());
    }
    let mut title = None;
    let mut consumed = 0;
    let mut lines = src.split_inclusive('\n');
    consumed += lines.next().map_or(0, str::len);
    for l in lines {
        consumed += l.len();
        let tl = l.trim();
        if tl == "---" || tl == "..." {
            return (title, src[consumed..].to_string());
        }
        if let Some(v) = tl.strip_prefix("title:") {
            let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
            if !v.is_empty() {
                title = Some(v.to_string());
            }
        }
    }
    (None, src.to_string()) // never closed: it was not front matter
}

/// Inline markdown to plain text: links keep their label, emphasis markers and html tags go, code keeps its text.
pub fn inline(s: &str) -> String {
    strip(&inline_marked(s)).into_owned()
}

fn inline_marked(s: &str) -> String {
    let s = emphasise(&s.chars().collect::<Vec<_>>(), 0);
    let segments: Vec<&str> = s.split('`').collect();
    let mut out = String::new();
    for (i, seg) in segments.iter().enumerate() {
        if i % 2 == 0 {
            out.push_str(&inline_plain(seg));
        } else if i + 1 < segments.len() {
            out.push_str(&wrap(seg, CODE)); // code span, verbatim
        } else {
            out.push_str(seg); // a backtick that was never closed
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Replaces pairs of `*`, `**`, `_` and `__` with style marks; anything unpaired is left as written.
fn emphasise(c: &[char], depth: u8) -> String {
    let run_at = |i: usize| c[i..].iter().take_while(|&&x| x == c[i]).count();
    let word = |i: Option<usize>| i.and_then(|i| c.get(i)).map_or(false, |x| x.is_alphanumeric());
    let mut out = String::new();
    // delimiter kinds already searched for in vain, so that long unpaired input stays quick
    let mut missing: Vec<(char, usize)> = Vec::new();
    let mut code = false;
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch == '`' {
            code = !code;
        }
        if ch == '\\' && i + 1 < c.len() && !code {
            out.extend([ch, c[i + 1]]);
            i += 2;
            continue;
        }
        if code || !matches!(ch, '*' | '_') {
            out.push(ch);
            i += 1;
            continue;
        }
        let run = run_at(i);
        let opens = run <= 3 && c.get(i + run).map_or(false, |x| !x.is_whitespace()) && (ch == '*' || !word(i.checked_sub(1)));
        let mut close = None;
        if opens && depth < 4 && !missing.contains(&(ch, run)) {
            let (mut j, mut inside) = (i + run, false);
            while j < c.len() {
                if c[j] == '`' {
                    inside = !inside;
                } else if !inside && c[j] == ch {
                    let found = run_at(j);
                    if found == run && j > i + run && !c[j - 1].is_whitespace() && (ch == '*' || !word(Some(j + run))) {
                        close = Some(j);
                        break;
                    }
                    j += found;
                    continue;
                }
                j += 1;
            }
            if close.is_none() {
                missing.push((ch, run));
            }
        }
        match close {
            Some(j) => {
                let mut inner = emphasise(&c[i + run..j], depth + 1);
                if run != 2 {
                    inner = wrap(&inner, ITALIC);
                }
                if run >= 2 {
                    inner = wrap(&inner, BOLD);
                }
                out.push_str(&inner);
                i = j + run;
            }
            None => {
                out.extend(std::iter::repeat(ch).take(run));
                i += run;
            }
        }
    }
    out
}

fn inline_plain(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        match ch {
            '\\' if i + 1 < c.len() && c[i + 1].is_ascii_punctuation() => {
                out.push(c[i + 1]);
                i += 2;
            }
            '!' if c.get(i + 1) == Some(&'[') && c.get(i + 2) == Some(&'[') => {
                // an embed inside a line: shown as written
                let end = (i + 3..c.len().saturating_sub(1)).find(|&j| c[j] == ']' && c[j + 1] == ']').map_or(i + 1, |j| j + 2);
                out.extend(&c[i..end]);
                i = end;
            }
            '!' if c.get(i + 1) == Some(&'[') => {
                // image: dropped
                if let Some((_, end)) = link_at(&c, i + 1) {
                    i = end;
                } else {
                    out.push(ch);
                    i += 1;
                }
            }
            '[' => {
                if c.get(i + 1) == Some(&'[') {
                    if let Some((target, label, end)) = wiki_link(&c, i) {
                        out.push(LINK_TARGET.0);
                        out.push_str(&target);
                        out.push(LINK_TARGET.1);
                        out.push(LINK_LABEL.0);
                        out.push_str(&inline_plain(&label));
                        out.push(LINK_LABEL.1);
                        i = end;
                    } else {
                        out.push(ch);
                        i += 1;
                    }
                } else if let Some((label, end)) = link_at(&c, i) {
                    out.push_str(&inline_plain(&label));
                    i = end;
                } else {
                    out.push(ch);
                    i += 1;
                }
            }
            '<' => {
                // html tag or comment; autolinks <https://..> keep their text
                if let Some(close) = c[i..].iter().position(|&x| x == '>') {
                    let inner: String = c[i + 1..i + close].iter().collect();
                    if inner.starts_with("http") && !inner.contains(' ') {
                        out.push_str(&inner);
                        i += close + 1;
                        continue;
                    }
                    if inner.starts_with('!') || inner.starts_with('/') || inner.chars().next().map_or(false, |x| x.is_ascii_alphabetic()) {
                        i += close + 1;
                        continue;
                    }
                }
                out.push('<');
                i += 1;
            }
            '*' | '~' => {
                // **bold**, *italic*, ~~strike~~: drop the markers when they hug text
                let run = c[i..].iter().take_while(|&&x| x == ch).count();
                let next = c.get(i + run).copied().unwrap_or(' ');
                let prev = if i == 0 { ' ' } else { c[i - 1] };
                if ch == '~' && run < 2 {
                    out.push(ch);
                    i += 1;
                } else if !next.is_whitespace() || !prev.is_whitespace() {
                    i += run;
                } else {
                    out.extend(std::iter::repeat(ch).take(run));
                    i += run;
                }
            }
            '_' => {
                // only at word edges, so snake_case survives
                let run = c[i..].iter().take_while(|&&x| x == '_').count();
                let prev = if i == 0 { ' ' } else { c[i - 1] };
                let next = c.get(i + run).copied().unwrap_or(' ');
                if (!prev.is_alphanumeric() && next.is_alphanumeric()) || (prev.is_alphanumeric() && !next.is_alphanumeric()) {
                    i += run;
                } else {
                    out.extend(std::iter::repeat('_').take(run));
                    i += run;
                }
            }
            '&' => {
                if let Some((ch, n)) = decode_entity(&c[i..]) {
                    out.push(ch);
                    i += n;
                } else {
                    out.push('&');
                    i += 1;
                }
            }
            _ => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

/// `[label](target)` or `[label][ref]` starting at `c[i] == '['`: the label and the index after it.
fn link_at(c: &[char], i: usize) -> Option<(String, usize)> {
    let mut depth = 0;
    let mut j = i;
    while j < c.len() {
        match c[j] {
            '\\' => j += 1,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        j += 1;
    }
    if j >= c.len() {
        return None;
    }
    let label: String = c[i + 1..j].iter().collect();
    let (open, close) = match c.get(j + 1) {
        Some('(') => ('(', ')'),
        Some('[') => ('[', ']'),
        _ => return None,
    };
    let _ = open;
    let end = c[j + 2..].iter().position(|&x| x == close)? + j + 2;
    Some((label, end + 1))
}

/// `[[target|label]]` starting at `c[i] == '['`: the target, the label and the index after it.
fn wiki_link(c: &[char], i: usize) -> Option<(String, String, usize)> {
    let end = (i + 2..c.len().checked_sub(1)?).find(|&j| c[j] == ']' && c[j + 1] == ']')?;
    let inside: String = c[i + 2..end].iter().collect::<String>().replace("\\|", "|");
    let (target, label) = match inside.split_once('|') {
        Some((target, label)) => (target.trim(), label.trim()),
        None => {
            let target = inside.split_once('#').map_or(inside.as_str(), |(t, _)| t).trim();
            (target, target)
        }
    };
    (!target.is_empty() && !label.is_empty()).then(|| (target.to_string(), label.to_string(), end + 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footnotes_become_numbered_references_and_a_section() {
        let page = convert("Text[^1] and more[^note].\n\n[^1]: first note\n[^note]: second note with\n   a second line\n", "label", "stem");
        assert!(page.contains("Text [1] and more [2]."), "{page:?}");
        assert!(page.contains("Footnotes"), "{page:?}");
        assert!(page.contains("[1]: first note"), "{page:?}");
        assert!(page.contains("[2]: second note with a second line"), "{page:?}");
        assert!(!page.contains("[^1]:"), "{page:?}");
    }

    #[test]
    fn footnote_syntax_inside_code_is_left_alone() {
        let page = convert("Real[^1].\n\n```\n[^1]: inside code\nlet r = \"[^1]\";\n```\n\nInline `a[^1]b`.\n\n[^1]: the note\n", "label", "stem");
        for part in ["Real [1].", "[^1]: inside code", "let r = \"[^1]\";", "Inline a[^1]b.", "[1]: the note"] {
            assert!(page.contains(part), "{part:?} missing in\n{page}");
        }
        assert!(!page.contains("[2]"), "{page}");
    }

    #[test]
    fn wiki_links_work_inside_tables_and_embeds_stay_as_written() {
        let page = convert_marked("| a | b |\n|---|---|\n| [[target\\|label]] | x |\n\nsee ![[inline]] here\n", "label", "stem");
        let plain = strip(&page);
        assert!(plain.contains("label │ x"), "{plain}");
        assert!(!plain.contains("target") && plain.contains("see ![[inline]] here"), "{plain}");
        assert!(page.contains(&format!("{}target{}", LINK_TARGET.0, LINK_TARGET.1)), "{page:?}");
    }

    #[test]
    fn wiki_links_show_their_label_instead_of_the_target() {
        assert_eq!(inline("see [[compaction-scheduler|the scheduler note]] now"), "see the scheduler note now");
        assert_eq!(inline("see [[notes#section]]"), "see notes");
        assert_eq!(inline("[[broken|]]"), "[[broken|]]");
    }

    #[test]
    fn lists_keep_their_shape_inside_callouts_and_quotes() {
        let page = convert("> [!note] t\n> text\n>\n> - one\n>   - deeper\n> 2. two\n\nx\n\n> - quoted\n", "label", "stem");
        for line in ["▌ text\n", "▌\n", "▌ * one\n", "▌   * deeper\n", "▌ 2. two\n", "> * quoted"] {
            assert!(page.contains(line), "{line:?} missing in\n{page}");
        }
    }
}
