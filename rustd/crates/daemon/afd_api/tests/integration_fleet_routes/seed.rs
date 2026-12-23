//! Real credential directory, encrypted provider key and tenant registry entry.

use super::{fixture::Fixture, mint};
use af_core::clock;
use af_core::id::Uuid7;
use af_core::money::NANOS_PER_USD;
use afd_api_tenant::services::TenantPlane as _;
use afd_auth::Scope;
use afd_db::test_util::{ModelSeed, RunnerPolicy, RunnerSeed};
use afd_tenant::test_util::{Signup, sign_up};
use afd_vault::{Kind, SecretBody, SecretName};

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
            &SecretBody::parse(&raw, Kind::ProviderKey).expect("fixture credential"),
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
pub(super) async fn live_run(f: &Fixture, fleet: &Uuid7, head_turn: &Uuid7) -> (String, Uuid7) {
    use afd_auth::{credential::Presented, directory::Digest};
    let (runner, run_id) = (mint(), mint());
    let token = format!("agt_r{}{}", mint(), mint()).replace('-', "");
    let digest = Digest::of(&Presented::new(&token).expect("runner credential"));
    let mut conn = f.db.acquire().await.expect("conn");
    RunnerSeed::new(
        &runner,
        afd_state::sql::RUNNER_STATUS_ACTIVE,
        RunnerPolicy {
            sandbox_tier: "firecracker",
            network_policy: "deny_all_egress",
        },
    )
    .token_hash(digest.as_str())
    .insert(&mut *conn)
    .await
    .expect("runner");
    sqlx::query(
        "UPDATE loops.active_turns SET run_fence = 1, opened_at = now(), status = 'received' WHERE id = $1",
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
    (token, run_id)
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
