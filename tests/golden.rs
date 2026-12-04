//! Imports a fixed set of documents and compares the pack that comes out, byte for byte. Hosts such as
//! the Android app read this format with their own code, so it must only change on purpose.
//!
//! After an intended change: `UPDATE_GOLDEN=1 cargo test --test golden` and review the diff.

use std::path::{Path, PathBuf};
use std::process::Command;

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden")
}

fn tdocs(home: &Path, args: &[&str]) -> Vec<u8> {
    let run = Command::new(env!("CARGO_BIN_EXE_tdocs"))
        .current_dir(golden())
        .args(args)
        .env("TDOCS_HOME", home)
        .env("TDOCS_REGISTRY", home.join("no-registry.json"))
        .env_remove("TDOCS_HOST")
        .env_remove("PMAN_HOST")
        .env_remove("TDOCS_DOCS")
        .env_remove("PMAN_DOCS")
        .output()
        .unwrap();
    assert!(run.status.success(), "{args:?}: {}", String::from_utf8_lossy(&run.stderr));
    run.stdout
}

fn check(name: &str, actual: &[u8]) {
    let path = golden().join("expected").join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(String::from_utf8_lossy(actual), String::from_utf8_lossy(&expected), "{name} changed");
}

#[test]
fn imported_documents_produce_the_same_pack() {
    let home = std::env::temp_dir().join(format!("tdocs-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    tdocs(&home, &["add", "input", "--name", "golden"]);
    let pack = home.join("packs").join("golden");
    check("bundle.txt", &std::fs::read(pack.join("bundle.txt")).unwrap());
    check("bundle.json", &std::fs::read(pack.join("bundle.json")).unwrap());
    check("search.idx", &std::fs::read(pack.join("search.idx")).unwrap());
    check("page.txt", &tdocs(&home, &["golden", "notes"]));
    check("section.txt", &tdocs(&home, &["golden.notes", "tables"]));
    check("search.txt", &tdocs(&home, &["-k", "wrapping", "-t", "golden"]));
    let _ = std::fs::remove_dir_all(home);
}
