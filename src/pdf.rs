//! PDF -> tdocs page text (feature `pdf`). PDF text streams carry no structural markup, so this
//! does no heading/list/table reconstruction (column order from extraction is unreliable) --
//! it synthesizes one title heading and treats the rest as plain indented paragraphs.

use std::path::Path;

/// Extracts text from `path` and formats it as one tdocs page body (same shape as
/// `md::convert`'s output). Errs with "no extractable text..." for a scanned/image-only PDF.
#[cfg(feature = "pdf")]
pub fn convert(path: &Path, label: &str, title_fallback: &str) -> Result<String, String> {
    use crate::md::{collapse_blanks, ensure_title_heading, IND};

    let text = pdf_extract::extract_text(path).map_err(|e| format!("cannot read: {e}"))?;
    let normalized = text.replace('\u{c}', "\n\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return Err("no extractable text (scanned/image pdf not supported)".to_string());
    }
    let mut out: Vec<String> = Vec::new();
    for raw_line in trimmed.lines() {
        let l = raw_line.trim();
        if l.is_empty() {
            if out.last().map_or(false, |x: &String| !x.is_empty()) {
                out.push(String::new());
            }
        } else {
            out.push(format!("{IND}{l}"));
        }
    }
    while out.last().map_or(false, |l| l.is_empty()) {
        out.pop();
    }
    ensure_title_heading(&mut out, title_fallback);
    Ok(collapse_blanks(&format!("{label}\n\n{}\n", out.join("\n"))))
}

#[cfg(not(feature = "pdf"))]
pub fn convert(_path: &Path, _label: &str, _title_fallback: &str) -> Result<String, String> {
    Err("pdf support not compiled in (build with --features pdf)".to_string())
}
