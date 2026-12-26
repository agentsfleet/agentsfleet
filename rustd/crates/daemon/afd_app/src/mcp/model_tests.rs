use af_core::error_code;
use af_crypto::secret::SecretString;

use super::{
    AuthKind, McpEndpointUrl, McpSlug, extract_secret_token, validate_auth_header,
    validate_create_auth, validate_display_name, validate_inline_token,
};

#[test]
fn should_reject_insecure_or_private_mcp_url() {
    for bad in [
        "",
        "http://mcp.example.com/sse",
        "https://127.0.0.1/mcp",
        "https://127.0.0.1:8443/mcp",
        "https://10.0.0.5/mcp",
        "https://169.254.169.254/latest",
        "https://[::1]/mcp",
        "https://localhost/mcp",
        "https://api.localhost/mcp",
        "https://service.internal/mcp",
        "https://user:pass@mcp.example.com/mcp",
        "ftp://mcp.example.com/mcp",
    ] {
        let err = McpEndpointUrl::parse(bad).err();
        assert_eq!(
            err.as_ref().map(crate::Error::code),
            Some(error_code::MCP_URL_INVALID),
            "expected UZ-MCP-003 for {bad:?}, got {err:?}"
        );
    }

    let long = format!("https://mcp.example.com/{}", "a".repeat(100_000));
    assert_eq!(
        McpEndpointUrl::parse(&long)
            .ok()
            .map(|url| url.as_str().len()),
        Some(long.len()),
        "an address is as long as its server needs"
    );
    let ok = McpEndpointUrl::parse("https://MCP.Sentry.dev/mcp");
    assert_eq!(
        ok.as_ref().ok().map(McpEndpointUrl::host),
        Some("mcp.sentry.dev")
    );
    let trailing_dot = McpEndpointUrl::parse("https://API.EXAMPLE.COM./mcp");
    assert_eq!(
        trailing_dot.as_ref().ok().map(McpEndpointUrl::as_str),
        Some("https://api.example.com/mcp")
    );
    let ipv4 = McpEndpointUrl::parse("https://1.1.1.1/mcp");
    assert_eq!(
        ipv4.as_ref().ok().map(McpEndpointUrl::host),
        Some("1.1.1.1")
    );
    let ipv6 = McpEndpointUrl::parse("https://[2606:4700:4700::1111]/mcp");
    assert_eq!(
        ipv6.as_ref().ok().map(McpEndpointUrl::host),
        Some("[2606:4700:4700::1111]")
    );
}

#[test]
fn validate_inline_token_rejects_empty_oversized_and_non_header_values() {
    assert_eq!(
        validate_inline_token("   ").err().map(|e| e.code()),
        Some(error_code::MCP_SECRET_NOT_FOUND)
    );
    assert_eq!(
        validate_inline_token(&"v".repeat(af_validate::TEXT_MAX_CHARS + 1))
            .err()
            .map(|e| e.code()),
        Some(error_code::INVALID_REQUEST)
    );
    assert_eq!(
        validate_inline_token("bad\r\nheader")
            .err()
            .map(|e| e.code()),
        Some(error_code::INVALID_REQUEST)
    );
}

#[test]
fn validates_slug_and_auth_combinations() -> crate::Result<()> {
    let parsed = McpSlug::parse("sentry-prod-1")?;
    assert_eq!(parsed.as_str(), "sentry-prod-1");
    for bad in ["", "Upper", "-lead", "trail-", "has space", "a_b"] {
        assert!(McpSlug::parse(bad).err().is_some(), "{bad:?}");
    }
    let tok = SecretString::new("tok".to_owned());
    let sentry = SecretString::new("sentry".to_owned());
    let _ = validate_create_auth(AuthKind::None, None, None)?;
    assert!(
        validate_create_auth(AuthKind::None, Some(&tok), None)
            .err()
            .is_some()
    );
    let _ = validate_create_auth(AuthKind::BearerSecret, Some(&sentry), None)?;
    assert!(
        validate_create_auth(AuthKind::BearerSecret, None, None)
            .err()
            .is_some()
    );
    let _ = validate_create_auth(AuthKind::HeaderSecret, Some(&sentry), Some("X-API-Key"))?;
    assert!(
        validate_create_auth(AuthKind::HeaderSecret, Some(&sentry), Some("Host"))
            .err()
            .is_some()
    );
    Ok(())
}

/// The caller fixes one field, so the sentence names it.
#[test]
fn each_refused_field_is_named_to_the_caller() {
    let tok = SecretString::new("key".to_owned());
    let refused = [
        (McpSlug::parse("Has Space").err(), "Slug must be"),
        (validate_display_name("  ").err(), "Display name must be"),
        (
            validate_create_auth(AuthKind::HeaderSecret, Some(&tok), Some("bad name")).err(),
            "Header name must be",
        ),
        (
            validate_inline_token("bad\r\nheader").err(),
            "MCP token must be",
        ),
        (
            McpEndpointUrl::parse("http://plain.example").err(),
            "Endpoint URL must be",
        ),
    ];
    for (error, names) in refused {
        let detail = error.as_ref().map(crate::Error::detail);
        assert!(
            detail.is_some_and(|detail| detail.starts_with(names)),
            "{names}: {detail:?}"
        );
    }
    let name = "n".repeat(200);
    assert_eq!(validate_display_name(&name).ok(), Some(name));
    let header = format!("x-{}", "h".repeat(300));
    assert_eq!(validate_auth_header(&header).ok(), Some(header));
}

#[test]
fn extracts_token_only_from_sign_in_token_shape_or_hosted_access_token() {
    let tok = extract_secret_token(br#"{"token":"sntry_live","host":"sentry.io"}"#);
    assert_eq!(tok.as_ref().map(SecretString::expose), Some("sntry_live"));
    assert!(extract_secret_token(br#"{"provider":"openai","api_key":"private"}"#).is_none());
    let oauth = extract_secret_token(br#"{"access_token":"access","refresh_token":"refresh"}"#);
    assert_eq!(oauth.as_ref().map(SecretString::expose), Some("access"));
    assert!(extract_secret_token(br#"{"refresh_token":"refresh"}"#).is_none());
    // Arbitrary field names and guess-list aliases are no longer accepted.
    assert!(extract_secret_token(br#"{"pat":"abc123","host":"example.com"}"#).is_none());
    assert!(extract_secret_token(br#"{"api_key":"abc123"}"#).is_none());
    assert!(extract_secret_token(br#"{"a":"1","b":"2"}"#).is_none());
}
