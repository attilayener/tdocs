//! `tdocs add`: collects .md/.html/.pdf files and turns each into a page. The converters for Markdown
//! and HTML are in `libtdocs`; PDF stays here, because its decoder can print and panic.

use std::fs;
use std::path::{Path, PathBuf};

pub use libtdocs::format::slug;
use libtdocs::style::PICTURE;

/// One converted note.
pub struct Note {
    pub slug: String,
    pub text: String,
    /// Pictures to copy into the pack: where from, and the name the page uses.
    pub pictures: Vec<(PathBuf, String)>,
}

/// Collects the `.md`/`.html`/`.pdf` files under `src` (a file or a folder), skipping hidden and
/// dependency dirs.
pub fn find_files(src: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if src.is_file() {
        out.push(src.to_path_buf());
        return out;
    }
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().to_string();
            let path = e.path();
            if path.is_dir() {
                if !name.starts_with('.') && name != "node_modules" && name != "target" {
                    walk(&path, out);
                }
            } else if !name.starts_with('.') && matches!(ext(&path).as_str(), "md" | "markdown" | "html" | "htm" | "pdf") {
                out.push(path);
            }
        }
    }
    walk(src, &mut out);
    out
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Converts `src` (file or folder, possibly a mix of `.md`/`.html`/`.pdf`) into notes. Single
/// file: one note slugged `""`; folder: one per file. A file that fails to convert (e.g. a
/// scanned/image-only PDF) is skipped with its reason noted, rather than aborting the whole
/// import; only an all-files-failed folder is a hard error.
pub fn convert_source(src: &Path, name: &str) -> Result<Vec<Note>, String> {
    let files = find_files(src);
    let single = src.is_file();
    let mut notes: Vec<Note> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    for f in files {
        let rel = if single { PathBuf::from(f.file_name().unwrap_or_default()) } else { f.strip_prefix(src).unwrap_or(&f).to_path_buf() };
        let stem = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let label = format!("{:<40}{name}", rel.to_string_lossy().replace('\\', "/"));
        let result = match ext(&f).as_str() {
            "html" | "htm" => fs::read(&f)
                .map_err(|e| e.to_string())
                .and_then(|bytes| crate::html::convert_marked(&String::from_utf8_lossy(&bytes), &label, &stem)),
            "pdf" => crate::pdf::convert(&f, &label, &stem),
            _ => fs::read(&f).map(|bytes| crate::markdown::convert_marked(&String::from_utf8_lossy(&bytes), &label, &stem)).map_err(|e| e.to_string()),
        };
        let text = match result {
            Ok(text) => text,
            Err(e) => {
                errors.push(format!("{}: {e}", rel.display()));
                continue;
            }
        };
        let mut slug = if single { String::new() } else { slug(&rel) };
        if !single {
            if slug.is_empty() {
                slug = "note".into();
            }
            let base = slug.clone();
            let mut n = 2;
            while notes.iter().any(|x| x.slug == slug) {
                slug = format!("{base}-{n}");
                n += 1;
            }
        }
        let root = if single { src.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")) } else { src };
        let taken: usize = notes.iter().map(|n| n.pictures.len()).sum();
        let (text, pictures) = take_pictures(&text, root, &f, taken);
        notes.push(Note { slug, text, pictures });
    }
    if notes.is_empty() {
        return Err(if errors.is_empty() {
            format!("no .md/.html/.pdf files in {}", src.display())
        } else {
            errors.join("\n")
        });
    }
    for e in &errors {
        eprintln!("tdocs: skipped {e}");
    }
    Ok(notes)
}

/// Points each picture mark at its copy in the pack; a picture that cannot be taken loses its mark and
/// leaves only its `[image: ...]` line.
fn take_pictures(text: &str, root: &Path, file: &Path, first: usize) -> (String, Vec<(PathBuf, String)>) {
    let mut out = String::new();
    let mut pictures = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(PICTURE.0) {
        out.push_str(&rest[..at]);
        rest = &rest[at + PICTURE.0.len_utf8()..];
        let Some(end) = rest.find(PICTURE.1) else { break };
        if let Some(found) = crate::picture::find(root, file, &rest[..end]) {
            let kind = ext(&found);
            let stored = format!("images/{}.{kind}", first + pictures.len() + 1);
            out.push_str(&format!("{}{stored}{}", PICTURE.0, PICTURE.1));
            pictures.push((found, stored));
        }
        rest = &rest[end + PICTURE.1.len_utf8()..];
    }
    out.push_str(rest);
    (out, pictures)
}
