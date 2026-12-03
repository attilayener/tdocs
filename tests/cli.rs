//! Drives the built binary against a tiny pack in a throwaway data folder.

use std::path::PathBuf;
use std::process::{Command, Output};

fn home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tdocs-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let man = dir.join("packs").join("demo").join("man");
    std::fs::create_dir_all(man.join("demo")).unwrap();
    std::fs::write(dir.join("packs").join("demo").join(".version"), "1").unwrap();
    let page = |title: &str| format!("{title}(1)          Sandbox manual          {title}(1)\n\nNAME\n\n       {title} - a test page\n\nUSAGE\n\n       words\n");
    std::fs::write(man.join("demo.txt"), page("DEMO")).unwrap();
    std::fs::write(man.join("demo").join("printing.txt"), page("PRINTING")).unwrap();
    // a page of another topic whose last part equals the first topic's name
    std::fs::create_dir_all(man.join("other")).unwrap();
    std::fs::write(man.join("other").join("demo.txt"), page("OTHERDEMO")).unwrap();
    dir
}

fn run(dir: &PathBuf, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tdocs"))
        .args(args)
        .env("TDOCS_HOME", dir)
        .env("TDOCS_REGISTRY", dir.join("no-registry.json"))
        .env_remove("TDOCS_HOST")
        .env_remove("PMAN_HOST")
        .env_remove("TDOCS_DOCS")
        .env_remove("PMAN_DOCS")
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn a_mistyped_page_suggests_and_does_not_open_another_one() {
    let dir = home("typo");
    let out = run(&dir, &["demo", "printign"]);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty(), "{}", text(&out.stdout));
    assert!(text(&out.stderr).contains("demo.printing"), "{}", text(&out.stderr));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unknown_options_are_reported_as_options() {
    let dir = home("option");
    let out = run(&dir, &["--bogus"]);
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("unknown option '--bogus'"), "{}", text(&out.stderr));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_missing_section_fails_when_piped() {
    let dir = home("section");
    let out = run(&dir, &["demo.printing", "nosuchsection"]);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty(), "{}", text(&out.stdout));
    assert!(text(&out.stderr).contains("no section 'nosuchsection'"), "{}", text(&out.stderr));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn old_page_headers_are_shown_under_the_new_name() {
    let dir = home("header");
    let out = run(&dir, &["demo.printing"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let shown = text(&out.stdout);
    assert!(shown.contains("tdocs manual") && !shown.contains("Sandbox manual"), "{shown}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_pack_list_works_without_a_registry() {
    let dir = home("offline");
    let out = run(&dir, &["pack", "list"]);
    assert!(out.status.success());
    assert!(text(&out.stdout).contains("demo"));
    assert!(text(&out.stderr).contains("showing installed packs only"), "{}", text(&out.stderr));
    let _ = std::fs::remove_dir_all(dir);
}
