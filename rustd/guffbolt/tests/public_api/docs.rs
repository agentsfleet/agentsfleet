//! Crate documentation checks: none of the three documents names a removed
//! symbol or marks a Rust doctest block `ignore`.

use std::path::PathBuf;

/// Retired symbols that must not appear in `guffbolt-ai/README.md`,
/// `guffbolt/README.md`, or `guffbolt/GUIDE.md`. Constructed with `concat!` so
/// this negative-check test does not trigger whole-repo retirement greps.
const REMOVED_TOKENS: &[&str] = &[
    concat!("accepts_", "images"),
    concat!("User", "Images"),
    concat!("strip_user_", "images"),
    concat!("carries_", "images"),
    concat!("Image", "Kind"),
    concat!("user_with_", "images"),
    concat!("with_", "image"),
    concat!("with_", "images"),
    concat!("transport::", "Send"),
    concat!("EventWait", "Source"),
    concat!("SessionsEvent", "Source"),
    concat!("Media", "Reader"),
    concat!("tools::", "propose"),
    concat!("guffbolt::", "input"),
];

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn contains_token(haystack: &str, token: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut offset = 0;
    while let Some(pos) = haystack.get(offset..).and_then(|slice| slice.find(token)) {
        let start = offset + pos;
        let end = start + token.len();
        let before_ok = start == 0 || bytes.get(start - 1).is_none_or(|b| !is_word_byte(*b));
        let after_ok = bytes.get(end).is_none_or(|b| !is_word_byte(*b));
        if before_ok && after_ok {
            return true;
        }
        offset = start + 1;
    }
    false
}

fn removed_tokens_in(text: &str) -> Vec<&'static str> {
    REMOVED_TOKENS
        .iter()
        .copied()
        .filter(|token| contains_token(text, token))
        .collect()
}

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

// Dimension 4.2 — the three crate documents name no removed symbol and hold no
// ignored doctest fence, while the same check catches a poisoned copy.
#[test]
fn the_documents_name_nothing_that_was_removed() {
    let mut first_body = String::new();
    for (label, path) in doc_files() {
        let body = std::fs::read_to_string(&path).expect("crate document is readable");
        assert!(!body.is_empty(), "{label} must not be empty");
        assert!(
            !has_ignored_rust_fence(&body),
            "{label} must not mark any Rust doctest fence ignore or no_run"
        );
        let found = removed_tokens_in(&body);
        assert!(
            found.is_empty(),
            "{label} still names removed symbols: {found:?}"
        );
        if first_body.is_empty() {
            first_body = body;
        }
    }

    // False-pass check: inserting every removed token into a copy must fail.
    for token in REMOVED_TOKENS {
        let poisoned = format!("{first_body}\nUse `{token}` here.\n");
        let found = removed_tokens_in(&poisoned);
        assert!(
            found.contains(token),
            "poisoned copy carrying {token} was not caught: {found:?}"
        );
    }
}
