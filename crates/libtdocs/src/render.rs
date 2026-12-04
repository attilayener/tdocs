//! A page and a width to screen rows. No terminal types: the caller decides colours and drawing.

use crate::format::{char_width, display_width};
use crate::style::{Link, Range, Style};
use crate::index::Page;

/// What a row is, so a program can choose how to show it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Body text.
    Normal,
    /// The first row of a section.
    Heading,
    /// The page's header line.
    Dim,
    /// A line of a callout (`> [!note]`).
    Callout,
    /// A line of a code block.
    Code,
}

/// One screen row of a page.
#[derive(Clone, Debug)]
pub struct Row {
    /// The text of the row, no wider than asked for.
    pub text: String,
    /// The line of the page it came from, counted from 0.
    pub line: usize,
    /// How to show it.
    pub kind: Kind,
    /// Styled stretches of the row: `(start, end, style)`, counted in characters.
    pub styles: Vec<(usize, usize, Style)>,
    /// Wiki links of the row: `(start, end, target)`, counted in characters.
    pub links: Vec<(usize, usize, String)>,
}

/// A piece of a row, and whether a search mark covers it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Span {
    /// The text of the piece.
    pub text: String,
    /// `None` outside every mark, else the number of the mark in the list given to [`spans`].
    pub mark: Option<usize>,
}

/// Splits a row into pieces at the marks, which are `(start, end)` positions counted in characters.
/// Marks may overlap or reach past the end; where they overlap the first in the list wins.
pub fn spans(text: &str, marks: &[(usize, usize)]) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let inside = marks.iter().position(|&(start, end)| start <= at && at < end);
        let next = match inside {
            Some(mark) => marks[mark].1.min(chars.len()),
            None => marks.iter().filter(|&&(start, end)| start > at && end > start).map(|m| m.0).min().unwrap_or(chars.len()).min(chars.len()),
        };
        out.push(Span { text: chars[at..next].iter().collect(), mark: inside });
        at = next;
    }
    out
}

/// [`spans`] of a row, cut further where its styles begin and end, each piece with its styles.
pub fn row_spans(row: &Row, marks: &[(usize, usize)]) -> Vec<(Span, Vec<Style>)> {
    let mut out = Vec::new();
    let mut at = 0;
    for span in spans(&row.text, marks) {
        let chars: Vec<char> = span.text.chars().collect();
        let end = at + chars.len();
        let mut cuts: Vec<usize> = row.styles.iter().flat_map(|&(s, e, _)| [s, e]).filter(|&c| c > at && c < end).collect();
        cuts.push(end);
        cuts.sort_unstable();
        cuts.dedup();
        let mut from = at;
        for to in cuts {
            let text = chars[from - at..to - at].iter().collect();
            let styles = row.styles.iter().filter(|&&(s, e, _)| s <= from && from < e).map(|&(_, _, style)| style).collect();
            out.push((Span { text, mark: span.mark }, styles));
            from = to;
        }
        at = end;
    }
    out
}

/// The wiki links of each wrapped row, from those of the line it was wrapped from.
fn row_links(line: &str, pieces: &[String], links: &[&Link]) -> Vec<Vec<(usize, usize, String)>> {
    let source: Vec<char> = line.chars().collect();
    let mut from = 0;
    pieces
        .iter()
        .map(|piece| {
            let mut content = piece.trim_start();
            if from > 0 {
                content = content.strip_prefix("▌ ").unwrap_or(content);
            }
            let lead = piece.chars().count() - content.chars().count();
            let content: Vec<char> = content.chars().collect();
            let found = (from..source.len()).find(|&at| source[at..].starts_with(&content[..]));
            let Some(start) = found.filter(|_| !content.is_empty()) else { return Vec::new() };
            from = start + content.len();
            links
                .iter()
                .filter(|l| l.start < from && l.end > start)
                .map(|l| (l.start.max(start) - start + lead, l.end.min(from) - start + lead, l.target.clone()))
                .collect()
        })
        .collect()
}

/// The styles of each wrapped row, from those of the line it was wrapped from.
fn row_styles(line: &str, pieces: &[String], ranges: &[&Range]) -> Vec<Vec<(usize, usize, Style)>> {
    let source: Vec<char> = line.chars().collect();
    let mut from = 0;
    pieces
        .iter()
        .map(|piece| {
            // a wrapped row is a stretch of the line behind some padding (and, in a callout, its bar)
            let mut content = piece.trim_start();
            if from > 0 {
                content = content.strip_prefix("▌ ").unwrap_or(content);
            }
            let lead = piece.chars().count() - content.chars().count();
            let content: Vec<char> = content.chars().collect();
            let found = (from..source.len()).find(|&at| source[at..].starts_with(&content[..]));
            let Some(start) = found.filter(|_| !content.is_empty()) else { return Vec::new() };
            from = start + content.len();
            ranges
                .iter()
                .filter(|r| r.start < from && r.end > start)
                .map(|r| (r.start.max(start) - start + lead, r.end.min(from) - start + lead, r.style))
                .collect()
        })
        .collect()
}

fn is_rule(line: &str) -> bool {
    let line = line.trim();
    line.contains('┼') && line.chars().all(|c| c == '─' || c == '┼')
}

/// How many of the first lines are one table: a header, its rule, and the rows after it.
fn table_length(lines: &[String]) -> usize {
    if lines.len() < 2 || !lines[0].contains('│') || !is_rule(&lines[1]) {
        return 0;
    }
    2 + lines[2..].iter().take_while(|l| l.contains('│')).count()
}

/// The cells of a table line, each with the character it starts at.
fn cells_of(line: &str) -> Vec<(usize, Vec<char>)> {
    let mut at = 0;
    line.split('│')
        .map(|part| {
            let lead = part.chars().count() - part.trim_start().chars().count();
            let cell = (at + lead, part.trim().chars().collect());
            at += part.chars().count() + 1;
            cell
        })
        .collect()
}

/// Cuts a cell into pieces no wider than `width` cells, at spaces where it can: `(first, past last)`.
fn pieces(cell: &[char], width: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < cell.len() {
        let (mut end, mut used) = (start, 0);
        while end < cell.len() && (used + char_width(cell[end]) <= width || end == start) {
            used += char_width(cell[end]);
            end += 1;
        }
        if end < cell.len() && cell[end] != ' ' {
            if let Some(space) = cell[start..end].iter().rposition(|&c| c == ' ').filter(|&s| s > 0) {
                end = start + space;
            }
        }
        out.push((start, end));
        start = end;
        while cell.get(start) == Some(&' ') {
            start += 1;
        }
    }
    out
}

/// Lays a table out in `width` cells by wrapping inside its widest columns. False when there are too
/// many columns for that.
fn narrow_table(lines: &[String], first: usize, width: usize, ranges: &[Range], wiki: &[Link], rows: &mut Vec<Row>, row_of_line: &mut Vec<usize>) -> bool {
    let indent = lines[0].chars().take_while(|&c| c == ' ').count().min(width / 4);
    let table: Vec<Vec<(usize, Vec<char>)>> = lines.iter().map(|l| if is_rule(l) { Vec::new() } else { cells_of(l) }).collect();
    let columns = table.iter().map(Vec::len).max().unwrap_or(0);
    let Some(room) = width.checked_sub(indent + 3 * columns.saturating_sub(1)).filter(|&r| r >= columns * 4) else { return false };
    let natural: Vec<usize> = (0..columns)
        .map(|c| table.iter().filter_map(|r| r.get(c)).map(|(_, cell)| cell.iter().map(|&c| char_width(c)).sum()).max().unwrap_or(0))
        .collect();
    // narrow columns keep their width; the wide ones share what is left equally
    let (mut low, mut high) = (4, room);
    while low < high {
        let middle = (low + high + 1) / 2;
        if natural.iter().map(|&w| w.min(middle)).sum::<usize>() <= room {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let widths: Vec<usize> = natural.iter().map(|&w| w.min(low)).collect();
    let pad = " ".repeat(indent);
    let rule = format!("{pad}{}", widths.iter().map(|&w| "─".repeat(w)).collect::<Vec<_>>().join("─┼─"));
    let plain = |text: String, line: usize| Row { text, line, kind: Kind::Normal, styles: Vec::new(), links: Vec::new() };
    for (n, cells) in table.iter().enumerate() {
        let line = first + n;
        row_of_line.push(rows.len());
        if is_rule(&lines[n]) {
            rows.push(plain(rule.clone(), line));
            continue;
        }
        let cut: Vec<Vec<(usize, usize)>> = (0..columns).map(|c| cells.get(c).map_or_else(Vec::new, |(_, cell)| pieces(cell, widths[c]))).collect();
        for part in 0..cut.iter().map(Vec::len).max().unwrap_or(0).max(1) {
            let mut text = pad.clone();
            let mut styles = Vec::new();
            let mut links = Vec::new();
            for c in 0..columns {
                if c > 0 {
                    text.push_str(" │ ");
                }
                let mut used = 0;
                if let (Some((offset, cell)), Some(&(from, to))) = (cells.get(c), cut[c].get(part)) {
                    let column = text.chars().count();
                    let (start, end) = (offset + from, offset + to);
                    styles.extend(
                        ranges
                            .iter()
                            .filter(|r| r.line == line && r.start < end && r.end > start)
                            .map(|r| (r.start.max(start) - start + column, r.end.min(end) - start + column, r.style)),
                    );
                    links.extend(
                        wiki.iter()
                            .filter(|l| l.line == line && l.start < end && l.end > start)
                            .map(|l| (l.start.max(start) - start + column, l.end.min(end) - start + column, l.target.clone())),
                    );
                    text.extend(&cell[from..to]);
                    used = cell[from..to].iter().map(|&c| char_width(c)).sum();
                }
                text.push_str(&" ".repeat(widths[c].saturating_sub(used)));
            }
            rows.push(Row { text: text.trim_end().to_string(), line, kind: Kind::Normal, styles, links });
        }
        // once rows take several lines each, a rule keeps them apart
        if n > 1 && n + 1 < table.len() && cut.iter().any(|c| c.len() > 1) {
            rows.push(plain(rule.clone(), line));
        }
    }
    true
}

/// Which lines of a page belong to a code block: indented lines set as code from end to end, and the
/// blank lines between them.
fn code_lines(lines: &[String], styles: &[Range]) -> Vec<bool> {
    let mut code = vec![false; lines.len()];
    for r in styles.iter().filter(|r| r.style == Style::Code) {
        let Some(line) = lines.get(r.line) else { continue };
        let indent = line.chars().take_while(|&c| c == ' ').count();
        if indent >= 2 && r.start == indent && r.end == line.trim_end().chars().count() {
            code[r.line] = true;
        }
    }
    let mut last: Option<usize> = None;
    for i in 0..lines.len() {
        if code[i] {
            if let Some(from) = last {
                code[from..i].fill(true);
            }
            last = Some(i);
        } else if !lines[i].is_empty() {
            last = None;
        }
    }
    code
}

/// Wraps `page` to rows narrower than `width` (at least 20 columns are used). The second value gives,
/// for each line of the page, the index of its first row.
///
/// Widths are counted in characters, so wide characters such as Chinese ones take more room on screen.
pub fn layout(page: &Page, width: usize) -> (Vec<Row>, Vec<usize>) {
    let width = width.max(20);
    let mut rows = Vec::new();
    let mut row_of_line = Vec::new();
    let headings: Vec<usize> = page.sections().iter().map(|s| s.line).collect();
    let code = code_lines(page.lines(), &page.body().extras.styles);
    let mut next = 0;
    for (i, line) in page.lines().iter().enumerate() {
        if i < next {
            continue;
        }
        let table = table_length(&page.lines()[i..]);
        if table > 0 && page.lines()[i..i + table].iter().any(|l| display_width(l) > width - 1) {
            let ranges = &page.body().extras.styles;
            if narrow_table(&page.lines()[i..i + table], i, width - 1, ranges, &page.body().extras.links, &mut rows, &mut row_of_line) {
                next = i + table;
                continue;
            }
        }
        row_of_line.push(rows.len());
        let kind = if headings.contains(&i) {
            Kind::Heading
        } else if i == 0 {
            Kind::Dim
        } else if code[i] {
            Kind::Code
        } else if line.trim_start().starts_with('▌') {
            Kind::Callout
        } else {
            Kind::Normal
        };
        let pieces = wrap(line, width - 1);
        let ranges: Vec<&Range> = page.body().extras.styles.iter().filter(|r| r.line == i).collect();
        let styles = if ranges.is_empty() { vec![Vec::new(); pieces.len()] } else { row_styles(line, &pieces, &ranges) };
        let wiki: Vec<&Link> = page.body().extras.links.iter().filter(|l| l.line == i).collect();
        let links = if wiki.is_empty() { vec![Vec::new(); pieces.len()] } else { row_links(line, &pieces, &wiki) };
        for ((piece, styles), links) in pieces.into_iter().zip(styles).zip(links) {
            rows.push(Row { text: piece, line: i, kind, styles, links });
        }
    }
    (rows, row_of_line)
}

/// Word-wraps `text` to `width` chars, keeping a leading indent on continuation lines of
/// verbatim/bullet lines.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= width {
        return vec![text.to_string()];
    }
    let indent = chars.iter().take_while(|&&c| c == ' ').count();
    let hang = if text.trim_start().starts_with("* ") || text.trim_start().starts_with("> ") { indent + 2 } else { indent };
    let hang = hang.min(width / 2);
    // every row of a callout starts with its bar
    if let Some(body) = text.trim_start().strip_prefix("▌ ") {
        let lead = format!("{}▌ ", " ".repeat(indent.min(width / 2)));
        let room = width.saturating_sub(lead.chars().count()).max(2);
        let item = body.trim_start();
        let nested = " ".repeat(body.len() - item.len());
        return wrap(item, room.saturating_sub(nested.len()).max(2)).into_iter().map(|row| format!("{lead}{nested}{row}")).collect();
    }
    let mut out = Vec::new();
    let mut start = 0;
    let mut first = true;
    while start < chars.len() {
        let pad = if first { 0 } else { hang };
        let room = width - pad;
        if chars.len() - start <= room {
            out.push(format!("{}{}", " ".repeat(pad), chars[start..].iter().collect::<String>()));
            break;
        }
        let mut cut = start + room;
        // A window ending on a space already ends at a word boundary; breaking
        // at the last space inside it would push a word that fits exactly down.
        if chars.get(cut) != Some(&' ') {
            if let Some(sp) = chars[start..cut].iter().rposition(|&c| c == ' ') {
                if sp > 0 {
                    cut = start + sp;
                }
            }
        }
        let seg: String = chars[start..cut].iter().collect();
        out.push(format!("{}{}", " ".repeat(pad), seg.trim_end()));
        start = cut;
        while start < chars.len() && chars[start] == ' ' {
            start += 1;
        }
        first = false;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_split_a_row_without_losing_text() {
        let pieces = spans("héllo world", &[(1, 3), (6, 99)]);
        let shown: Vec<(&str, Option<usize>)> = pieces.iter().map(|s| (s.text.as_str(), s.mark)).collect();
        assert_eq!(shown, [("h", None), ("él", Some(0)), ("lo ", None), ("world", Some(1))]);
        assert_eq!(spans("abc", &[(2, 2), (5, 9)]).len(), 1);
        assert!(spans("", &[(0, 4)]).is_empty());
    }

    #[test]
    fn styles_follow_their_words_onto_wrapped_rows() {
        let pieces: Vec<String> = ["  * one two", "    three", "    four"].map(String::from).to_vec();
        let range = Range { line: 0, start: 8, end: 19, style: Style::Bold };
        let styles = row_styles("  * one two three four", &pieces, &[&range]);
        assert_eq!(styles, [vec![(8, 11, Style::Bold)], vec![(4, 9, Style::Bold)], vec![(4, 5, Style::Bold)]]);
        let row = Row { text: "ab cd".into(), line: 0, kind: Kind::Normal, styles: vec![(3, 5, Style::Code)], links: Vec::new() };
        let cut: Vec<(String, Vec<Style>)> = row_spans(&row, &[(1, 4)]).into_iter().map(|(s, st)| (s.text, st)).collect();
        assert_eq!(cut, [("a".into(), vec![]), ("b ".into(), vec![]), ("c".into(), vec![Style::Code]), ("d".into(), vec![Style::Code])]);
    }

    #[test]
    fn a_table_too_wide_for_the_window_wraps_inside_its_cells() {
        let lines: Vec<String> = ["  Name  │ Notes", "  ──────┼──────", "  first │ a long note that cannot fit on one row", "  b     │ short"].map(String::from).to_vec();
        assert_eq!(table_length(&lines), 4);
        let (mut rows, mut row_of_line) = (Vec::new(), Vec::new());
        let range = Range { line: 12, start: 10, end: 16, style: Style::Bold };
        let link = Link { line: 12, start: 10, end: 16, target: "there".into() };
        assert!(narrow_table(&lines, 10, 28, &[range], &[link], &mut rows, &mut row_of_line));
        let text: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(text.iter().all(|t| display_width(t) <= 28), "{text:?}");
        let bar = text[0].chars().position(|c| c == '│').unwrap();
        assert!(text.iter().filter(|t| t.contains('│')).all(|t| t.chars().position(|c| c == '│') == Some(bar)), "{text:?}");
        assert_eq!(row_of_line.len(), 4);
        assert_eq!(rows[row_of_line[2]].styles, [(10, 16, Style::Bold)]);
        assert_eq!(rows[row_of_line[2]].links, [(10, 16, "there".to_string())]);
        assert!(!narrow_table(&lines, 0, 9, &[], &[], &mut rows, &mut row_of_line));
    }

    #[test]
    fn wiki_links_stay_on_their_piece_of_a_wrapped_row() {
        let piece = String::from("see my notes");
        let link = Link { line: 0, start: 4, end: 12, target: String::from("notes") };
        assert_eq!(row_links("see my notes", &[piece], &[&link]), [vec![(4, 12, String::from("notes"))]]);
    }

    #[test]
    fn code_blocks_are_told_from_inline_code() {
        let lines: Vec<String> = ["text with code", "", "  let a = 1;", "", "      a", "", "after", "  x"].map(String::from).to_vec();
        let set = |line: usize, start: usize, end: usize| Range { line, start, end, style: Style::Code };
        let found = code_lines(&lines, &[set(0, 10, 14), set(2, 2, 12), set(4, 6, 7), set(99, 2, 3)]);
        assert_eq!(found, [false, false, true, true, true, false, false, false]);
    }

    #[test]
    fn long_lines_wrap_at_spaces_and_hang_under_their_indent() {
        assert_eq!(wrap("short", 20), ["short"]);
        assert_eq!(wrap("  * one two three four five", 14), ["  * one two", "    three four", "    five"]);
        assert_eq!(wrap("  * one two three four", 14), ["  * one two", "    three four"]);
        for width in [1, 2, 7, 19, 40] {
            assert!(wrap("averyveryveryverylongwordwithoutspaces and more", width.max(2)).iter().all(|r| r.chars().count() <= width.max(2)));
        }
    }
}
