//! `LocalOutbound`: the allowlist, and the refusals before a request leaves.

use super::*;

#[test]
fn an_allowlist_allows_a_listed_host_and_its_subdomains_in_any_case() {
    let hosts = Allowlist::Hosts(vec!["Example.com".to_owned()]);

    let judged: Vec<bool> = [
        "example.com",
        "API.example.COM",
        "a.b.example.com",
        "badexample.com",
        "example.com.evil",
        "",
    ]
    .iter()
    .map(|host| hosts.allows(host))
    .collect();

    assert_eq!(judged, [true, true, true, false, false, false]);
    assert!(Allowlist::Any.allows("anything.test"));
    assert!(
        !Allowlist::Hosts(Vec::new()).allows("example.com"),
        "an empty list allows nothing"
    );
}

/// Every request `LocalOutbound` will not send is refused before a lookup or
/// a connection: a method it does not send, a URL that is no URL, plain
/// HTTP, a private literal, and a host off the allowlist.
#[tokio::test]
async fn local_outbound_refuses_a_request_before_it_leaves() {
    let lookup = Arc::new(Fixed::default());
    let outbound = LocalOutbound::resolving(
        Allowlist::Hosts(vec!["docs.test".to_owned()]),
        Arc::<Fixed>::clone(&lookup),
    )
    .expect("the client builds");
    let tools = web(&outbound, &["http_request"]);

    let mut read = Vec::new();
    for arguments in [
        json!({"url": "https://docs.test/", "method": "TRACE"}),
        json!({"url": "not a url"}),
        json!({"url": "https://private-user:private-password@docs.test/"}),
        json!({"url": "http://docs.test/"}),
        json!({"url": "https://127.0.0.1/"}),
        json!({"url": "https://[::ffff:10.0.0.1]/"}),
        json!({"url": "https://elsewhere.test/"}),
    ] {
        read.push(dispatch(&tools, "http_request", arguments).await.text);
    }

    assert_eq!(
        read,
        [
            "[method_not_allowed] TRACE is not a method this tool sends",
            "[invalid_arguments] not a url is not a URL: relative URL without a base",
            "[invalid_arguments] credentials are not allowed in the URL",
            "[https_required] http://docs.test/ is not https",
            "[egress_denied] 127.0.0.1 is a private, loopback or reserved address",
            "[egress_denied] [::ffff:a00:1] is a private, loopback or reserved address",
            "[host_not_allowed] elsewhere.test is not an allowed host",
        ]
    );
    assert_eq!(
        lookup.asked(),
        Vec::<String>::new(),
        "no name was looked up"
    );
}

/// A name that resolves to a private address is refused whole by the
/// client's guard, after the credential was placed and before any
/// connection; a name no lookup answers reads as unreachable, with no URL.
#[tokio::test]
async fn local_outbound_refuses_a_name_that_resolves_private_or_not_at_all() {
    let lookup = Arc::new(Fixed::default().answering("inside.test", "10.0.0.7:443"));
    let outbound = LocalOutbound::resolving(Allowlist::Any, Arc::<Fixed>::clone(&lookup))
        .expect("the client builds")
        .with_bearer("inside.test", "s3cret");
    let tools = web(&outbound, &["http_request"]);

    let inside = dispatch(
        &tools,
        "http_request",
        json!({"url": "https://inside.test/v1", "method": "POST", "body": "{}",
               "headers": {"X-Trace": "1"}}),
    )
    .await;
    let nowhere = dispatch(
        &tools,
        "http_request",
        json!({"url": "https://nowhere.test/secret-path"}),
    )
    .await;

    assert_eq!(
        inside.text,
        "[egress_denied] inside.test resolves to a private, loopback or reserved address"
    );
    assert_eq!(nowhere.error_code, Some(code::UPSTREAM_UNREACHABLE));
    assert!(
        !nowhere.text.contains("secret-path"),
        "the refusal carries no URL: {}",
        nowhere.text
    );
    assert_eq!(lookup.asked(), ["inside.test", "nowhere.test"]);
}

/// A header that is no secret travels beside the sign-in, whichever was given
/// first, and only the sign-in is hidden from what is read back.
#[tokio::test]
async fn local_outbound_carries_a_plain_header_and_masks_only_the_sign_in() {
    let lookup = Arc::new(Fixed::default().answering("docs.test", "192.0.2.10:443"));
    let outbound = LocalOutbound::resolving(Allowlist::Any, lookup)
        .expect("the client builds")
        .with_header("docs.test", "x-readonly", "true")
        .with_bearer("docs.test", "0ld")
        .with_bearer("docs.test", "s3cret");

    let admitted = outbound.connect("mcp", "https://docs.test/mcp").await;
    let masked = outbound.mask("s3cret, readonly: true".to_owned()).await;

    let header = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    assert_eq!(
        admitted,
        Ok(Admitted {
            url: "https://docs.test/mcp".to_owned(),
            headers: vec![
                header("x-readonly", "true"),
                header("authorization", "Bearer s3cret"),
            ],
            secrets: vec!["Bearer s3cret".to_owned()],
        })
    );
    assert_eq!(masked, "[masked], readonly: true");
}

/// A server is given its own sign-in and the key in its address, so those are
/// what it may quote back; another host's sign-in and a secret it never sees
/// are not.
#[tokio::test]
async fn local_outbound_names_the_secrets_one_connection_carries() {
    let outbound = LocalOutbound::resolving(Allowlist::Any, Arc::new(Fixed::default()))
        .expect("the client builds")
        .with_secret("docs", "key", "K3Y/+=")
        .with_secret("docs", "user", "ada")
        .with_secret("wiki", "key", "a%2Fb")
        .with_bearer("docs.test", "s3cret")
        .with_bearer("other.test", "0ther");

    for (address, key) in [
        ("mcp?key=K3Y%2F%2B%3D", "K3Y/+="),
        ("K3Y%2f%2B=/mcp", "K3Y/+="),
        ("K3Y/+=/mcp", "K3Y/+="),
        ("a%2Fb/mcp", "a%2Fb"),
    ] {
        let url = format!("https://docs.test/{address}");
        let admitted = outbound.connect("mcp", &url).await.expect("it is admitted");

        assert_eq!(admitted.secrets, [key, "Bearer s3cret"], "{address}");
    }
    let keyless = outbound.connect("mcp", "https://docs.test/mcp").await;
    let keyless = keyless.expect("it is admitted");
    assert_eq!(keyless.secrets, ["Bearer s3cret"]);
}

/// A server's credential never shows where its connection is printed.
#[test]
fn an_admitted_connection_prints_no_value() {
    let admitted = Admitted {
        url: "https://docs.test/mcp?key=s3cret".to_owned(),
        headers: vec![("authorization".to_owned(), "Bearer s3cret".to_owned())],
        secrets: vec!["Bearer s3cret".to_owned()],
    };

    assert_eq!(format!("{admitted:?}"), "Admitted { .. }");
}

#[tokio::test]
async fn local_outbound_masks_places_and_admits_as_its_secrets_and_allowlist_say() {
    let lookup = Arc::new(Fixed::default().answering("docs.test", "192.0.2.10:443"));
    let outbound = LocalOutbound::resolving(
        Allowlist::Hosts(vec!["docs.test".to_owned()]),
        Arc::<Fixed>::clone(&lookup),
    )
    .expect("the client builds")
    .with_secret("api", "token", "s3cret")
    .with_secret("api", "user", "ada")
    .with_secret("blank", "value", "");

    let masked = outbound
        .mask("ada sent s3cret, and s3cret again".to_owned())
        .await;
    let admitted = outbound.connect("mcp", "https://docs.test/mcp").await;
    let plain = outbound.connect("mcp", "http://docs.test/mcp").await;
    let resolved: Vec<SocketAddr> = outbound
        .lookup()
        .resolve("docs.test".parse().expect("a name"))
        .await
        .expect("the fixed lookup answers")
        .collect();

    assert_eq!(
        masked, "[masked] sent [masked], and [masked] again",
        "a blank secret masks nothing"
    );
    assert_eq!(
        admitted,
        Ok(Admitted {
            url: "https://docs.test/mcp".to_owned(),
            headers: Vec::new(),
            secrets: Vec::new(),
        })
    );
    assert_eq!(
        plain,
        Err(Refused::new(
            code::HTTPS_REQUIRED,
            "http://docs.test/mcp is not https"
        ))
    );
    assert_eq!(
        resolved,
        ["192.0.2.10:443".parse::<SocketAddr>().expect("an address")]
    );
    assert_eq!(
        lookup.asked(),
        ["docs.test"],
        "its lookup is the one it was built with"
    );
    assert_eq!(
        format!("{outbound:?}"),
        r#"LocalOutbound { allowlist: Hosts(["docs.test"]), .. }"#,
        "its Debug never prints a secret"
    );
}

#[test]
fn local_outbound_over_this_hosts_resolver_builds() {
    let outbound = LocalOutbound::new(Allowlist::Any).expect("the TLS backend takes the client");

    assert_eq!(
        format!("{outbound:?}"),
        "LocalOutbound { allowlist: Any, .. }"
    );
}

/// A refused request reads as its code and sentence wherever it lands.
#[test]
fn a_refusal_reads_as_a_failed_call() {
    let output = ToolOutput::from(Refused::new(code::EGRESS_DENIED, "10.0.0.1 is private"));

    assert_eq!(output.error_code, Some(code::EGRESS_DENIED));
    assert_eq!(output.text, "[egress_denied] 10.0.0.1 is private");
}

/// A client that speaks to a server itself is handed the sign-in bound to
/// that server's host, and no other host's.
#[tokio::test]
async fn a_connection_carries_the_sign_in_bound_to_its_host_and_no_other() {
    let outbound = LocalOutbound::new(Allowlist::Any)
        .expect("the client builds")
        .with_bearer("mcp.test", "mcp-token")
        .with_bearer("other.test", "other-token");

    let signed = outbound.connect("mcp", "https://mcp.test/mcp").await;
    let elsewhere = outbound.connect("mcp", "https://mcp.test:8443/mcp").await;
    let unsigned = outbound.connect("mcp", "https://docs.test/mcp").await;

    let headers = |admitted: Result<Admitted, Refused>| admitted.map(|admitted| admitted.headers);
    assert_eq!(
        headers(signed),
        Ok(vec![(
            "authorization".to_owned(),
            "Bearer mcp-token".to_owned()
        )])
    );
    assert_eq!(
        headers(elsewhere),
        Ok(Vec::new()),
        "another port is another server"
    );
    assert_eq!(headers(unsigned), Ok(Vec::new()));
}
