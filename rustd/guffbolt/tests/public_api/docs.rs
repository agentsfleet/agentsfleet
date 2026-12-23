//! The three crate documents' code is all run as doctests.

use std::path::PathBuf;

fn has_ignored_rust_fence(text: &str) -> bool {
    text.lines().any(|line| {
        let trimmed = line.trim();
        trimmed.starts_with("```")
            && trimmed.contains("rust")
            && (trimmed.contains("ignore") || trimmed.contains("no_run"))
    })
}

fn doc_files() -> [(&'static str, PathBuf); 3] {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = crate_root
        .parent()
        .expect("guffbolt lives inside the rustd workspace");
    [
        (
            "guffbolt-ai/README.md",
            workspace_root.join("guffbolt-ai").join("README.md"),
        ),
        ("guffbolt/README.md", crate_root.join("README.md")),
        ("guffbolt/GUIDE.md", crate_root.join("GUIDE.md")),
    ]
}

/// A block marked `ignore` or `no_run` is never checked, so its code can go
/// stale while the suite passes.
#[test]
fn every_rust_block_of_the_documents_is_run() {
    for (label, path) in doc_files() {
        let body = std::fs::read_to_string(&path).expect("crate document is readable");
        assert!(body.contains("```rust\n"), "{label} shows code");
        assert!(!has_ignored_rust_fence(&body), "{label}");
    }
    assert!(has_ignored_rust_fence("```rust,no_run\n"));
}
