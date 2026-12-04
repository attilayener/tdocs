//! Any text given as Markdown must convert without a panic.
#![no_main]

libfuzzer_sys::fuzz_target!(|text: &str| {
    libtdocs::markdown::convert_marked(text, "label", "stem");
});
