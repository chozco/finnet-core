//! User story 4 of plan 005: the version is written in one place, and the package has what a registry asks for.

use std::fs::read_to_string;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn read(file: &str) -> String {
    read_to_string(format!("{}/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// What follows `name` in the line that starts with it.
fn value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut lines = text.lines();
    lines.find_map(|line| Some(line.strip_prefix(name)?.trim()))
}

#[test]
fn ac_017_the_version_is_written_once() {
    let manifest = read("Cargo.toml");
    assert_eq!(
        value(&manifest, "version ="),
        Some(&*format!("\"{VERSION}\""))
    );
    // The only copy, because nothing can write it there.
    let citation = read("CITATION.cff");
    assert_eq!(
        value(&citation, "version:"),
        Some(&*format!("\"{VERSION}\""))
    );
    let python = read("pyproject.toml");
    assert_eq!(value(&python, "version ="), None);
    assert!(value(&python, "dynamic =").unwrap().contains("\"version\""));
    assert_eq!(value(&python, "requires-python ="), Some("\">=3.12\""));
}

#[test]
fn ac_018_only_maturin_builds_an_extension() {
    let manifest = read("Cargo.toml");
    assert_eq!(value(&manifest, "python ="), Some("[\"dep:pyo3\"]"));
    let python = read("pyproject.toml");
    assert_eq!(value(&python, "features ="), Some("[\"extension-module\"]"));
}

#[test]
fn ac_019_the_package_has_what_a_registry_asks_for() {
    for (name, text) in [
        ("description", env!("CARGO_PKG_DESCRIPTION")),
        ("repository", env!("CARGO_PKG_REPOSITORY")),
        ("readme", env!("CARGO_PKG_README")),
        ("license", env!("CARGO_PKG_LICENSE")),
    ] {
        assert!(!text.is_empty(), "{name}");
    }
    let manifest = read("Cargo.toml");
    let list = |name: &str| -> Vec<String> {
        let list = value(&manifest, name).unwrap().trim_matches(['[', ']']);
        let items = list.split(',').map(|item| item.trim().trim_matches('"'));
        items.map(String::from).collect()
    };
    // The limits of crates.io.
    let keywords = list("keywords =");
    assert!((1..=5).contains(&keywords.len()), "{keywords:?}");
    assert!(keywords
        .iter()
        .all(|word| word.len() <= 20 && word.is_ascii()));
    assert!((1..=5).contains(&list("categories =").len()));
    for only_python in ["pyproject.toml", "*.pyi", "tests/python/"] {
        assert!(list("exclude =").iter().any(|file| file == only_python));
    }
    let python = read("pyproject.toml");
    assert_eq!(
        value(&python, "Repository ="),
        Some("\"https://github.com/chozco/finnet-core\"")
    );
    let readme = read("README.md");
    for broken_on_pypi in ["(LICENSE)", "(NOTICE)", "(CITATION.cff)"] {
        assert!(
            !readme.contains(broken_on_pypi),
            "relative link {broken_on_pypi} breaks on PyPI and crates.io"
        );
    }
}

#[test]
fn plan_010_ac_002_no_private_logbook_mentions_remain() {
    for file in [
        "Cargo.toml",
        "pyproject.toml",
        "CITATION.cff",
        "README.md",
        "src/hand_solved.rs",
        "src/reconstruction/ensemble.rs",
        "tests/panel.rs",
        "tests/report.rs",
        "tests/snapshot.rs",
    ] {
        let content = read(file).to_lowercase();
        assert!(
            !content.contains("logbook")
                && !content.contains("bitácora")
                && !content.contains("bitacora"),
            "{file} still references the private logbook"
        );
    }
}
