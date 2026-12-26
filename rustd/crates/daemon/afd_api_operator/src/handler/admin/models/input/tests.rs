#![expect(
    clippy::expect_used,
    reason = "test fixtures must fail loudly when malformed"
)]

use super::*;

/// The instant every fixture's evidence was verified at.
const VERIFIED: &str = "2026-10-18T00:00:00Z";

/// A complete create body: evidence and one open-ended base tier.
fn valid() -> serde_json::Value {
    serde_json::json!({
        (FIELD_PROVIDER): "anthropic",
        (FIELD_MODEL_ID): "claude-opus-5",
        "metadata": {
            "display_name": "Opus 5",
            "context_cap_tokens": 200_000,
            "context_source_url": "https://example.test/models",
            "context_verified_at": VERIFIED,
            "advanced": false
        },
        "prices": [price(0, "2026-10-01T00:00:00Z", None)]
    })
}

fn price(tier: i64, from: &str, until: Option<&str>) -> serde_json::Value {
    serde_json::json!({
        "effective_from": from,
        "effective_until": until,
        "prompt_tokens_above": tier,
        "input_nanos_per_mtok": "5",
        "cached_input_nanos_per_mtok": "1",
        "cache_write_nanos_per_mtok": null,
        "cache_write_5m_nanos_per_mtok": "6",
        "cache_write_1h_nanos_per_mtok": null,
        "output_nanos_per_mtok": "25",
        "source_url": "https://example.test/pricing",
        "verified_at": VERIFIED,
        "conditions": ""
    })
}

fn create(body: &serde_json::Value) -> Result<(), &'static str> {
    create_request(body.to_string().as_bytes()).map(|_valid| ())
}

fn patch(body: &serde_json::Value) -> Result<(), &'static str> {
    let mut patch = body.clone();
    // A body that is not an object goes through unchanged and is refused.
    if let Some(object) = patch.as_object_mut() {
        object.remove(FIELD_PROVIDER);
        object.remove(FIELD_MODEL_ID);
    }
    patch_request(patch.to_string().as_bytes()).map(|_valid| ())
}

fn with(mut body: serde_json::Value, pointer: &str, value: serde_json::Value) -> serde_json::Value {
    *body.pointer_mut(pointer).expect("fixture field") = value;
    body
}

#[test]
fn create_validation_pins_every_bound() {
    assert_eq!(create(&valid()), Ok(()));
    assert_eq!(
        create_request(b"").map(|_valid| ()),
        Err(DETAIL_BODY_REQUIRED)
    );
    assert_eq!(
        create_request(b"[]").map(|_valid| ()),
        Err(DETAIL_MALFORMED_JSON)
    );
    for (pointer, value, expected) in [
        ("/provider", serde_json::json!(""), DETAIL_PROVIDER_LEN),
        (
            "/metadata/context_cap_tokens",
            serde_json::json!(0),
            DETAIL_CAP_POSITIVE,
        ),
        (
            "/metadata/display_name",
            serde_json::json!(""),
            DETAIL_DISPLAY_NAME_LEN,
        ),
        (
            "/metadata/context_source_url",
            serde_json::json!(""),
            DETAIL_CONTEXT_SOURCE_LEN,
        ),
        (
            "/prices/0/input_nanos_per_mtok",
            serde_json::json!("-1"),
            DETAIL_RATES,
        ),
        (
            "/prices/0/cache_write_1h_nanos_per_mtok",
            serde_json::json!("-1"),
            DETAIL_RATES,
        ),
        (
            "/prices/0/output_nanos_per_mtok",
            serde_json::json!("9223372036854775808"),
            DETAIL_RATES,
        ),
        (
            "/prices/0/output_nanos_per_mtok",
            serde_json::json!(25),
            DETAIL_MALFORMED_JSON,
        ),
        (
            "/prices/0/prompt_tokens_above",
            serde_json::json!(-1),
            DETAIL_PRICE_TIER,
        ),
        (
            "/prices/0/source_url",
            serde_json::json!(""),
            DETAIL_PRICE_SOURCE_LEN,
        ),
        ("/prices", serde_json::json!([]), DETAIL_PRICES),
    ] {
        let body = with(valid(), pointer, value);
        assert_eq!(create(&body), Err(expected), "{pointer}");
        if pointer == "/prices" {
            assert_eq!(
                patch(&body),
                Ok(()),
                "saved settings determine the coding schedule requirement"
            );
        } else if !pointer.starts_with("/provider") {
            assert_eq!(patch(&body), Err(expected), "{pointer} on a patch");
        }
    }
}

// Value: protects=two quotes for one tier can never both apply at one instant;
// fails_when=an overlapping or reversed range, or a schedule with no base tier,
// reaches the store; why_new=dated prices; seam=none; no_claim=storage.
#[test]
fn a_schedule_with_overlapping_reversed_or_no_base_ranges_is_refused() {
    for prices in [
        vec![
            price(0, "2026-10-01T00:00:00Z", None),
            price(0, "2026-11-01T00:00:00Z", None),
        ],
        vec![
            price(0, "2026-10-01T00:00:00Z", Some("2026-12-01T00:00:00Z")),
            price(0, "2026-11-01T00:00:00Z", None),
        ],
        vec![price(
            0,
            "2026-10-01T00:00:00Z",
            Some("2026-09-01T00:00:00Z"),
        )],
        vec![price(200_000, "2026-10-01T00:00:00Z", None)],
    ] {
        let body = with(valid(), "/prices", serde_json::Value::Array(prices));
        assert_eq!(create(&body), Err(DETAIL_PRICES));
        assert_eq!(patch(&body), Err(DETAIL_PRICES));
    }
    let successive = with(
        valid(),
        "/prices",
        serde_json::json!([
            price(0, "2026-10-01T00:00:00Z", Some("2026-11-01T00:00:00Z")),
            price(0, "2026-11-01T00:00:00Z", None),
            price(200_000, "2026-10-01T00:00:00Z", None),
        ]),
    );
    assert_eq!(create(&successive), Ok(()));
}

#[test]
fn inference_validation_names_the_field_in_create_and_patch() {
    for (field, invalid, expected) in [
        ("base_url", serde_json::json!(""), DETAIL_INFERENCE_URL),
        ("dialect", serde_json::json!(""), DETAIL_INFERENCE_DIALECT),
        (
            "max_output_tokens",
            serde_json::json!(0),
            DETAIL_INFERENCE_OUTPUT,
        ),
        (
            "max_input_tokens",
            serde_json::json!(0),
            DETAIL_INFERENCE_INPUT,
        ),
    ] {
        let mut inference = serde_json::json!({"api":"chat","base_url":"https://models.example/v1","max_output_tokens":4096});
        inference
            .as_object_mut()
            .expect("inference object")
            .insert(field.into(), invalid);
        let mut body = valid();
        body.as_object_mut()
            .expect("body object")
            .insert("inference".into(), inference);
        assert_eq!(create(&body), Err(expected));
        assert_eq!(patch(&body), Err(expected));
    }
}

#[test]
fn a_models_longest_prompt_is_kept() {
    let inference = serde_json::json!({"api":"responses","base_url":"https://models.example/v1",
        "max_output_tokens":128_000,"max_input_tokens":922_000});
    let body = body_with_inputs(&serde_json::json!(["text"]));
    let body = with(body, "/inference", inference).to_string();
    let taken = create_request(body.as_bytes()).expect("a complete body");
    let inference = taken.inference.as_ref().expect("a connection");
    assert_eq!(inference.max_input_tokens, Some(922_000));
}

fn body_with_inputs(inputs: &serde_json::Value) -> serde_json::Value {
    let mut body = valid();
    let inf = serde_json::json!({"api":"chat","base_url":"https://models.example/v1","max_output_tokens":4096,"inputs":inputs});
    body.as_object_mut()
        .expect("body")
        .insert("inference".into(), inf);
    body
}

#[test]
fn inputs_refuse_an_unknown_kind_a_repeat_and_a_list_without_text() {
    for accepted in [
        serde_json::json!(["text"]),
        serde_json::json!(["text", "image", "pdf", "audio", "video"]),
    ] {
        let body = body_with_inputs(&accepted);
        assert_eq!(create(&body), Ok(()));
        assert_eq!(patch(&body), Ok(()));
    }
    for (inputs, expected) in [
        (
            serde_json::json!(["text", "hologram"]),
            DETAIL_INFERENCE_INPUTS_UNKNOWN,
        ),
        (
            serde_json::json!(["text", "text"]),
            DETAIL_INFERENCE_INPUTS_DUPLICATE,
        ),
        (serde_json::json!(["image"]), DETAIL_INFERENCE_INPUTS_TEXT),
        (serde_json::json!([]), DETAIL_INFERENCE_INPUTS_TEXT),
    ] {
        let body = body_with_inputs(&inputs);
        let err = create(&body).expect_err("invalid inputs refuse create");
        assert_eq!(err, expected);
        assert_eq!(
            patch(&body).expect_err("invalid inputs refuse patch"),
            expected
        );
        assert!(!err.contains("hologram"), "caller text leaked: {err}");
    }
    assert_ne!(
        DETAIL_INFERENCE_INPUTS_UNKNOWN,
        DETAIL_INFERENCE_INPUTS_DUPLICATE
    );
    assert_ne!(
        DETAIL_INFERENCE_INPUTS_DUPLICATE,
        DETAIL_INFERENCE_INPUTS_TEXT
    );
    assert_ne!(
        DETAIL_INFERENCE_INPUTS_UNKNOWN,
        DETAIL_INFERENCE_INPUTS_TEXT
    );
}

#[test]
fn patch_requires_a_bounded_body() {
    assert_eq!(
        patch_request(b"").map(|_valid| ()),
        Err(DETAIL_BODY_REQUIRED)
    );
    assert_eq!(
        patch_request(b"[]").map(|_valid| ()),
        Err(DETAIL_MALFORMED_JSON)
    );
    assert_eq!(patch(&valid()), Ok(()));
}

fn reviewed_decision() -> serde_json::Value {
    let mut body = valid();
    let decision = serde_json::json!({
        "enabled":true, "prices":body.get("prices").expect("model prices"),
        "profile":{
            "revision":"reviewed-1", "api":"typesafe",
            "endpoint":"https://api.typesafe.ai/v1/systemone",
            "capabilities":{"noul":true,"choice":true,"score":true},
            "input_max_bytes":24576,
            "goal":{
                "questions_revision":"dt-goal-v1", "statement_min_bps":9500,
                "continue_action":{"probability_bps":8000,"confidence_bps":7000},
                "wait":{"probability_bps":8500,"confidence_bps":7500}
            }
        }
    });
    body.as_object_mut()
        .expect("model object")
        .insert("decision".into(), decision);
    body
}

#[test]
fn decision_configuration_bounds_name_the_decision_without_echoing_inputs() {
    let body = reviewed_decision();
    assert_eq!(create(&body), Ok(()));
    assert_eq!(patch(&body), Ok(()));
    let decision_only = with(body.clone(), "/prices", serde_json::json!([]));
    assert_eq!(create(&decision_only), Ok(()));
    assert_eq!(patch(&decision_only), Ok(()));
    for (pointer, invalid) in [
        (
            "/decision/profile/endpoint",
            serde_json::json!("private\u{0}value"),
        ),
        (
            "/decision/profile/goal/wait/probability_bps",
            serde_json::json!(10001),
        ),
        ("/decision/prices", serde_json::json!([])),
    ] {
        let broken = with(body.clone(), pointer, invalid);
        assert_eq!(create(&broken), Err(DETAIL_DECISION), "{pointer}");
        assert_eq!(patch(&broken), Err(DETAIL_DECISION), "{pointer}");
    }
}

/// Postgres refuses NUL inside `text`: every string an operator types is
/// refused here, before the store would answer it as a 500.
#[test]
fn a_nul_in_any_text_field_is_refused_before_the_store() {
    for pointer in [
        "/provider",
        "/model_id",
        "/metadata/display_name",
        "/metadata/context_source_url",
        "/prices/0/source_url",
        "/prices/0/conditions",
    ] {
        let body = with(valid(), pointer, serde_json::json!("a\u{0}b"));
        assert!(create(&body).is_err(), "{pointer} reached the store");
        if pointer.starts_with("/metadata") || pointer.starts_with("/prices") {
            assert!(
                patch(&body).is_err(),
                "{pointer} reached the store on patch"
            );
        }
    }
}
