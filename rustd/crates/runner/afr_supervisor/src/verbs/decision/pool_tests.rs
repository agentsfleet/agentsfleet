//! Preflight refusals and pooled HTTP client initialization for decision dispatches.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use af_wire::decision::{DecisionApi, DecisionCapabilities, DecisionProfile};
use axum::body::{Body, to_bytes};
use http::{HeaderValue, Response, StatusCode, header::CONTENT_TYPE};
use hyper::{body::Incoming, service::service_fn};
use hyper_util::rt::TokioIo;
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

use super::tests::{ID, request};
use super::*;

type TestResult<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const FIXTURE_HOST: &str = "decision.fixture.test";
const OK_BODY: &[u8] =
    br#"{"model":"fixture-model","usage":{"input_tokens":10,"output_tokens":5},"answers":{}}"#;

fn dispatch_to(
    endpoint: &str,
    api: DecisionApi,
    expires_at: jiff::Timestamp,
) -> TestResult<DecisionDispatch<'static>> {
    let req = request()?.into_inner();
    Ok(DecisionDispatch {
        assessment_id: ID.to_owned(),
        attempt: 0,
        expires_at,
        api_key: std::borrow::Cow::Borrowed("fixture-key"),
        assignment: af_wire::decision::DecisionAssignment {
            revision_id: ID.to_owned(),
            profile: DecisionProfile {
                model_id: ID.to_owned(),
                revision: "reviewed".to_owned(),
                api,
                endpoint: endpoint.to_owned(),
                model: "fixture-model".to_owned(),
                capabilities: DecisionCapabilities {
                    noul: true,
                    choice: true,
                    score: true,
                },
                input_max_bytes: 24576,
            },
            goal: af_wire::decision::GoalDecisionPolicy {
                questions_revision: "dt-goal-v1".to_owned(),
                statement_min_bps: 7000,
                continue_action: af_wire::decision::DecisionThreshold {
                    probability_bps: 7000,
                    confidence_bps: 7000,
                },
                wait: af_wire::decision::DecisionThreshold {
                    probability_bps: 7000,
                    confidence_bps: 7000,
                },
            },
        },
        request: req,
    })
}

fn loopback_dispatch(
    api: DecisionApi,
    expires_at: jiff::Timestamp,
) -> TestResult<DecisionDispatch<'static>> {
    dispatch_to("https://127.0.0.1:1/v1/systemone", api, expires_at)
}

struct KeepAliveHttpsServer {
    endpoint: String,
    cert: reqwest::Certificate,
    addr: SocketAddr,
    connections: Arc<AtomicUsize>,
    requests: Arc<AtomicUsize>,
    stop: oneshot::Sender<()>,
    worker: JoinHandle<TestResult>,
}

impl KeepAliveHttpsServer {
    async fn start() -> TestResult<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let (cert, acceptor) = fixture_tls()?;
        let (stop, stopped) = oneshot::channel();
        let connections = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(AtomicUsize::new(0));
        let worker = tokio::spawn(serve_keep_alive(
            listener,
            acceptor,
            stopped,
            Arc::clone(&connections),
            Arc::clone(&requests),
        ));
        Ok(Self {
            endpoint: format!("https://{FIXTURE_HOST}:{}/v1/systemone", addr.port()),
            cert,
            addr,
            connections,
            requests,
            stop,
            worker,
        })
    }

    fn build_client(&self) -> Result<reqwest::Client, af_providers::Error> {
        #[expect(
            clippy::disallowed_methods,
            reason = "unit test pins synthetic hostname to local keep-alive TLS fixture"
        )]
        reqwest::Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .add_root_certificate(self.cert.clone())
            .resolve(FIXTURE_HOST, self.addr)
            .build()
            .map_err(|source| af_providers::Error::lost(source.without_url()))
    }

    async fn finish(self) -> TestResult<(usize, usize)> {
        self.stop
            .send(())
            .map_err(|()| "keep-alive fixture server stopped early")?;
        tokio::time::timeout(Duration::from_secs(5), self.worker).await???;
        Ok((
            self.connections.load(Ordering::SeqCst),
            self.requests.load(Ordering::SeqCst),
        ))
    }
}

fn fixture_tls() -> TestResult<(reqwest::Certificate, TlsAcceptor)> {
    let mut authority = CertificateParams::new(Vec::<String>::new())?;
    authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let issuer = CertifiedIssuer::self_signed(authority, KeyPair::generate()?)?;
    let key = KeyPair::generate()?;
    let leaf = CertificateParams::new(vec![FIXTURE_HOST.to_owned()])?.signed_by(&key, &issuer)?;
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(
        vec![leaf.der().clone()],
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
    )?;
    Ok((
        reqwest::Certificate::from_der(issuer.der())?,
        TlsAcceptor::from(Arc::new(config)),
    ))
}

async fn serve_keep_alive(
    listener: TcpListener,
    acceptor: TlsAcceptor,
    mut stopped: oneshot::Receiver<()>,
    connections: Arc<AtomicUsize>,
    requests: Arc<AtomicUsize>,
) -> TestResult {
    let mut workers = tokio::task::JoinSet::new();
    loop {
        let (socket, _) = tokio::select! {
            _ = &mut stopped => {
                workers.shutdown().await;
                return Ok(());
            },
            accepted = listener.accept() => accepted?,
        };
        connections.fetch_add(1, Ordering::SeqCst);
        let stream = acceptor.accept(socket).await?;
        let requests = Arc::clone(&requests);
        workers.spawn(async move {
            let service = service_fn(move |request: hyper::Request<Incoming>| {
                let requests = Arc::clone(&requests);
                async move {
                    requests.fetch_add(1, Ordering::SeqCst);
                    let Ok(_body) = to_bytes(Body::new(request.into_body()), 1024 * 1024).await
                    else {
                        return Ok(Response::new(Body::empty()));
                    };
                    let mut response = Response::new(Body::from(OK_BODY));
                    *response.status_mut() = StatusCode::OK;
                    response
                        .headers_mut()
                        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
                    Ok::<_, Infallible>(response)
                }
            });
            let _closed = hyper::server::conn::http1::Builder::new()
                .keep_alive(true)
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

#[tokio::test]
async fn physical_refuses_expired_and_invalid_dispatches_before_pooling() -> TestResult {
    for api in [
        DecisionApi::Typesafe,
        DecisionApi::Openai,
        DecisionApi::Perplexity,
        DecisionApi::Cloudflare,
    ] {
        let dispatch = loopback_dispatch(api, af_core::clock::now())?;
        assert!(progress_of(ID, &dispatch).provider.is_some());
    }

    let stop = tokio_util::sync::CancellationToken::new();
    let pool = OnceLock::new();
    let timeouts = DecisionTimeouts::DEFAULT;
    let future = af_core::clock::after(af_core::clock::now(), Duration::from_secs(5));

    let expired = loopback_dispatch(DecisionApi::Typesafe, af_core::clock::now())?;
    assert!(matches!(
        physical(&pool, expired, timeouts, &stop).await,
        DecisionReceipt::NotSent { .. }
    ));

    let mut bad_profile = loopback_dispatch(DecisionApi::Typesafe, future)?;
    bad_profile.assignment.profile.model.clear();
    assert!(matches!(
        physical(&pool, bad_profile, timeouts, &stop).await,
        DecisionReceipt::NotSent { .. }
    ));

    let mut bad_req = loopback_dispatch(DecisionApi::Typesafe, future)?;
    bad_req.request.questions.clear();
    assert!(matches!(
        physical(&pool, bad_req, timeouts, &stop).await,
        DecisionReceipt::NotSent { .. }
    ));
    Ok(())
}

#[tokio::test]
async fn physical_refuses_loopback_and_initializes_the_shared_pool_once() -> TestResult {
    let stop = tokio_util::sync::CancellationToken::new();
    let pool = OnceLock::new();
    let timeouts = DecisionTimeouts::DEFAULT;
    let future = af_core::clock::after(af_core::clock::now(), Duration::from_secs(5));

    for _ in 0..2 {
        let dispatch = loopback_dispatch(DecisionApi::Typesafe, future)?;
        let receipt = physical(&pool, dispatch, timeouts, &stop).await;
        assert!(matches!(
            receipt,
            DecisionReceipt::NotSent {
                cause: DecisionNotSentCause::Preflight
            }
        ));
    }
    assert!(pool.get().is_some());
    Ok(())
}

async fn send_over(
    http: reqwest::Client,
    endpoint: &str,
    future: jiff::Timestamp,
    stop: &tokio_util::sync::CancellationToken,
) -> TestResult {
    let dispatch = dispatch_to(endpoint, DecisionApi::Typesafe, future)?;
    let profile = garde::Unvalidated::new(dispatch.assignment.profile).validate()?;
    let req = garde::Unvalidated::new(dispatch.request).validate()?;
    let client = DecisionClient::with_client(
        http,
        profile,
        SecretString::new(dispatch.api_key.into_owned()),
    );
    let receipt = execute_call(client, req, future, stop).await;
    assert!(matches!(receipt, DecisionReceipt::Provider { .. }));
    Ok(())
}

#[tokio::test]
async fn pooled_http_reuses_one_connection_across_concurrent_init_and_repeated_dispatches()
-> TestResult {
    let server = Arc::new(KeepAliveHttpsServer::start().await?);
    let pool = Arc::new(OnceLock::new());
    let barrier = Arc::new(tokio::sync::Barrier::new(4));
    let mut tasks = Vec::new();
    for _ in 0..4 {
        let pool = Arc::clone(&pool);
        let barrier = Arc::clone(&barrier);
        let server = Arc::clone(&server);
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            pooled_http_with(&pool, || server.build_client())
        }));
    }
    let mut clients = Vec::with_capacity(4);
    for task in tasks {
        clients.push(task.await??);
    }

    let stop = tokio_util::sync::CancellationToken::new();
    let future = af_core::clock::after(af_core::clock::now(), Duration::from_secs(5));
    for http in clients {
        send_over(http, &server.endpoint, future, &stop).await?;
        tokio::task::yield_now().await;
    }
    for _ in 0..2 {
        let dispatch = dispatch_to(&server.endpoint, DecisionApi::Typesafe, future)?;
        let receipt = physical(&pool, dispatch, DecisionTimeouts::DEFAULT, &stop).await;
        assert!(matches!(receipt, DecisionReceipt::Provider { .. }));
        tokio::task::yield_now().await;
    }

    let server = Arc::try_unwrap(server).map_err(|_shared| "server handle still shared")?;
    let (connections, requests) = server.finish().await?;
    assert_eq!(requests, 6);
    assert_eq!(
        connections, 1,
        "concurrent init callers and repeated physical dispatches must reuse one keep-alive connection"
    );
    Ok(())
}
