//! Any file given as a search index must be refused or searched without a panic.
#![no_main]

use libtdocs::searchidx::Reader;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    let path = std::env::temp_dir().join(format!("libtdocs-fuzz-{}.idx", std::process::id()));
    if std::fs::write(&path, bytes).is_ok() {
        if let Some(index) = Reader::open(&path) {
            index.candidates(&["ab".to_string(), "al".to_string()]);
        }
    }
});
