//! Prints a Markdown file as tdocs would lay it out.
//!
//!     cargo run -p libtdocs --example show -- README.md 60

use libtdocs::index::Index;
use libtdocs::render::{layout, Kind};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let file = args.next().ok_or("usage: show <file.md> [width]")?;
    let width: usize = args.next().map_or(Ok(80), |w| w.parse())?;
    let text = libtdocs::markdown::convert(&std::fs::read_to_string(&file)?, &file, "note");

    // the index reads pages from a folder, so the converted page goes into a temporary one
    let folder = std::env::temp_dir().join(format!("libtdocs-show-{}", std::process::id()));
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("note.txt"), text)?;
    let mut index = Index::default();
    index.scan(&folder);
    let page = index.page("note").ok_or("nothing to show")?;
    for row in layout(page, width).0 {
        match row.kind {
            Kind::Heading => println!("\x1b[1m{}\x1b[0m", row.text),
            _ => println!("{}", row.text),
        }
    }
    std::fs::remove_dir_all(folder)?;
    Ok(())
}
