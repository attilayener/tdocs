//! PDF -> page text (feature `pdf`). A PDF holds characters at positions and no structure, so columns,
//! lines, tables and headings are worked out from where each character sits, how large it is and
//! which font draws it.
#![cfg_attr(not(feature = "pdf"), allow(dead_code, unused_imports))]

use std::path::Path;

use libtdocs::format::{collapse_blanks, ensure_title_heading, table, HEADING_MARK, IND};
use libtdocs::style::{wrap, BOLD, CODE, ITALIC};

const IS_BOLD: u8 = 1;
const IS_ITALIC: u8 = 2;
const IS_MONO: u8 = 4;

/// One character on a page: left edge, distance from the top, right edge, size, kind of font.
#[derive(Clone)]
struct Glyph {
    page: u32,
    x: f64,
    y: f64,
    end: f64,
    size: f64,
    font: u8,
    /// a space character came before it
    spaced: bool,
    text: String,
}

/// A run of characters with no wide gap in it: a line of prose, or one cell of a table.
struct Segment {
    x: f64,
    end: f64,
    glyphs: Vec<Glyph>,
}

struct Line {
    /// which stretch of which page: lines of different regions are never put together
    region: usize,
    y: f64,
    size: f64,
    segments: Vec<Segment>,
}

impl Line {
    fn font_of_all(&self, flag: u8) -> bool {
        self.segments.iter().flat_map(|s| &s.glyphs).all(|g| g.font & flag != 0)
    }
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len().saturating_sub(1) / 2).copied().unwrap_or(0.0)
}

/// Characters grouped by height, top first, each group from left to right.
fn rows(mut glyphs: Vec<Glyph>) -> Vec<Vec<Glyph>> {
    glyphs.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut groups: Vec<Vec<Glyph>> = Vec::new();
    for g in glyphs {
        match groups.last_mut() {
            Some(group) if (g.y - group[0].y).abs() <= group[0].size * 0.4 => group.push(g),
            _ => groups.push(vec![g]),
        }
    }
    for group in &mut groups {
        group.sort_by(|a, b| a.x.total_cmp(&b.x));
    }
    groups
}

/// True when a row of characters runs across the place `at`, leaving no room for a gutter there.
fn crosses(row: &[Glyph], at: f64, size: f64) -> bool {
    if row.iter().any(|g| g.x < at && g.end > at) {
        return true;
    }
    let left = row.iter().filter(|g| g.end <= at).map(|g| g.end).fold(f64::NEG_INFINITY, f64::max);
    let right = row.iter().filter(|g| g.x >= at).map(|g| g.x).fold(f64::INFINITY, f64::min);
    right - left < size * 1.2
}

/// Where the gutter of a two-column page lies, if it has one: a place that many long lines on both
/// sides keep clear of.
fn gutter(rows: &[Vec<Glyph>], size: f64) -> Option<f64> {
    let all = || rows.iter().flatten();
    let low = all().map(|g| g.x).fold(f64::INFINITY, f64::min);
    let high = all().map(|g| g.end).fold(f64::NEG_INFINITY, f64::max);
    let width = high - low;
    if !width.is_finite() || width < size * 20.0 || width > 100_000.0 {
        return None;
    }
    let mut best: Vec<f64> = Vec::new();
    let mut fewest = usize::MAX;
    let step = (width / 400.0).max(1.0);
    let mut at = low + width * 0.3;
    while at < low + width * 0.7 {
        let (mut left, mut right, mut crossing) = (Vec::new(), Vec::new(), 0);
        for row in rows {
            if crosses(row, at, size) {
                crossing += 1;
                continue;
            }
            for (side, widths) in [(false, &mut left), (true, &mut right)] {
                let part = row.iter().filter(|g| (g.x >= at) == side);
                let from = part.clone().map(|g| g.x).fold(f64::INFINITY, f64::min);
                let to = part.map(|g| g.end).fold(f64::NEG_INFINITY, f64::max);
                if to > from {
                    widths.push(to - from);
                }
            }
        }
        // columns of prose fill much of their half; the cells of a table do not
        let prose = left.len() >= 6 && right.len() >= 6 && median(left) > (at - low) * 0.6 && median(right) > (high - at) * 0.6;
        if prose && crossing <= fewest {
            if crossing < fewest {
                best.clear();
                fewest = crossing;
            }
            best.push(at);
        }
        at += step;
    }
    best.get(best.len() / 2).copied()
}

/// A page cut into regions in reading order: full-width stretches, and between them the left column
/// followed by the right one.
fn regions(glyphs: Vec<Glyph>) -> Vec<Vec<Glyph>> {
    let size = median(glyphs.iter().map(|g| g.size).collect());
    let rows = rows(glyphs);
    let Some(at) = gutter(&rows, size) else { return vec![rows.concat()] };
    let mut out = Vec::new();
    let (mut full, mut left, mut right) = (Vec::new(), Vec::new(), Vec::new());
    for row in rows {
        if crosses(&row, at, size) {
            out.extend([std::mem::take(&mut left), std::mem::take(&mut right)]);
            full.extend(row);
        } else {
            out.push(std::mem::take(&mut full));
            for g in row {
                if g.x < at {
                    left.push(g)
                } else {
                    right.push(g)
                }
            }
        }
    }
    out.extend([full, left, right]);
    out.retain(|r: &Vec<Glyph>| !r.is_empty());
    out
}

/// Lines of the whole document in reading order.
fn lines(mut glyphs: Vec<Glyph>) -> Vec<Line> {
    glyphs.retain(|g| g.x.is_finite() && g.y.is_finite() && g.end.is_finite() && g.size.is_finite() && g.size > 0.0);
    glyphs.sort_by_key(|g| g.page);
    let mut out = Vec::new();
    let mut region = 0;
    for page in glyphs.chunk_by(|a, b| a.page == b.page) {
        for part in regions(page.to_vec()) {
            region += 1;
            for row in rows(part) {
                let size = row.iter().map(|g| g.size).fold(0.0, f64::max);
                let y = row[0].y;
                let mut segments: Vec<Segment> = Vec::new();
                for g in row {
                    // code keeps its own spacing and is never cut into cells
                    match segments.last_mut() {
                        Some(s) if g.x - s.end <= g.size || (g.font & IS_MONO != 0 && s.glyphs.iter().all(|x| x.font & IS_MONO != 0)) => {
                            s.end = s.end.max(g.end);
                            s.glyphs.push(g);
                        }
                        _ => segments.push(Segment { x: g.x, end: g.end, glyphs: vec![g] }),
                    }
                }
                out.push(Line { region, y, size, segments });
            }
        }
    }
    out
}

/// The text of a segment, with spaces where the page leaves room and marks around bold, italic and
/// code (none of them when `plain`).
fn text_of(segment: &Segment, plain: bool) -> String {
    fn close(out: &mut String, run: &mut String, font: u8, plain: bool) {
        let mut text = std::mem::take(run);
        if !plain {
            for (flag, marks) in [(IS_MONO, CODE), (IS_ITALIC, ITALIC), (IS_BOLD, BOLD)] {
                if font & flag != 0 {
                    text = wrap(&text, marks);
                }
            }
        }
        out.push_str(&text);
    }
    let mut out = String::new();
    let mut run = String::new();
    let mut font = 0;
    let mut end: Option<f64> = None;
    for g in &segment.glyphs {
        if g.font != font {
            close(&mut out, &mut run, font, plain);
            font = g.font;
        }
        if let Some(end) = end {
            if (g.spaced || g.x - end > g.size * 0.17) && !run.ends_with(' ') && !(run.is_empty() && out.ends_with(' ')) {
                run.push(' ');
            }
        }
        run.push_str(&g.text);
        end = Some(g.end);
    }
    close(&mut out, &mut run, font, plain);
    out.trim().to_string()
}

/// A line of code, each character in the column its position gives, counted from `margin`.
fn code_text(line: &Line, margin: f64) -> String {
    let glyphs: Vec<&Glyph> = line.segments.iter().flat_map(|s| &s.glyphs).collect();
    let steps: Vec<f64> = glyphs.windows(2).filter(|p| !p[1].spaced).map(|p| p[1].x - p[0].x).filter(|&d| d > line.size * 0.3).collect();
    let advance = if steps.is_empty() { line.size * 0.6 } else { median(steps) };
    let mut out = String::new();
    for g in glyphs {
        let column = ((g.x - margin) / advance).round().clamp(0.0, 200.0) as usize;
        let have = out.chars().count();
        out.push_str(&" ".repeat(column.saturating_sub(have)));
        out.push_str(&g.text);
    }
    out.trim_end().to_string()
}

/// The cells of consecutive lines that have gaps in them: columns are the stretches of the page that
/// their segments cover. `None` unless there are at least two.
fn cells(block: &[Line]) -> Option<Vec<Vec<String>>> {
    let size = block.iter().map(|l| l.size).fold(0.0, f64::max);
    let mut covered: Vec<(f64, f64)> = block.iter().flat_map(|l| &l.segments).map(|s| (s.x, s.end)).collect();
    covered.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut columns: Vec<(f64, f64)> = Vec::new();
    for (x, end) in covered {
        match columns.last_mut() {
            Some(column) if x <= column.1 + size * 0.3 => column.1 = column.1.max(end),
            _ => columns.push((x, end)),
        }
    }
    if columns.len() < 2 {
        return None;
    }
    Some(
        block
            .iter()
            .map(|line| {
                let mut row = vec![String::new(); columns.len()];
                for s in &line.segments {
                    let middle = (s.x + s.end) / 2.0;
                    let at = columns.iter().position(|c| middle <= c.1).unwrap_or(columns.len() - 1);
                    if !row[at].is_empty() {
                        row[at].push(' ');
                    }
                    row[at].push_str(&text_of(s, false));
                }
                row
            })
            .collect(),
    )
}

/// Page text from the lines: a blank line where the PDF leaves room, larger or bold short lines as
/// headings, gapped lines as tables.
fn page_text(lines: &[Line], label: &str, title_fallback: &str) -> Result<String, String> {
    if lines.is_empty() {
        return Err("no extractable text (scanned/image pdf not supported)".to_string());
    }
    let body = median(lines.iter().map(|l| l.size).collect());
    let near = |a: &Line, b: &Line| a.region == b.region && b.y - a.y <= a.size.max(b.size) * 1.8;
    let bold = |l: &Line| l.segments.len() == 1 && l.font_of_all(IS_BOLD);
    let short = |text: &str| text.chars().count() <= 90 && !text.ends_with(['.', ',', ';']);
    let blank = |out: &mut Vec<String>| {
        if out.last().is_some_and(|l| !l.is_empty()) {
            out.push(String::new());
        }
    };
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        let apart = i == 0 || !near(&lines[i - 1], line);
        if line.font_of_all(IS_MONO) {
            let count = lines[i..].iter().take_while(|l| l.region == line.region && l.font_of_all(IS_MONO)).count();
            let block = &lines[i..i + count];
            let margin = block.iter().map(|l| l.segments[0].x).fold(f64::INFINITY, f64::min);
            blank(&mut out);
            out.extend(block.iter().map(|l| format!("{IND}  {}", wrap(&code_text(l, margin), CODE))));
            out.push(String::new());
            i += count;
            continue;
        }
        if line.segments.len() > 1 {
            let mut count = 1;
            while lines.get(i + count).is_some_and(|l| l.region == line.region && l.segments.len() > 1 && l.y - lines[i + count - 1].y <= l.size * 3.5) {
                count += 1;
            }
            blank(&mut out);
            match cells(&lines[i..i + count]) {
                Some(rows) => out.extend(table(&rows)),
                None => out.extend(lines[i..i + count].iter().map(|l| format!("{IND}  {}", l.segments.iter().map(|s| text_of(s, false)).collect::<Vec<_>>().join("   ")))),
            }
            out.push(String::new());
            i += count;
            continue;
        }
        let plain = text_of(&line.segments[0], true);
        let large = line.size > body * 1.15 && short(&plain);
        // a bold line standing on its own heads what follows; a bold paragraph does not
        let alone = bold(line)
            && short(&plain)
            && (apart || !bold(&lines[i - 1]))
            && !(1..3).all(|n| lines.get(i + n).is_some_and(|l| near(&lines[i + n - 1], l) && bold(l)));
        if large || alone {
            let mut text = plain;
            // a heading broken over two lines
            if let Some(next) = lines.get(i + 1) {
                if near(line, next) && next.segments.len() == 1 && (next.size - line.size).abs() < 0.5 && bold(next) == bold(line) && (large || bold(next)) {
                    text = format!("{text} {}", text_of(&next.segments[0], true));
                    i += 1;
                }
            }
            blank(&mut out);
            out.push(format!("{IND}{HEADING_MARK}{text}"));
            out.push(String::new());
        } else {
            if apart {
                blank(&mut out);
            }
            let set_in = |l: &Line| {
                let margin = lines.iter().filter(|o| o.region == l.region).map(|o| o.segments[0].x).fold(f64::INFINITY, f64::min);
                l.segments.len() == 1 && l.segments[0].x - margin > l.size
            };
            let beside = |j: usize| lines.get(j).is_some_and(|l| l.region == line.region && set_in(l));
            let listed = set_in(line) && ((i > 0 && beside(i - 1)) || beside(i + 1));
            let lead = if listed { "  " } else { "" };
            out.push(format!("{IND}{lead}{}", text_of(&line.segments[0], false)));
        }
        i += 1;
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    ensure_title_heading(&mut out, title_fallback);
    Ok(collapse_blanks(&format!("{label}\n\n{}\n", out.join("\n"))))
}

#[cfg(feature = "pdf")]
mod read {
    use super::*;
    use pdf_extract::content::{Content, Operation};
    use pdf_extract::{Dictionary, Document, MediaBox, Object, OutputDev, OutputError, Transform};
    use std::collections::HashMap;

    /// The reader reports no font names, so the kind of font travels in the text rise, which moves a
    /// character far off the page without changing where the next one goes.
    const SIGNAL: i64 = 10_000_000;

    fn kind_of(font: &Dictionary) -> u8 {
        let Ok(name) = font.get(b"BaseFont").and_then(Object::as_name) else { return 0 };
        let name = String::from_utf8_lossy(name).to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        let mut kind = 0;
        if has(&["bold", "black", "heavy", "cmbx", "-medi"]) {
            kind |= IS_BOLD;
        }
        if has(&["italic", "oblique", "cmti", "-ital"]) {
            kind |= IS_ITALIC;
        }
        if has(&["mono", "courier", "consol", "menlo", "typewriter", "cmtt", "sourcecode"]) {
            kind |= IS_MONO;
        }
        kind
    }

    /// Follows every font selection in a content stream with the signal for its kind.
    fn signal(bytes: &[u8], kinds: &HashMap<Vec<u8>, u8>) -> Option<Vec<u8>> {
        if kinds.values().all(|&k| k == 0) {
            return None;
        }
        let content = Content::decode(bytes).ok()?;
        // inline pictures do not survive being written back
        if content.operations.iter().any(|o| o.operator == "BI") {
            return None;
        }
        let mut operations = Vec::with_capacity(content.operations.len());
        for operation in content.operations {
            let kind = match (operation.operator.as_str(), operation.operands.first()) {
                ("Tf", Some(Object::Name(name))) => Some(kinds.get(name).copied().unwrap_or(0)),
                _ => None,
            };
            operations.push(operation);
            if let Some(kind) = kind {
                operations.push(Operation::new("Ts", vec![Object::Integer(i64::from(kind) * SIGNAL)]));
            }
        }
        Content { operations }.encode().ok()
    }

    fn mark_fonts(document: &mut Document) {
        let pages: Vec<_> = document.get_pages().into_values().collect();
        for page in pages {
            let kinds: HashMap<Vec<u8>, u8> = document.get_page_fonts(page).unwrap_or_default().into_iter().map(|(name, font)| (name, kind_of(font))).collect();
            let Some(changed) = document.get_page_content(page).ok().and_then(|bytes| signal(&bytes, &kinds)) else { continue };
            let _ = document.change_page_content(page, changed);
        }
    }

    #[derive(Default)]
    struct Collector {
        glyphs: Vec<Glyph>,
        page: u32,
        height: f64,
        space: bool,
    }

    impl OutputDev for Collector {
        fn begin_page(&mut self, number: u32, media: &MediaBox, _: Option<(f64, f64, f64, f64)>) -> Result<(), OutputError> {
            self.page = number;
            self.height = media.ury - media.lly;
            Ok(())
        }
        fn end_page(&mut self) -> Result<(), OutputError> {
            Ok(())
        }
        fn output_character(&mut self, trm: &Transform, width: f64, _: f64, font_size: f64, text: &str) -> Result<(), OutputError> {
            let (mut x, mut y) = (trm.m31, trm.m32);
            let upward = trm.m21 * trm.m21 + trm.m22 * trm.m22;
            let kind = ((x * trm.m21 + y * trm.m22) / upward / SIGNAL as f64).round();
            let font = if (1.0..=7.0).contains(&kind) {
                x -= kind * SIGNAL as f64 * trm.m21;
                y -= kind * SIGNAL as f64 * trm.m22;
                kind as u8
            } else {
                0
            };
            let across = (trm.m11 * trm.m11 + trm.m12 * trm.m12).sqrt() * font_size;
            let size = (across * upward.sqrt() * font_size).abs().sqrt();
            if text.trim().is_empty() {
                self.space = true;
            } else {
                let spaced = std::mem::take(&mut self.space);
                self.glyphs.push(Glyph { page: self.page, x, y: self.height - y, end: x + width * across, size, font, spaced, text: text.to_string() });
            }
            Ok(())
        }
        fn begin_word(&mut self) -> Result<(), OutputError> {
            Ok(())
        }
        fn end_word(&mut self) -> Result<(), OutputError> {
            Ok(())
        }
        fn end_line(&mut self) -> Result<(), OutputError> {
            Ok(())
        }
    }

    pub(super) fn glyphs(path: &Path) -> Result<Vec<Glyph>, String> {
        let mut document = Document::load(path).map_err(|e| format!("cannot read: {e}"))?;
        if document.is_encrypted() {
            document.decrypt("").map_err(|e| format!("cannot read: encrypted ({e})"))?;
        }
        mark_fonts(&mut document);
        let mut collector = Collector::default();
        pdf_extract::output_doc(&document, &mut collector).map_err(|e| format!("cannot read: {e}"))?;
        Ok(collector.glyphs)
    }
}

/// Reads `path` and formats it as one page (same shape as `markdown::convert_marked`'s output). Errs
/// with "no extractable text..." for a scanned/image-only PDF.
#[cfg(feature = "pdf")]
pub fn convert(path: &Path, label: &str, title_fallback: &str) -> Result<String, String> {
    page_text(&lines(read::glyphs(path)?), label, title_fallback)
}

#[cfg(not(feature = "pdf"))]
pub fn convert(_path: &Path, _label: &str, _title_fallback: &str) -> Result<String, String> {
    Err("pdf support not compiled in (build with --features pdf)".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use libtdocs::style::strip;

    fn word(x: f64, y: f64, size: f64, font: u8, text: &str) -> Vec<Glyph> {
        text.chars()
            .enumerate()
            .map(|(i, c)| Glyph { page: 1, x: x + i as f64 * size * 0.5, y, end: x + (i + 1) as f64 * size * 0.5, size, font, spaced: false, text: c.to_string() })
            .scan(false, |space, mut g| {
                g.spaced = std::mem::replace(space, g.text == " ");
                Some(g)
            })
            .filter(|g| g.text != " ")
            .collect()
    }

    fn page(glyphs: Vec<Glyph>) -> String {
        page_text(&lines(glyphs), "x.pdf", "x").unwrap()
    }

    #[test]
    fn large_and_bold_lines_become_headings() {
        let mut glyphs = word(72.0, 70.0, 22.0, 0, "Title");
        glyphs.extend(word(72.0, 110.0, 12.0, IS_BOLD, "Method"));
        glyphs.extend(word(72.0, 124.0, 12.0, 0, "first line"));
        glyphs.extend(word(72.0, 138.0, 12.0, 0, "same paragraph"));
        let text = page(glyphs);
        assert!(text.contains("\u{2}Title"), "{text}");
        assert!(text.contains("\u{2}Method"), "{text}");
        assert!(text.contains("       first line\n       same paragraph"), "{text}");
    }

    #[test]
    fn two_columns_are_read_one_after_the_other() {
        let mut glyphs = word(72.0, 60.0, 10.0, 0, "a title running over the whole width of the page here and further on");
        for n in 0..8 {
            let y = 100.0 + f64::from(n) * 14.0;
            glyphs.extend(word(72.0, y, 10.0, 0, &format!("left column line number {n} of text")));
            glyphs.extend(word(280.0, y + 5.0, 10.0, 0, &format!("right column line number {n} of text")));
        }
        let text = page(glyphs);
        let left = text.find("left column line number 7").expect(&text);
        let right = text.find("right column line number 0").expect(&text);
        assert!(left < right, "{text}");
    }

    #[test]
    fn gapped_lines_become_an_aligned_table() {
        let mut glyphs = Vec::new();
        for (n, row) in [["Design", "Write", "p99"], ["Leveled", "18.4", "4 ms"], ["Tiered", "4.7", "10 ms"]].iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                glyphs.extend(word(72.0 + c as f64 * 110.0, 100.0 + n as f64 * 20.0, 10.0, if n == 0 { IS_BOLD } else { 0 }, cell));
            }
        }
        let text = strip(&page(glyphs)).into_owned();
        assert!(text.contains("Design  │ Write │ p99\n"), "{text}");
        assert!(text.contains("Tiered  │ 4.7   │ 10 ms"), "{text}");
    }

    #[test]
    fn a_pdf_without_text_is_refused() {
        assert!(page_text(&lines(Vec::new()), "x.pdf", "x").unwrap_err().contains("no extractable text"));
    }
}
