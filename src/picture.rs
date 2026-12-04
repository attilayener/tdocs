//! Pictures in pages: copied into the pack on import, and drawn with half-block characters, two
//! pixels to a cell, which any terminal with 24-bit colour shows.

use std::path::{Path, PathBuf};

/// Largest file taken into a pack.
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// The local picture `address` names, relative to the document at `file`. Only files inside `root`,
/// the folder being imported, are taken: a document must not be able to pull in anything else.
pub fn find(root: &Path, file: &Path, address: &str) -> Option<PathBuf> {
    if address.contains("://") || address.starts_with("data:") {
        return None;
    }
    let address = address.replace("%20", " ");
    let root = std::fs::canonicalize(root).ok()?;
    let near = file.parent().map(|folder| folder.join(&address));
    let found = near.into_iter().chain([root.join(&address)]).find_map(|path| std::fs::canonicalize(path).ok())?;
    let kind = found.extension()?.to_str()?.to_ascii_lowercase();
    let size = std::fs::metadata(&found).ok()?.len();
    (found.starts_with(&root) && matches!(kind.as_str(), "png" | "jpg" | "jpeg" | "gif") && size <= MAX_BYTES).then_some(found)
}

/// One cell: the colour of its upper and of its lower half.
pub type Cell = ([u8; 3], [u8; 3]);

/// The picture `stored` (`images/<file>`) of the pack in `folder`, at most `columns` by `rows` cells.
#[cfg(feature = "images")]
pub fn cells(folder: &Path, stored: &str, columns: u32, rows: u32) -> Option<Vec<Vec<Cell>>> {
    let name = stored.strip_prefix("images/")?;
    if name.is_empty() || name.contains(['/', '\\', ':']) || name.starts_with('.') {
        return None;
    }
    let mut reader = image::ImageReader::open(folder.join("images").join(name)).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    if columns == 0 || rows == 0 {
        return None;
    }
    // never enlarged; a cell is about twice as tall as wide, so half a cell is a square pixel
    let small = if picture.width() > columns || picture.height() > rows * 2 {
        picture.thumbnail(columns, rows * 2)
    } else {
        picture
    }
    .to_rgba8();
    let colour = |x: u32, y: u32| {
        let back = [12u32; 3];
        if y >= small.height() {
            return [12; 3];
        }
        let p = small.get_pixel(x, y).0;
        let alpha = u32::from(p[3]);
        std::array::from_fn(|i| ((u32::from(p[i]) * alpha + back[i] * (255 - alpha)) / 255) as u8)
    };
    Some((0..small.height().div_ceil(2)).map(|row| (0..small.width()).map(|x| (colour(x, row * 2), colour(x, row * 2 + 1))).collect()).collect())
}

#[cfg(not(feature = "images"))]
pub fn cells(_folder: &Path, _stored: &str, _columns: u32, _rows: u32) -> Option<Vec<Vec<Cell>>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures_inside_the_imported_folder_are_taken() {
        let base = std::env::temp_dir().join(format!("tdocs-picture-{}", std::process::id()));
        let root = base.join("notes");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        for file in [base.join("outside.png"), root.join("a.png"), root.join("sub/b b.png"), root.join("key.txt")] {
            std::fs::write(file, b"x").unwrap();
        }
        let note = root.join("sub/note.md");
        assert!(find(&root, &note, "b%20b.png").is_some());
        assert!(find(&root, &note, "a.png").is_some());
        for refused in ["../../outside.png", "../key.txt", "https://example.com/a.png", "missing.png"] {
            assert!(find(&root, &note, refused).is_none(), "{refused}");
        }
        assert!(cells(&base, "images/../outside.png", 10, 10).is_none());
        let _ = std::fs::remove_dir_all(base);
    }
}
