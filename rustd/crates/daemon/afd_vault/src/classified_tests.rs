use af_secrets::Shape;

use crate::classified::{Classified, WIRE_KIND_UNPLACEABLE};

#[test]
fn should_classify_each_spelling_with_the_fields_its_kind_carries() {
    assert_eq!(
        Classified::classify(
            Some("provider_key"),
            "a-key",
            Some("anthropic".to_owned()),
            None,
            None,
            None,
        ),
        Classified::ProviderKey {
            provider: "anthropic".into(),
        }
    );
    assert_eq!(
        Classified::classify(
            Some("custom_endpoint"),
            "gw",
            Some("openai-compatible".to_owned()),
            Some("https://gw.example.com/v1".to_owned()),
            None,
            None,
        ),
        Classified::CustomEndpoint {
            provider: "openai-compatible".into(),
            base_url: Some("https://gw.example.com/v1".into()),
        }
    );
    assert_eq!(
        Classified::classify(
            Some("custom_secret"),
            "stripe",
            None,
            None,
            Some("api.stripe.com".to_owned()),
            Some("token"),
        ),
        Classified::CustomSecret {
            host: Some("api.stripe.com".into()),
            shape: Some(Shape::Token),
        }
    );
    assert_eq!(
        Classified::classify(Some("platform_key"), "mail-smtp", None, None, None, None),
        Classified::PlatformKey
    );
    assert_eq!(
        Classified::classify(Some("webhook_secret"), "hook", None, None, None, None),
        Classified::WebhookSecret
    );
    assert_eq!(
        Classified::classify(Some("connection"), "github", None, None, None, None),
        Classified::Connection
    );
    assert_eq!(
        Classified::classify(
            Some("encryption_key"),
            "encryption-checkpoint",
            None,
            None,
            None,
            None,
        ),
        Classified::EncryptionKey
    );
}

#[test]
fn should_fail_closed_into_unplaceable_never_custom_secret() {
    let _capture = af_core::test_util::trace::Capture::install();
    for stored in [
        None,
        Some("a-kind-no-build-spells"),
        Some("provider_key_v2"),
        // An organization token must never surface as a selectable workspace
        // secret, even if the row has a plausible provider, host and shape.
        Some("mcp_token"),
        Some(""),
        Some("PROVIDER_KEY"),
    ] {
        let classified = Classified::classify(
            stored,
            "foreign",
            Some("anthropic".to_owned()),
            Some("https://kept.example.com".to_owned()),
            Some("api.example.com".to_owned()),
            Some("token"),
        );
        assert_eq!(classified, Classified::Unplaceable, "stored {stored:?}");
        assert_eq!(classified.kind(), None);
        assert_eq!(classified.wire_kind(), WIRE_KIND_UNPLACEABLE);
        assert_eq!(classified.provider(), None);
        assert_eq!(classified.base_url(), None);
        assert_eq!(classified.host(), None);
        assert_eq!(classified.shape(), None);
    }
}

#[test]
fn should_fail_closed_when_provider_kind_is_missing_its_provider() {
    let _capture = af_core::test_util::trace::Capture::install();
    assert_eq!(
        Classified::classify(Some("provider_key"), "half", None, None, None, None),
        Classified::Unplaceable
    );
    assert_eq!(
        Classified::classify(
            Some("custom_endpoint"),
            "half",
            None,
            Some("https://orphaned.example.com".to_owned()),
            None,
            None,
        ),
        Classified::Unplaceable
    );
}

#[test]
fn should_omit_unknown_shape_without_failing_the_list() {
    let _capture = af_core::test_util::trace::Capture::install();
    let classified = Classified::classify(
        Some("custom_secret"),
        "stripe",
        None,
        None,
        Some("api.stripe.com".to_owned()),
        Some("mtls"),
    );
    assert_eq!(
        classified,
        Classified::CustomSecret {
            host: Some("api.stripe.com".into()),
            shape: None,
        }
    );
}

#[test]
fn should_not_carry_base_url_or_host_on_non_matching_kinds() {
    let classified = Classified::classify(
        Some("provider_key"),
        "a-key",
        Some("anthropic".to_owned()),
        Some("https://stray.example.com".to_owned()),
        Some("stray.example.com".to_owned()),
        Some("token"),
    );
    assert_eq!(classified.base_url(), None);
    assert_eq!(classified.host(), None);
    assert_eq!(classified.shape(), None);
    assert_eq!(classified.provider(), Some("anthropic"));
}
