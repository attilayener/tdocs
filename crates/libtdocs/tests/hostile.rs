//! Made-up and damaged input must never panic: documents come from anywhere, and pack files can be
//! cut short. The input is seeded, so a failing case can be run again.

use std::panic::{catch_unwind, AssertUnwindSafe};

use libtdocs::index::Index;
use libtdocs::render::layout;
use libtdocs::searchidx::Reader;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

const PIECES: &[&str] = &[
    "#", "##", " ", "  ", "\n", "\n\n", "\t", "*", "**", "_", "`", "```", "~~~", "[", "]", "(", ")", "!", "|", "-", "---",
    "===", ">", "<", "</", "/>", "=", "\"", "'", "&", "&amp;", "&#", "&#x110000;", ";", "<p>", "<ul>", "<li>", "<table>",
    "<tr>", "<td>", "<pre>", "<script>", "<!--", "-->", "word", "NAME", "1.", "é", "漢", "😀", "\u{2}", "\r", "\0", "![", "](", "![[", "]]", "\u{e001}", "\u{e002}", "\u{e010}", "\u{e011}", "&#xe010;", "<img src=a.png>", "<b>", "</b>", "```mermaid", "graph LR", "-->|",
];

fn soup(rng: &mut Rng) -> String {
    (0..rng.below(200)).map(|_| PIECES[rng.below(PIECES.len())]).collect()
}

fn run(name: &str, cases: u64, case: impl Fn(&mut Rng)) {
    let failed: Vec<u64> = (1..=cases)
        .filter(|seed| catch_unwind(AssertUnwindSafe(|| case(&mut Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)))).is_err())
        .collect();
    assert!(failed.is_empty(), "{name}: {} cases panicked, first {:?}", failed.len(), &failed[..failed.len().min(8)]);
}

#[test]
fn markdown_of_any_shape() {
    run("markdown", 4000, |rng| {
        libtdocs::markdown::convert_marked(&soup(rng), "label", "stem");
    });
}

#[test]
fn html_of_any_shape() {
    run("html", 4000, |rng| {
        let _ = libtdocs::html::convert_marked(&soup(rng), "label", "stem");
    });
}

#[test]
fn flowcharts_of_any_shape() {
    run("flowchart", 6000, |rng| {
        let nodes = 1 + rng.below(9);
        let mut source = String::from("flowchart TD");
        for _ in 0..rng.below(14) {
            let label = ["", "|y|", "|a longer label|", "|é|"][rng.below(4)];
            source.push_str(&format!("{}n{}[node {}] -->{label} n{}", char::from(10), rng.below(nodes), rng.below(1000), rng.below(nodes)));
        }
        libtdocs::diagram::flowchart(&source);
        libtdocs::diagram::sequence(&source.replace("flowchart TD", "sequenceDiagram").replace("-->", "->>"));
    });
}

#[test]
fn pages_of_any_shape_at_any_width() {
    let folder = std::env::temp_dir().join(format!("libtdocs-hostile-pages-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    run("page", 600, |rng| {
        std::fs::write(folder.join("p.txt"), soup(rng)).unwrap();
        let mut index = Index::default();
        index.scan(&folder);
        if let Some(page) = index.page("p") {
            layout(page, rng.below(120));
            page.section_at(rng.below(50));
        }
    });
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn damaged_search_indexes() {
    let folder = std::env::temp_dir().join(format!("libtdocs-hostile-idx-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("man")).unwrap();
    for i in 0..5 {
        std::fs::write(folder.join("man").join(format!("p{i}.txt")), format!("p{i}\n\n       NAME\n\n       alpha beta gamma{i}\n")).unwrap();
    }
    libtdocs::index::build_bundle(&folder).unwrap();
    let good = std::fs::read(folder.join("search.idx")).unwrap();
    let path = folder.join("damaged.idx");
    run("search index", 1500, |rng| {
        let mut bytes = good.clone();
        if rng.below(3) == 0 {
            bytes.truncate(rng.below(bytes.len()));
        } else {
            for _ in 0..1 + rng.below(8) {
                let at = rng.below(bytes.len());
                bytes[at] = rng.below(256) as u8;
            }
        }
        std::fs::write(&path, &bytes).unwrap();
        if Reader::open(&path).is_some() {
            let mut whole = Index::default();
            std::fs::copy(&path, folder.join("search.idx")).unwrap();
            whole.load_pack(&folder);
            whole.search_filtered("alpha gamma1", 5, None);
        }
    });
    let _ = std::fs::remove_dir_all(folder);
}
