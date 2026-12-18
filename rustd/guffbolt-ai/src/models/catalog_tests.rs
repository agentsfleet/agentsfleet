//! Catalogue parse error tests: unreadable JSON and rejected legacy `images` keys.

use std::error::Error as _;

use super::super::{Catalog, Models, Provider};

fn chat_provider(
    id: &'static str,
    url: &'static str,
    env: &'static str,
    cat: &'static Catalog,
) -> Provider {
    Provider::new(id, crate::wire::Api::Chat, None, url, (env, true), cat)
}

// Value: a catalogue that is not the rows it should hold names its
// provider rather than serving none.
#[test]
fn an_unreadable_catalogue_names_its_provider() {
    static BROKEN: Catalog = Catalog::new("[{\"id\": 1}]");
    let provider = chat_provider(
        "broken",
        "https://broken.example/v1",
        "BROKEN_API_KEY",
        &BROKEN,
    );
    let expected = "the model catalogue of provider broken cannot be read";
    assert_eq!(provider.specs().unwrap_err().to_string(), expected);
    assert_eq!(
        Models::new()
            .with(provider)
            .get("broken", "any")
            .unwrap_err()
            .to_string(),
        expected
    );
}

#[test]
fn a_catalogue_row_with_the_images_key_fails_to_parse() {
    static LEGACY: Catalog = Catalog::new(
        r#"[{"id":"legacy-vision","context_tokens":128000,"max_output_tokens":8192,"images":true}]"#,
    );
    let provider = chat_provider(
        "legacy",
        "https://legacy.example/v1",
        "LEGACY_API_KEY",
        &LEGACY,
    );
    let err = provider.specs().unwrap_err();
    assert_eq!(
        err.to_string(),
        "the model catalogue of provider legacy cannot be read"
    );
    let cause = err.source().unwrap().to_string();
    assert!(
        cause.contains("unknown field `images`") && cause.contains("line 1"),
        "{cause}"
    );
}
