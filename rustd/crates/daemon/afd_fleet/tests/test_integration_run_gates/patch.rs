//! A person's patch moves a fleet's model or opens its network, and the
//! fleet's next run is delivered with the change.
//!
//! Each case issues a real run through the gate chain, patches the fleet
//! through the store the `PATCH F` route calls, queues the person's next
//! message and reads the policy that message's run is delivered.

use super::access::Live;
use super::*;

use af_crypto::entropy::Entropy;
use af_wire::reasoning::{Choice, Effort};
use af_wire::subagent_verb::WorkspaceMode;
use afd_api_wire::fleet::PatchFleetRequest;
use afd_credential::provider::PLATFORM_MODEL_REF;
use afd_db::test_util::{ModelSeed, UserSeed, mint_id};
use afd_fleet::{run::write_fence::WriteFence, subagent::InvokeSubagent};
use afd_fleet_lifecycle::{Access, Creations, types::SavedFleet};
use serde_json::{Value, json};

use crate::seed::MODEL;

/// The catalogue model a patch moves the fleet onto, beside the platform
/// default's [`MODEL`].
const OTHER_PROVIDER: &str = "blazeinfer";
const OTHER_MODEL: &str = "deepseek-ai/deepseek-v4.1-flash-1214";
const OTHER_INFERENCE: &str =
    r#"{"api":"chat","base_url":"https://blaze.e2enetworks.net/v1","max_output_tokens":8192}"#;

/// The vault entry the moved-to model reads its key from, and the key.
const OTHER_MODEL_SECRET: &str = "fleet-other-model";
const OTHER_MODEL_KEY: &str = "sk-other-fixture-not-a-credential";

/// The stored kind of the receipt a model change writes to the fleet.
const MODEL_CHANGED: &str = "model_changed";

/// The account's own registration of one catalogue model.
const TENANT_MODEL: &str = "INSERT INTO model.tenant_models \
    (id, tenant_id, model_name, secret_id, workspace_id, selected, created_at, updated_at) \
    SELECT $1, $2, $3, s.id, $5, false, now(), now() \
      FROM vault.secrets s \
     WHERE s.workspace_id = $5 AND s.key_name = $4";

/// A signed-in person of the live fleet's account, patching through the
/// store the route calls.
struct Person {
    subject: String,
    creations: Creations,
}

impl Person {
    async fn sign_in(fixtures: &Fixtures, live: &Live) -> Self {
        let id = mint_id();
        UserSeed::new(&id, &live.ready.tenant, id.as_str(), id.as_str())
            .insert(&mut *fixtures.database.acquire().await.expect("a connection"))
            .await
            .expect("the person seeds");
        let turns = afd_turns::Turns::new(
            fixtures.database.clone(),
            fixtures.bus().clone(),
            Entropy::new(),
        );
        Self {
            subject: id.as_str().to_owned(),
            creations: Creations::new(fixtures.database.clone(), Entropy::new(), turns),
        }
    }

    /// Applies `change` to the live fleet under the tag it reads first, and
    /// answers that tag beside the patched fleet.
    async fn patch(&self, live: &Live, change: PatchFleetRequest) -> (String, SavedFleet) {
        let access = Access {
            workspace: &live.workspace,
            subject: &self.subject,
            verified: None,
        };
        let read = self
            .creations
            .read(access, &live.ready.fleet)
            .await
            .expect("the person reads the fleet");
        let valid = garde::Unvalidated::new(change)
            .validate()
            .expect("a patch inside its bounds");
        let patched = self
            .creations
            .patch(access, &live.ready.fleet, Some(&read.etag), &valid)
            .await
            .expect("the person's patch is taken");
        (read.etag, patched)
    }
}

/// A patch that changes nothing but what the caller sets.
const fn unchanged() -> PatchFleetRequest {
    PatchFleetRequest {
        reasoning_effort: None,
        status: None,
        name: None,
        model_ref: None,
        http_egress: None,
        package_domains: None,
    }
}

/// Registers [`OTHER_MODEL`] for the live fleet's account, priced and keyed,
/// and answers the entry a patch names.
async fn other_model(fixtures: &Fixtures, live: &Live) -> Uuid7 {
    ModelSeed::new(&mint_id(), OTHER_PROVIDER, OTHER_MODEL, CONTEXT_CAP_TOKENS)
        .inference(OTHER_INFERENCE)
        .insert(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("the effort-enabled model is priced");
    let key = json!({"provider": OTHER_PROVIDER, "api_key": OTHER_MODEL_KEY});
    fixtures
        .store_secret_kind(
            &live.workspace,
            OTHER_MODEL_SECRET,
            afd_vault::Kind::ProviderKey,
            &key,
        )
        .await;
    let entry = mint_id();
    sqlx::query(TENANT_MODEL)
        .bind(&entry)
        .bind(&live.ready.tenant)
        .bind(OTHER_MODEL)
        .bind(OTHER_MODEL_SECRET)
        .bind(&live.workspace)
        .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("the account registers the model");
    entry
}

/// Queues the person's next message behind the live run.
async fn next_message(fixtures: &Fixtures, live: &Live) {
    crate::queue::enqueue(
        &fixtures.database,
        &live.ready.fleet,
        &live.workspace,
        ACTOR,
        EVENT_TYPE_CHAT,
        REQUEST_JSON,
        fixtures.enrolled_at(),
    )
    .await;
}

/// One string a delivered payload carries at `pointer`.
fn text<'a>(payload: &'a Value, pointer: &str) -> Option<&'a str> {
    payload.pointer(pointer).and_then(Value::as_str)
}

// Value: protects=moving a fleet to another eligible model is one patch that
// stores the model, writes one receipt, and hands the fleet's next run the new
// model and its key; fails_when=the patch skips the receipt, writes two,
// leaves the old model, or the run path resolves a model the patch did not
// store; seam=`Creations::patch` and the gate chain's delivery over live
// Postgres and NATS.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_model_change_is_one_patch() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    assert_eq!(text(&live.payload, "/policy/context/model"), Some(MODEL));
    assert_eq!(text(&live.payload, "/policy/reasoning_effort"), None);
    let entry = other_model(&fixtures, &live).await;
    let person = Person::sign_in(&fixtures, &live).await;

    let change = PatchFleetRequest {
        model_ref: Some(entry.to_string()),
        reasoning_effort: Some(Choice::Level(Effort::Max)),
        ..unchanged()
    };
    let (before, patched) = person.patch(&live, change).await;
    next_message(&fixtures, &live).await;
    let next = live
        .next(&fixtures)
        .await
        .expect("the person's next message is delivered");

    assert_eq!(patched.model_ref, entry.to_string());
    assert_ne!(patched.etag, before, "the patch moves the tag");
    let receipts: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM loops.done_turns WHERE fleet_id = $1 AND kind = $2",
    )
    .bind(&live.ready.fleet)
    .bind(MODEL_CHANGED)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("the fleet's receipts");
    assert_eq!(receipts, 1, "one model change, one receipt");
    assert_eq!(text(&next, "/policy/context/model"), Some(OTHER_MODEL));
    assert_eq!(text(&next, "/policy/provider"), Some(OTHER_PROVIDER));
    assert_eq!(text(&next, "/policy/api_key"), Some(OTHER_MODEL_KEY));
    assert_eq!(text(&next, "/policy/reasoning_effort"), Some("max"));
    fixtures.cleanup().await;
}

#[tokio::test]
async fn a_subagent_on_another_model_does_not_inherit_the_fleets_effort() {
    let fixtures = Fixtures::create_isolated().await;
    let live = Live::issue(&fixtures).await;
    let entry = other_model(&fixtures, &live).await;
    Person::sign_in(&fixtures, &live)
        .await
        .patch(
            &live,
            PatchFleetRequest {
                model_ref: Some(entry.to_string()),
                reasoning_effort: Some(Choice::Level(Effort::Max)),
                ..unchanged()
            },
        )
        .await;

    let runner = &live.ready.runner;
    let run = live.run_id();
    let fence = live.fencing_token();
    let standing = fixtures
        .plane()
        .standing(runner, run.clone(), fence)
        .await
        .expect("the parent run is active");
    let child = fixtures
        .runs()
        .invoke_subagent(
            &standing,
            InvokeSubagent {
                type_name: None,
                role: "Review",
                prompt: "Review the changes",
                model: None,
                workspace: WorkspaceMode::Inherit,
            },
            &WriteFence::new(runner.clone(), run, fence),
            fixtures.enrolled_at(),
        )
        .await
        .expect("spawn a child lane");

    // Exercise assignment with a saved model reference on the child lane.
    sqlx::query("UPDATE loops.threads SET model_override = $2 WHERE id = $1")
        .bind(&child.conversation_id)
        .bind(PLATFORM_MODEL_REF)
        .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("the child has a different model from the fleet");
    let delivered = live
        .next(&fixtures)
        .await
        .expect("the child can run on the selected model");
    assert_eq!(
        text(&delivered, "/subagent/lane_id"),
        Some(child.conversation_id.as_str())
    );
    assert_eq!(text(&delivered, "/policy/context/model"), Some(MODEL));
    assert_eq!(text(&delivered, "/policy/reasoning_effort"), None);
    fixtures.cleanup().await;
}

// Value: protects=a person's `PATCH F {http_egress:...}` transitions reach the
// fleet's next run in both directions (`public -> restricted -> public`);
// fails_when=the policy build reads the network from anywhere but the patched
// row, or the patch stores it nowhere the build reads; seam=`Creations::patch`
// and the gate chain's delivery over live Postgres and NATS.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_public_fleets_next_run_holds_a_public_network() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    let egress = "/policy/network_policy/http_egress";
    assert_eq!(text(&live.payload, egress), Some("public"));
    let person = Person::sign_in(&fixtures, &live).await;

    for (target, expected) in [
        (af_wire::policy::HttpEgress::Restricted, "restricted"),
        (af_wire::policy::HttpEgress::Public, "public"),
    ] {
        let change = PatchFleetRequest {
            http_egress: Some(target),
            ..unchanged()
        };
        let (_, patched) = person.patch(&live, change).await;
        next_message(&fixtures, &live).await;
        let next = live
            .next(&fixtures)
            .await
            .expect("the person's next message is delivered");

        assert_eq!(patched.http_egress, target);
        assert_eq!(text(&next, egress), Some(expected));
    }
    fixtures.cleanup().await;
}
