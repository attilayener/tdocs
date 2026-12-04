//! tdocs: read man-style docs for any language or tool in the terminal. Docs come as packs
//! (`tdocs pack install c`); `tdocs -k words` searches every installed pack.

mod clipboard;
mod host;
mod import;
mod picture;
mod pack;
mod pdf;
mod pager;
use pager::Nav;
mod repl;
#[cfg(unix)]
mod pty;

use index::Index;
use libtdocs::{html, index, markdown, render, searchidx};
use std::io::{self, BufRead, IsTerminal, Write};
use std::process::ExitCode;

macro_rules! outln {
    ($($a:tt)*) => {
        // a closed pipe (| head) is not an error worth a panic
        let _ = writeln!(io::stdout(), $($a)*);
    };
}

/// A topic's own page plus its sub-pages, as "N page"/"N pages" (sub_pages excludes the topic's
/// own page, so every topic has at least one).
fn page_count(n: usize) -> String {
    let total = n + 1;
    format!("{total} page{}", if total == 1 { "" } else { "s" })
}

const USAGE: &str = "\
tdocs: man-style docs for languages and tools

usage:
  tdocs <topic> [section...]    open a page or jump to a section
  tdocs <function>              open the page that documents it (tdocs sprintf)
  tdocs -k <words> [-t topic|pack]... [-n max] [--all] [--by-page]
                               ranked search of every installed pack
  tdocs -g <regex> [-t topic|pack]... [-p page]... [-n max] [--all] [-s|-i] [-w] [-F]
                               grep: every line matching the regex, as page:line: text
                               (-p one page, -s match case, -i ignore case, -w whole word,
                               -F plain text; default: case matters only if there is a capital)
  tdocs -f <words>              find pages by name or title
  tdocs reindex [pack...]       (re)build search.idx for installed packs lacking one
  tdocs list [topic]            topics, or the pages of one topic
  tdocs pack list               available and installed packs, grouped
  tdocs pack install <id|@group>...    download packs or a whole group (or: pack install all)
                               pack remove <id|@group>...   delete them (or: pack remove all)
  tdocs pack update             update installed packs (and re-import local ones)
  tdocs pack info <id>          source, upstream version, fetched date, license
  tdocs pack outdated           installed packs with a newer version or a stale snapshot
  tdocs license <pack|page>     license of the pack providing a page
  tdocs add <file.md|.html|.pdf|dir|url> [--name n]
                               read your own notes/pages/pdfs (or a url) as a pack (tdocs n);
                               refresh with tdocs add again or tdocs pack update, delete with
                               pack remove n

examples:
  tdocs c printf        tdocs c syntax        tdocs ts generics
  tdocs py str.join     tdocs -k type guard   tdocs c 2.1

in a page: j/k line  space/b page  d/u half  gg/G ends  /text ?text search  n/N next/prev  t sections
            :N line  :set nu/rnu  :grep words  :open name  F1 all keys  q quit
When output is not a terminal the page is printed as plain text.
env: TDOCS_HOME (data dir), TDOCS_REGISTRY (registry URL or file), TDOCS_DOCS (extra docs dir)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("tdocs: {msg}");
            }
            ExitCode::from(1)
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let Some(first) = args.first() else {
        outln!("{USAGE}");
        return Ok(());
    };
    match first.as_str() {
        "-h" | "--help" | "help" => {
            outln!("{USAGE}");
            Ok(())
        }
        "-V" | "--version" => {
            outln!("tdocs {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "pack" => packs(&args[1..]),
        "add" => add(&args[1..]),
        "--repl" => repl(&args[1..]),
        #[cfg(unix)]
        "--pty-host" => {
            let n = |i: usize, d: u16| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(d);
            let code = pty::host(n(1, 80), n(2, 24), &args[3..]);
            std::process::exit(code);
        }
        "list" => {
            let ix = load_index();
            list(&ix, args.get(1).map(String::as_str));
            Ok(())
        }
        "-k" | "--apropos" | "apropos" => {
            ensure_indexes();
            let ix = load_index();
            apropos(&ix, &args[1..])
        }
        "-g" | "--grep" => {
            ensure_indexes();
            let ix = load_index();
            grep_cmd(&ix, &args[1..])
        }
        "-f" | "--find" => {
            let ix = load_index();
            find_cmd(&ix, &args[1..])
        }
        "reindex" => reindex(&args[1..]),
        "license" => license(args.get(1).map(String::as_str)),
        other if other.starts_with('-') => Err(format!("unknown option '{other}' (tdocs --help lists them)")),
        _ => lookup(args),
    }
}

fn load_index() -> Index {
    let mut ix = Index::default();
    for (id, _) in pack::installed() {
        ix.load_pack(&pack::pack_dir(&id));
    }
    if let Some(dir) = pack::env_var("DOCS") {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                ix.scan(&e.path().join("man"));
            }
        }
    }
    ix
}

fn tty() -> bool {
    io::stdout().is_terminal()
}

// ---- lookup ----------------------------------------------------------------------------------

fn lookup(args: &[String]) -> Result<(), String> {
    let mut ix = load_index();
    match resolve(&ix, args) {
        Resolved::Page(id, line, section_only) => show(&ix, &id, line, vec![], section_only),
        Resolved::Topic(t) => browse(&ix, &t),
        Resolved::Choose(found) => choose(&ix, &found, &args[1..].join(" ")),
        Resolved::NoSection(msg) => Err(msg),
        Resolved::Missing(msg) => {
            // `tdocs web`: the name of an installed pack lists the topics inside it.
            let key = args[0].to_lowercase();
            if args.len() == 1 && pack::installed_version(&key).is_some() {
                let mut one = Index::default();
                one.load_pack(&pack::pack_dir(&key));
                outln!("pack '{key}' holds these topics (tdocs <topic> [page]):");
                let topics = one.topics();
                let w = topics.iter().map(String::len).max().unwrap_or(0).max(2);
                for t in &topics {
                    let n = one.sub_pages(t).len();
                    outln!("  {t:<w$} {}   (tdocs list {t})", page_count(n));
                }
                return Ok(());
            }
            if args.len() > 1 {
                if !ix.sub_pages(&key).is_empty() {
                    let prefix = format!("{key}.");
                    let near: Vec<String> = ix.suggest(&args[1], 200).into_iter().filter(|s| *s == key || s.starts_with(&prefix)).take(5).collect();
                    return Err(if near.is_empty() { msg } else { format!("{msg}. Did you mean: {}?", near.join(", ")) });
                }
            }
            // Tail match unique to one page (e.g. only w3s.bash_intro) opens directly.
            let tails: Vec<&str> = ix.pages.keys().filter(|id| id.rsplit('.').next() == Some(key.as_str())).map(|s| s.as_str()).collect();
            if args.len() == 1 && tails.len() == 1 {
                let id = tails[0].to_string();
                eprintln!("tdocs: showing {id}");
                return show(&ix, &id, 0, vec![], false);
            }
            let suggestions = ix.suggest(&key, 8);
            if !suggestions.is_empty() {
                if !(tty() && io::stdin().is_terminal()) {
                    return Err(format!("no manual for '{key}'. Did you mean: {}?", suggestions.join(", ")));
                }
                outln!("no manual for '{key}'. did you mean:");
                for (n, s) in suggestions.iter().enumerate() {
                    outln!("{:>2}. {s}", n + 1);
                }
                print!("open # (enter to quit): ");
                let _ = io::stdout().flush();
                let mut ans = String::new();
                io::stdin().lock().read_line(&mut ans).map_err(|e| e.to_string())?;
                if let Ok(n) = ans.trim().parse::<usize>() {
                    if n >= 1 && n <= suggestions.len() {
                        return show(&ix, &suggestions[n - 1], 0, vec![], false);
                    }
                }
                return Ok(());
            }
            // Not found locally: maybe a pack that is not installed has it.
            if try_install_for(&args[0])? {
                ix = load_index();
                if let Resolved::Page(id, line, so) = resolve(&ix, args) {
                    return show(&ix, &id, line, vec![], so);
                }
                if let Resolved::NoSection(msg) = resolve(&ix, args) {
                    return Err(msg);
                }
                if let Resolved::Topic(t) = resolve(&ix, args) {
                    return browse(&ix, &t);
                }
                if let Resolved::Choose(found) = resolve(&ix, args) {
                    return choose(&ix, &found, &args[1..].join(" "));
                }
            }
            Err(msg)
        }
    }
}

enum Resolved {
    /// page id, start line, whether only that section should be printed in plain-text mode
    Page(String, usize, bool),
    Topic(String),
    /// several sections match; (page, section, score)
    Choose(Vec<(String, usize, i32)>),
    Missing(String),
    /// the page exists but the section does not, and nobody is there to read the top of it
    NoSection(String),
}

fn resolve(ix: &Index, args: &[String]) -> Resolved {
    let key = args[0].to_lowercase();
    let rest = args[1..].join(" ");
    let mut page = ix.page(&key);
    let mut rest = rest;
    if page.is_none() && key.contains('.') {
        // tdocs py.str.join -> page py.str, section join
        let mut k = key.clone();
        while page.is_none() && k.contains('.') {
            k.truncate(k.rfind('.').unwrap());
            page = ix.page(&k);
        }
        if page.is_some() {
            rest = format!("{} {}", &key[k.len() + 1..], rest).trim().to_string();
        }
    }
    if page.is_none() && args.len() > 1 && ix.sub_pages(&key).is_empty() {
        // tdocs docker run -> the page that documents "docker-run"
        if let Some(p) = ix.by_name(&format!("{key}-{}", args[1].to_lowercase())) {
            return open_query(ix, p, &args[2..].join(" "));
        }
    }
    if page.is_none() && ix.sub_pages(&key).is_empty() {
        page = ix.by_name(&key); // tdocs sprintf
    }
    if let Some(p) = page {
        if p.id == key && args.len() > 1 && !ix.sub_pages(&key).is_empty() {
            // tdocs js array map -> js.array-map ; tdocs bash ref -> bash.ref
            let joined = format!("{key}.{}", args[1..].join("-").to_lowercase());
            if let Some(sp) = ix.page(&joined) {
                return open_query(ix, sp, "");
            }
            if let Some(sp) = ix.page(&format!("{key}.{}", args[1].to_lowercase())) {
                return open_query(ix, sp, &args[2..].join(" "));
            }
        }
        return open_query(ix, p, &rest);
    }
    if !ix.sub_pages(&key).is_empty() {
        if rest.is_empty() {
            return Resolved::Topic(key);
        }
        // tdocs cpp vector push_back -> cpp.vector-push_back ; tdocs css selector hover -> css.selector-hover
        let joined = format!("{key}.{}", args[1..].join("-").to_lowercase());
        if let Some(sp) = ix.page(&joined) {
            return open_query(ix, sp, "");
        }
        let first = args[1].to_lowercase();
        let mut sub = ix.page(&format!("{key}.{first}"));
        if sub.is_none() {
            if let Some(a) = ix.by_name(&first) {
                if a.topic == key {
                    sub = Some(a);
                }
            }
        }
        if let Some(sp) = sub {
            return open_query(ix, sp, &args[2..].join(" "));
        }
        return topic_sections(ix, &key, &rest)
            .unwrap_or_else(|| Resolved::Missing(format!("no section '{rest}' in {key} (try: tdocs -k {rest})")));
    }
    Resolved::Missing(format!("no manual for '{key}' (tdocs list shows what is installed)"))
}

fn open_query(ix: &Index, p: &index::Page, q: &str) -> Resolved {
    if q.is_empty() {
        return Resolved::Page(p.id.clone(), 0, false);
    }
    if let Some(s) = ix.find_section(p, q) {
        return Resolved::Page(p.id.clone(), p.sections()[s].line, true);
    }
    // Not a section of this page: maybe one of its topic's other pages (tdocs bash cd -> bash.ref).
    if let Some(r) = topic_sections(ix, &p.topic, q) {
        return r;
    }
    let mut suggestions = ix.suggest_sections(p, q, 5);
    // a topic's own page: the mistyped word may be one of the topic's other pages
    if p.id == p.topic {
        let prefix = format!("{}.", p.topic);
        suggestions.extend(ix.suggest(q, 200).into_iter().filter(|s| s.starts_with(&prefix)).take(3));
    }
    if !tty() {
        let hint = if suggestions.is_empty() { String::new() } else { format!(". Did you mean: {}?", suggestions.join(", ")) };
        return Resolved::NoSection(format!("no section '{q}' in {}{hint}", p.id));
    }
    if suggestions.is_empty() {
        eprintln!("tdocs: no section '{q}' in {}; opening the top", p.id);
    } else {
        eprintln!("tdocs: no section '{q}' in {}; did you mean: {}? opening the top", p.id, suggestions.join(", "));
    }
    Resolved::Page(p.id.clone(), 0, false)
}

/// Sections of a topic matching `q`: one is opened, several are offered as a list in a terminal.
fn topic_sections(ix: &Index, topic: &str, q: &str) -> Option<Resolved> {
    let found = ix.find_in_topic(topic, q);
    let best = found.first()?;
    if best.2 < 4 && found.len() > 1 && tty() && io::stdin().is_terminal() {
        return Some(Resolved::Choose(found.into_iter().take(12).collect()));
    }
    let line = ix.page(&best.0)?.sections()[best.1].line;
    Some(Resolved::Page(best.0.clone(), line, true))
}

/// `tdocs html`: in a terminal an interactive, filterable list of the topic's pages (Enter opens a page,
/// closing it returns to the list); otherwise a plain listing.
fn browse(ix: &Index, topic: &str) -> Result<(), String> {
    if !(tty() && io::stdin().is_terminal()) {
        list(ix, Some(topic));
        return Ok(());
    }
    let pages = ix.sub_pages(topic);
    let items: Vec<(String, String)> = pages.iter().map(|p| (p.id.clone(), p.title.to_lowercase())).collect();
    let title = format!("{topic} - {} pages", items.len());
    let (mut filter, mut selected) = (String::new(), 0usize);
    while let Some(i) = pager::pick(&title, &items, &mut filter, &mut selected).map_err(|e| e.to_string())? {
        show(ix, &items[i].0, 0, vec![], false)?;
    }
    Ok(())
}

/// Several sections match a section query: list them and let the user pick one.
fn choose(ix: &Index, found: &[(String, usize, i32)], query: &str) -> Result<(), String> {
    for (n, (id, s, _)) in found.iter().enumerate() {
        let p = ix.page(id).unwrap();
        outln!("{:>2}. {} › {}", n + 1, p.id, p.sections()[*s].title);
    }
    print!("open # (enter to quit): ");
    let _ = io::stdout().flush();
    let mut ans = String::new();
    io::stdin().lock().read_line(&mut ans).map_err(|e| e.to_string())?;
    if let Ok(n) = ans.trim().parse::<usize>() {
        if n >= 1 && n <= found.len() {
            let (id, s, _) = &found[n - 1];
            let line = ix.page(id).unwrap().sections()[*s].line;
            let terms = query.to_lowercase().split_whitespace().map(String::from).collect();
            return show(ix, id, line, terms, true);
        }
    }
    Ok(())
}

/// A tutorial's contents page ("w3s.bash_getstarted  Getting started" lines) as a filterable list; Enter opens
/// the page, closing it returns to the list.
fn contents(ix: &Index, toc: &index::Page) -> Result<(), String> {
    // entries are "* w3s.id  Title"; split on the ids so a re-wrapped page parses the same
    let mut items: Vec<(String, String)> = Vec::new();
    let body = toc.lines().iter().take_while(|l| !l.trim_start().starts_with("W3Schools manual"));
    for word in body.flat_map(|l| l.split_whitespace()) {
        if word.starts_with("w3s.") && ix.page(word).is_some() {
            items.push((word.to_string(), String::new()));
        } else if word != "*" {
            if let Some(last) = items.last_mut() {
                if !last.1.is_empty() {
                    last.1.push(' ');
                }
                last.1.push_str(&word.to_lowercase());
            }
        }
    }
    items.retain(|(id, _)| id != &toc.id);
    let title = format!("{} - {} pages", toc.id, items.len());
    let (mut filter, mut selected) = (String::new(), 0usize);
    while let Some(i) = pager::pick(&title, &items, &mut filter, &mut selected).map_err(|e| e.to_string())? {
        show(ix, &items[i].0, 0, vec![], false)?;
    }
    Ok(())
}

/// Shows a page in the pager, or as plain text when stdout is not a terminal. In the pager `[` `]` `c`,
/// `:open` and `:grep` move on to other pages from here.
fn show(ix: &Index, id: &str, line: usize, terms: Vec<String>, section_only: bool) -> Result<(), String> {
    let page = ix.page(id).ok_or("page vanished")?;
    if tty() && io::stdin().is_terminal() && page.id.ends_with("_contents") {
        return contents(ix, page);
    }
    if tty() {
        let (mut cur, mut line, mut terms, mut note) = (id.to_string(), line, terms, String::new());
        let mut first = true;
        loop {
            let Some(p) = ix.page(&cur) else { break };
            if !first && p.id.ends_with("_contents") {
                return contents(ix, p);
            }
            first = false;
            match pager::run(p, line, terms.clone(), &note).map_err(|e| e.to_string())? {
                None => break,
                Some(Nav::Page(target)) => (cur, line, terms, note) = (target, 0, vec![], String::new()),
                Some(Nav::Open(name, at)) => match open_name(ix, &name)? {
                    Opened::Page(target) => (cur, line, terms, note) = (target, 0, vec![], String::new()),
                    Opened::Nothing => (line, note) = (at, format!("no page matches '{name}'")),
                    Opened::Cancelled => (line, note) = (at, String::new()),
                },
                Some(Nav::Grep(query, at)) => {
                    let found = grep_pick(ix, &query)?;
                    (line, note) = (at, if found { String::new() } else { format!("nothing found for '{query}'") });
                }
            }
        }
        return Ok(());
    }
    let (from, to) = if section_only {
        let s = page.section_at(line);
        let end = page.sections().get(s + 1).map_or(page.lines().len(), |n| n.line);
        (page.sections()[s].line, end)
    } else {
        (0, page.lines().len())
    };
    let mut out = io::stdout().lock();
    for l in &page.lines()[from..to] {
        if writeln!(out, "{l}").is_err() {
            break; // closed pipe, e.g. | head
        }
    }
    Ok(())
}

enum Opened {
    Page(String),
    Nothing,
    Cancelled,
}

/// `:open name`: a page id or alias, else the pages whose name or title match (one opens, several are listed).
fn open_name(ix: &Index, name: &str) -> Result<Opened, String> {
    let key = name.trim().to_lowercase();
    if let Some(p) = ix.page(&key).or_else(|| ix.by_name(&key)) {
        return Ok(Opened::Page(p.id.clone()));
    }
    let found = ix.find_pages(name);
    match found.len() {
        0 => Ok(Opened::Nothing),
        1 => Ok(Opened::Page(found[0].id.clone())),
        _ => {
            let items: Vec<(String, String)> = found.iter().map(|p| (p.id.clone(), p.title.to_lowercase())).collect();
            let title = format!("find '{}' - {} pages", name.trim(), items.len());
            let (mut filter, mut selected) = (String::new(), 0usize);
            let chosen = pager::pick(&title, &items, &mut filter, &mut selected).map_err(|e| e.to_string())?;
            Ok(chosen.map_or(Opened::Cancelled, |i| Opened::Page(items[i].0.clone())))
        }
    }
}

/// Max lines in the interactive grep list.
const GREP_LIST: usize = 500;

/// `:grep text` from the pager: a filterable list of matching lines. Returns false when nothing matched.
fn grep_pick(ix: &Index, query: &str) -> Result<bool, String> {
    let cs = query.chars().any(char::is_uppercase);
    // a regex, or the text itself when it is not a valid one
    let regex = index::Matcher::new(query, true, cs, false);
    let Ok(m) = regex.or_else(|_| index::Matcher::new(query, false, cs, false)) else { return Ok(false) };
    let hits = ix.grep(&m, None, &[], GREP_LIST);
    if hits.is_empty() {
        return Ok(false);
    }
    grep_browse(ix, query, &hits)?;
    Ok(true)
}

/// The grep result list: Enter opens the page at the line (matches highlighted), closing it returns here.
fn grep_browse(ix: &Index, query: &str, hits: &[index::LineHit]) -> Result<(), String> {
    let items: Vec<(String, String)> = hits.iter().map(|h| (format!("{}:{}", h.page, h.line + 1), clip_text(&h.text, 200))).collect();
    let more = if hits.len() >= GREP_LIST { "+" } else { "" };
    let title = format!("grep '{}' - {}{more} lines", query.trim(), hits.len());
    let terms = vec![pager::regex_term(query.trim())];
    let (mut filter, mut selected) = (String::new(), 0usize);
    while let Some(i) = pager::pick(&title, &items, &mut filter, &mut selected).map_err(|e| e.to_string())? {
        show(ix, &hits[i].page, hits[i].line, terms.clone(), false)?;
    }
    Ok(())
}

fn clip_text(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        s.chars().take(max).collect::<String>() + "…"
    } else {
        s.to_string()
    }
}

fn interactive() -> bool {
    tty() && io::stdin().is_terminal()
}

/// `tdocs -g text`: every line containing the text. Plain `page:line: text` when piped, a list in a terminal.
fn grep_cmd(ix: &Index, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: tdocs -g <regex> [-t topic|pack]... [-p page]... [-n max] [--all] [-s|-i] [-w] [-F]";
    let (mut words, mut topic_names, mut pages) = (Vec::new(), Vec::new(), Vec::new());
    let (mut max, mut all, mut case, mut word, mut fixed) = (30usize, false, None, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-t" => topic_names.push(it.next().ok_or("-t needs a value")?.clone()),
            "-p" => pages.push(it.next().ok_or("-p needs a page")?.clone()),
            "-n" => max = it.next().ok_or("-n needs a value")?.parse().map_err(|_| "-n needs a number".to_string())?,
            "--all" => all = true,
            "-s" => case = Some(true),
            "-i" => case = Some(false),
            "-w" => word = true,
            "-F" => fixed = true,
            _ => words.push(a.clone()),
        }
    }
    let text = words.join(" ");
    if text.trim().is_empty() {
        return Err(USAGE.into());
    }
    let topics: Option<Vec<String>> = if topic_names.is_empty() {
        None
    } else {
        let reg = pack::fetch_registry_cached().ok();
        Some(topic_names.iter().flat_map(|n| expand_topic_filter(ix, &reg, n)).collect())
    };
    let mut only = Vec::new();
    for name in &pages {
        let key = name.to_lowercase();
        let p = ix.page(&key).or_else(|| ix.by_name(&key)).ok_or_else(|| format!("no page '{name}' (tdocs -f {name} finds pages)"))?;
        only.push(p.id.clone());
    }
    let case_sensitive = case.unwrap_or_else(|| text.chars().any(char::is_uppercase));
    let interactive = interactive();
    let cap = if all { 0 } else if interactive { GREP_LIST } else { max.max(1) + 1 };
    let matcher = index::Matcher::new(&text, !fixed, case_sensitive, word).map_err(|e| format!("{e} (-F searches for the text as it is)"))?;
    let mut hits = ix.grep(&matcher, topics.as_deref(), &only, cap);
    if hits.is_empty() {
        outln!("nothing found for '{}'", text.trim());
        return Ok(());
    }
    if interactive {
        return grep_browse(ix, &text, &hits);
    }
    let more = !all && hits.len() > max.max(1);
    hits.truncate(if all { hits.len() } else { max.max(1) });
    for h in &hits {
        outln!("{}:{}: {}", h.page, h.line + 1, clip_text(&h.text, 160));
    }
    if more {
        eprintln!("tdocs: more matches; raise -n or use --all");
    }
    Ok(())
}

/// `tdocs -f words`: pages whose name or title match. A filterable list in a terminal, `id  title` lines when piped.
fn find_cmd(ix: &Index, args: &[String]) -> Result<(), String> {
    let query = args.join(" ");
    if query.trim().is_empty() {
        return Err("usage: tdocs -f <words>".into());
    }
    let found = ix.find_pages(&query);
    if found.is_empty() {
        outln!("no page matches '{}' (tdocs -k searches the text)", query.trim());
        return Ok(());
    }
    if !interactive() {
        for p in &found {
            outln!("{}  {}", p.id, p.title.to_lowercase());
        }
        return Ok(());
    }
    let items: Vec<(String, String)> = found.iter().map(|p| (p.id.clone(), p.title.to_lowercase())).collect();
    let title = format!("find '{}' - {} pages", query.trim(), items.len());
    let (mut filter, mut selected) = (String::new(), 0usize);
    while let Some(i) = pager::pick(&title, &items, &mut filter, &mut selected).map_err(|e| e.to_string())? {
        show(ix, &items[i].0, 0, vec![], false)?;
    }
    Ok(())
}

/// If a registry pack provides `key` and it is not installed, offers to install it. Returns true when installed.
fn try_install_for(key: &str) -> Result<bool, String> {
    let topic = key.split('.').next().unwrap_or(key).to_lowercase();
    let Ok(reg) = pack::fetch_registry_cached() else { return Ok(false) };
    let Some((id, info)) = reg
        .packs
        .iter()
        .find(|(id, i)| **id == topic || i.topics.iter().any(|t| *t == topic))
    else {
        return Ok(false);
    };
    if pack::installed_version(id) == Some(info.version) {
        return Ok(false);
    }
    eprintln!("tdocs: '{topic}' docs are in the '{id}' pack, not installed ({:.1} MB).", info.size as f64 / 1048576.0);
    if !(io::stdin().is_terminal() && io::stderr().is_terminal()) {
        return Err(format!("run: tdocs pack install {id}"));
    }
    eprint!("install now? [Y/n] ");
    let _ = io::stderr().flush();
    let mut ans = String::new();
    io::stdin().lock().read_line(&mut ans).map_err(|e| e.to_string())?;
    if matches!(ans.trim().to_lowercase().as_str(), "" | "y" | "yes") {
        pack::install(id, info, false)?;
        eprintln!("installed {id}");
        Ok(true)
    } else {
        Ok(false)
    }
}

// ---- list / search ---------------------------------------------------------------------------

/// Which installed pack each topic came from (a pack can hold several topics, e.g. `tools` -> posix/jq/cmake/vim).
fn topic_packs() -> std::collections::BTreeMap<String, String> {
    let mut map = std::collections::BTreeMap::new();
    for (id, _) in pack::installed() {
        let mut one = Index::default();
        one.load_pack(&pack::pack_dir(&id));
        for t in one.topics() {
            map.entry(t).or_insert_with(|| id.clone());
        }
    }
    map
}

/// Prepends a 1-based row number to each row.
fn numbered(rows: Vec<Vec<String>>) -> Vec<Vec<String>> {
    rows.into_iter().enumerate().map(|(i, r)| { let mut r = r; r.insert(0, (i + 1).to_string()); r }).collect()
}

/// Splits `rows` into two halves and lays them out side by side (left half, then right half),
/// doubling the column count so a long single-column list uses the terminal's width instead of its height.
fn side_by_side(rows: Vec<Vec<String>>) -> Vec<Vec<String>> {
    let width = rows.first().map_or(0, Vec::len);
    let half = rows.len().div_ceil(2);
    let (left, right) = rows.split_at(half);
    left.iter()
        .enumerate()
        .map(|(i, l)| {
            let mut row = l.clone();
            row.extend(right.get(i).cloned().unwrap_or_else(|| vec![String::new(); width]));
            row
        })
        .collect()
}

fn list(ix: &Index, topic: Option<&str>) {
    if ix.pages.is_empty() {
        outln!("no docs installed. try: tdocs pack list");
        return;
    }
    match topic {
        None => {
            let packs = topic_packs();
            let rows: Vec<Vec<String>> = ix
                .topics()
                .iter()
                .map(|t| vec![t.clone(), packs.get(t).cloned().unwrap_or_default(), page_count(ix.sub_pages(t).len())])
                .collect();
            let headers = ["#", "TOPIC", "PACK", "PAGES"];
            let doubled: Vec<&str> = headers.iter().chain(headers.iter()).copied().collect();
            table("topics", &doubled, &side_by_side(numbered(rows)), 60);
        }
        Some(t) => {
            let rows: Vec<Vec<String>> = ix.sub_pages(t).iter().map(|p| vec![p.id.clone(), p.title.to_lowercase()]).collect();
            table(&format!("{t} pages"), &["PAGE", "TITLE"], &rows, 60);
        }
    }
}

/// `-t <topic|pack>` expands a pack id to its topics (registry, or the installed pack's own topics).
fn expand_topic_filter(ix: &Index, reg: &Option<pack::Registry>, name: &str) -> Vec<String> {
    let name = name.to_lowercase();
    if let Some(r) = reg {
        if let Some(info) = r.packs.get(&name) {
            if !info.topics.is_empty() {
                return info.topics.clone();
            }
        }
    }
    if ix.topics().contains(&name) {
        return vec![name];
    }
    let mut one = Index::default();
    one.load_pack(&pack::pack_dir(&name));
    let ts = one.topics();
    if !ts.is_empty() {
        return ts;
    }
    vec![name]
}

fn apropos(ix: &Index, args: &[String]) -> Result<(), String> {
    let (mut words, mut topic_names, mut max, mut all, mut by_page) = (Vec::new(), Vec::new(), 15usize, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-t" => topic_names.push(it.next().ok_or("-t needs a value")?.clone()),
            "-n" => max = it.next().ok_or("-n needs a value")?.parse().map_err(|_| "-n needs a number".to_string())?,
            "--all" => all = true,
            "--by-page" => by_page = true,
            _ => words.push(a.clone()),
        }
    }
    let query = words.join(" ");
    if query.trim().is_empty() {
        return Err("usage: tdocs -k <words> [-t topic|pack]... [-n max] [--all] [--by-page]".into());
    }
    let topics: Option<Vec<String>> = if topic_names.is_empty() {
        None
    } else {
        let reg = pack::fetch_registry_cached().ok();
        Some(topic_names.iter().flat_map(|n| expand_topic_filter(ix, &reg, n)).collect())
    };
    let cap = if all { usize::MAX } else { max.max(1) };
    let mut hits = ix.search_filtered(&query, 0, topics.as_deref());
    hits.sort_by(|a, b| b.score.cmp(&a.score));
    if by_page {
        let mut seen = std::collections::HashSet::new();
        hits.retain(|h| seen.insert(h.page.clone()));
    }
    let mut notes: std::collections::HashMap<(String, usize), String> = std::collections::HashMap::new();
    if !by_page {
        // near-duplicate collapse: same section title in > 3 packs -> keep the best, note the rest
        let mut by_title: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
        for (i, h) in hits.iter().enumerate() {
            let p = ix.page(&h.page).unwrap();
            by_title.entry(p.sections()[h.section].title.to_lowercase()).or_default().push(i);
        }
        let mut drop: std::collections::HashSet<usize> = std::collections::HashSet::new();
        for idxs in by_title.values() {
            let packs: std::collections::BTreeSet<&str> = idxs.iter().map(|&i| ix.page(&hits[i].page).unwrap().topic.as_str()).collect();
            if idxs.len() <= 3 || packs.len() <= 3 {
                continue;
            }
            let best = idxs[0];
            for &i in &idxs[1..] {
                drop.insert(i);
            }
            let best_topic = ix.page(&hits[best].page).unwrap().topic.clone();
            let others: Vec<&str> = packs.iter().filter(|t| **t != best_topic).take(3).cloned().collect();
            notes.insert((hits[best].page.clone(), hits[best].section), format!(" (+{} more in {})", idxs.len() - 1, others.join(", ")));
        }
        if !drop.is_empty() {
            hits = hits.into_iter().enumerate().filter(|(i, _)| !drop.contains(i)).map(|(_, h)| h).collect();
        }
    }
    hits.truncate(cap.min(hits.len()));
    if hits.is_empty() {
        outln!("nothing found for '{query}'");
        return Ok(());
    }
    for (n, h) in hits.iter().enumerate() {
        let p = ix.page(&h.page).unwrap();
        let note = notes.get(&(h.page.clone(), h.section)).cloned().unwrap_or_default();
        outln!("{:>2}. {} › {}{}", n + 1, p.id, p.sections()[h.section].title, note);
        if !h.snippet.is_empty() {
            outln!("      {}", h.snippet);
        }
    }
    if !(tty() && io::stdin().is_terminal()) {
        return Ok(());
    }
    print!("open # (enter to quit): ");
    let _ = io::stdout().flush();
    let mut ans = String::new();
    io::stdin().lock().read_line(&mut ans).map_err(|e| e.to_string())?;
    if let Ok(n) = ans.trim().parse::<usize>() {
        if n >= 1 && n <= hits.len() {
            let h = &hits[n - 1];
            let terms = query.to_lowercase().split_whitespace().map(String::from).collect();
            return show(ix, &h.page, h.line, terms, false);
        }
    }
    Ok(())
}

/// Builds `search.idx` for installed packs that do not have one yet (installs from before this
/// feature, or `tdocs reindex` asked explicitly).
fn reindex(args: &[String]) -> Result<(), String> {
    let ids: Vec<String> = if args.is_empty() { pack::installed().into_iter().map(|(id, _)| id).collect() } else { args.to_vec() };
    let mut n = 0;
    for id in ids {
        let dir = pack::pack_dir(&id);
        if !dir.join("bundle.json").exists() {
            continue;
        }
        index::reindex_installed(&dir).map_err(|e| format!("{id}: {e}"))?;
        outln!("reindexed {id}");
        n += 1;
    }
    if n == 0 {
        outln!("nothing to reindex");
    }
    Ok(())
}

/// `tdocs license [pack|page]`: the license of the pack providing a page, or of a pack itself.
fn license(key: Option<&str>) -> Result<(), String> {
    let key = key.ok_or("usage: tdocs license <pack|page>")?;
    let reg = pack::fetch_registry_cached()?;
    let id = if reg.packs.contains_key(key) {
        key.to_string()
    } else {
        let ix = load_index();
        let topic = ix.page(key).map(|p| p.topic.clone()).or_else(|| ix.by_name(key).map(|p| p.topic.clone())).unwrap_or_else(|| key.to_string());
        reg.packs
            .iter()
            .find(|(id, i)| **id == topic || i.topics.iter().any(|t| *t == topic))
            .map(|(id, _)| id.clone())
            .ok_or(format!("no pack found for '{key}'"))?
    };
    let info = reg.packs.get(&id).ok_or(format!("no pack '{id}'"))?;
    match &info.license {
        Some(l) => {
            outln!("{id}: {l}{}", info.license_url.as_deref().map(|u| format!(" ({u})")).unwrap_or_default());
        }
        None => {
            outln!("{id}: license unknown");
        }
    }
    Ok(())
}

/// Quietly (re)builds `search.idx` for any installed pack missing one or whose file a `Reader` can't
/// open (older format version, truncated write): checking the file parses, not just that it exists,
/// so a format bump doesn't leave every `-k` silently falling back to a full scan forever.
fn ensure_indexes() {
    for (id, _) in pack::installed() {
        let dir = pack::pack_dir(&id);
        if !dir.join("bundle.json").exists() {
            continue;
        }
        if searchidx::Reader::open(&dir.join("search.idx")).is_some() {
            continue;
        }
        eprintln!("indexing {id}...");
        if let Err(e) = index::reindex_installed(&dir) {
            eprintln!("tdocs: failed to index {id}: {e}");
        }
    }
}

// ---- packs -----------------------------------------------------------------------------------

/// `tdocs --repl [command...]`: a prompt with history and tab completion, for hosts that give tdocs a
/// terminal but no shell (the phone).
fn repl(initial: &[String]) -> Result<(), String> {
    outln!("tdocs: topic or page to open, -k words to search, list, pack, exit  (tab completes)");
    let run_line = |words: &[String]| {
        if let Err(e) = run(words) {
            if !e.is_empty() {
                eprintln!("tdocs: {e}");
            }
        }
    };
    if !initial.is_empty() {
        run_line(initial);
    }
    let interactive = io::stdin().is_terminal();
    let mut history = repl::History::load();
    let mut words = completion_words();
    loop {
        let line = if interactive {
            match repl::read_line("tdocs> ", &history, &|b| complete(&words, b)).map_err(|e| e.to_string())? {
                Some(l) => l,
                None => return Ok(()),
            }
        } else {
            print!("tdocs> ");
            let _ = io::stdout().flush();
            let mut l = String::new();
            if io::stdin().lock().read_line(&mut l).map_err(|e| e.to_string())? == 0 {
                return Ok(());
            }
            l
        };
        history.add(line.trim());
        let mut args: Vec<String> = line.split_whitespace().map(String::from).collect();
        if args.first().map_or(false, |w| w == "tdocs" || w == "man") {
            args.remove(0);
        }
        match args.first().map(String::as_str) {
            None => continue,
            Some("exit") | Some("quit") => return Ok(()),
            Some("clear") => {
                print!("\x1b[2J\x1b[H");
                continue;
            }
            _ => {}
        }
        let changes_packs = matches!(args[0].as_str(), "pack" | "add");
        run_line(&args);
        if changes_packs {
            words = completion_words();
        }
    }
}

struct Words {
    first: Vec<String>,
    subs: std::collections::HashMap<String, Vec<String>>,
    topics: Vec<String>,
    packs: Vec<String>,
}

fn completion_words() -> Words {
    let ix = load_index();
    let mut first: std::collections::BTreeSet<String> =
        ["list", "pack", "add", "exit", "clear", "help", "reindex", "license"].iter().map(|s| s.to_string()).collect();
    let mut subs: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for p in ix.pages.values() {
        first.insert(p.topic.clone());
        if p.id.len() > p.topic.len() {
            subs.entry(p.topic.clone()).or_default().push(p.id[p.topic.len() + 1..].to_string());
        }
        for a in &p.aliases {
            first.insert(a.clone());
        }
    }
    let mut packs: std::collections::BTreeSet<String> = pack::installed().into_iter().map(|(id, _)| id).collect();
    if let Ok(reg) = pack::fetch_registry_cached() {
        packs.extend(reg.packs.keys().cloned());
    }
    let topics = ix.topics();
    Words { first: first.into_iter().collect(), subs, topics, packs: packs.into_iter().collect() }
}

/// What can follow `before` (the line up to the cursor): (char index where the current word starts, matches).
fn complete(w: &Words, before: &str) -> (usize, Vec<String>) {
    let cur: String = if before.ends_with(char::is_whitespace) { String::new() } else { before.split_whitespace().last().unwrap_or("").to_string() };
    let start = before.chars().count() - cur.chars().count();
    let mut prev: Vec<&str> = before[..before.len() - cur.len()].split_whitespace().collect();
    if prev.first().map_or(false, |p| *p == "tdocs" || *p == "man") {
        prev.remove(0);
    }
    let lc = cur.to_lowercase();
    let pool: Vec<String> = match prev.as_slice() {
        [] => w.first.clone(),
        ["pack"] => ["install", "list", "remove", "update", "info", "outdated"].iter().map(|s| s.to_string()).collect(),
        ["pack", "install"] | ["pack", "remove"] => w.packs.clone(),
        ["pack", "info"] => w.packs.clone(),
        ["license"] => w.packs.clone(),
        ["list"] => w.topics.clone(),
        [topic] => w.subs.get(&topic.to_lowercase()).cloned().unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut found: Vec<String> = pool.into_iter().filter(|c| c.to_lowercase().starts_with(&lc)).collect();
    found.sort();
    found.dedup();
    (start, found)
}

fn add(args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: tdocs add <file.md|.html|.pdf|dir|pack.zip|url> [--name n]";
    let (mut path, mut name) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--name" || a == "-n" {
            name = Some(it.next().ok_or("--name needs a value")?.clone());
        } else if path.is_none() {
            path = Some(a.clone());
        } else {
            return Err(USAGE.into());
        }
    }
    let path = path.ok_or(USAGE)?;
    if pack::is_url(&path) {
        let name = name
            .or_else(|| derive_name_from_url(&path))
            .map(|n| import::slug(std::path::Path::new(&n)))
            .filter(|n| !n.is_empty())
            .ok_or("cannot derive a name from the url; use --name")?;
        return import_url(&name, &path);
    }
    let src = std::path::Path::new(&path);
    if !src.exists() {
        return Err(format!("{path}: no such file or folder"));
    }
    let name = name
        .or_else(|| {
            let abs = std::fs::canonicalize(src).ok()?;
            abs.file_stem().map(|s| s.to_string_lossy().to_string())
        })
        .map(|n| import::slug(std::path::Path::new(&n)))
        .filter(|n| !n.is_empty())
        .ok_or("cannot derive a name; use --name")?;
    import_local(&name, src)
}

/// Last non-empty path segment of a url, percent-decoded and without its extension (e.g.
/// `https://x.com/docs/guide.html` -> `"guide"`, `https://x.com/docs/` -> `"docs"`, no path
/// segment at all -> `None`, forcing `--name`.
fn derive_name_from_url(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let path = path.strip_prefix("http://").or_else(|| path.strip_prefix("https://")).unwrap_or(path);
    let path = path.split_once('/').map(|(_, rest)| rest).unwrap_or("");
    let seg = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let seg = percent_decode(seg);
    let seg = std::path::Path::new(&seg).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(seg);
    if seg.is_empty() {
        None
    } else {
        Some(seg)
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(byte) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn guard_name(name: &str) -> Result<(), String> {
    const RESERVED: [&str; 10] = ["pack", "list", "add", "help", "update", "remove", "install", "all", "reindex", "license"];
    if RESERVED.contains(&name) {
        return Err(format!("'{name}' is a tdocs command; pick another with --name"));
    }
    if pack::installed_version(name).is_some() && pack::local_source(name).is_none() {
        return Err(format!("'{name}' is an installed doc pack; pick another with --name"));
    }
    let known = pack::fetch_registry_cached().map(|r| r.packs.contains_key(name)).unwrap_or(false);
    if known && pack::local_source(name).is_none() {
        return Err(format!("'{name}' is a downloadable doc pack; pick another with --name"));
    }
    Ok(())
}

fn import_local(name: &str, src: &std::path::Path) -> Result<(), String> {
    guard_name(name)?;
    let again = pack::local_source(name).is_some();
    let n = pack::add_local(name, src)?;
    outln!("{} {name}: {n} page{} (tdocs {name})", if again { "updated" } else { "added" }, if n == 1 { "" } else { "s" });
    Ok(())
}

fn import_url(name: &str, url: &str) -> Result<(), String> {
    guard_name(name)?;
    let again = pack::local_source(name).is_some();
    let tmp = pack::fetch_to_temp(url)?;
    let n = pack::add_local_as(name, &tmp, Some(url))?;
    outln!("{} {name}: {n} page{} (tdocs {name})", if again { "updated" } else { "added" }, if n == 1 { "" } else { "s" });
    Ok(())
}

/// Days since the Unix epoch for a "YYYY-MM-DD" string (Howard Hinnant's `days_from_civil`).
fn parse_date(s: &str) -> Option<i64> {
    let mut it = s.split('-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next()?.parse().ok()?;
    let d: i64 = it.next()?.parse().ok()?;
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe - 719468)
}

fn days_since(epoch_days: i64) -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64 / 86400).unwrap_or(0);
    now - epoch_days
}

/// `@devops` is always a group; a bare `devops` is a group only when no pack has that id.
fn expand_group_ids(reg: &pack::Registry, ids: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for id in ids {
        let bare = id.strip_prefix('@').unwrap_or(id);
        if (id.starts_with('@') || !reg.packs.contains_key(id.as_str())) && reg.groups.contains_key(bare) {
            for p in &reg.groups[bare].packs {
                if !out.contains(p) {
                    out.push(p.clone());
                }
            }
        } else {
            out.push(id.clone());
        }
    }
    out
}

/// Truncates to at most `max` characters, with a trailing "…" when it was cut.
fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut s = s.chars().take(max.saturating_sub(1)).collect::<String>();
    s.push('…');
    s
}

/// Prints `rows` as a bordered table under `title`, with a colored header row when stdout is a
/// terminal (plain borders, no color, when piped). The last column is capped at `last_col_cap`
/// characters (truncated with "…") so one long description can't drag every row that wide.
fn table(title: &str, headers: &[&str], rows: &[Vec<String>], last_col_cap: usize) {
    if rows.is_empty() {
        return;
    }
    let n = headers.len();
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            let mut r = r.clone();
            if let Some(last) = r.last_mut() {
                *last = truncate(last, last_col_cap);
            }
            r
        })
        .collect();
    let mut w: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for r in &rows {
        for i in 0..n {
            w[i] = w[i].max(r[i].chars().count());
        }
    }
    let border = |l: &str, m: &str, r: &str| {
        let mut s = l.to_string();
        for i in 0..n {
            s.push_str(&"─".repeat(w[i] + 2));
            s.push_str(if i + 1 == n { r } else { m });
        }
        s
    };
    let row = |cells: &[String]| {
        let mut s = String::from("│");
        for i in 0..n {
            s.push_str(&format!(" {:<width$} │", cells[i], width = w[i]));
        }
        s
    };
    outln!("\n{title}");
    outln!("{}", border("┌", "┬", "┐"));
    if tty() {
        use crossterm::style::{Attribute, Color, ResetColor, SetAttribute, SetForegroundColor};
        let _ = crossterm::execute!(io::stdout(), SetAttribute(Attribute::Bold), SetForegroundColor(Color::Yellow));
        outln!("{}", row(&headers.iter().map(|h| h.to_string()).collect::<Vec<_>>()));
        let _ = crossterm::execute!(io::stdout(), SetAttribute(Attribute::Reset), ResetColor);
    } else {
        outln!("{}", row(&headers.iter().map(|h| h.to_string()).collect::<Vec<_>>()));
    }
    outln!("{}", border("├", "┼", "┤"));
    for r in &rows {
        outln!("{}", row(r));
    }
    outln!("{}", border("└", "┴", "┘"));
}

fn packs(args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
    match sub {
        "list" => {
            let installed = pack::installed();
            let reg_result = pack::fetch_registry_cached();
            let mut installed_rows: Vec<Vec<String>> = Vec::new();
            for (id, v) in &installed {
                let (status, desc) = if let Some(src) = pack::local_source(id) {
                    ("local".to_string(), src.display().to_string())
                } else {
                    let desc = reg_result.as_ref().ok().and_then(|reg| reg.packs.get(id)).map(|i| i.desc.clone()).unwrap_or_default();
                    let status = match &reg_result {
                        Ok(reg) if reg.packs.get(id).is_some_and(|i| i.version != *v) => "update available".to_string(),
                        _ => "installed".to_string(),
                    };
                    (status, desc)
                };
                installed_rows.push(vec![id.clone(), status, desc]);
            }
            installed_rows.sort_by(|a, b| a[0].cmp(&b[0]));
            table("installed", &["#", "PACK", "STATUS", "DESCRIPTION"], &numbered(installed_rows), 60);

            match reg_result {
                Ok(reg) => {
                    let mut available_rows: Vec<Vec<String>> = Vec::new();
                    for (id, info) in &reg.packs {
                        if pack::installed_version(id).is_some() {
                            continue;
                        }
                        available_rows.push(vec![id.clone(), format!("{:.1} MB", info.size as f64 / 1048576.0), info.desc.clone()]);
                    }
                    available_rows.sort_by(|a, b| a[0].cmp(&b[0]));
                    table("available (tdocs pack install <id>)", &["#", "PACK", "SIZE", "DESCRIPTION"], &numbered(available_rows), 60);
                }
                Err(e) => eprintln!("tdocs: showing installed packs only; the list of available packs could not be loaded.\n       {e}"),
            }
            Ok(())
        }
        "info" => {
            let id = args.get(1).ok_or("usage: tdocs pack info <id>")?;
            let reg = pack::fetch_registry_cached()?;
            let info = reg.packs.get(id).ok_or(format!("no pack '{id}' (tdocs pack list)"))?;
            outln!("{id}: {}", info.desc);
            outln!("  registry version: {}", info.version);
            if let Some(v) = pack::installed_version(id) {
                outln!("  installed version: {v}{}", if v == info.version { " (up to date)" } else { " (update available)" });
            } else {
                outln!("  not installed ({:.1} MB)", info.size as f64 / 1048576.0);
            }
            if let Some(g) = &info.group {
                outln!("  group: @{g}");
            }
            if let Some(s) = &info.source {
                outln!("  source: {s}");
            }
            if let Some(v) = &info.upstream_version {
                outln!("  upstream version: {v}");
            }
            if let Some(f) = &info.fetched {
                outln!("  fetched: {f}");
            }
            if let Some(l) = &info.license {
                outln!("  license: {l}{}", info.license_url.as_deref().map(|u| format!(" ({u})")).unwrap_or_default());
            }
            Ok(())
        }
        "outdated" => {
            let reg = pack::fetch_registry()?;
            let mut any = false;
            for (id, v) in pack::installed() {
                if pack::local_source(&id).is_some() {
                    continue;
                }
                let Some(info) = reg.packs.get(&id) else { continue };
                let stale = info
                    .fetched
                    .as_deref()
                    .and_then(|d| parse_date(d))
                    .map_or(false, |days| days_since(days) > 365);
                if v < info.version || stale {
                    any = true;
                    let tag = if v < info.version && stale {
                        "update available, stale"
                    } else if v < info.version {
                        "update available"
                    } else {
                        "stale?"
                    };
                    outln!("  {id:<8} v{v} -> v{} ({tag})", info.version);
                }
            }
            if !any {
                outln!("all packs up to date");
            }
            Ok(())
        }
        "install" | "update" | "remove" => {
            // `update` means "check for real"; everything else is happy with a <24h cached copy, so
            // one fetch serves both the group lookup below and the install/update pass further down.
            let group_reg = if sub == "update" { pack::fetch_registry().ok() } else { pack::fetch_registry_cached().ok() };
            let ids: Vec<String> = args[1..].to_vec();
            if sub == "remove" {
                if ids.is_empty() {
                    return Err("usage: tdocs pack remove <id>... | @group | all".into());
                }
                let ids = if ids.iter().any(|i| i == "all" || i == "--all") {
                    pack::installed().into_iter().map(|(id, _)| id).collect()
                } else if let Some(reg) = &group_reg {
                    expand_group_ids(reg, &ids)
                } else {
                    ids
                };
                for id in ids {
                    pack::remove(&id).map_err(|e| e.to_string())?;
                    outln!("removed {id}");
                }
                return Ok(());
            }
            let mut locals = 0;
            if sub == "update" {
                for (id, _) in pack::installed() {
                    if let Some(src) = pack::local_source(&id) {
                        let url = src.to_string_lossy().to_string();
                        if pack::is_url(&url) {
                            import_url(&id, &url)?;
                        } else if !src.exists() {
                            eprintln!("tdocs: source of '{id}' is gone ({}); keeping the imported copy", src.display());
                        } else if pack::local_source_stale(&id, &src) {
                            import_local(&id, &src)?;
                        }
                        locals += 1;
                    }
                }
            }
            let reg = match group_reg {
                Some(r) => r,
                None => pack::fetch_registry()?,
            };
            let targets: Vec<String> = if sub == "update" {
                pack::installed().into_iter().map(|(id, _)| id).filter(|id| pack::local_source(id).is_none()).collect()
            } else if ids.iter().any(|i| i == "all" || i == "--all") {
                reg.packs.keys().cloned().collect()
            } else {
                let expanded = expand_group_ids(&reg, &ids);
                if expanded.len() > ids.len() {
                    let new_mb: f64 = expanded
                        .iter()
                        .filter(|id| reg.packs.contains_key(*id) && pack::installed_version(id) != reg.packs.get(*id).map(|i| i.version))
                        .filter_map(|id| reg.packs.get(id))
                        .map(|i| i.size as f64 / 1048576.0)
                        .sum();
                    if io::stdin().is_terminal() && io::stderr().is_terminal() {
                        eprint!("group expands to {} packs, {new_mb:.1} MB to download. proceed? [Y/n] ", expanded.len());
                        let _ = io::stderr().flush();
                        let mut ans = String::new();
                        io::stdin().lock().read_line(&mut ans).map_err(|e| e.to_string())?;
                        if !matches!(ans.trim().to_lowercase().as_str(), "" | "y" | "yes") {
                            return Ok(());
                        }
                    } else {
                        eprintln!("tdocs: group expands to {} packs, {new_mb:.1} MB", expanded.len());
                    }
                }
                expanded
            };
            if targets.is_empty() {
                if sub == "update" && locals > 0 {
                    return Ok(());
                }
                return Err(if sub == "update" { "nothing installed".into() } else { "usage: tdocs pack install <id>...".into() });
            }
            let mut current = 0;
            let mut to_install: Vec<(String, u32, Option<u32>)> = Vec::new();
            for id in targets {
                let Some(info) = reg.packs.get(&id) else {
                    if sub == "update" {
                        eprintln!("tdocs: '{id}' is no longer in the registry; keeping the installed copy");
                        continue;
                    }
                    return Err(format!("no pack '{id}' (tdocs pack list)"));
                };
                if pack::local_source(&id).is_some() {
                    return Err(format!("'{id}' is one of your local packs; remove it first (tdocs pack remove {id})"));
                }
                let old = pack::installed_version(&id);
                if old == Some(info.version) {
                    outln!("{id} is up to date (v{})", info.version);
                    current += 1;
                    continue;
                }
                to_install.push((id, info.version, old));
            }
            let changed = install_parallel(&reg, to_install)?;
            if sub == "update" {
                outln!("{changed} updated, {current} already up to date");
            }
            Ok(())
        }
        _ => Err("usage: tdocs pack list | install <id|@group>... | remove <id|@group>... | update | info <id> | outdated".into()),
    }
}

/// Installs/updates several packs concurrently (network download dominates, so this overlaps their
/// latency instead of paying it one pack at a time, as `pack install all` does). A lone pack keeps
/// the live progress bar; two or more install quietly and report as each finishes, since interleaved
/// progress bars would garble the terminal.
fn install_parallel(reg: &pack::Registry, to_install: Vec<(String, u32, Option<u32>)>) -> Result<usize, String> {
    if to_install.is_empty() {
        return Ok(0);
    }
    if to_install.len() == 1 {
        let (id, version, old) = &to_install[0];
        let info = reg.packs.get(id).expect("checked above");
        pack::install(id, info, false)?;
        match old {
            Some(v) => { outln!("updated {id} v{v} -> v{version}"); }
            None => { outln!("installed {id} v{version}"); }
        }
        return Ok(1);
    }
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8).min(to_install.len());
    let queue = std::sync::Mutex::new(to_install.into_iter());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let queue = &queue;
            let tx = tx.clone();
            scope.spawn(move || loop {
                let next = queue.lock().unwrap().next();
                let Some((id, version, old)) = next else { break };
                let info = reg.packs.get(&id).expect("checked above");
                let result = pack::install(&id, info, true);
                let _ = tx.send((id, version, old, result));
            });
        }
    });
    drop(tx);
    let (mut changed, mut failed) = (0, 0);
    for (id, version, old, result) in rx {
        match result {
            Ok(()) => {
                match old {
                    Some(v) => { outln!("updated {id} v{v} -> v{version}"); }
                    None => { outln!("installed {id} v{version}"); }
                }
                changed += 1;
            }
            Err(e) => {
                eprintln!("tdocs: {id}: {e}");
                failed += 1;
            }
        }
    }
    if changed == 0 && failed > 0 {
        return Err(format!("{failed} pack(s) failed to install"));
    }
    if failed > 0 {
        eprintln!("tdocs: {failed} pack(s) failed to install, {changed} installed");
    }
    Ok(changed)
}
