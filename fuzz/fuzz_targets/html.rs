//! Any text given as HTML must convert or be refused without a panic.
#![no_main]

libfuzzer_sys::fuzz_target!(|text: &str| {
    let _ = libtdocs::html::convert_marked(text, "label", "stem");
});
