//! Real credential directory, encrypted provider key and tenant registry entry.

use super::{fixture::Fixture, mint};
use af_core::clock;
use af_core::id::Uuid7;
use af_core::money::NANOS_PER_USD;
use afd_api_tenant::services::TenantPlane as _;
use afd_auth::Scope;
use afd_db::test_util::{ModelSeed, RunnerPolicy, RunnerSeed};
use afd_tenant::test_util::{Signup, sign_up};
use afd_vault::{SecretBody, SecretName};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Mutex;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// The fixture model's prices: a dollar per million input tokens, a tenth of
/// that cached, two dollars per million output tokens.
pub(super) const INPUT_NANOS_PER_MTOK: i64 = NANOS_PER_USD;
/// See [`INPUT_NANOS_PER_MTOK`].
const CACHED_INPUT_NANOS_PER_MTOK: i64 = NANOS_PER_USD / 10;
/// See [`INPUT_NANOS_PER_MTOK`].
pub(super) const OUTPUT_NANOS_PER_MTOK: i64 = 2 * NANOS_PER_USD;

/// The fixture model's context window.
const CONTEXT_CAP_TOKENS: i32 = 128_000;

/// The fixture model's saved inference settings: the Responses API at a
/// stand-in base URL, with the output limit the model-choice cases assert on.
const MODEL_INFERENCE: &str =
    r#"{"api":"responses","base_url":"https://models.example.com/v1","max_output_tokens":8192}"#;

/// The chat model's saved inference settings: chat completions, which carry no image.
const CHAT_INFERENCE: &str =
    r#"{"api":"chat","base_url":"https://models.example.com/v1","max_output_tokens":8192}"#;

pub(super) async fn account(f: &Fixture) {
    sign_up(
        &f.db,
        &Signup {
            tenant: &f.tenant,
            user: &f.owner,
            subject: f.owner.as_str(),
            email: f.owner.as_str(),
            name: "fleet-routes",
            display_name: None,
            workspace: &f.workspace,
        },
    )
    .await;
}

/// A second person with an account of their own and a membership in the
/// owner's, as an accepted invite leaves them.
pub(super) async fn member(f: &Fixture, tenant: &Uuid7) {
    let workspace = mint();
    sign_up(
        &f.db,
        &Signup {
            tenant,
            user: &f.member,
            subject: f.member.as_str(),
            email: f.member.as_str(),
            name: "fleet-routes-member",
            display_name: None,
            workspace: &workspace,
        },
    )
    .await;
    sqlx::query(
        "INSERT INTO identity.memberships (id, tenant_id, user_id, role, created_at) \
         VALUES ($1, $2, $3, $4, now())",
    )
    .bind(mint())
    .bind(&f.tenant)
    .bind(&f.member)
    .bind(afd_tenant::workspace::access::ROLE_MEMBER)
    .execute(&mut *f.db.acquire().await.expect("membership connection"))
    .await
    .expect("the member joins the owner's account");
}

pub(super) async fn model(f: &Fixture) {
    let mut connection = f.db.acquire().await.expect("model connection");
    let model = format!("workspace-model-{}", f.catalogue);
    ModelSeed::new(&f.catalogue, "openai", &model, CONTEXT_CAP_TOKENS)
        .rates(
            INPUT_NANOS_PER_MTOK,
            CACHED_INPUT_NANOS_PER_MTOK,
            OUTPUT_NANOS_PER_MTOK,
        )
        .inference(MODEL_INFERENCE)
        .insert(&mut *connection)
        .await
        .expect("seed isolated priced model");
    drop(connection);
    let raw = serde_json::value::RawValue::from_string(
        r#"{"provider":"openai","api_key":"fixture-model-key"}"#.to_owned(),
    )
    .expect("credential JSON");
    f.services(&Scope::ALL)
        .secrets()
        .create(
            &f.workspace,
            &SecretName::parse("fleet-model").expect("fixture name"),
            &SecretBody::parse(&raw).expect("fixture credential"),
            clock::now(),
        )
        .await
        .expect("seal real credential using the router's own vault");
    let mut connection = f.db.acquire().await.expect("model connection");
    sqlx::query(
        "INSERT INTO model.tenant_models(id,tenant_id,model_name,secret_id,workspace_id,selected,created_at,updated_at) \
         SELECT $1,$2,$3,s.id,$4,false,now(),now() \
           FROM vault.secrets s WHERE s.workspace_id=$4 AND s.key_name='fleet-model'",
    )
    .bind(&f.model)
    .bind(&f.tenant)
    .bind(&model)
    .bind(&f.workspace)
    .execute(&mut *connection)
    .await
    .expect("register owner's explicit model");
}

/// A second model of the owner's, routed through chat completions, registered
/// as `entry` over its own catalogue row.
pub(super) async fn chat_model(f: &Fixture, catalogue: &Uuid7, entry: &Uuid7) {
    extra_model(f, (catalogue, entry), CHAT_INFERENCE, CONTEXT_CAP_TOKENS).await;
}

/// A second model of the owner's whose window is smaller than its settings'
/// output limit, so it lists but routes nowhere.
pub(super) async fn unroutable_model(f: &Fixture, catalogue: &Uuid7, entry: &Uuid7) {
    extra_model(
        f,
        (catalogue, entry),
        MODEL_INFERENCE,
        SMALLER_THAN_OUTPUT_TOKENS,
    )
    .await;
}

/// A window under the fixture settings' 8192 output tokens.
const SMALLER_THAN_OUTPUT_TOKENS: i32 = 4_096;

async fn extra_model(
    f: &Fixture,
    (catalogue, entry): (&Uuid7, &Uuid7),
    inference: &str,
    context: i32,
) {
    let mut connection = f.db.acquire().await.expect("model connection");
    let model = format!("workspace-model-{catalogue}");
    ModelSeed::new(catalogue, "openai", &model, context)
        .rates(
            INPUT_NANOS_PER_MTOK,
            CACHED_INPUT_NANOS_PER_MTOK,
            OUTPUT_NANOS_PER_MTOK,
        )
        .inference(inference)
        .insert(&mut *connection)
        .await
        .expect("seed isolated extra model");
    sqlx::query(
        "INSERT INTO model.tenant_models(id,tenant_id,model_name,secret_id,workspace_id,selected,created_at,updated_at) \
         SELECT $1,$2,$3,s.id,$4,false,now(),now() \
           FROM vault.secrets s WHERE s.workspace_id=$4 AND s.key_name='fleet-model'",
    )
    .bind(entry)
    .bind(&f.tenant)
    .bind(&model)
    .bind(&f.workspace)
    .execute(&mut *connection)
    .await
    .expect("register owner's extra model");
}

/// Seeds an active runner + active run on `fleet`/`head_turn` so new messages
/// see a live run in progress.
pub(super) async fn live_run(f: &Fixture, fleet: &Uuid7, head_turn: &Uuid7) {
    let (runner, run_id) = (mint(), mint());
    let mut conn = f.db.acquire().await.expect("conn");
    RunnerSeed::new(
        &runner,
        afd_state::sql::RUNNER_STATUS_ACTIVE,
        RunnerPolicy {
            sandbox_tier: "firecracker",
            network_policy: "deny_all_egress",
        },
    )
    .insert(&mut *conn)
    .await
    .expect("runner");
    sqlx::query(
        "UPDATE loops.active_turns SET opened_at = now(), status = 'received' WHERE id = $1",
    )
    .bind(head_turn)
    .execute(&mut *conn)
    .await
    .expect("open turn");
    sqlx::query(
        "INSERT INTO loops.runs \
           (id, thread_id, runner_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at, \
            posture, provider, model, last_metered_at, fencing_token, run_expires_at, status, created_at, updated_at) \
         VALUES ($1, $3, $2, $3, $4, $5, $6, now(), 'platform', 'test', 'test', now(), 1, now() + interval '1 hour', 'active', now(), now())",
    )
    .bind(&run_id)
    .bind(&runner)
    .bind(fleet)
    .bind(&f.workspace)
    .bind(&f.tenant)
    .bind(head_turn)
    .execute(&mut *conn)
    .await
    .expect("run");
    sqlx::query(
        "UPDATE loops.threads SET last_runner_id = $2, active_run_id = $3, status = 'running', \
         fencing_token = 1, run_expires_at = now() + interval '1 hour', ready_at = NULL WHERE id = $1",
    )
    .bind(fleet)
    .bind(&runner)
    .bind(&run_id)
    .execute(&mut *conn)
    .await
    .expect("thread");
}

pub(super) const BOUNDARY: &str = "AfTestBoundary77";

pub(super) type MultipartPart<'a> = (&'a str, Option<&'a str>, Option<&'a str>, &'a [u8]);

pub(super) fn build_multipart(parts: &[MultipartPart<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, filename, content_type, data) in parts {
        out.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        let disp = filename.map_or_else(
            || format!("Content-Disposition: form-data; name=\"{name}\"\r\n"),
            |f| format!("Content-Disposition: form-data; name=\"{name}\"; filename=\"{f}\"\r\n"),
        );
        out.extend_from_slice(disp.as_bytes());
        if let Some(ct) = content_type {
            out.extend_from_slice(format!("Content-Type: {ct}\r\n").as_bytes());
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(data);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    out
}

struct BucketRequest {
    method: String,
    path: String,
    create_only: bool,
    has_checksum: bool,
    body: Vec<u8>,
}

async fn read_bucket_request<S: tokio::io::AsyncRead + Unpin>(
    stream: &mut S,
) -> Option<BucketRequest> {
    let (mut raw, mut buf) = (Vec::new(), [0_u8; 4096]);
    let end = loop {
        let n = stream.read(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&raw[..end]).to_string();
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or_default().split_whitespace();
    let method = first.next().unwrap_or_default().to_owned();
    let path = first
        .next()
        .unwrap_or_default()
        .split('?')
        .next()
        .unwrap_or_default()
        .to_owned();
    let (mut len, mut create_only, mut has_checksum) = (0_usize, false, false);
    for (k, v) in lines.filter_map(|l| l.split_once(':')) {
        if k.eq_ignore_ascii_case("content-length") {
            len = v.trim().parse().unwrap_or(0);
        } else if k.eq_ignore_ascii_case("if-none-match") && v.trim() == "*" {
            create_only = true;
        } else if k.eq_ignore_ascii_case("x-amz-checksum-sha256") {
            has_checksum = true;
        }
    }
    while raw.len() < end + len {
        let Ok(n) = stream.read(&mut buf).await else {
            break;
        };
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
    }
    let body = raw.get(end..end + len).unwrap_or_default().to_vec();
    Some(BucketRequest {
        method,
        path,
        create_only,
        has_checksum,
        body,
    })
}

fn dispatch_bucket_request(
    req: BucketRequest,
    objects: &Mutex<BTreeMap<String, Vec<u8>>>,
) -> (u16, Vec<u8>) {
    match req.method.as_str() {
        "PUT" if req.has_checksum => (400, Vec::new()),
        "PUT" => {
            let mut map = objects.lock().expect("map");
            if req.create_only && map.contains_key(&req.path) {
                (412, Vec::new())
            } else {
                map.insert(req.path, req.body);
                (200, Vec::new())
            }
        }
        "GET" => objects
            .lock()
            .expect("map")
            .get(&req.path)
            .cloned()
            .map_or((404, Vec::new()), |b| (200, b)),
        "DELETE" => {
            objects.lock().expect("map").remove(&req.path);
            (204, Vec::new())
        }
        "POST" => {
            let text = String::from_utf8_lossy(&req.body);
            let mut map = objects.lock().expect("map");
            let mut xml =
                String::from("<DeleteResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">");
            for chunk in text.split("<Key>").skip(1) {
                if let Some((key, _)) = chunk.split_once("</Key>") {
                    map.remove(&format!("/route-test/{key}"));
                    let _res = write!(xml, "<Deleted><Key>{key}</Key></Deleted>");
                }
            }
            xml.push_str("</DeleteResult>");
            (200, xml.into_bytes())
        }
        _ => (200, Vec::new()),
    }
}

pub(super) async fn serve_bucket_conn<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut S,
    objects: &Mutex<BTreeMap<String, Vec<u8>>>,
) {
    let Some(req) = read_bucket_request(stream).await else {
        return;
    };
    let (status, out) = dispatch_bucket_request(req, objects);
    let reply = format!(
        "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nETag: \"e\"\r\nConnection: close\r\n\r\n",
        out.len()
    );
    let _res = stream.write_all(reply.as_bytes()).await;
    if !out.is_empty() {
        let _res = stream.write_all(&out).await;
    }
    let _res = stream.shutdown().await;
}
