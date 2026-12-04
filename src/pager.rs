//! A small `less`-style pager with vim-style motions: a cursor line, counts (`5j`), `gg`/`G`,
//! `H`/`M`/`L`, `zt`/`zz`/`zb`, `{`/`}`, `:N` jumps and `:set nu`/`rnu` line numbers. Also wrapped
//! text, section headings, `/` search with highlights, `n`/`N`, a section list (`t`) and paging keys.
//! `?` searches backwards, `:grep words` searches every installed page and `:open name` jumps to a
//! page (both are handed back to `main.rs` as a `Nav`). Works on Windows, Linux, macOS and Android.

use crate::index::Page;
use crate::render::{layout, row_spans, Kind, Row};
use libtdocs::style::Style;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use crossterm::{
    cursor, event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    execute, queue,
    style::{Attribute, Color, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor},
    terminal::{self, ClearType},
};
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::Duration;

/// One screen update, collected before it is sent.
type Frame = Vec<u8>;

fn present(frame: &[u8]) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(frame)?;
    out.flush()
}

/// Marks a search term as a regular expression (see `regex_term`).
const REGEX_MARK: char = '\u{1}';

/// A `terms` entry for `run` that is a regular expression, not plain text.
pub fn regex_term(pattern: &str) -> String {
    format!("{REGEX_MARK}{pattern}")
}

/// Where the pager wants to go next; `main.rs` does the work (it owns the index and the pickers).
/// The `usize` is the cursor line, so a cancelled picker returns to the same spot.
pub enum Nav {
    /// a page id (from `[` / `]` / `c`)
    Page(String),
    /// `:open name`
    Open(String, usize),
    /// `:grep words`
    Grep(String, usize),
}

/// Session history for the `/` `?` prompt and the `:` prompt (Up / Down recall).
static SEARCH_HIST: Mutex<Vec<String>> = Mutex::new(Vec::new());
static CMD_HIST: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn remember(hist: &Mutex<Vec<String>>, entry: &str) {
    if let Ok(mut v) = hist.lock() {
        if !entry.is_empty() && v.last().map(String::as_str) != Some(entry) {
            v.push(entry.to_string());
        }
    }
}

/// Up / Down through `hist`; `pos` is `usize::MAX` when not browsing.
fn recall(hist: &Mutex<Vec<String>>, pos: &mut usize, up: bool) -> Option<String> {
    let v = hist.lock().ok()?;
    if v.is_empty() || (!up && *pos == usize::MAX) {
        return None;
    }
    if up {
        *pos = if *pos == usize::MAX { v.len() - 1 } else { pos.saturating_sub(1) };
        v.get(*pos).cloned()
    } else if *pos + 1 < v.len() {
        *pos += 1;
        v.get(*pos).cloned()
    } else {
        *pos = usize::MAX;
        Some(String::new())
    }
}

const HELP: &[&str] = &[
    "move      j k  down/up [N]     gg G  top/bottom, [N]G = line N     H M L  screen top/middle/bottom",
    "          { }  paragraph       ctrl-e ctrl-y  scroll a line         :N :$ :+N :-N  jump to a line",
    "scroll    space f  page down   b  page up   d u  half page   zt zz zb  cursor line to top/middle/bottom",
    "search    /text  forward   ?text  backward   n N  next/previous   up/down in the prompt  history",
    "          the text is a regex (a\\.b, ^foo, x|y, \\bword\\b); lower-case ignores case, a capital makes it exact",
    "tdocs      :grep regex  search every installed page (S)     :open name  jump to a page (O)",
    "          [ ] or left/right  previous/next page   c  contents   t  sections",
    "view      :set nu  :set rnu  line numbers (also nonu, nornu, nu!, rnu!; saved)",
    "          v  select lines, y copies them",
    "mouse     wheel scrolls   click places the cursor   drag selects, right click copies",
    "          double click follows a [[link]] or searches the word   click the status bar for sections",
    "          :set nomouse  hands the mouse back to the terminal",
    "other     :help or F1  this screen     q or :q  quit",
];

/// `:set nu` / `:set rnu`; saved in `<data dir>/pager` so they stick between runs.
static NUMBER: AtomicBool = AtomicBool::new(false);
static RELATIVE: AtomicBool = AtomicBool::new(false);

/// Lines kept visible above and below the cursor before the view scrolls (vim's `scrolloff`).
const SCROLLOFF: usize = 5;

fn settings_file() -> std::path::PathBuf {
    crate::pack::data_dir().join("pager")
}

static MOUSE: AtomicBool = AtomicBool::new(true);
/// Rows the wheel moves at one notch.
const WHEEL: isize = 3;

fn load_settings() {
    let text = std::fs::read_to_string(settings_file()).unwrap_or_default();
    let has = |w: &str| text.split_whitespace().any(|x| x == w);
    NUMBER.store(has("nu"), Relaxed);
    RELATIVE.store(has("rnu"), Relaxed);
    // a host application's terminal view handles touches itself
    MOUSE.store(if crate::host::active() { has("mouse") } else { !has("nomouse") }, Relaxed);
}

fn save_settings() {
    let mut words = Vec::new();
    if NUMBER.load(Relaxed) {
        words.push("nu");
    }
    if RELATIVE.load(Relaxed) {
        words.push("rnu");
    }
    if !MOUSE.load(Relaxed) {
        words.push("nomouse");
    } else if crate::host::active() {
        words.push("mouse");
    }
    let path = settings_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, words.join(" "));
}

enum Mode {
    Normal,
    Search(String),
    Help,
    /// `:` command line
    Command(String),
    Toc(usize),
    /// host builds: pick lines to send to the host's editor: (marked start, cursor), logical lines
    Select(Option<usize>, usize),
}

struct Pager<'a> {
    page: &'a Page,
    rows: Vec<Row>,
    row_of_line: Vec<usize>,
    top: usize,
    /// cursor, as a logical line of the page
    cursor: usize,
    /// (line, wrapped row within it) the arrows reached; ignored once the cursor is on another line
    sub: (usize, usize),
    /// pending vim-style prefix: count typed so far (0 = none), and a waiting `g` / `z`
    count: usize,
    pend_g: bool,
    pend_z: bool,
    width: usize,
    height: usize,
    terms: Vec<String>,
    /// rows that show part of a picture, by row number
    art: std::collections::HashMap<usize, Vec<crate::picture::Cell>>,
    /// (row, start char, length in chars)
    matches: Vec<(usize, usize, usize)>,
    current: Option<usize>,
    mode: Mode,
    note: String,
    go: Option<Nav>,
    /// the search pattern when it is a regular expression (else `terms` holds plain text)
    regex: Option<regex::Regex>,
    /// `/` (true) or `?` (false) was the last search
    search_fwd: bool,
    /// the last search had a capital letter, so it matches case
    case_sensitive: bool,
    /// position in the prompt history, `usize::MAX` when not browsing
    hist_pos: usize,
    /// line the left button went down on, while it is held
    press: Option<usize>,
    /// row and time of the last click, to tell a double click
    clicked: Option<(usize, std::time::Instant)>,
}

/// Takes the mouse from the terminal, or gives it back.
fn set_mouse(on: bool) {
    static TAKEN: AtomicBool = AtomicBool::new(false);
    if TAKEN.swap(on, Relaxed) != on {
        let _ = if on {
            execute!(io::stdout(), crossterm::event::EnableMouseCapture)
        } else {
            execute!(io::stdout(), crossterm::event::DisableMouseCapture)
        };
    }
}

/// The target of a `[[page]]` or `[[page|label]]` that covers `column`.
fn link_under(chars: &[char], column: usize) -> Option<String> {
    let open = (0..=column.min(chars.len().checked_sub(2)?)).rev().find(|&i| chars[i..].starts_with(&['[', '[']))?;
    let close = (open + 2..chars.len() - 1).find(|&i| chars[i..].starts_with(&[']', ']']))?;
    if column > close + 1 {
        return None;
    }
    let inside: String = chars[open + 2..close].iter().collect();
    let target = inside.split(['|', '#']).next()?.trim().to_string();
    (!target.is_empty()).then_some(target)
}

/// The word covering `column`, empty if there is none.
fn word_under(chars: &[char], column: usize) -> String {
    let part = |c: &char| c.is_alphanumeric() || *c == '_';
    if !chars.get(column).is_some_and(part) {
        return String::new();
    }
    let start = (0..column).rev().take_while(|&i| part(&chars[i])).last().unwrap_or(column);
    chars[start..].iter().take_while(|c| part(c)).collect()
}

struct RawGuard;

impl RawGuard {
    fn new() -> io::Result<RawGuard> {
        terminal::enable_raw_mode()?;
        execute!(io::stdout(), terminal::EnterAlternateScreen, cursor::Hide)?;
        Ok(RawGuard)
    }
}

impl Drop for RawGuard {
    fn drop(&mut self) {
        set_mouse(false);
        let _ = execute!(io::stdout(), cursor::Show, terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

/// Returns where to go next, if anywhere ([ and ] follow the page's Previous:/Next: lines).
pub fn run(page: &Page, start_line: usize, terms: Vec<String>, note: &str) -> io::Result<Option<Nav>> {
    let _guard = RawGuard::new()?;
    load_settings();
    set_mouse(MOUSE.load(Relaxed));
    let (w, h) = terminal::size()?;
    let mut p = Pager {
        page,
        rows: Vec::new(),
        row_of_line: Vec::new(),
        top: 0,
        cursor: start_line,
        sub: (usize::MAX, 0),
        count: 0,
        pend_g: false,
        pend_z: false,
        width: w as usize,
        height: h as usize,
        terms,
        art: Default::default(),
        matches: Vec::new(),
        current: None,
        mode: Mode::Normal,
        note: note.to_string(),
        go: None,
        regex: None,
        search_fwd: true,
        case_sensitive: false,
        hist_pos: usize::MAX,
        press: None,
        clicked: None,
    };
    if let Some(pat) = p.terms.first().and_then(|t| t.strip_prefix(REGEX_MARK)).map(String::from) {
        p.set_pattern(&pat);
    }
    p.layout();
    p.cursor = start_line.min(p.last_line());
    p.top = p.row_of_line.get(start_line).copied().unwrap_or(0);
    p.find_matches();
    if !p.matches.is_empty() {
        p.current = p.matches.iter().position(|m| m.0 >= p.top).or(Some(0));
    }
    p.clamp();
    loop {
        p.draw()?;
        // A held arrow key repeats faster than a slow terminal repaints. Applying every waiting event
        // before the next frame keeps the view in step with the keyboard instead of trailing behind it.
        let mut next = Some(event::read()?);
        while let Some(ev) = next {
            match ev {
                Event::Resize(w, h) => {
                    p.width = w as usize;
                    p.height = h as usize;
                    p.relayout();
                }
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    if p.key(k) {
                        return Ok(p.go.take());
                    }
                }
                Event::Mouse(m) => {
                    if p.mouse(m) {
                        return Ok(p.go.take());
                    }
                }
                _ => {}
            }
            next = if event::poll(Duration::ZERO)? { Some(event::read()?) } else { None };
        }
    }
}

impl<'a> Pager<'a> {
    fn body_height(&self) -> usize {
        // two bottom rows: the status bar, and below it the command / message line
        self.height.saturating_sub(2).max(1)
    }

    fn gutter_width(&self) -> usize {
        if NUMBER.load(Relaxed) || RELATIVE.load(Relaxed) {
            self.page.lines().len().to_string().len().max(2) + 1
        } else {
            0
        }
    }

    /// Re-wraps for the current size / gutter, keeping the top line and the cursor.
    fn relayout(&mut self) {
        let line = self.rows.get(self.top).map_or(0, |r| r.line);
        self.layout();
        self.top = self.row_of_line.get(line).copied().unwrap_or(0);
        self.find_matches();
        self.clamp();
        self.keep_in_view();
    }

    fn last_line(&self) -> usize {
        self.page.lines().len().saturating_sub(1)
    }

    /// Display row of the cursor: the first row of its line, or the wrapped row the arrows reached.
    fn cur_row(&self) -> usize {
        let Some(&first) = self.row_of_line.get(self.cursor) else { return 0 };
        if self.sub.0 != self.cursor {
            return first;
        }
        let end = self.row_of_line.get(self.cursor + 1).copied().unwrap_or(self.rows.len());
        first + self.sub.1.min(end.saturating_sub(first + 1))
    }

    /// Moves the cursor to a logical line and scrolls just enough to show it.
    fn set_cursor(&mut self, line: usize) {
        self.cursor = line.min(self.last_line());
        self.sub = (usize::MAX, 0);
        self.follow();
    }

    /// Moves by screen rows, so passing a long wrapped line scrolls as evenly as passing short ones.
    fn step_rows(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let row = (self.cur_row() as isize + delta).clamp(0, self.rows.len() as isize - 1) as usize;
        self.cursor = self.rows[row].line;
        self.sub = (self.cursor, row - self.row_of_line[self.cursor]);
        self.follow();
    }

    /// Scrolls just enough to keep the cursor row inside the margin.
    fn follow(&mut self) {
        let (r, body) = (self.cur_row(), self.body_height());
        let so = self.scrolloff();
        if r < self.top + so {
            self.top = r.saturating_sub(so);
        } else if r + so >= self.top + body {
            self.top = r + so + 1 - body;
        }
        self.clamp();
    }

    fn scrolloff(&self) -> usize {
        SCROLLOFF.min(self.body_height().saturating_sub(1) / 2)
    }

    /// Pulls the cursor back inside the screen (minus the scrolloff margin) after the view moved.
    fn keep_in_view(&mut self) {
        let (r, body, so) = (self.cur_row(), self.body_height(), self.scrolloff());
        let last = self.rows.len().saturating_sub(1);
        let max = self.rows.len().saturating_sub(body);
        let lo = if self.top == 0 { 0 } else { self.top + so };
        let hi = if self.top >= max { last } else { self.top + body - 1 - so };
        if r < lo {
            self.cursor = self.rows.get(lo.min(last)).map_or(0, |x| x.line);
        } else if r > hi {
            self.cursor = self.rows.get(hi).map_or(0, |x| x.line);
        }
    }

    /// Scrolls the view by `delta` rows; the cursor moves along with it (Ctrl-d / Ctrl-f style).
    fn scroll(&mut self, delta: isize) {
        let max = self.rows.len().saturating_sub(self.body_height()) as isize;
        self.top = (self.top as isize + delta).clamp(0, max) as usize;
        let r = (self.cur_row() as isize + delta).clamp(0, self.rows.len() as isize - 1) as usize;
        self.cursor = self.rows[r].line;
        self.keep_in_view();
    }

    /// Scrolls the view without moving the cursor, unless it would leave the screen (Ctrl-e / Ctrl-y).
    fn scroll_view(&mut self, delta: isize) {
        let max = self.rows.len().saturating_sub(self.body_height()) as isize;
        self.top = (self.top as isize + delta).clamp(0, max) as usize;
        self.keep_in_view();
    }

    /// Next / previous blank line (`}` / `{`), `n` times.
    fn paragraph(&mut self, forward: bool, n: usize) {
        let lines = self.page.lines();
        let step = |i: usize| if forward { (i + 1).min(lines.len() - 1) } else { i.saturating_sub(1) };
        let edge = if forward { lines.len() - 1 } else { 0 };
        let mut i = self.cursor;
        for _ in 0..n {
            while i != edge && lines[i].trim().is_empty() {
                i = step(i);
            }
            while i != edge && !lines[i].trim().is_empty() {
                i = step(i);
            }
        }
        self.set_cursor(i);
    }

    fn jump_to_section(&mut self, section: usize) {
        let line = self.page.sections()[section].line;
        self.mode = Mode::Normal;
        self.top = self.row_of_line.get(line).copied().unwrap_or(0);
        self.clamp();
        self.cursor = line.min(self.last_line());
    }

    /// Runs a `:` command. Returns true to quit.
    fn command(&mut self, cmd: &str) -> bool {
        let cmd = cmd.trim();
        let cur = self.cursor;
        if let Ok(n) = cmd.parse::<usize>() {
            self.set_cursor(n.saturating_sub(1));
        } else if cmd == "$" {
            self.set_cursor(self.last_line());
        } else if let Some(n) = cmd.strip_prefix('+').and_then(|n| n.parse::<usize>().ok()) {
            self.set_cursor(cur + n);
        } else if let Some(n) = cmd.strip_prefix('-').and_then(|n| n.parse::<usize>().ok()) {
            self.set_cursor(cur.saturating_sub(n));
        } else if matches!(cmd, "q" | "q!" | "quit") {
            return true;
        } else if let Some(opts) = cmd.strip_prefix("set ").or_else(|| cmd.strip_prefix("se ")) {
            for o in opts.split_whitespace() {
                let (flag, name) = match o.strip_suffix('!') {
                    Some(n) => (None, n),
                    None => match o.strip_prefix("no") {
                        Some(n) => (Some(false), n),
                        None => (Some(true), o),
                    },
                };
                let target = match name {
                    "nu" | "number" => &NUMBER,
                    "rnu" | "relativenumber" => &RELATIVE,
                    "mouse" => &MOUSE,
                    _ => {
                        self.note = format!("unknown option: {o}");
                        continue;
                    }
                };
                target.store(flag.unwrap_or_else(|| !target.load(Relaxed)), Relaxed);
            }
            save_settings();
            set_mouse(MOUSE.load(Relaxed));
            self.relayout();
        } else if matches!(cmd, "help" | "h") {
            self.mode = Mode::Help;
        } else if let Some(rest) = command_arg(cmd, &["grep", "gr", "k", "vimgrep"]) {
            if rest.is_empty() {
                self.note = "usage: :grep words".into();
            } else {
                self.go = Some(Nav::Grep(rest.to_string(), self.cursor));
                return true;
            }
        } else if let Some(rest) = command_arg(cmd, &["open", "o", "find", "f", "e", "edit"]) {
            if rest.is_empty() {
                self.note = "usage: :open page-name".into();
            } else {
                self.go = Some(Nav::Open(rest.to_string(), self.cursor));
                return true;
            }
        } else if !cmd.is_empty() {
            self.note = format!("not a command: {cmd}");
        }
        false
    }

    fn layout(&mut self) {
        let width = self.width.saturating_sub(self.gutter_width()).max(20);
        (self.rows, self.row_of_line) = layout(self.page, width);
        self.add_pictures(width);
    }

    /// Puts the rows of each picture under the line that names it. They count as rows of that line, so
    /// moving and scrolling treat them like wrapped text. Without colour there is only the line.
    fn add_pictures(&mut self, width: usize) {
        self.art.clear();
        let pictures = &self.page.body().extras.pictures;
        let Some(folder) = self.page.pack_dir() else { return };
        if pictures.is_empty() || std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
            return;
        }
        let columns = width.saturating_sub(4).min(100) as u32;
        let height = self.height.saturating_sub(4).clamp(4, 40) as u32;
        let plain = std::mem::take(&mut self.rows);
        self.row_of_line.clear();
        let mut plain = plain.into_iter().peekable();
        while let Some(row) = plain.next() {
            let line = row.line;
            while self.row_of_line.len() <= line {
                self.row_of_line.push(self.rows.len());
            }
            self.rows.push(row);
            if plain.peek().is_some_and(|next| next.line == line) {
                continue;
            }
            for picture in pictures.iter().filter(|p| p.line == line) {
                for cells in crate::picture::cells(folder, &picture.src, columns, height).unwrap_or_default() {
                    self.art.insert(self.rows.len(), cells);
                    self.rows.push(Row { text: String::new(), line, kind: Kind::Normal, styles: Vec::new(), links: Vec::new() });
                }
            }
        }
    }

    fn clamp(&mut self) {
        let max = self.rows.len().saturating_sub(self.body_height());
        if self.top > max {
            self.top = max;
        }
    }

    /// Sets the search pattern: a regular expression (smartcase), or plain text when it does not compile.
    /// Returns false for the plain-text fallback.
    fn set_pattern(&mut self, q: &str) -> bool {
        self.case_sensitive = q.chars().any(char::is_uppercase);
        match regex::RegexBuilder::new(q).case_insensitive(!self.case_sensitive).build() {
            Ok(re) => {
                self.regex = Some(re);
                self.terms.clear();
                true
            }
            Err(_) => {
                self.regex = None;
                self.terms = vec![if self.case_sensitive { q.to_string() } else { q.to_lowercase() }];
                false
            }
        }
    }

    fn find_matches(&mut self) {
        self.matches.clear();
        if let Some(re) = &self.regex {
            for (ri, row) in self.rows.iter().enumerate() {
                for m in re.find_iter(&row.text).filter(|m| !m.is_empty()) {
                    let start = row.text[..m.start()].chars().count();
                    self.matches.push((ri, start, row.text[m.start()..m.end()].chars().count()));
                }
            }
            self.current = None;
            return;
        }
        for (ri, row) in self.rows.iter().enumerate() {
            let chars: Vec<char> = if self.case_sensitive { row.text.chars().collect() } else { row.text.to_lowercase().chars().collect() };
            for t in &self.terms {
                let needle: Vec<char> = t.chars().collect();
                if needle.is_empty() || chars.len() < needle.len() {
                    continue;
                }
                let mut i = 0;
                while i + needle.len() <= chars.len() {
                    if chars[i..i + needle.len()] == needle[..] {
                        self.matches.push((ri, i, needle.len()));
                        i += needle.len();
                    } else {
                        i += 1;
                    }
                }
            }
        }
        self.matches.sort();
        self.current = None;
    }

    fn goto_match(&mut self, idx: usize) {
        self.current = Some(idx);
        let row = self.matches[idx].0;
        let third = self.body_height() / 3;
        self.top = row.saturating_sub(third);
        self.clamp();
        self.cursor = self.rows[row].line;
    }

    fn search(&mut self, q: &str) {
        let q = q.trim();
        if q.is_empty() {
            return;
        }
        // a regular expression, smartcase: a capital letter in the pattern makes it exact
        let is_regex = self.set_pattern(q);
        self.find_matches();
        if self.matches.is_empty() {
            self.note = format!("pattern not found: {q}");
            return;
        }
        if !is_regex {
            self.note = "not a valid regex, searching for the text".into();
        }
        let row = self.cur_row();
        let idx = if self.search_fwd {
            self.matches.iter().position(|m| m.0 > row).unwrap_or(0)
        } else {
            self.matches.iter().rposition(|m| m.0 < row).unwrap_or(self.matches.len() - 1)
        };
        self.goto_match(idx);
    }

    fn step_match(&mut self, forward: bool) {
        if self.matches.is_empty() {
            self.note = "no search pattern (use /word or ?word)".into();
            return;
        }
        let n = self.matches.len();
        let cur = self.current.unwrap_or(if forward { n - 1 } else { 0 });
        let next = if forward { (cur + 1) % n } else { (cur + n - 1) % n };
        self.goto_match(next);
    }

    /// Returns true to quit.
    fn key(&mut self, k: KeyEvent) -> bool {
        self.note.clear();
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match &mut self.mode {
            Mode::Search(buf) => {
                match k.code {
                    KeyCode::Esc => self.mode = Mode::Normal,
                    KeyCode::Enter => {
                        let q = std::mem::take(buf);
                        self.mode = Mode::Normal;
                        remember(&SEARCH_HIST, q.trim());
                        self.search(&q);
                    }
                    KeyCode::Up | KeyCode::Down => {
                        if let Some(h) = recall(&SEARCH_HIST, &mut self.hist_pos, k.code == KeyCode::Up) {
                            *buf = h;
                        }
                    }
                    KeyCode::Backspace => {
                        if buf.pop().is_none() {
                            self.mode = Mode::Normal;
                        }
                    }
                    KeyCode::Char(c) if !ctrl => buf.push(c),
                    _ => {}
                }
                return false;
            }
            Mode::Help => {
                self.mode = Mode::Normal;
                return false;
            }
            Mode::Command(buf) => {
                match k.code {
                    KeyCode::Esc => self.mode = Mode::Normal,
                    KeyCode::Enter => {
                        let c = std::mem::take(buf);
                        self.mode = Mode::Normal;
                        remember(&CMD_HIST, c.trim());
                        return self.command(&c);
                    }
                    KeyCode::Up | KeyCode::Down => {
                        if let Some(h) = recall(&CMD_HIST, &mut self.hist_pos, k.code == KeyCode::Up) {
                            *buf = h;
                        }
                    }
                    KeyCode::Backspace => {
                        if buf.pop().is_none() {
                            self.mode = Mode::Normal;
                        }
                    }
                    KeyCode::Char(c) if !ctrl => buf.push(c),
                    _ => {}
                }
                return false;
            }
            Mode::Toc(sel) => {
                let n = self.page.sections().len();
                match k.code {
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('t') => self.mode = Mode::Normal,
                    KeyCode::Down | KeyCode::Char('j') => *sel = (*sel + 1).min(n - 1),
                    KeyCode::Up | KeyCode::Char('k') => *sel = sel.saturating_sub(1),
                    KeyCode::Home | KeyCode::Char('g') => *sel = 0,
                    KeyCode::End | KeyCode::Char('G') => *sel = n - 1,
                    KeyCode::Enter => {
                        let chosen = *sel;
                        self.jump_to_section(chosen);
                    }
                    _ => {}
                }
                return false;
            }
            Mode::Normal => {}
            Mode::Select(..) => {}
        }
        if let Mode::Select(mark, cur) = self.mode {
            let n = self.page.lines().len();
            match k.code {
                KeyCode::Esc | KeyCode::Char('q') => self.mode = Mode::Normal,
                KeyCode::Down | KeyCode::Char('j') => self.select_to(mark, (cur + 1).min(n - 1)),
                KeyCode::Up | KeyCode::Char('k') => self.select_to(mark, cur.saturating_sub(1)),
                KeyCode::Char('v') | KeyCode::Char(' ') => self.select_to(Some(mark.unwrap_or(cur)), cur),
                KeyCode::Enter | KeyCode::Char('y') => {
                    let a = mark.unwrap_or(cur);
                    return self.take_lines(a.min(cur), a.max(cur));
                }
                _ => {}
            }
            return false;
        }
        let page = self.body_height();
        let max = self.rows.len().saturating_sub(page);
        // vim-style prefixes: a count (`12j`), then possibly `g` or `z` waiting for a second key
        let count = self.count;
        let (g, z) = (std::mem::take(&mut self.pend_g), std::mem::take(&mut self.pend_z));
        if let KeyCode::Char(c) = k.code {
            if !ctrl && !g && !z && c.is_ascii_digit() && (c != '0' || count > 0) {
                self.count = (count * 10 + c as usize - '0' as usize).min(100_000);
                return false;
            }
        }
        self.count = 0;
        let n = count.max(1);
        if g || z {
            let r = self.cur_row();
            match (g, k.code) {
                (true, KeyCode::Char('g')) => self.set_cursor(count.saturating_sub(1)),
                (true, KeyCode::Char('j')) => self.set_cursor(self.cursor + n),
                (true, KeyCode::Char('k')) => self.set_cursor(self.cursor.saturating_sub(n)),
                (false, KeyCode::Char('t') | KeyCode::Enter) => self.top = r.min(max),
                (false, KeyCode::Char('z' | '.')) => self.top = r.saturating_sub(page / 2).min(max),
                (false, KeyCode::Char('b' | '-')) => self.top = (r + 1).saturating_sub(page).min(max),
                _ => {}
            }
            return false;
        }
        let line_at = |p: &Self, row: usize| p.rows.get(row.min(p.rows.len().saturating_sub(1))).map_or(0, |r| r.line);
        match k.code {
            KeyCode::Char('q') | KeyCode::Esc => return true,
            KeyCode::Char('c') if ctrl => return true,
            KeyCode::Char('e') if ctrl => self.scroll_view(n as isize),
            KeyCode::Char('y') if ctrl => self.scroll_view(-(n as isize)),
            KeyCode::Down => self.step_rows(n as isize),
            KeyCode::Up => self.step_rows(-(n as isize)),
            KeyCode::Char('j') | KeyCode::Enter => self.set_cursor(self.cursor + n),
            KeyCode::Char('k') => self.set_cursor(self.cursor.saturating_sub(n)),
            KeyCode::PageDown | KeyCode::Char(' ') | KeyCode::Char('f') => self.scroll(page.saturating_sub(1) as isize),
            KeyCode::PageUp | KeyCode::Char('b') => self.scroll(-(page.saturating_sub(1) as isize)),
            KeyCode::Char('d') => self.scroll((page / 2) as isize),
            KeyCode::Char('u') => self.scroll(-((page / 2) as isize)),
            KeyCode::Home => self.set_cursor(0),
            KeyCode::End => self.set_cursor(self.last_line()),
            KeyCode::Char('g') => {
                self.pend_g = true;
                self.count = count;
            }
            KeyCode::Char('z') => {
                self.pend_z = true;
                self.count = count;
            }
            KeyCode::Char('G') => self.set_cursor(if count > 0 { count - 1 } else { self.last_line() }),
            KeyCode::Char('H') => self.set_cursor(line_at(self, self.top + n - 1)),
            KeyCode::Char('L') => self.set_cursor(line_at(self, (self.top + page).saturating_sub(n))),
            KeyCode::Char('M') => self.set_cursor(line_at(self, self.top + page.min(self.rows.len()) / 2)),
            KeyCode::Char('}') => self.paragraph(true, n),
            KeyCode::Char('{') => self.paragraph(false, n),
            KeyCode::Char(':') => {
                self.hist_pos = usize::MAX;
                self.mode = Mode::Command(String::new());
            }
            code @ (KeyCode::Right | KeyCode::Left | KeyCode::Char(']' | '[' | 'c')) => {
                let (label, what) = match code {
                    KeyCode::Right | KeyCode::Char(']') => ("Next:", "next page"),
                    KeyCode::Left | KeyCode::Char('[') => ("Previous:", "previous page"),
                    _ => ("Contents:", "contents list"),
                };
                let lines = self.page.lines();
                let target = lines[lines.len().saturating_sub(12)..].iter().find_map(|l| {
                    // the two links may share one wrapped line: "Previous: a Next: b"
                    let words: Vec<&str> = l.split_whitespace().collect();
                    let i = words.iter().position(|w| *w == label)?;
                    words.get(i + 1).filter(|w| !w.ends_with(':')).map(|w| w.to_string())
                });
                match target {
                    Some(id) if !id.is_empty() => {
                        self.go = Some(Nav::Page(id));
                        return true;
                    }
                    _ => self.note = format!("no {what}"),
                }
            }
            KeyCode::Char('/') | KeyCode::Char('?') => {
                self.search_fwd = k.code == KeyCode::Char('/');
                self.hist_pos = usize::MAX;
                self.mode = Mode::Search(String::new());
            }
            KeyCode::Char('n') => self.step_match(self.search_fwd),
            KeyCode::Char('N') => self.step_match(!self.search_fwd),
            KeyCode::Char('S') | KeyCode::Char('O') => {
                self.hist_pos = usize::MAX;
                self.mode = Mode::Command(if k.code == KeyCode::Char('S') { "grep " } else { "open " }.to_string());
            }
            KeyCode::Char('t') => {
                let line = self.rows.get(self.top).map_or(0, |r| r.line);
                self.mode = Mode::Toc(self.page.section_at(line));
            }
            KeyCode::Char('v') => {
                let line = self.rows.get(self.top).map_or(0, |r| r.line);
                self.mode = Mode::Select(None, line);
            }
            KeyCode::F(1) | KeyCode::Char('h') => self.mode = Mode::Help,
            _ => {}
        }
        false
    }

    fn select_to(&mut self, mark: Option<usize>, cur: usize) {
        self.mode = Mode::Select(mark, cur);
        let row = self.row_of_line.get(cur).copied().unwrap_or(0);
        let body = self.body_height();
        if row < self.top {
            self.top = row;
        } else if row >= self.top + body {
            self.top = row + 1 - body;
        }
        self.clamp();
    }

    /// Gives lines `a..=b` to the host's editor and closes (true), or copies them and stays.
    fn take_lines(&mut self, a: usize, b: usize) -> bool {
        let text = self.lines_text(a, b);
        self.mode = Mode::Normal;
        if crate::host::active() {
            crate::host::emit(&format!("insert {}", crate::host::base64(text.as_bytes())));
            return true;
        }
        crate::clipboard::copy(&text);
        self.note = format!("copied {} line{}", b - a + 1, if a == b { "" } else { "s" });
        false
    }

    /// Lines `a..=b` of the page without their common indent.
    fn lines_text(&self, a: usize, b: usize) -> String {
        let lines: Vec<&String> = self.page.lines()[a..=b].iter().collect();
        let indent = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
        let text: Vec<String> = lines.iter().map(|l| if l.len() >= indent { l[indent..].to_string() } else { String::new() }).collect();
        text.join("\n")
    }

    /// Wheel scrolls; a click places the cursor (in the section list, opens; on the status bar, lists
    /// the sections); a drag selects lines; a double click follows a link or searches for the word.
    /// Returns true to leave the page.
    fn mouse(&mut self, m: MouseEvent) -> bool {
        let (column, y, body) = (m.column as usize, m.row as usize, self.body_height());
        if matches!(self.mode, Mode::Search(_) | Mode::Command(_)) {
            return false;
        }
        let wheel = match m.kind {
            MouseEventKind::ScrollUp => Some(-WHEEL),
            MouseEventKind::ScrollDown => Some(WHEEL),
            _ => None,
        };
        if let Mode::Toc(selected) = self.mode {
            let sections = self.page.sections().len();
            if let Some(by) = wheel {
                self.mode = Mode::Toc(selected.saturating_add_signed(by.signum()).min(sections - 1));
            } else if m.kind == MouseEventKind::Down(MouseButton::Left) {
                let first = if selected >= body { selected + 1 - body } else { 0 };
                if y < body && first + y < sections {
                    self.jump_to_section(first + y);
                } else {
                    self.mode = Mode::Normal;
                }
            }
            return false;
        }
        if let Mode::Help = self.mode {
            if matches!(m.kind, MouseEventKind::Down(_)) {
                self.mode = Mode::Normal;
            }
            return false;
        }
        if let Some(by) = wheel {
            self.scroll_view(by);
            return false;
        }
        let row = (self.top + y.min(body - 1)).min(self.rows.len().saturating_sub(1));
        let Some(line) = self.rows.get(row).map(|r| r.line) else { return false };
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if y == body {
                    self.mode = Mode::Toc(self.page.section_at(self.cursor));
                    return false;
                }
                if y > body || self.top + y >= self.rows.len() {
                    return false;
                }
                self.mode = Mode::Normal;
                self.note.clear();
                self.press = Some(line);
                self.cursor = line;
                self.sub = (line, row - self.row_of_line[line]);
                let now = std::time::Instant::now();
                let double = self.clicked.is_some_and(|(r, at)| r == row && now - at < Duration::from_millis(400));
                self.clicked = (!double).then_some((row, now));
                if double {
                    self.press = None;
                    return self.activate(row, column.saturating_sub(self.gutter_width()));
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let Some(from) = self.press else { return false };
                // holding at an edge scrolls on
                if y == 0 {
                    self.scroll_view(-1);
                } else if y + 1 >= body {
                    self.scroll_view(1);
                }
                if line != from || matches!(self.mode, Mode::Select(..)) {
                    self.mode = Mode::Select(Some(from), line);
                    self.cursor = line;
                    self.sub = (usize::MAX, 0);
                }
            }
            MouseEventKind::Up(MouseButton::Left) => self.press = None,
            MouseEventKind::Down(MouseButton::Right) => {
                if let Mode::Select(mark, cur) = self.mode {
                    let a = mark.unwrap_or(cur);
                    return self.take_lines(a.min(cur), a.max(cur));
                }
            }
            _ => {}
        }
        false
    }

    /// A double click on `column` of a row.
    fn activate(&mut self, row: usize, column: usize) -> bool {
        let chars: Vec<char> = self.rows[row].text.chars().collect();
        if let Some((_, _, target)) = self.rows[row].links.iter().find(|&&(start, end, _)| start <= column && column < end) {
            self.go = Some(Nav::Open(target.clone(), self.cursor));
            return true;
        }
        if let Some(target) = link_under(&chars, column) {
            self.go = Some(Nav::Open(target, self.cursor));
            return true;
        }
        let word = word_under(&chars, column);
        if word.chars().count() > 1 {
            self.set_pattern(&format!("\\b{}\\b", regex::escape(&word)));
            self.find_matches();
            self.current = self.matches.iter().position(|m| m.0 >= row);
            self.search_fwd = true;
        }
        false
    }

    fn draw(&self) -> io::Result<()> {
        let mut out = Frame::new();
        queue!(out, terminal::BeginSynchronizedUpdate, cursor::MoveTo(0, 0))?;
        let body = self.body_height();
        let gw = self.gutter_width();
        if let Mode::Toc(sel) = self.mode {
            self.draw_toc(&mut out, sel, body)?;
        } else if let Mode::Help = self.mode {
            for y in 0..body {
                queue!(out, cursor::MoveTo(0, y as u16))?;
                let line: String = HELP.get(y).map_or("", |l| l).chars().take(self.width.saturating_sub(1)).collect();
                queue!(out, Print(line), terminal::Clear(ClearType::UntilNewLine))?;
            }
        } else {
            for y in 0..body {
                let ri = self.top + y;
                queue!(out, cursor::MoveTo(0, y as u16))?;
                let Some(row) = self.rows.get(ri) else {
                    queue!(out, terminal::Clear(ClearType::UntilNewLine))?;
                    continue;
                };
                if gw > 0 {
                    self.draw_gutter(&mut out, ri, row, gw)?;
                }
                let selected = match self.mode {
                    Mode::Select(mark, cur) => {
                        let a = mark.unwrap_or(cur);
                        (a.min(cur)..=a.max(cur)).contains(&row.line)
                    }
                    _ => false,
                };
                if selected {
                    let text: String = row.text.chars().take(self.width.saturating_sub(gw + 1)).collect();
                    queue!(out, SetAttribute(Attribute::Reverse), Print(pad(&text, self.width.saturating_sub(gw))), SetAttribute(Attribute::Reset))?;
                } else {
                    let on_cursor = ri == self.cur_row() && matches!(self.mode, Mode::Normal | Mode::Command(_) | Mode::Search(_));
                    self.draw_row(&mut out, ri, row, on_cursor.then_some(gw))?;
                }
                queue!(out, terminal::Clear(ClearType::UntilNewLine))?;
            }
        }
        // status bar, always shown; the command / message line is the row under it
        let w = self.width.saturating_sub(1);
        let status = self.status();
        let mut bar: String = status.chars().take(w).collect();
        while bar.chars().count() < w {
            bar.push(' ');
        }
        queue!(out, cursor::MoveTo(0, self.height.saturating_sub(2) as u16), SetAttribute(Attribute::Reverse), Print(bar), SetAttribute(Attribute::Reset))?;
        queue!(out, cursor::MoveTo(0, (self.height - 1) as u16), terminal::Clear(ClearType::UntilNewLine))?;
        match &self.mode {
            Mode::Search(buf) => queue!(out, Print(format!("{}{buf}", if self.search_fwd { '/' } else { '?' })), cursor::Show)?,
            Mode::Command(buf) => queue!(out, Print(format!(":{buf}")), cursor::Show)?,
            _ => {
                let line: String = self.note.chars().take(w).collect();
                queue!(out, cursor::Hide, Print(line))?;
            }
        }
        queue!(out, terminal::EndSynchronizedUpdate)?;
        present(&out)
    }

    /// Line number for display row `ri`: absolute, relative to the cursor, or both (cursor line absolute).
    fn draw_gutter(&self, out: &mut Frame, ri: usize, row: &Row, gw: usize) -> io::Result<()> {
        let w = gw - 1;
        if self.row_of_line.get(row.line) != Some(&ri) {
            return queue!(out, Print(" ".repeat(gw)));
        }
        let (nu, rnu) = (NUMBER.load(Relaxed), RELATIVE.load(Relaxed));
        let is_cur = row.line == self.cursor;
        let text = match (nu, rnu, is_cur) {
            (true, true, true) => format!("{:<w$} ", row.line + 1),
            (_, true, _) => format!("{:>w$} ", row.line.abs_diff(self.cursor)),
            _ => format!("{:>w$} ", row.line + 1),
        };
        if is_cur {
            queue!(out, SetForegroundColor(Color::Yellow), SetAttribute(Attribute::Bold), Print(text), SetAttribute(Attribute::Reset), ResetColor)
        } else {
            queue!(out, SetForegroundColor(Color::DarkGrey), Print(text), ResetColor)
        }
    }

    fn draw_toc(&self, out: &mut Frame, sel: usize, body: usize) -> io::Result<()> {
        let n = self.page.sections().len();
        let start = if sel >= body { sel + 1 - body } else { 0 };
        for y in 0..body {
            let i = start + y;
            queue!(out, cursor::MoveTo(0, y as u16))?;
            if i >= n {
                queue!(out, terminal::Clear(ClearType::UntilNewLine))?;
                continue;
            }
            let title: String = self.page.sections()[i].title.chars().take(self.width.saturating_sub(5)).collect();
            if i == sel {
                queue!(out, SetAttribute(Attribute::Reverse), Print(format!(" {:>3} {title}", i + 1)), SetAttribute(Attribute::Reset))?;
            } else {
                queue!(out, Print(format!(" {:>3} {title}", i + 1)))?;
            }
            queue!(out, terminal::Clear(ClearType::UntilNewLine))?;
        }
        Ok(())
    }

    /// `cursor_gutter` is `Some(gutter width)` on the cursor line, which gets a full-width background.
    fn draw_row(&self, out: &mut Frame, ri: usize, row: &Row, cursor_gutter: Option<usize>) -> io::Result<()> {
        let cursor_bg = Color::AnsiValue(237);
        let chars: Vec<char> = row.text.chars().collect();
        // highlight ranges on this row
        let mut hl: Vec<(usize, usize, bool)> = Vec::new();
        let lo = self.matches.partition_point(|m| m.0 < ri);
        for (idx, m) in self.matches.iter().enumerate().skip(lo) {
            if m.0 != ri {
                break;
            }
            hl.push((m.1, m.1 + m.2, self.current == Some(idx)));
        }
        if cursor_gutter.is_some() {
            queue!(out, SetBackgroundColor(cursor_bg))?;
        }
        match row.kind {
            Kind::Heading => queue!(out, SetAttribute(Attribute::Bold), SetForegroundColor(Color::Yellow))?,
            Kind::Dim => queue!(out, SetForegroundColor(Color::DarkGrey))?,
            Kind::Callout => queue!(out, SetForegroundColor(Color::Cyan))?,
            Kind::Normal | Kind::Code => {}
        }
        if let Some(cells) = self.art.get(&ri) {
            queue!(out, SetAttribute(Attribute::Reset), ResetColor, Print("  "))?;
            let rgb = |c: [u8; 3]| Color::Rgb { r: c[0], g: c[1], b: c[2] };
            for &(upper, lower) in cells {
                queue!(out, SetForegroundColor(rgb(upper)), SetBackgroundColor(rgb(lower)), Print('▀'))?;
            }
            queue!(out, ResetColor)?;
            return Ok(());
        }
        let mut marks: Vec<(usize, usize)> = hl.iter().map(|h| (h.0, h.1)).collect();
        // a line of a code block sits on a panel as wide as the window, with a bar down its left side
        let panel = (row.kind == Kind::Code).then(|| self.width.saturating_sub(cursor_gutter.unwrap_or_else(|| self.gutter_width()) + 4));
        let code_bg = Color::AnsiValue(if cursor_gutter.is_some() { 239 } else { 235 });
        let mut shown = std::borrow::Cow::Borrowed(row);
        if panel.is_some() {
            // the panel takes the place of the two spaces code is indented by
            let cut = |at: usize| at.saturating_sub(2);
            let inner = Row {
                text: row.text.chars().skip(2).collect(),
                line: row.line,
                kind: Kind::Code,
                styles: row.styles.iter().map(|&(s, e, style)| (cut(s), cut(e), style)).collect(),
                links: Vec::new(),
            };
            marks = marks.iter().map(|&(s, e)| (cut(s), cut(e))).collect();
            shown = std::borrow::Cow::Owned(inner);
            queue!(out, SetAttribute(Attribute::Reset), ResetColor)?;
            if cursor_gutter.is_some() {
                queue!(out, SetBackgroundColor(cursor_bg))?;
            }
            queue!(out, Print("  "), SetBackgroundColor(code_bg), SetForegroundColor(Color::DarkCyan), Print("│ "))?;
        }
        for (span, styles) in row_spans(&shown, &marks) {
            // each piece starts from the look of its row
            queue!(out, SetAttribute(Attribute::Reset), ResetColor)?;
            if panel.is_some() {
                queue!(out, SetBackgroundColor(code_bg))?;
            } else if cursor_gutter.is_some() {
                queue!(out, SetBackgroundColor(cursor_bg))?;
            }
            match row.kind {
                // underlined too: many terminals show bold as no more than a brighter colour
                Kind::Heading => queue!(out, SetAttribute(Attribute::Bold), SetAttribute(Attribute::Underlined), SetForegroundColor(Color::Yellow))?,
                Kind::Dim => queue!(out, SetForegroundColor(Color::DarkGrey))?,
                Kind::Callout => queue!(out, SetForegroundColor(Color::Cyan))?,
                Kind::Normal | Kind::Code => {}
            }
            for style in styles {
                match style {
                    Style::Bold => queue!(out, SetAttribute(Attribute::Bold))?,
                    Style::Italic => queue!(out, SetAttribute(Attribute::Italic))?,
                    Style::Code => queue!(out, SetForegroundColor(Color::Green))?,
                }
            }
            if let Some(mark) = span.mark {
                let bg = if hl[mark].2 { Color::Yellow } else { Color::DarkYellow };
                queue!(out, SetBackgroundColor(bg), SetForegroundColor(Color::Black))?;
            }
            queue!(out, Print(span.text))?;
        }
        if let Some(width) = panel {
            let rest = width.saturating_sub(libtdocs::format::display_width(&shown.text));
            queue!(out, SetAttribute(Attribute::Reset), ResetColor, SetBackgroundColor(code_bg), Print(" ".repeat(rest)))?;
        }
        queue!(out, SetAttribute(Attribute::Reset), ResetColor)?;
        if cursor_gutter.is_some() {
            queue!(out, SetBackgroundColor(cursor_bg))?;
        }
        if let Some(gw) = cursor_gutter {
            let used = chars.len() + gw;
            queue!(out, Print(" ".repeat(self.width.saturating_sub(used + 1))))?;
        }
        queue!(out, SetAttribute(Attribute::Reset), ResetColor)?;
        Ok(())
    }

    fn status(&self) -> String {
        if let Mode::Help = self.mode {
            return format!("{} · help · any key to close", self.page.id);
        }
        if let Mode::Toc(_) = self.mode {
            return format!("{} · sections · enter jump  q back", self.page.id);
        }
        if let Mode::Select(mark, _) = self.mode {
            let take = if crate::host::active() { "insert" } else { "copy" };
            return if mark.is_none() {
                format!("select · j/k move  v mark start  y/enter {take} this line  esc cancel")
            } else {
                format!("select · j/k or drag to extend  y/enter {take}  esc cancel")
            };
        }
        let sec = &self.page.sections()[self.page.section_at(self.cursor)].title;
        let max = self.rows.len().saturating_sub(self.body_height()).max(1);
        let pct = (self.top * 100 / max).min(100);
        let mut s = format!("{} · {} · {}/{} {pct}%", self.page.id, sec.to_lowercase(), self.cursor + 1, self.page.lines().len());
        if !self.matches.is_empty() {
            let c = self.current.map_or("-".to_string(), |c| (c + 1).to_string());
            s.push_str(&format!(" · match {c}/{}", self.matches.len()));
        }
        if self.has_nav() {
            s.push_str("  [ ] page  c contents");
        }
        if self.count > 0 || self.pend_g || self.pend_z {
            let (g, z) = (if self.pend_g { "g" } else { "" }, if self.pend_z { "z" } else { "" });
            let c = if self.count > 0 { self.count.to_string() } else { String::new() };
            s.push_str(&format!("  {c}{g}{z}"));
        }
        s.push_str("  (F1 help)");
        s
    }

    /// Whether the page's footer carries `Previous:`/`Next:`/`Contents:` links (checked like the
    /// `[`/`]`/`c` handler: the last 12 lines).
    fn has_nav(&self) -> bool {
        let lines = self.page.lines();
        lines[lines.len().saturating_sub(12)..]
            .iter()
            .any(|l| l.contains("Previous:") || l.contains("Next:") || l.contains("Contents:"))
    }
}

/// The argument of `:name arg` when `name` is one of `names`.
fn command_arg<'a>(cmd: &'a str, names: &[&str]) -> Option<&'a str> {
    let (head, rest) = cmd.split_once(char::is_whitespace).unwrap_or((cmd, ""));
    names.contains(&head).then(|| rest.trim())
}

/// Interactive list of `(id, description)` items with type-to-filter. Enter returns the chosen item's
/// index in `items`; Esc/Ctrl-C returns `None`. `filter` and `selected` carry over between calls so the
/// list looks the same when the user comes back from reading a page.
pub fn pick(title: &str, items: &[(String, String)], filter: &mut String, selected: &mut usize) -> io::Result<Option<usize>> {
    let _guard = RawGuard::new()?;
    let (mut w, mut h) = terminal::size()?;
    let mut cursor_pos = 0usize; // index into the filtered list
    let mut top = 0usize;
    let mut first = true;
    loop {
        let shown = filtered(items, filter);
        if first {
            cursor_pos = shown.iter().position(|&i| i == *selected).unwrap_or(0);
            first = false;
        }
        if cursor_pos >= shown.len() {
            cursor_pos = shown.len().saturating_sub(1);
        }
        let rows = (h as usize).saturating_sub(3).max(1);
        if cursor_pos < top {
            top = cursor_pos;
        }
        if cursor_pos >= top + rows {
            top = cursor_pos + 1 - rows;
        }
        draw_pick(title, items, &shown, filter, cursor_pos, top, w as usize, h as usize)?;
        match event::read()? {
            Event::Resize(nw, nh) => {
                w = nw;
                h = nh;
            }
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
                match k.code {
                    KeyCode::Esc => return Ok(None),
                    KeyCode::Char('c') if ctrl => return Ok(None),
                    KeyCode::Enter => {
                        if let Some(&i) = shown.get(cursor_pos) {
                            *selected = i;
                            return Ok(Some(i));
                        }
                    }
                    KeyCode::Down => cursor_pos = (cursor_pos + 1).min(shown.len().saturating_sub(1)),
                    KeyCode::Up => cursor_pos = cursor_pos.saturating_sub(1),
                    KeyCode::PageDown => cursor_pos = (cursor_pos + rows).min(shown.len().saturating_sub(1)),
                    KeyCode::PageUp => cursor_pos = cursor_pos.saturating_sub(rows),
                    KeyCode::Home => cursor_pos = 0,
                    KeyCode::End => cursor_pos = shown.len().saturating_sub(1),
                    KeyCode::Backspace => {
                        filter.pop();
                        cursor_pos = 0;
                        top = 0;
                    }
                    KeyCode::Char('u') if ctrl => {
                        filter.clear();
                        cursor_pos = 0;
                        top = 0;
                    }
                    KeyCode::Char(c) if !ctrl => {
                        filter.push(c);
                        cursor_pos = 0;
                        top = 0;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// Indexes of the items matching every word of `filter`; names that start with the first word come first.
fn filtered(items: &[(String, String)], filter: &str) -> Vec<usize> {
    let words: Vec<String> = filter.to_lowercase().split_whitespace().map(String::from).collect();
    let mut out: Vec<(bool, usize)> = Vec::new();
    for (i, (id, desc)) in items.iter().enumerate() {
        let hay = format!("{id} {desc}").to_lowercase();
        if words.iter().all(|w| hay.contains(w.as_str())) {
            let name = id.split_once('.').map_or(id.as_str(), |(_, n)| n).to_lowercase();
            let prefix = words.first().map_or(true, |w| name.starts_with(w.as_str()));
            out.push((!prefix, i));
        }
    }
    out.sort();
    out.into_iter().map(|(_, i)| i).collect()
}

#[allow(clippy::too_many_arguments)]
fn draw_pick(title: &str, items: &[(String, String)], shown: &[usize], filter: &str, cur: usize, top: usize, w: usize, h: usize) -> io::Result<()> {
    let mut out = Frame::new();
    queue!(out, terminal::BeginSynchronizedUpdate, cursor::Hide, cursor::MoveTo(0, 0))?;
    queue!(out, SetAttribute(Attribute::Bold), SetForegroundColor(Color::Yellow), Print(clip(title, w)), SetAttribute(Attribute::Reset), ResetColor, terminal::Clear(ClearType::UntilNewLine))?;
    queue!(out, cursor::MoveTo(0, 1), Print(format!("filter: {filter}")), terminal::Clear(ClearType::UntilNewLine))?;
    let rows = h.saturating_sub(3).max(1);
    // one id column for the whole list: as wide as the longest id, but never more than ~45% of the screen
    let col = items.iter().map(|(id, _)| id.chars().count()).max().unwrap_or(10).min(w * 45 / 100).max(8);
    for y in 0..rows {
        queue!(out, cursor::MoveTo(0, (y + 2) as u16), terminal::Clear(ClearType::UntilNewLine))?;
        let Some(&i) = shown.get(top + y) else { continue };
        let (id, desc) = &items[i];
        let id: String = if id.chars().count() > col {
            id.chars().take(col - 1).chain(std::iter::once('…')).collect()
        } else {
            id.clone()
        };
        let line = clip(&format!(" {id:<col$} {desc}"), w);
        queue!(out, cursor::MoveTo(0, (y + 2) as u16))?;
        if top + y == cur {
            queue!(out, SetAttribute(Attribute::Reverse), Print(pad(&line, w)), SetAttribute(Attribute::Reset))?;
        } else {
            queue!(out, Print(line))?;
        }
    }
    let status = format!(" {} of {}   type to filter   up/down move   Enter open   Esc quit", shown.len(), items.len());
    queue!(out, cursor::MoveTo(0, (h - 1) as u16), SetAttribute(Attribute::Reverse), Print(pad(&clip(&status, w), w)), SetAttribute(Attribute::Reset))?;
    // show the text cursor after the filter text
    let cx = ("filter: ".len() + filter.chars().count()).min(w.saturating_sub(1));
    queue!(out, cursor::MoveTo(cx as u16, 1), cursor::Show, terminal::EndSynchronizedUpdate)?;
    present(&out)
}

fn clip(s: &str, w: usize) -> String {
    s.chars().take(w.saturating_sub(1).max(1)).collect()
}

fn pad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n + 1 >= w { s.to_string() } else { format!("{s}{}", " ".repeat(w - 1 - n)) }
}

#[cfg(test)]
mod row_tests {
    use super::*;

    #[test]
    fn arrows_step_through_a_wrapped_line_one_screen_row_at_a_time() {
        let dir = std::env::temp_dir().join(format!("tdocs-rows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let long = "word ".repeat(60);
        let body: String = (0..40).map(|i| if i == 20 { format!("{long}\n\n") } else { format!("line{i}\n\n") }).collect();
        std::fs::write(dir.join("t.txt"), format!("T(1)   tdocs manual   T(1)\n\nNAME\n\n{body}")).unwrap();
        let mut index = crate::index::Index::default();
        index.scan(&dir);
        let mut p = Pager {
            page: index.page("t").unwrap(),
            rows: Vec::new(),
            row_of_line: Vec::new(),
            top: 0,
            cursor: 0,
            sub: (usize::MAX, 0),
            count: 0,
            pend_g: false,
            pend_z: false,
            width: 40,
            height: 12,
            terms: Vec::new(),
            art: Default::default(),
        matches: Vec::new(),
            current: None,
            mode: Mode::Normal,
            note: String::new(),
            go: None,
            regex: None,
            search_fwd: true,
            case_sensitive: false,
            hist_pos: usize::MAX,
            press: None,
            clicked: None,
        };
        p.layout();
        assert!(p.rows.len() > p.page.lines().len() + 3, "the long line wraps");
        let mut last_top = p.top;
        for expected in 1..p.rows.len() {
            p.step_rows(1);
            assert_eq!(p.cur_row(), expected);
            assert!(p.top - last_top <= 1, "the view moved {} rows at once", p.top - last_top);
            last_top = p.top;
        }
        for expected in (0..p.rows.len() - 1).rev() {
            p.step_rows(-1);
            assert_eq!(p.cur_row(), expected);
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod mouse_tests {
    use super::{link_under, word_under};

    #[test]
    fn words_and_links_are_found_under_the_pointer() {
        let row: Vec<char> = "see [[notes|my notes]] and read_it".chars().collect();
        assert_eq!(link_under(&row, 9).as_deref(), Some("notes"));
        assert_eq!(link_under(&row, 25), None);
        assert_eq!(link_under(&row, 0), None);
        assert_eq!(link_under(&[], 0), None);
        assert_eq!(word_under(&row, 29), "read_it");
        assert_eq!(word_under(&row, 3), "");
        assert_eq!(word_under(&row, 99), "");
    }
}
