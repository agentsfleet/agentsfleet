//! What a request that leaves reads back: a public redirect followed, a body
//! cut at its limit, and a dropped connection.

use super::*;

#[tokio::test]
async fn local_outbound_follows_a_redirect_to_a_public_host() {
    let arrived = "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\narrived";
    let onward = redirect("https://public.test/next");
    let (address, root, seen) = fake(&[("/start", onward.as_str()), ("/next", arrived)]).await;
    let outbound = LocalOutbound::routed(
        Arc::new(FixedLookup::default()),
        PUBLIC,
        address,
        root.clone(),
    );

    let answered = sent(&outbound, "https://public.test/start").await;

    assert_eq!(
        answered,
        Ok(Response {
            status: 200,
            body: "arrived".to_owned(),
            followed_redirects: 1,
            ..Response::default()
        })
    );
    assert_eq!(requests(&seen), ["GET /start", "GET /next"]);
}

#[tokio::test]
async fn local_outbound_signs_in_only_on_the_bound_host() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback listener");
    let port = listener.local_addr().expect("bound listener").port();
    let onward = redirect(&format!("https://{PUBLIC}:{port}/next"));
    let arrived = "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\narrived";
    let (address, root, seen) = serve(listener, &[("/start", &onward), ("/next", arrived)]);
    let outbound = LocalOutbound::routed(
        Arc::new(FixedLookup::default()),
        PUBLIC,
        address,
        root.clone(),
    )
    .with_bearer(PUBLIC, "credential-fixture");
    let mut request = get("https://public.test/start");
    request.sign_in = SignInChoice::Automatic;

    let response = outbound
        .send("http_request", request)
        .await
        .expect("redirect is followed");

    assert_eq!(response.status, 200);
    assert_eq!(response.followed_redirects, 1);
    assert_eq!(requests(&seen), ["GET /start", "GET /next"]);
    let captured = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert!(
        captured
            .first()
            .expect("initial request")
            .contains("authorization: Bearer credential-fixture")
    );
    assert!(
        !captured
            .get(1)
            .expect("redirect request")
            .contains("authorization:")
    );

    // A conflicting header is refused before sending.
    let mut conflicting = get("https://public.test/start");
    conflicting.sign_in = SignInChoice::Automatic;
    conflicting
        .headers
        .push(("Authorization".to_owned(), "Bearer override".to_owned()));
    let refused = outbound
        .send("http_request", conflicting)
        .await
        .expect_err("header conflict");
    assert_eq!(refused.code, code::CREDENTIAL_HEADER_CONFLICT);

    // Caller-provided Host header is refused before sending.
    let mut bad_host = get("https://public.test/start");
    bad_host
        .headers
        .push(("Host".to_owned(), "evil.example".to_owned()));
    let host_refused = outbound
        .send("http_request", bad_host)
        .await
        .expect_err("Host header must be refused");
    assert_eq!(host_refused.code, code::INVALID_ARGUMENTS);

    // Basic sign-in header masks both full value and raw base64 pair.
    let basic_outbound =
        LocalOutbound::routed(Arc::new(FixedLookup::default()), PUBLIC, address, root)
            .with_sign_in(
                PUBLIC,
                vec![("Authorization".to_owned(), "Basic dXNlcjpwYXNz".to_owned())],
            );
    assert!(
        !basic_outbound
            .mask("leaked Basic dXNlcjpwYXNz and dXNlcjpwYXNz".to_owned())
            .await
            .contains("dXNlcjpwYXNz")
    );
}

#[tokio::test]
async fn local_outbound_sends_post_headers_and_body_without_following_a_redirect() {
    let onward = redirect("/unexpected");
    let (address, root, seen) = fake(&[("/submit", &onward)]).await;
    let outbound = LocalOutbound::routed(
        Arc::new(FixedLookup::default()),
        PUBLIC,
        address,
        root.clone(),
    );
    let mut request = get("https://public.test/submit");
    request.method = "POST".to_owned();
    request.body = Some("payload".to_owned());
    request
        .headers
        .push(("X-Request-Tag".to_owned(), "example".to_owned()));

    let response = outbound
        .send("http_request", request)
        .await
        .expect("original response");

    assert_eq!(response.status, 302);
    assert_eq!(response.location.as_deref(), Some("/unexpected"));
    assert_eq!(response.followed_redirects, 0);
    assert_eq!(requests(&seen), ["POST /submit"]);
    let request = seen.lock().unwrap_or_else(PoisonError::into_inner);
    let request = request.first().expect("initial request");
    assert!(request.contains("x-request-tag: example"));
    assert!(request.contains("content-length: 7"));
}

#[tokio::test]
async fn local_outbound_refuses_an_unsupported_method_before_contacting_the_origin() {
    let (address, root, seen) = fake(&[]).await;
    let outbound = LocalOutbound::routed(
        Arc::new(FixedLookup::default()),
        PUBLIC,
        address,
        root.clone(),
    );
    let mut request = get("https://public.test/");
    request.method = "CONNECT".to_owned();

    let response = outbound.send("http_request", request).await;

    assert_eq!(
        response,
        Err(Refused::new(
            code::METHOD_NOT_ALLOWED,
            "CONNECT is not a method this tool sends"
        ))
    );
    assert_eq!(requests(&seen).len(), 0);
}

/// A body past the hook's limit is cut there, and the answer's media type
/// comes back with it.
#[tokio::test]
async fn local_outbound_cuts_a_body_at_its_limit_and_reads_the_media_type() {
    let body = "a".repeat(RESPONSE_MAX_BYTES + 1);
    let large = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let (address, root, _seen) = fake(&[("/large", large.as_str())]).await;
    let outbound = LocalOutbound::routed(
        Arc::new(FixedLookup::default()),
        PUBLIC,
        address,
        root.clone(),
    );

    let answered = sent(&outbound, "https://public.test/large")
        .await
        .expect("the server answers");

    assert_eq!(answered.content_type.as_deref(), Some("text/plain"));
    assert!(answered.truncated, "the body ran past the limit");
    assert_eq!(answered.body.len(), RESPONSE_MAX_BYTES);
}

/// A host that takes the connection and drops it unanswered reads as
/// unreachable.
#[tokio::test]
async fn local_outbound_reads_a_dropped_connection_as_unreachable() {
    let dropping = Counted::listen().await;
    let (root, _acceptor) = authority();
    let outbound = LocalOutbound::routed(
        Arc::new(FixedLookup::default()),
        PUBLIC,
        dropping.address,
        root,
    );

    let refused = sent(&outbound, "https://public.test/")
        .await
        .expect_err("nothing answered");

    assert_eq!(
        refused.code,
        code::UPSTREAM_UNREACHABLE,
        "{}",
        refused.detail
    );
    assert!(dropping.connections() >= 1, "the host was reached");
}

/// A host whose certificate no root the hook trusts signed is refused as
/// unreachable during the handshake: no request reaches it.
#[tokio::test]
async fn local_outbound_refuses_a_host_whose_certificate_it_does_not_trust() {
    let (address, root, seen) =
        fake(&[("/", "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")]).await;
    let (stranger, _acceptor) = authority();
    let outbound =
        LocalOutbound::routed(Arc::new(FixedLookup::default()), PUBLIC, address, stranger);

    let refused = sent(&outbound, "https://public.test/")
        .await
        .expect_err("the handshake fails");

    assert_eq!(
        refused.code,
        code::UPSTREAM_UNREACHABLE,
        "{}",
        refused.detail
    );
    assert_eq!(requests(&seen), Vec::<String>::new(), "nothing was asked");
    let trusted = LocalOutbound::routed(Arc::new(FixedLookup::default()), PUBLIC, address, root);
    let recovered = sent(&trusted, "https://public.test/")
        .await
        .expect("a trusted client still connects");
    assert_eq!(recovered.status, 200);
    assert_eq!(requests(&seen), ["GET /"]);
}

#[tokio::test]
async fn a_not_modified_response_does_not_follow_its_location() {
    let unchanged = "HTTP/1.1 304 Not Modified\r\nLocation: https://unlisted.test/next\r\nConnection: close\r\n\r\n";
    let (address, root, seen) = fake(&[("/start", unchanged)]).await;
    let lookup = Arc::new(FixedLookup::default());
    let outbound = LocalOutbound::routed(Arc::clone(&lookup), PUBLIC, address, root);

    let answer = sent(&outbound, "https://public.test/start")
        .await
        .expect("the upstream responds");
    assert_eq!(answer.status, 304);
    assert_eq!(answer.followed_redirects, 0);
    assert_eq!(requests(&seen), ["GET /start"]);
    assert_eq!(lookup.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn overlapping_secrets_and_location_headers_are_masked_longest_first() {
    let response = "HTTP/1.1 304 Not Modified\r\nLocation: https://public.test/cb?t=secret-token-long\r\nContent-Length: 0\r\n\r\n";
    let (address, root, _seen) = fake(&[("/start", response)]).await;
    let outbound = LocalOutbound::routed(
        Arc::new(FixedLookup::default()),
        PUBLIC,
        address,
        root.clone(),
    )
    .with_secret("a", "short", "secret")
    .with_secret("b", "long", "secret-token-long");

    let answer = sent(&outbound, "https://public.test/start")
        .await
        .expect("304 response");

    assert_eq!(
        answer.location.as_deref(),
        Some("https://public.test/cb?t=[masked]")
    );
    assert_eq!(
        outbound
            .mask("prefix secret-token-long suffix".to_owned())
            .await,
        "prefix [masked] suffix"
    );
    let basic_outbound = outbound.with_sign_in(
        "public.test",
        vec![("Authorization".to_owned(), "Basic dXNlcjpwYXNz".to_owned())],
    );
    assert_eq!(
        basic_outbound
            .mask("raw dXNlcjpwYXNz and Basic dXNlcjpwYXNz".to_owned())
            .await,
        "raw [masked] and [masked]"
    );
}

#[tokio::test]
async fn a_truncated_response_stream_or_overall_timeout_fails_as_unreachable() {
    let broken = "HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort";
    let (address, root, _seen) = fake(&[("/cut", broken)]).await;
    let mut outbound =
        LocalOutbound::routed(Arc::new(FixedLookup::default()), PUBLIC, address, root);

    let refused = sent(&outbound, "https://public.test/cut")
        .await
        .expect_err("truncated body must fail rather than return partial 200");
    assert_eq!(refused.code, code::UPSTREAM_UNREACHABLE);

    outbound.timeout = std::time::Duration::ZERO;
    let timed_out = sent(&outbound, "https://public.test/cut")
        .await
        .expect_err("zero deadline must time out");
    assert_eq!(timed_out.code, code::UPSTREAM_UNREACHABLE);
}
