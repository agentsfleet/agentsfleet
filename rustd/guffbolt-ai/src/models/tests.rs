//! A collection finds a provider by id and a model by its catalogue row,
//! reads the provider's key from its variable, and refuses what it cannot
//! find before anything is sent.

#![expect(clippy::unwrap_used, reason = "fixture preconditions must fail loudly")]

use std::collections::HashSet;

use super::{Models, Provider, Spec};
#[cfg(feature = "minimax")]
use crate::Model as _;
#[cfg(any(feature = "minimax", feature = "gemini", feature = "fireworks"))]
use crate::providers;
use crate::{Inputs, Kind};

#[cfg(feature = "minimax")]
const FLASH: &str = "MiniMax-M3.1-Flash";

// Value: every compiled-in row is one a route can be built from, and a
// provider never names one model twice.
#[test]
fn every_catalogue_row_parses_and_fits() {
    let models = Models::builtin();
    for provider in &models.providers {
        let rows = provider.specs().unwrap();
        let mut ids = HashSet::new();
        for row in &rows {
            assert!(
                row.max_output_tokens <= row.context_tokens,
                "{} {}",
                provider.id(),
                row.id
            );
            assert!(row.max_output_tokens > 0, "{} {}", provider.id(), row.id);
            assert!(ids.insert(row.id.as_str()), "{} {}", provider.id(), row.id);
        }
    }
}

// Value: the Gemini list is what its wire serves: Neon resolves, a
// computer-use or live model does not, and every Gemini 4 row states Google's
// 65,536-token output limit rather than its context window.
#[cfg(feature = "gemini")]
#[test]
fn the_gemini_list_serves_neon_and_caps_gemini_4_output() {
    let rows = providers::gemini().specs().unwrap();
    let named = |id: &str| rows.iter().any(|row| row.id == id);

    assert!(named("gemini-4-neon"));
    for gone in [
        "gemini-2.5-computer-use-preview-10-2025",
        "gemini-3.1-flash-live-preview",
    ] {
        assert!(!named(gone), "{gone}");
    }
    for row in rows.iter().filter(|row| row.id.starts_with("gemini-4")) {
        assert_eq!(row.max_output_tokens, 65_536, "{}", row.id);
    }
}

// Value: the error names the variable to set and carries nothing else.
#[cfg(feature = "minimax")]
#[test]
fn connect_without_the_key_names_its_variable() {
    let models = Models::new().with(providers::minimax());

    for unset in [None, Some(String::new())] {
        let refused = models
            .connect_reading("minimax", FLASH, |_| unset.clone())
            .unwrap_err();

        assert_eq!(
            refused.to_string(),
            "the provider's key is missing: set MINIMAX_API_KEY"
        );
        assert!(refused.is_invalid_request());
    }
}

// Value: a model the catalogue lacks is refused by name, whatever the
// environment's key, before any request.
#[cfg(feature = "minimax")]
#[test]
fn an_unknown_model_id_is_refused_with_its_provider() {
    let models = Models::new().with(providers::minimax());

    let refused = models.connect("minimax", "no-such-model").unwrap_err();

    assert_eq!(
        refused.to_string(),
        "provider minimax has no model no-such-model"
    );
    assert!(refused.is_invalid_request());
}

// Value: a provider whose feature is off, or that was never added, is named
// in the refusal.
#[cfg(feature = "minimax")]
#[test]
fn an_unregistered_provider_is_refused() {
    let refused = Models::new().connect("minimax", FLASH).unwrap_err();

    assert_eq!(refused.to_string(), "provider minimax is not registered");
    assert!(refused.is_invalid_request());
    let missing = Models::new().get("minimax", FLASH).unwrap_err();
    assert_eq!(missing.to_string(), "provider minimax is not registered");
}

// Value: a model claims inputs only when its row reads them and its wire carries them.
#[cfg(feature = "minimax")]
#[test]
fn inputs_follow_the_row_and_the_wire() {
    let models = Models::new().with(providers::minimax());
    let messages = models.connect_with_key("minimax", FLASH, "k").unwrap();
    let route = crate::wire::Route::new(
        crate::wire::Api::Chat,
        "https://chat.example/v1",
        None,
        1,
        2,
    )
    .unwrap();
    let chat = crate::wire::Connected::new(
        route,
        FLASH,
        "k",
        crate::wire::transport::Reqwest::new().unwrap(),
    );
    let text_only = Models::new()
        .with(providers::minimax().with_spec(Spec {
            inputs: Inputs::TEXT,
            ..models.get("minimax", FLASH).unwrap()
        }))
        .connect_with_key("minimax", FLASH, "k")
        .unwrap();
    assert!(messages.inputs().contains(Kind::Image));
    assert!(chat.inputs().contains(Kind::Image));
    assert_eq!(text_only.inputs(), Inputs::TEXT);
}

// Value: a connected model is bounded by its row's numbers, on the
// provider's wire and base URL.
#[cfg(feature = "minimax")]
#[test]
fn a_connected_model_takes_its_row_and_its_provider() {
    let models = Models::new().with(providers::minimax());

    let model = models.connect_with_key("minimax", FLASH, "k").unwrap();

    let route = model.route();
    assert_eq!(route.api(), crate::wire::Api::Messages);
    assert_eq!(route.base_url(), "https://api.minimax.io/anthropic");
    assert_eq!(route.context_tokens(), 1_000_000);
    assert_eq!(route.max_output_tokens(), 524_288);
    assert_eq!(providers::minimax().key_variable(), "MINIMAX_API_KEY");
}

// Value: a provider added again replaces the first, so a base URL set later
// is the one requests go to.
#[cfg(feature = "minimax")]
#[test]
fn a_provider_added_twice_is_the_later_one() {
    let proxied = providers::minimax().with_base_url("https://proxy.example/anthropic");
    assert_eq!(
        providers::minimax().base_url(),
        "https://api.minimax.io/anthropic"
    );
    assert_eq!(proxied.base_url(), "https://proxy.example/anthropic");
    let models = Models::new().with(providers::minimax()).with(proxied);

    let model = models.connect_with_key("minimax", FLASH, "k").unwrap();

    assert_eq!(model.route().base_url(), "https://proxy.example/anthropic");
    assert_eq!(models.providers.len(), 1);
}

// Value: a row added for a model the catalogue lacks, or in place of one it
// holds, is the row a connect reads; one past its window is refused.
#[cfg(feature = "minimax")]
#[test]
fn an_added_row_is_served_and_still_checked() {
    let added = Spec {
        id: "MiniMax-Next".into(),
        context_tokens: 4096,
        max_output_tokens: 1024,
        inputs: Inputs::TEXT,
    };
    let oversized = Spec {
        id: FLASH.into(),
        context_tokens: 10,
        max_output_tokens: 20,
        inputs: Inputs::TEXT_AND_IMAGE,
    };
    let models = Models::new().with(
        providers::minimax()
            .with_spec(added.clone())
            .with_spec(added.clone())
            .with_spec(oversized.clone()),
    );

    assert_eq!(models.get("minimax", "MiniMax-Next").unwrap(), added);
    assert_eq!(models.get("minimax", FLASH).unwrap(), oversized);
    let refused = models.connect_with_key("minimax", FLASH, "k").unwrap_err();
    assert!(refused.is_invalid_request(), "{refused:?}");
}

// Value: a catalogue that is not the rows it should hold names its
// provider rather than serving none.
#[test]
fn an_unreadable_catalogue_names_its_provider() {
    static BROKEN: super::Catalog = super::Catalog::new("[{\"id\": 1}]");
    let provider = Provider::new(
        "broken",
        crate::wire::Api::Chat,
        None,
        "https://broken.example/v1",
        ("BROKEN_API_KEY", true),
        &BROKEN,
    );

    let listing = provider.specs().unwrap_err();
    assert_eq!(
        listing.to_string(),
        "the model catalogue of provider broken cannot be read"
    );

    let refused = Models::new()
        .with(provider)
        .get("broken", "any")
        .unwrap_err();

    assert_eq!(
        refused.to_string(),
        "the model catalogue of provider broken cannot be read"
    );
}

#[cfg(feature = "blazeinfer")]
#[test]
fn blazeinfer_is_a_builtin_chat_provider_with_the_deployment_key_variable() {
    let models = Models::builtin();
    let provider = models.provider("blazeinfer").unwrap();
    assert_eq!(provider.base_url(), "https://blaze.e2enetworks.net/v1");
    assert_eq!(provider.key_variable(), "BLAZE_API_KEY");
    assert_eq!(provider.specs().unwrap(), Vec::<Spec>::new());
}

#[test]
fn a_custom_provider_reads_its_own_key_variable() {
    let provider =
        Provider::openai_compatible("example", "https://example.com/v1", "CUSTOM_API_KEY")
            .with_spec(Spec {
                id: "local-model".into(),
                context_tokens: 1000,
                max_output_tokens: 100,
                inputs: Inputs::TEXT,
            });
    let models = Models::new().with(provider);
    let model = models
        .connect_reading("example", "local-model", |name| {
            assert_eq!(name, "CUSTOM_API_KEY");
            Some("fixture-key".into())
        })
        .unwrap();
    assert_eq!(model.route().api(), crate::wire::Api::Chat);
    assert_eq!(model.route().base_url(), "https://example.com/v1");
}

#[cfg(feature = "fireworks")]
#[test]
fn fireworks_serves_open_weight_models_without_added_rows() {
    let rows = providers::fireworks().specs().unwrap();
    let models = Models::builtin();
    for row in rows {
        let model = models
            .connect_with_key("fireworks", &row.id, "fixture-key")
            .unwrap();
        assert_eq!(model.route().api(), crate::wire::Api::Chat);
        assert_eq!(model.route().context_tokens(), row.context_tokens);
    }
    let kimi = models
        .get("fireworks", "accounts/fireworks/models/kimi-k3")
        .unwrap();
    assert_eq!(kimi.context_tokens, 1_048_576);
}

// Value: a local server's key is optional: unset, the model still connects,
// read through the process environment.
#[cfg(feature = "ollama")]
#[test]
fn an_optional_key_unset_still_connects() {
    let models = Models::new().with(providers::ollama());
    let id = providers::ollama().specs().unwrap().remove(0).id;

    let unkeyed = models.connect_reading("ollama", &id, |_| None).unwrap();
    let read = models.connect("ollama", &id).unwrap();

    assert_eq!(unkeyed.route().base_url(), "http://localhost:11434");
    assert_eq!(read.route().base_url(), "http://localhost:11434");
}

#[test]
fn a_transport_build_error_retains_the_clients_cause() {
    use std::error::Error as _;

    let error = reqwest::ClientBuilder::new()
        .user_agent("not a valid\nheader")
        .build()
        .map_err(crate::Error::client)
        .unwrap_err();

    assert_eq!(error.to_string(), "the default transport cannot be built");
    assert!(
        error
            .source()
            .and_then(|source| source.downcast_ref::<reqwest::Error>())
            .is_some_and(reqwest::Error::is_builder)
    );
}

#[cfg(feature = "minimax")]
#[test]
fn catalogue_listing_replaces_the_built_in_row_without_duplicates() {
    let original = providers::minimax();
    let row = original.spec(FLASH).unwrap();
    let replacement = Spec {
        max_output_tokens: 10,
        ..row
    };
    let custom = original.clone().with_spec(replacement.clone());

    let listed: Vec<_> = custom
        .specs()
        .unwrap()
        .into_iter()
        .filter(|spec| spec.id == FLASH)
        .collect();
    assert_eq!(listed, [replacement]);
    assert_ne!(original.spec(FLASH).unwrap().max_output_tokens, 10);
}

#[test]
fn a_catalogue_row_with_the_images_key_fails_to_parse() {
    use std::error::Error as _;
    static LEGACY: super::Catalog = super::Catalog::new(
        r#"[{"id":"legacy-vision","context_tokens":128000,"max_output_tokens":8192,"images":true}]"#,
    );
    let provider = Provider::new(
        "legacy",
        crate::wire::Api::Chat,
        None,
        "https://legacy.example/v1",
        ("LEGACY_API_KEY", true),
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
