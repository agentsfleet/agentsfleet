//! Real credential directory, encrypted provider key and tenant registry entry.

use super::{fixture::Fixture, mint};
use af_core::clock;
use af_core::id::Uuid7;
use af_core::money::NANOS_PER_USD;
use afd_api_tenant::services::TenantPlane as _;
use afd_auth::Scope;
use afd_db::test_util::{ApiKeySeed, ModelSeed};
use afd_tenant::test_util::{Signup, sign_up};
use afd_vault::{SecretBody, SecretName};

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

pub(super) async fn account(f: &Fixture, digest: &str) {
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
    // The account's API key, the credential the router's requests present.
    ApiKeySeed::new(&mint(), &f.tenant, digest, f.owner.as_str())
        .insert(&mut *f.db.acquire().await.expect("seed connection"))
        .await
        .expect("seed authenticated account");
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
