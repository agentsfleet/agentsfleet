use af_egress::Refusal;
use af_egress::error::one_of_each_kind;
use guffbolt::ToolOutput;

use super::refused;
use crate::catalog::HTTP_REQUEST;
use crate::runtime::ToolErrorCode;

// Every refusal goes back to the model as an error: its code, then the
// sentence that names what was refused, never the registry's `[CODE]`.
#[test]
fn should_hand_every_refusal_back_as_an_error_under_its_own_code() {
    for (name, failure) in one_of_each_kind() {
        let code = failure
            .refusal()
            .map_or(ToolErrorCode::UpstreamUnreachable, ToolErrorCode::from);

        let output = ToolOutput::from(refused(HTTP_REQUEST.name(), "run-1", &failure));

        assert_eq!(output.error_code, Some(code.into()), "{name}");
        assert_eq!(
            output.text,
            format!("[{code}] {}", failure.detail()),
            "{name}"
        );
        assert!(!output.text.contains(failure.code().as_str()), "{name}");
    }
}

#[test]
fn should_map_every_refusal_to_its_code() {
    let cases = [
        (Refusal::InvalidUrl, ToolErrorCode::InvalidArguments),
        (Refusal::InvalidHeader, ToolErrorCode::InvalidArguments),
        (Refusal::HttpsRequired, ToolErrorCode::HttpsRequired),
        (Refusal::MethodNotAllowed, ToolErrorCode::MethodNotAllowed),
        (Refusal::HostNotAllowed, ToolErrorCode::HostNotAllowed),
        (Refusal::EgressDenied, ToolErrorCode::EgressDenied),
        (
            Refusal::PlacementNotAllowed,
            ToolErrorCode::CredentialPlacementNotAllowed,
        ),
        (
            Refusal::CredentialHostNotAllowed,
            ToolErrorCode::CredentialHostNotAllowed,
        ),
        (Refusal::SecretNotFound, ToolErrorCode::SecretNotFound),
        (
            Refusal::CredentialMintRefused,
            ToolErrorCode::CredentialMintRefused,
        ),
        (
            Refusal::UpstreamUnreachable,
            ToolErrorCode::UpstreamUnreachable,
        ),
    ];

    for (refusal, code) in cases {
        assert_eq!(ToolErrorCode::from(refusal), code, "{refusal:?}");
    }
}

/// An MCP connection is admitted by the run's own policy: an allowed host
/// connects with no header added, any other is refused under the guard's
/// code before anything is sent.
#[tokio::test]
async fn should_admit_an_mcp_connection_only_to_a_host_the_policy_allows() {
    use af_wire::policy::HttpEgress;
    use guffbolt::tools::outbound::Outbound as _;

    let fixture = crate::testing::RunFixture::new();
    let run = fixture.run();
    let egressed = super::Egressed::new(None, &run);

    let Ok(admitted) = egressed
        .connect("mcp", "https://demo-grafana.internal/mcp")
        .await
    else {
        unreachable!("a public policy allows the host");
    };

    let mut restricted_fixture = crate::testing::RunFixture::new();
    restricted_fixture.policy.network_policy.http_egress = HttpEgress::Restricted;
    let restricted_run = restricted_fixture.run();
    let restricted = super::Egressed::new(None, &restricted_run);
    let Err(refused) = restricted
        .connect("mcp", "https://elsewhere.example/mcp")
        .await
    else {
        unreachable!("a restricted policy refuses an unlisted host");
    };

    assert_eq!(admitted.url, "https://demo-grafana.internal/mcp");
    assert_eq!(admitted.headers, Vec::<(String, String)>::new());
    assert_eq!(refused.code, ToolErrorCode::HostNotAllowed.into());
    assert_eq!(fixture.mint.asked(), 0, "a connection mints nothing");
}

#[tokio::test]
async fn should_attach_resolved_mcp_auth_headers_for_bearer_and_header_secrets() {
    use af_wire::policy::McpServerPolicy;
    use guffbolt::tools::outbound::Outbound as _;
    use std::borrow::Cow;

    let mcp_servers = [
        McpServerPolicy {
            slug: Cow::Borrowed("grafana"),
            endpoint_url: Cow::Borrowed("https://demo-grafana.internal/mcp"),
            auth_kind: Cow::Borrowed("bearer_secret"),
            secret_name: Some(Cow::Borrowed("grafana")),
            auth_header: None,
        },
        McpServerPolicy {
            slug: Cow::Borrowed("grafana-hdr"),
            endpoint_url: Cow::Borrowed("https://demo-grafana.internal/mcp-header"),
            auth_kind: Cow::Borrowed("header_secret"),
            secret_name: Some(Cow::Borrowed("grafana")),
            auth_header: Some(Cow::Borrowed("X-MCP-Key")),
        },
    ];
    let fixture = crate::testing::RunFixture::new();
    let run = fixture.run().with_mcp_servers(&mcp_servers);
    let egressed = super::Egressed::new(None, &run);

    let Ok(bearer) = egressed
        .connect("mcp", "https://demo-grafana.internal/mcp")
        .await
    else {
        unreachable!("bearer MCP server must be admitted");
    };
    let Ok(header) = egressed
        .connect("mcp", "https://demo-grafana.internal/mcp-header")
        .await
    else {
        unreachable!("header MCP server must be admitted");
    };

    assert_eq!(
        bearer.headers,
        vec![(
            "authorization".to_owned(),
            format!("Bearer {}", af_egress::fixture::GRAFANA_TOKEN)
        )]
    );
    assert_eq!(
        header.headers,
        vec![(
            "X-MCP-Key".to_owned(),
            af_egress::fixture::GRAFANA_TOKEN.to_owned()
        )]
    );
}

#[tokio::test]
async fn should_handle_mcp_auth_edge_cases_and_fallbacks() {
    use af_wire::policy::McpServerPolicy;
    use guffbolt::tools::outbound::Outbound as _;
    use serde_json::json;
    use std::borrow::Cow;

    let policy = |slug, path, auth_kind, secret_name: Option<&'static str>| McpServerPolicy {
        slug: Cow::Borrowed(slug),
        endpoint_url: Cow::Borrowed(path),
        auth_kind: Cow::Borrowed(auth_kind),
        secret_name: secret_name.map(Cow::Borrowed),
        auth_header: None,
    };
    let mcp_servers = [
        policy("open", "https://demo-grafana.internal/open", "none", None),
        policy(
            "missing",
            "https://demo-grafana.internal/missing",
            "bearer_secret",
            None,
        ),
        policy(
            "prov",
            "https://demo-grafana.internal/prov",
            "bearer_secret",
            Some("provider_bag"),
        ),
        policy(
            "custom",
            "https://demo-grafana.internal/custom",
            "header_secret",
            Some("custom_bag"),
        ),
        policy(
            "other",
            "https://demo-grafana.internal/other",
            "mtls",
            Some("grafana"),
        ),
    ];
    let mut fixture = crate::testing::RunFixture::new();
    if let Some(map) = fixture
        .policy
        .secrets_map
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        map.insert(
            "provider_bag".to_owned(),
            json!({"provider": "notion", "token": "ignored"}),
        );
        map.insert(
            "custom_bag".to_owned(),
            json!({"host": "demo-grafana.internal", "refresh_token": "r", "secret_val": "s-42"}),
        );
    }
    let run = fixture.run().with_mcp_servers(&mcp_servers);
    let egressed = super::Egressed::new(None, &run);

    assert!(
        egressed
            .connect("mcp", "https://demo-grafana.internal/open")
            .await
            .is_ok_and(|a| a.headers.is_empty())
    );
    assert!(
        egressed
            .connect("mcp", "https://demo-grafana.internal/missing")
            .await
            .is_err_and(|e| e.code == ToolErrorCode::SecretNotFound.into())
    );
    assert!(
        egressed
            .connect("mcp", "https://demo-grafana.internal/prov")
            .await
            .is_err_and(|e| e.code == ToolErrorCode::SecretNotFound.into())
    );
    let Ok(custom) = egressed
        .connect("mcp", "https://demo-grafana.internal/custom")
        .await
    else {
        unreachable!("custom single-field secret must resolve");
    };
    assert_eq!(
        custom.headers,
        vec![("x-api-key".to_owned(), "s-42".to_owned())]
    );
    assert!(
        egressed
            .connect("mcp", "https://demo-grafana.internal/other")
            .await
            .is_ok_and(|a| a.headers.is_empty())
    );
}
