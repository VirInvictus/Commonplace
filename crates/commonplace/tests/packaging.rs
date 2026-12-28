//! The files a package is made from follow the code: one version
//! everywhere, and the offline crate list matches the lockfile.

use std::fs;
use std::path::PathBuf;

const ID: &str = "io.github.virinvictus.Commonplace";

fn read(path: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(root.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// The first value after `mark`, up to `end`.
fn after<'a>(text: &'a str, mark: &str, end: char) -> &'a str {
    let at = text.find(mark).unwrap_or_else(|| panic!("no {mark}")) + mark.len();
    text[at..].split(end).next().unwrap().trim()
}

#[test]
fn every_file_names_the_same_version() {
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(read("VERSION"), version);
    let metainfo = read(&format!("data/{ID}.metainfo.xml"));
    assert_eq!(after(&metainfo, "<release version=\"", '"'), version);
    let notes = read("patchnotes.md");
    let date = after(&metainfo, "date=\"", '"');
    assert!(
        notes.contains(&format!("## v{version} ({date}): ")),
        "patchnotes and metainfo disagree on the newest release"
    );
    let manifest = read(&format!("data/{ID}.yml"));
    assert_eq!(after(&manifest, "tag: v", '\n'), version);
}

/// The Flatpak builds without a network, from this list.
#[test]
fn the_offline_crates_match_the_lockfile() {
    let sources = read("data/cargo-sources.json");
    let lock = read("Cargo.lock");
    let mut missing = Vec::new();
    for package in lock.split("[[package]]").skip(1) {
        let name = after(package, "name = \"", '"');
        if package.contains("checksum = \"") {
            if !sources.contains(after(package, "checksum = \"", '"')) {
                missing.push(name);
            }
        } else if package.contains("source = \"git+") {
            let commit = after(package, "source = \"git+", '"');
            let commit = commit.rsplit('#').next().unwrap();
            if !sources.contains(commit) {
                missing.push(name);
            }
        }
    }
    assert!(
        missing.is_empty(),
        "run scripts/flatpak-cargo-generator.py again: {missing:?}"
    );
}
