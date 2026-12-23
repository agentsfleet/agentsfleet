//! `LocalOutbound` never reaches a private address: not by a literal, not by
//! a name that resolves to one, and not by a redirect to either.

#![expect(
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::{Stream, StreamExt as _, stream};
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair, KeyUsagePurpose};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;

use super::{Allowlist, LocalOutbound, REQUEST_TIMEOUT, RESPONSE_MAX_BYTES};
use crate::tools::code;
use crate::tools::outbound::testing::{Counted, FixedLookup, incoming};
use crate::tools::outbound::{
    Outbound as _, Redirects, Refused, Request, Response, SignInChoice, client,
};

mod answers;
mod cut;
mod refusals;

/// The public name the fake server stands in for.
const PUBLIC: &str = "public.test";

impl LocalOutbound {
    /// Reaches `host` at `address`, trusting only `root`, and looks every
    /// other name up through `lookup`.
    ///
    /// The route skips the guard for `host` alone, since reqwest answers a
    /// routed name itself, so a fake server on loopback can stand in for a
    /// public host. That is why this lives with the tests: no constructor
    /// outside them routes a name.
    fn routed(
        lookup: Arc<FixedLookup>,
        host: &str,
        address: SocketAddr,
        root: reqwest::Certificate,
    ) -> Self {
        let client = client(REQUEST_TIMEOUT, Arc::<FixedLookup>::clone(&lookup))
            .tls_certs_only([root])
            .resolve(host, address)
            .build()
            .expect("the test client builds");
        Self {
            client,
            lookup,
            allowlist: Allowlist::Any,
            sign_ins: BTreeMap::new(),
            secrets: BTreeMap::new(),
            timeout: REQUEST_TIMEOUT,
        }
    }
}

/// A GET of `url` that follows its redirects.
fn get(url: &str) -> Request {
    Request {
        method: "GET".to_owned(),
        url: url.to_owned(),
        headers: Vec::new(),
        body: None,
        sign_in: SignInChoice::Never,
        redirects: Redirects::Follow,
    }
}

/// A new authority's root, and an acceptor presenting a leaf it signed for
/// [`PUBLIC`].
fn authority() -> (reqwest::Certificate, TlsAcceptor) {
    let mut authority = CertificateParams::new(Vec::<String>::new()).expect("CA params");
    authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    authority.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let issuer = CertifiedIssuer::self_signed(authority, KeyPair::generate().expect("a CA key"))
        .expect("the CA signs itself");
    let leaf_key = KeyPair::generate().expect("a leaf key");
    let leaf = CertificateParams::new(vec![PUBLIC.to_owned()])
        .expect("leaf params")
        .signed_by(&leaf_key, &issuer)
        .expect("the CA signs the leaf");
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("the provider speaks TLS 1.2 and 1.3")
    .with_no_client_auth()
    .with_single_cert(vec![leaf.der().clone()], key)
    .expect("the leaf and its key match");
    let root = reqwest::Certificate::from_der(issuer.der()).expect("the CA is DER");
    (root, TlsAcceptor::from(Arc::new(config)))
}

/// An HTTPS server for [`PUBLIC`] on loopback, answering each path from
/// `answers` and recording each request line it reads, and the root that
/// signed its certificate.
async fn fake(
    answers: &[(&str, &str)],
) -> (SocketAddr, reqwest::Certificate, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback takes a listener");
    serve(listener, answers)
}

fn serve(
    listener: TcpListener,
    answers: &[(&str, &str)],
) -> (SocketAddr, reqwest::Certificate, Arc<Mutex<Vec<String>>>) {
    let (root, acceptor) = authority();
    let address = listener
        .local_addr()
        .expect("a bound listener has an address");
    let answers: BTreeMap<String, String> = answers
        .iter()
        .map(|(path, answer)| ((*path).to_owned(), (*answer).to_owned()))
        .collect();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&seen);
    tokio::spawn(serve_incoming(
        incoming(listener),
        acceptor,
        answers,
        recorded,
    ));
    (address, root, seen)
}

async fn serve_incoming(
    connections: impl Stream<Item = TcpStream>,
    acceptor: TlsAcceptor,
    answers: BTreeMap<String, String>,
    recorded: Arc<Mutex<Vec<String>>>,
) {
    let mut connections = std::pin::pin!(connections);
    while let Some(socket) = connections.next().await {
        if let Ok(stream) = acceptor.accept(socket).await {
            answer(stream, &answers, &recorded).await;
        }
    }
}

#[tokio::test]
async fn the_tls_fixture_serves_the_next_connection_after_a_failed_handshake() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback listener");
    let address = listener.local_addr().expect("bound listener");
    let (root, acceptor) = authority();
    let mut invalid = TcpStream::connect(address).await.expect("test socket");
    invalid
        .write_all(b"not TLS\r\n")
        .await
        .expect("invalid handshake");
    invalid.shutdown().await.expect("end invalid handshake");
    let (first, _) = listener.accept().await.expect("first connection");
    let outbound = LocalOutbound::routed(Arc::new(FixedLookup::default()), PUBLIC, address, root);
    let genuine = tokio::spawn(async move { sent(&outbound, "https://public.test/check").await });
    let (second, _) = listener.accept().await.expect("second connection");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let answers = BTreeMap::from([(
        "/check".to_owned(),
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_owned(),
    )]);

    serve_incoming(
        stream::iter([first, second]),
        acceptor,
        answers,
        Arc::clone(&recorded),
    )
    .await;
    let response = genuine
        .await
        .expect("client completes")
        .expect("successful response");

    assert_eq!(response.body, "ok");
    assert_eq!(requests(&recorded), ["GET /check"]);
}

/// Reads one request's head from `stream`, records its method and path in
/// `recorded`, and writes the answer `answers` holds for the path.
async fn answer(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    answers: &BTreeMap<String, String>,
    recorded: &Mutex<Vec<String>>,
) {
    let mut head = Vec::new();
    let mut buffer = [0; 1024];
    while !head.windows(4).any(|end| end == b"\r\n\r\n") {
        match stream.read(&mut buffer).await {
            Ok(read @ 1..) => head.extend_from_slice(buffer.get(..read).unwrap_or_default()),
            _closed => return,
        }
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let line = text.lines().next().unwrap_or_default();
    let path = line.split(' ').nth(1).unwrap_or_default();
    let reply = answers.get(path).cloned().unwrap_or_default();
    recorded
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(text);
    let _written = stream.write_all(reply.as_bytes()).await;
    let _closed = stream.shutdown().await;
}

#[tokio::test]
async fn the_tls_fixture_only_records_a_complete_request_head() {
    let recorded = Mutex::new(Vec::new());
    let reply = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
    let answers = BTreeMap::from([("/check".to_owned(), reply.to_owned())]);

    for (request, expected_reply) in [
        ("GET /check HTTP/1.1\r\nHost: public.test\r\n", ""),
        ("GET /check HTTP/1.1\r\nHost: public.test\r\n\r\n", reply),
    ] {
        let (mut client, server) = tokio::io::duplex(1024);
        client
            .write_all(request.as_bytes())
            .await
            .expect("request bytes");
        client.shutdown().await.expect("end of request");
        answer(server, &answers, &recorded).await;
        let mut received = String::new();
        client
            .read_to_string(&mut received)
            .await
            .expect("fixture reply");
        assert_eq!(received, expected_reply);
    }
    assert_eq!(requests(&recorded), ["GET /check"]);
}

/// A redirect to `location`, as the fake writes it.
fn redirect(location: &str) -> String {
    format!(
        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
}

/// What a sent request answered, or why it was refused.
async fn sent(outbound: &LocalOutbound, url: &str) -> Result<Response, Refused> {
    outbound.send("http_request", get(url)).await
}

fn requests(seen: &Mutex<Vec<String>>) -> Vec<String> {
    seen.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|request| {
            let mut parts = request.split_whitespace();
            let method = parts.next().unwrap_or_default();
            let path = parts.next().unwrap_or_default();
            format!("{method} {path}")
        })
        .collect()
}
