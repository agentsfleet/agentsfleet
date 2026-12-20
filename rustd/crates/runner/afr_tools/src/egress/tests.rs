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
            Refusal::SignInConflict,
            ToolErrorCode::CredentialHeaderConflict,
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

fn mcp_policy(
    slug: &'static str,
    path: &'static str,
    auth_kind: &'static str,
    secret_name: Option<&'static str>,
) -> af_wire::policy::McpServerPolicy<'static> {
    af_wire::policy::McpServerPolicy {
        slug: std::borrow::Cow::Borrowed(slug),
        endpoint_url: std::borrow::Cow::Borrowed(path),
        auth_kind: std::borrow::Cow::Borrowed(auth_kind),
        secret_name: secret_name.map(std::borrow::Cow::Borrowed),
        auth_header: None,
    }
}

#[tokio::test]
async fn mcp_headers_come_from_the_secrets_shape() {
    use guffbolt::tools::outbound::Outbound as _;
    use serde_json::json;

    let mcp_servers = [
        mcp_policy("open", "https://demo-grafana.internal/open", "none", None),
        mcp_policy(
            "missing",
            "https://demo-grafana.internal/missing",
            "bearer_secret",
            None,
        ),
        mcp_policy(
            "prov",
            "https://demo-grafana.internal/prov",
            "bearer_secret",
            Some("provider_bag"),
        ),
        mcp_policy(
            "legacy",
            "https://demo-grafana.internal/legacy",
            "bearer_secret",
            Some("legacy_bag"),
        ),
        mcp_policy(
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
        map.insert("legacy_bag".to_owned(), json!({"api_key": "a", "key": "b"}));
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
    assert!(
        egressed
            .connect("mcp", "https://demo-grafana.internal/legacy")
            .await
            .is_err_and(|e| {
                e.code == ToolErrorCode::SecretNotFound.into()
                    && e.detail.contains("{token}")
                    && e.detail.contains("{username, password}")
                    && e.detail.contains("{headers}")
            })
    );
    assert!(
        egressed
            .connect("mcp", "https://demo-grafana.internal/other")
            .await
            .is_err_and(|e| e.code == ToolErrorCode::InvalidArguments.into())
    );
}

#[tokio::test]
async fn mcp_connect_enforces_host_fence_and_resolves_sign_in_headers() {
    use guffbolt::tools::outbound::Outbound as _;

    let mcp_servers = [
        mcp_policy(
            "headers-mcp",
            "https://demo.es.example/mcp",
            "bearer_secret",
            Some("elastic"),
        ),
        mcp_policy(
            "wrong-host",
            "https://other.example/mcp",
            "bearer_secret",
            Some("grafana"),
        ),
        mcp_policy(
            "unbound",
            "https://other.example/unbound-mcp",
            "bearer_secret",
            Some("unbound"),
        ),
    ];
    let fixture = crate::testing::RunFixture::new();
    let run = fixture.run().with_mcp_servers(&mcp_servers);
    let egressed = super::Egressed::new(None, &run);

    let Ok(headers_mcp) = egressed.connect("mcp", "https://demo.es.example/mcp").await else {
        unreachable!("headers-shape secret must resolve for bearer_secret");
    };
    assert_eq!(
        headers_mcp.headers,
        vec![("X-API-Key".to_owned(), "es_live_key".to_owned())]
    );
    assert!(
        egressed
            .connect("mcp", "https://other.example/mcp")
            .await
            .is_err_and(|e| e.code == ToolErrorCode::CredentialHostNotAllowed.into()),
        "connect must refuse a host-bound secret on another server host"
    );
    let Ok(unbound) = egressed
        .connect("mcp", "https://other.example/unbound-mcp")
        .await
    else {
        unreachable!("host-less secret must resolve for the MCP server that names it");
    };
    assert_eq!(
        unbound.headers,
        vec![(
            "authorization".to_owned(),
            "Bearer no_host_token".to_owned()
        )]
    );
}

#[tokio::test]
async fn should_refuse_mcp_secret_outside_a_shape() {
    use af_wire::policy::McpServerPolicy;
    use guffbolt::tools::outbound::Outbound as _;
    use serde_json::json;
    use std::borrow::Cow;

    let mcp_servers = [McpServerPolicy {
        slug: Cow::Borrowed("ambig"),
        endpoint_url: Cow::Borrowed("https://demo-grafana.internal/ambig"),
        auth_kind: Cow::Borrowed("bearer_secret"),
        secret_name: Some(Cow::Borrowed("ambiguous")),
        auth_header: None,
    }];
    let mut fixture = crate::testing::RunFixture::new();
    if let Some(map) = fixture
        .policy
        .secrets_map
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        map.insert("ambiguous".to_owned(), json!({"api_key": "a", "key": "b"}));
    }
    let run = fixture.run().with_mcp_servers(&mcp_servers);
    let egressed = super::Egressed::new(None, &run);
    let Err(refused) = egressed
        .connect("mcp", "https://demo-grafana.internal/ambig")
        .await
    else {
        unreachable!("a secret outside the three sign-in shapes must be refused");
    };
    assert_eq!(refused.code, ToolErrorCode::SecretNotFound.into());
    assert!(refused.detail.contains("{token}"), "{}", refused.detail);
    assert!(
        refused.detail.contains("{username, password}"),
        "{}",
        refused.detail
    );
    assert!(refused.detail.contains("{headers}"), "{}", refused.detail);
}
