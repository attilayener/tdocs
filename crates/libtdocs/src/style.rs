//! Bold, italic, code and pictures. Converters mark them in the page text with private-use characters.
//! A built pack stores the text without the marks and lists them in `styles.json`, so the text stays
//! plain for search and for other readers of the format.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

/// Around bold text.
pub const BOLD: (char, char) = ('\u{e001}', '\u{e002}');
/// Around italic text.
pub const ITALIC: (char, char) = ('\u{e003}', '\u{e004}');
/// Around code.
pub const CODE: (char, char) = ('\u{e005}', '\u{e006}');
/// Around the address of a picture; the address is not part of the text.
pub const PICTURE: (char, char) = ('\u{e010}', '\u{e011}');
/// Around the target of a `[[page|label]]` link; the target is not part of the text.
pub const LINK_TARGET: (char, char) = ('\u{e012}', '\u{e013}');
/// Around the displayed label of a `[[page|label]]` link.
pub const LINK_LABEL: (char, char) = ('\u{e014}', '\u{e015}');

/// How a stretch of text is set.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Style {
    /// Strong emphasis.
    Bold,
    /// Emphasis.
    Italic,
    /// Code.
    Code,
}

/// A styled stretch of one line, from `start` up to `end`, counted in characters.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Range {
    /// Line of the page, counted from 0.
    pub line: usize,
    /// First character.
    pub start: usize,
    /// One past the last character.
    pub end: usize,
    /// The style.
    pub style: Style,
}

/// A picture that belongs under a line.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Picture {
    /// Line of the page, counted from 0.
    pub line: usize,
    /// Where the picture is, as the converter or the importer wrote it.
    pub src: String,
}

/// A wiki link shown by its label, with the page it opens kept out of the text.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Link {
    /// Line of the page, counted from 0.
    pub line: usize,
    /// First character of the displayed label.
    pub start: usize,
    /// One past the last character of the displayed label.
    pub end: usize,
    /// The page the link opens.
    pub target: String,
}

/// Everything about a page that its plain text does not say.
#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Extras {
    /// Styled stretches.
    #[serde(default)]
    pub styles: Vec<Range>,
    /// Pictures.
    #[serde(default)]
    pub pictures: Vec<Picture>,
    /// Wiki links.
    #[serde(default)]
    pub links: Vec<Link>,
}

impl Extras {
    /// True when there is nothing to keep.
    pub fn is_empty(&self) -> bool {
        self.styles.is_empty() && self.pictures.is_empty() && self.links.is_empty()
    }
}

/// True for the characters used as marks.
pub fn is_mark(c: char) -> bool {
    matches!(c, '\u{e001}'..='\u{e006}' | '\u{e010}'..='\u{e015}')
}

/// The text without marks and picture addresses.
pub fn strip(text: &str) -> Cow<'_, str> {
    if !text.contains(is_mark) {
        return text.into();
    }
    let mut hidden = false;
    let kept: String = text
        .chars()
        .filter(|&c| {
            if c == PICTURE.0 || c == LINK_TARGET.0 {
                hidden = true;
            } else if c == PICTURE.1 || c == LINK_TARGET.1 {
                hidden = false;
                return false;
            } else if c == LINK_LABEL.0 || c == LINK_LABEL.1 {
                return false;
            } else if c == '\n' {
                hidden = false;
            }
            !hidden && !is_mark(c)
        })
        .collect();
    kept.into()
}

/// Puts `text` between a pair of marks, leaving surrounding spaces outside. Blank text stays as it is.
pub fn wrap(text: &str, marks: (char, char)) -> String {
    let inner = text.trim();
    if inner.is_empty() {
        return text.to_string();
    }
    let lead = &text[..text.len() - text.trim_start().len()];
    let tail = &text[text.trim_end().len()..];
    format!("{lead}{}{inner}{}{tail}", marks.0, marks.1)
}

/// Adds what the marks in one line say to `extras`. Marks without a partner are ignored.
pub(crate) fn read_line(number: usize, line: &str, extras: &mut Extras) {
    let mut at = 0;
    let mut open: Vec<(char, usize)> = Vec::new();
    let mut address: Option<String> = None;
    let mut target: Option<String> = None;
    let mut pending_target: Option<String> = None;
    let mut label_start: Option<usize> = None;
    for c in line.chars() {
        if c == PICTURE.0 {
            address = Some(String::new());
        } else if c == PICTURE.1 {
            if let Some(src) = address.take() {
                extras.pictures.push(Picture { line: number, src });
            }
        } else if c == LINK_TARGET.0 {
            target = Some(String::new());
        } else if c == LINK_TARGET.1 {
            pending_target = target.take();
        } else if c == LINK_LABEL.0 {
            label_start = Some(at);
        } else if c == LINK_LABEL.1 {
            if let (Some(start), Some(target)) = (label_start.take(), pending_target.take()) {
                if at > start {
                    extras.links.push(Link { line: number, start, end: at, target });
                }
            }
        } else if let Some(t) = target.as_mut() {
            t.push(c);
        } else if let Some(src) = address.as_mut() {
            src.push(c);
        } else if !is_mark(c) {
            at += 1;
        } else if let Some(style) = [(BOLD, Style::Bold), (ITALIC, Style::Italic), (CODE, Style::Code)].iter().find(|(m, _)| m.1 == c) {
            if let Some(found) = open.iter().rposition(|(o, _)| *o == (style.0).0) {
                let (_, start) = open.remove(found);
                if at > start {
                    extras.styles.push(Range { line: number, start, end: at, style: style.1 });
                }
            }
        } else {
            open.push((c, at));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_become_ranges_and_leave_the_text() {
        let line = format!("a {} b {}", wrap("bold", BOLD), wrap("é", CODE));
        assert_eq!(strip(&line), "a bold b é");
        let mut extras = Extras::default();
        read_line(3, &line, &mut extras);
        assert_eq!(extras.styles, [Range { line: 3, start: 2, end: 6, style: Style::Bold }, Range { line: 3, start: 9, end: 10, style: Style::Code }]);
        let picture = format!("{}images/1.png{}[image: x]", PICTURE.0, PICTURE.1);
        assert_eq!(strip(&picture), "[image: x]");
        read_line(0, &picture, &mut extras);
        assert_eq!(extras.pictures[0].src, "images/1.png");
    }

    #[test]
    fn wiki_links_show_their_label_and_keep_the_target() {
        let line = format!("see {}{}{}{}{}", LINK_TARGET.0, "notes", LINK_TARGET.1, LINK_LABEL.0, wrap("my notes", BOLD));
        let line = format!("{line}{}", LINK_LABEL.1);
        assert_eq!(strip(&line), "see my notes");
        let mut extras = Extras::default();
        read_line(2, &line, &mut extras);
        assert_eq!(extras.links, [Link { line: 2, start: 4, end: 12, target: "notes".into() }]);
        assert_eq!(extras.styles, [Range { line: 2, start: 4, end: 12, style: Style::Bold }]);
    }

    #[test]
    fn marks_without_a_partner_are_ignored() {
        let mut extras = Extras::default();
        read_line(0, "\u{e002}a\u{e001}b\u{e011}c\u{e010}d", &mut extras);
        assert!(extras.is_empty(), "{extras:?}");
    }
}
