//! The compiled-in rows: they parse, or name their provider when they do not,
//! and they say what the wire library's own catalogue says.

use std::collections::BTreeMap;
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

/// Rows whose output limit differs from the one rig lists: the provider states
/// this one, or for Mistral, which states none, `OpenRouter` lists it.
const CORRECTED: [(&str, u32); 4] = [
    ("google/gemini-4-argon", 65_536),
    ("meta/muse-ember", 524_288),
    ("mistral-small-2603", 209_715),
    ("mistral-small-latest", 209_715),
];

// Value: a model's window and output limit bound every turn sent to it, so the
// rows copied from the wire library's catalogue say what it says now, but for
// the ones corrected here.
#[test]
fn rows_taken_from_rigs_catalogue_match_the_rig_this_crate_pins() {
    let own = ["gemini", "fireworks", "blazeinfer"];
    for provider in &Models::builtin().providers {
        if own.contains(&provider.id()) {
            continue;
        }
        let listed: BTreeMap<_, _> = rig_core::catalog::Catalog::builtin()
            .iter()
            .filter(|model| model.provider.vendor() == provider.id())
            .filter(|model| model.tools && !model.deprecated)
            .filter_map(|model| {
                let stated = CORRECTED.iter().find(|(id, _)| *id == model.id);
                let output = stated.map_or(model.max_output_tokens?, |(_, output)| *output);
                Some((model.id.clone(), (model.context_window?, output)))
            })
            .collect();
        let rows = provider.specs().unwrap();
        let kept = rows
            .into_iter()
            .map(|row| (row.id, (row.context_tokens, row.max_output_tokens)));
        assert_eq!(
            kept.collect::<BTreeMap<_, _>>(),
            listed,
            "{}",
            provider.id()
        );
    }
}
