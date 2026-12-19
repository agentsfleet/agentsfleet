//! The workspace secret surface's payloads: create, list, replace.
//!
//! There is no response shape carrying a stored value, and no request shape
//! asking for one. A secret is write-only by design — `SecretSummary` in
//! `public/openapi/` documents the descriptors and nothing else.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

/// Stores one secret under a name you choose.
///
/// Every write states its `kind` explicitly (`custom_secret`, `provider_key`,
/// `custom_endpoint`, `platform_key`, or `webhook_secret`).
// Unknown fields are refused via `deny_unknown_fields`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreSecretRequest<'a> {
    /// Secret name: 1 to 64 lowercase letters, digits, or `-`.
    #[serde(borrow)]
    pub name: Cow<'a, str>,
    /// Secret kind (`custom_secret`, `provider_key`, `custom_endpoint`,
    /// `platform_key`, or `webhook_secret`).
    #[serde(borrow)]
    pub kind: Cow<'a, str>,
    /// The JSON object to seal (at most 4 KiB canonical).
    #[cfg_attr(feature = "openapi", schema(value_type = Object, write_only = true))]
    #[serde(borrow)]
    pub data: &'a RawValue,
    /// Optional existing `custom_secret` holding the same canonical host to
    /// delete and replace atomically in one transaction.
    #[serde(default, borrow)]
    pub replaces: Option<Cow<'a, str>>,
}

/// `PUT /v1/workspaces/{workspace_id}/secrets/{name}` — replace the body.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplaceSecretRequest<'a> {
    /// Complete replacement JSON object. Fields omitted from this object are removed from the
    /// secret. The secret keeps its stored `kind`.
    #[cfg_attr(feature = "openapi", schema(value_type = Object, write_only = true))]
    #[serde(borrow)]
    pub data: &'a RawValue,
}

/// What a create and a replace both answer with.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoredSecretResponse<'a> {
    /// The name the secret is stored under.
    pub name: Cow<'a, str>,
}

/// One credential as the list shows it.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SecretSummary<'a> {
    /// The name the secret is stored under.
    pub name: Cow<'a, str>,
    /// When it was first stored.
    #[serde(with = "af_wire::instant")]
    pub created_at: jiff::Timestamp,
    /// The server's stored kind (`custom_secret`, `provider_key`,
    /// `custom_endpoint`, `platform_key`, `webhook_secret`, `connection`,
    /// `encryption_key`, or `unplaceable`).
    pub kind: &'static str,
    /// The provider label, for `provider_key` and `custom_endpoint`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<Cow<'a, str>>,
    /// The custom endpoint URL, where one may be displayed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<Cow<'a, str>>,
    /// The canonical host this `custom_secret` signs in to, when host-bound.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub host: Option<Cow<'a, str>>,
    /// The sign-in shape (`token`, `basic`, `headers`), present only on `custom_secret` rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub shape: Option<&'static str>,
    /// Fleets in this workspace holding an approved grant for this secret.
    /// Present only when the caller may read fleets; an empty list means no
    /// fleet uses it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    pub available_to: Option<Vec<SecretFleet<'a>>>,
}

/// One fleet a secret is available to.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SecretFleet<'a> {
    /// The fleet's identifier.
    pub id: Cow<'a, str>,
    /// Its current name.
    pub name: Cow<'a, str>,
}

/// `GET /v1/workspaces/{workspace_id}/secrets` — every secret the workspace holds.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SecretsResponse<'a> {
    /// The rows, by name.
    pub secrets: Vec<SecretSummary<'a>>,
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
    )]

    use super::{
        SecretFleet, SecretSummary, SecretsResponse, StoreSecretRequest, StoredSecretResponse,
    };
    use std::borrow::Cow;

    #[test]
    fn a_create_and_a_replace_answer_with_the_name_and_nothing_else() {
        let body = serde_json::to_string(&StoredSecretResponse {
            name: Cow::Borrowed("anthropic-prod"),
        })
        .expect("the response serializes");

        assert_eq!(body, r#"{"name":"anthropic-prod"}"#);
    }

    #[test]
    fn a_workspace_holding_nothing_answers_an_empty_array() {
        let body = serde_json::to_string(&SecretsResponse { secrets: vec![] })
            .expect("the response serializes");

        assert_eq!(body, r#"{"secrets":[]}"#);
    }

    #[test]
    fn a_custom_secret_carries_its_sign_in_descriptors_and_omits_absent_ones() {
        let body = serde_json::to_string(&SecretsResponse {
            secrets: vec![SecretSummary {
                name: Cow::Borrowed("stripe"),
                created_at: jiff::Timestamp::constant(1_777_507_200, 0),
                kind: "custom_secret",
                provider: None,
                base_url: None,
                host: Some(Cow::Borrowed("api.stripe.com")),
                shape: Some("token"),
                available_to: None,
            }],
        })
        .expect("the response serializes");

        assert_eq!(
            body,
            r#"{"secrets":[{"name":"stripe","created_at":"2026-04-30T00:00:00Z","kind":"custom_secret","host":"api.stripe.com","shape":"token"}]}"#
        );
    }

    #[test]
    fn a_custom_endpoint_carries_both_descriptors() {
        let body = serde_json::to_string(&SecretSummary {
            name: Cow::Borrowed("gateway"),
            created_at: jiff::Timestamp::constant(1, 0),
            kind: "custom_endpoint",
            provider: Some(Cow::Borrowed("openai-compatible")),
            base_url: Some(Cow::Borrowed("https://gw.example.com/v1")),
            host: None,
            shape: None,
            available_to: None,
        })
        .expect("the row serializes");

        assert_eq!(
            body,
            r#"{"name":"gateway","created_at":"1970-01-01T00:00:01Z","kind":"custom_endpoint","provider":"openai-compatible","base_url":"https://gw.example.com/v1"}"#
        );
    }

    #[test]
    fn available_to_is_absent_when_unserved_and_a_list_when_recorded() {
        let row = |available_to| SecretSummary {
            name: Cow::Borrowed("stripe"),
            created_at: jiff::Timestamp::constant(1, 0),
            kind: "custom_secret",
            provider: None,
            base_url: None,
            host: None,
            shape: Some("token"),
            available_to,
        };
        let none = serde_json::to_string(&row(Some(Vec::new()))).expect("the row serializes");
        assert!(none.ends_with(r#""available_to":[]}"#), "{none}");
        let named = serde_json::to_string(&row(Some(vec![SecretFleet {
            id: Cow::Borrowed("01924f4e-0000-7000-8000-00000000c4a1"),
            name: Cow::Borrowed("Payment alerts"),
        }])))
        .expect("the row serializes");
        assert!(
            named.ends_with(r#""available_to":[{"id":"01924f4e-0000-7000-8000-00000000c4a1","name":"Payment alerts"}]}"#),
            "{named}"
        );
        let unserved = serde_json::to_string(&row(None)).expect("the row serializes");
        assert!(!unserved.contains("available_to"), "{unserved}");
    }

    #[test]
    fn a_create_body_refuses_a_stray_key_beside_its_verbatim_data() {
        let refused = serde_json::from_str::<StoreSecretRequest<'_>>(
            r#"{"name":"openai","kind":"provider_key","data":{"provider":"openai","api_key":"sk"},"extra":1}"#,
        )
        .expect_err("a closed envelope refuses a key it does not carry");

        assert!(
            refused.to_string().starts_with("unknown field `extra`"),
            "and names it: {refused}"
        );
    }

    #[test]
    fn a_create_body_requires_kind_and_accepts_optional_replaces() {
        serde_json::from_str::<StoreSecretRequest<'_>>(
            r#"{"name":"stripe","data":{"token":"tok"}}"#,
        )
        .expect_err("kind is required");

        let request: StoreSecretRequest<'_> = serde_json::from_str(
            r#"{"name":"stripe-new","kind":"custom_secret","data":{"host":"api.stripe.com","token":"tok"},"replaces":"stripe-old"}"#,
        )
        .expect("the request parses");

        assert_eq!(request.name, "stripe-new");
        assert_eq!(request.kind, "custom_secret");
        assert_eq!(request.replaces.as_deref(), Some("stripe-old"));
        assert_eq!(
            request.data.get(),
            r#"{"host":"api.stripe.com","token":"tok"}"#
        );
    }
}
