//! Documents to readable terminal pages: convert Markdown or HTML, pack pages, search them and lay them
//! out for a screen. The library behind the `tdocs` command.
//!
//! ```
//! let page = libtdocs::markdown::convert("# Title\n\nSome *text*.", "title.md", "title");
//! assert!(page.contains("Some text."));
//! ```
//!
//! Before 1.0 a new minor version may change the API. The page and pack formats are read by other
//! programs and change only on purpose.

#![warn(missing_docs)]

pub mod diagram;
pub mod format;
pub mod html;
pub mod index;
pub mod markdown;
pub mod render;
pub mod searchidx;
pub mod style;
