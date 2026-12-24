//! Loopback identity-provider HTTP stub shared by `identity` and `plane` unit tests.
#![expect(
    clippy::expect_used,
    reason = "test stub: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use afd_api_tenant::services::TenantKeys as _;
use afd_auth::api_key::ApiKeyVerifier as _;
use afd_auth::capability::CapabilitySource as _;
use afd_auth::credential::Presented;
use afd_auth::principal::Subject;
use afd_tenant::apikey::{ApiKeySort, Deactivation, KeyId, KeyName, MintRequest};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

/// Counters and scripted error switch for the loopback Clerk Backend API stub.
#[derive(Default)]
pub(crate) struct IdentityStubState {
    pub(crate) capability_hits: AtomicUsize,
    pub(crate) verify_hits: AtomicUsize,
    pub(crate) list_500: AtomicBool,
}

/// Spawns a loopback stub serving `/users/{subject}` and `/api_keys/*`.
pub(crate) async fn spawn_identity_stub(
    state: Arc<IdentityStubState>,
    subject: &'static str,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let st = Arc::clone(&state);
            tokio::spawn(async move {
                let head = read_head(&mut stream).await;
                let mut parts = head.lines().next().unwrap_or("").split_whitespace();
                let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                let (status, body) = route_stub(&st, subject, method, path);
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                drop(stream.write_all(resp.as_bytes()).await);
                drop(stream.shutdown().await);
            });
        }
    });
    (format!("http://{addr}"), handle)
}

async fn read_head(stream: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut byte = [0_u8; 1];
    while buf.len() < 8192 && stream.read_exact(&mut byte).await.is_ok() {
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let content_len = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0)
        .min(65_536);
    if content_len > 0 {
        let mut discard = vec![0_u8; content_len];
        drop(stream.read_exact(&mut discard).await);
    }
    head
}

fn route_stub(state: &IdentityStubState, subject: &str, method: &str, path: &str) -> (u16, String) {
    if method == "GET" && path.starts_with("/users/") {
        state.capability_hits.fetch_add(1, Ordering::SeqCst);
        return (
            200,
            r#"{"public_metadata":{"scopes":"fleet:read"}}"#.to_owned(),
        );
    }
    if method == "POST" && path == "/api_keys/verify" {
        state.verify_hits.fetch_add(1, Ordering::SeqCst);
        return (200, api_key_json("ak_1", "k", subject, false));
    }
    if method == "GET" && path.starts_with("/api_keys?") {
        return if state.list_500.load(Ordering::SeqCst) {
            (500, r#"{"errors":[]}"#.to_owned())
        } else {
            (200, r#"{"data":[],"total_count":0}"#.to_owned())
        };
    }
    if method == "POST" && path == "/api_keys" {
        return (409, r#"{"errors":[]}"#.to_owned());
    }
    if method == "GET"
        && let Some(reply) = api_key_lookup_reply(subject, path)
    {
        return reply;
    }
    (404, "{}".to_owned())
}

fn api_key_lookup_reply(subject: &str, path: &str) -> Option<(u16, String)> {
    match path {
        "/api_keys/ak_1" => Some((200, api_key_json("ak_1", "k", subject, false))),
        "/api_keys/ak_revoked" => Some((200, api_key_json("ak_revoked", "r", subject, true))),
        "/api_keys/ak_active" => Some((200, api_key_json("ak_active", "a", subject, false))),
        _ => None,
    }
}

fn api_key_json(id: &str, name: &str, subject: &str, revoked: bool) -> String {
    format!(
        r#"{{"id":"{id}","name":"{name}","subject":"{subject}","revoked":{revoked},"expired":false,"created_at":1700000000000}}"#
    )
}

pub(crate) fn stub_identity_config(api_base: String) -> crate::preflight::IdentityConfig {
    crate::preflight::IdentityConfig {
        provider: crate::preflight::IdentityProvider::Clerk(crate::preflight::ClerkConfig {
            api_base: api_base.into(),
            secret: afd_identity::ProviderSecret::new("fixture-secret").expect("secret"),
        }),
        issuer: "https://identity.example.test".into(),
        audience: "agentsfleet".into(),
        client_id: None,
        mcp: None,
        jwks_url: None,
        transport: afd_identity::Transport::Direct,
    }
}

#[tokio::test]
async fn configured_evictions_force_upstream_refetch_on_both_seams() {
    let state = Arc::new(IdentityStubState::default());
    let (base, task) = spawn_identity_stub(Arc::clone(&state), "user_evict").await;
    let db = afd_db::test_util::unreachable_db();
    let identity = super::Identity::open(
        &stub_identity_config(base),
        super::Timing::default(),
        &db,
        af_crypto::entropy::Entropy::new(),
    )
    .await
    .expect("clerk identity opens");
    let subject = Subject::new("user_evict").expect("subject");
    let presented = Presented::new("ak_live_secret").expect("presented");

    assert!(
        !identity
            .capabilities(&subject)
            .await
            .expect("cap 1")
            .is_empty()
    );
    assert!(
        !identity
            .capabilities(&subject)
            .await
            .expect("cap 2")
            .is_empty()
    );
    assert_eq!(state.capability_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        identity
            .verify_api_key(&presented)
            .await
            .expect("key 1")
            .id
            .as_ref(),
        "ak_1"
    );
    assert_eq!(
        identity
            .verify_api_key(&presented)
            .await
            .expect("key 2")
            .id
            .as_ref(),
        "ak_1"
    );
    assert_eq!(state.verify_hits.load(Ordering::SeqCst), 1);

    identity.evict_subject(&subject).await;

    assert!(
        !identity
            .capabilities(&subject)
            .await
            .expect("cap 3")
            .is_empty()
    );
    assert_eq!(state.capability_hits.load(Ordering::SeqCst), 2);
    assert_eq!(
        identity
            .verify_api_key(&presented)
            .await
            .expect("key 3")
            .id
            .as_ref(),
        "ak_1"
    );
    assert_eq!(state.verify_hits.load(Ordering::SeqCst), 2);
    task.abort();
}

#[tokio::test]
async fn tenant_keys_maps_every_provider_error_to_its_tenant_code() {
    let state = Arc::new(IdentityStubState::default());
    let (base, task) = spawn_identity_stub(Arc::clone(&state), "user_err").await;
    let db = afd_db::test_util::unreachable_db();
    let keys = super::Identity::open(
        &stub_identity_config(base),
        super::Timing::default(),
        &db,
        af_crypto::entropy::Entropy::new(),
    )
    .await
    .expect("clerk identity opens");
    let subject = Subject::new("user_err").expect("subject");
    let req = MintRequest {
        subject: &subject,
        name: KeyName::parse("ci").expect("name"),
    };
    let mint_err = keys
        .mint(&req, af_core::clock::now())
        .await
        .expect_err("409");
    assert_eq!(mint_err.code(), af_core::error_code::APIKEY_NAME_TAKEN);

    let missing = KeyId::parse("ak_missing").expect("id");
    let not_found = keys.delete(&subject, missing).await.expect_err("404");
    assert_eq!(not_found.code(), af_core::error_code::APIKEY_NOT_FOUND);

    let revoked = KeyId::parse("ak_revoked").expect("id");
    let deactivate = Deactivation::parse(false).expect("d");
    let already = keys
        .revoke(&subject, revoked, deactivate)
        .await
        .expect_err("revoked");
    assert_eq!(already.code(), af_core::error_code::APIKEY_ALREADY_REVOKED);

    let active = KeyId::parse("ak_active").expect("id");
    let active_err = keys.delete(&subject, active).await.expect_err("active");
    assert_eq!(
        active_err.code(),
        af_core::error_code::APIKEY_MUST_REVOKE_FIRST
    );

    state.list_500.store(true, Ordering::SeqCst);
    let page = af_core::paging::Page::<ApiKeySort> {
        limit: 10,
        sort: ApiKeySort::CreatedDescending,
        cursor: None,
    };
    let list_err = keys.list(&subject, &page).await.expect_err("500");
    assert_eq!(list_err.code(), af_core::error_code::AUTH_UNAVAILABLE);
    task.abort();
}
