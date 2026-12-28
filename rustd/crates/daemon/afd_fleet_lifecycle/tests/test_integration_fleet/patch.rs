//! A fleet's model is a field a person patches, checked as a create checks it.
//!
//! A change that is taken, and the next run it reaches, is proven where a run
//! can be delivered: `afd_fleet`'s run-gate suite.

use af_core::error_code;
use af_core::id::Uuid7;
use af_wire::policy::HttpEgress;
use af_wire::reasoning::{Choice, Effort, Reset};
use afd_api_wire::fleet::{CreateFleetRequest, PatchFleetRequest, PatchStatus};
use afd_credential::provider::PLATFORM_MODEL_REF;
use afd_fleet_lifecycle::types::SavedFleet;

use super::fixture::{Fixture, now, patch, valid};
use super::mint;

/// The stored kind of the receipt a model change writes to the fleet.
const MODEL_CHANGED: &str = "model_changed";

/// A fleet the owner created on the fixture's model.
async fn created(f: &Fixture) -> SavedFleet {
    f.creations
        .create(f.access(), &valid(f.request(&mint())), now())
        .await
        .expect("the owner creates a fleet")
        .fleet
}

/// How many model-change receipts `fleet` holds.
async fn model_changes(f: &Fixture, fleet: &Uuid7) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM loops.done_turns WHERE fleet_id = $1 AND kind = $2")
        .bind(fleet)
        .bind(MODEL_CHANGED)
        .fetch_one(&mut *f.connection().await)
        .await
        .expect("the fleet's receipts")
}

#[tokio::test]
async fn effort_saves_with_the_model_and_resets_without_overriding_the_default() {
    let f = Fixture::isolated().await;
    let selected = mint();
    super::seed::effort_model(&f, &mint(), &selected).await;
    let SavedFleet { id, etag, .. } = created(&f).await;
    let chosen = f
        .creations
        .patch(
            f.access(),
            &id,
            Some(&etag),
            &valid(PatchFleetRequest {
                model_ref: Some(selected.to_string()),
                reasoning_effort: Some(Choice::Level(Effort::Max)),
                ..patch()
            }),
        )
        .await
        .expect("the model and effort save together");
    assert_eq!(chosen.reasoning_effort, Some(Effort::Max));
    let refused = f
        .creations
        .patch(
            f.access(),
            &id,
            Some(&chosen.etag),
            &valid(PatchFleetRequest {
                reasoning_effort: Some(Choice::Level(Effort::Medium)),
                ..patch()
            }),
        )
        .await
        .expect_err("unsupported effort leaves the fleet alone");
    assert_eq!(refused.code(), error_code::INVALID_REQUEST);
    let reset = f
        .creations
        .patch(
            f.access(),
            &id,
            Some(&chosen.etag),
            &valid(PatchFleetRequest {
                reasoning_effort: Some(Choice::Inherit(Reset::Default)),
                ..patch()
            }),
        )
        .await
        .expect("reset clears the saved effort");
    assert_eq!(
        (reset.model_ref, reset.reasoning_effort),
        (chosen.model_ref, None)
    );
    f.cleanup().await;
}

#[tokio::test]
async fn stale_platform_effort_blocks_creation_but_allows_clearing_an_override() {
    let f = Fixture::isolated().await;
    let catalogue = mint();
    super::seed::effort_model(&f, &catalogue, &mint()).await;
    sqlx::query(
        "INSERT INTO model.platform_defaults \
           (provider, source_workspace_id, active, platform_model_id, reasoning_effort, created_at, updated_at) \
         SELECT provider, $2, true, id, 'max', now(), now() FROM model.platform_models WHERE id = $1",
    )
    .bind(&catalogue)
    .bind(&f.workspace)
    .execute(&mut *f.connection().await)
    .await
    .expect("activate the reviewed platform model with a shared effort");
    let request = CreateFleetRequest {
        model_ref: Some(PLATFORM_MODEL_REF.into()),
        reasoning_effort: Some(Effort::Low),
        ..f.request(&mint())
    };
    let fleet = f
        .creations
        .create(f.access(), &valid(request), now())
        .await
        .expect("the platform route accepts the saved override")
        .fleet;
    assert_eq!(fleet.reasoning_effort, Some(Effort::Low));

    sqlx::query("UPDATE model.platform_models SET inference = jsonb_set(inference, '{base_url}', '\"https://models.example.test/v1\"') WHERE id = $1")
        .bind(&catalogue)
        .execute(&mut *f.connection().await)
        .await
        .expect("simulate a stale shared effort after a route change");
    let inherit = valid(CreateFleetRequest {
        model_ref: Some(PLATFORM_MODEL_REF.into()),
        ..f.request(&mint())
    });
    let failure = f
        .creations
        .create(f.access(), &inherit, now())
        .await
        .expect_err("an inherited stale effort cannot start a fleet");
    assert_eq!(failure.code(), error_code::INVALID_REQUEST);
    assert!(
        failure
            .detail()
            .contains("shared default reasoning effort is unavailable")
    );

    let reset = valid(PatchFleetRequest {
        reasoning_effort: Some(Choice::Inherit(Reset::Default)),
        ..patch()
    });
    let updated = f
        .creations
        .patch(f.access(), &fleet.id, Some(&fleet.etag), &reset)
        .await
        .expect("clearing a fleet override is independent of the available defaults");
    assert_eq!(updated.model_ref, PLATFORM_MODEL_REF);
    assert_eq!(updated.reasoning_effort, None);

    sqlx::query("DELETE FROM model.platform_defaults WHERE platform_model_id = $1")
        .bind(&catalogue)
        .execute(&mut *f.connection().await)
        .await
        .expect("remove the isolated default");
    f.cleanup().await;
}

// Value: protects=a model the workspace cannot run is refused as a create
// refuses it, and the fleet keeps its model; fails_when=the patch stores an
// unregistered reference; seam=`Creations::patch` over live Postgres.
#[tokio::test]
async fn an_ineligible_model_ref_changes_nothing() {
    let f = Fixture::create().await;
    let fleet = created(&f).await;
    let change = PatchFleetRequest {
        model_ref: Some(mint().to_string()),
        ..patch()
    };

    let refused = f
        .creations
        .patch(f.access(), &fleet.id, Some(&fleet.etag), &valid(change))
        .await
        .expect_err("no registered model answers to the reference");

    assert_eq!(refused.code(), error_code::FLEET_MODEL);
    let read = f
        .creations
        .read(f.access(), &fleet.id)
        .await
        .expect("the fleet reads");
    assert_eq!(read.model_ref, fleet.model_ref);
    assert_eq!(read.etag, fleet.etag);
    assert_eq!(model_changes(&f, &fleet.id).await, 0);
    f.cleanup().await;
}

// Value: protects=a patch that names no field is refused before any row is
// read; fails_when=an empty patch bumps the fleet's tag; seam=`Creations::patch`
// over live Postgres.
#[tokio::test]
async fn an_empty_patch_is_refused() {
    let f = Fixture::create().await;
    let fleet = created(&f).await;

    let refused = f
        .creations
        .patch(f.access(), &fleet.id, Some(&fleet.etag), &valid(patch()))
        .await
        .expect_err("a patch names a field");

    assert_eq!(refused.code(), error_code::INVALID_REQUEST);
    let read = f
        .creations
        .read(f.access(), &fleet.id)
        .await
        .expect("the fleet reads");
    assert_eq!(read.etag, fleet.etag);
    f.cleanup().await;
}

// Value: protects=a patch is taken only against the tag the fleet holds now,
// and a refusal says what the tag is; fails_when=a stale or missing tag is
// taken as the current one, or the stale refusal drops the fresh tag;
// seam=`Creations::patch` over live Postgres.
#[tokio::test]
async fn a_patch_is_refused_unless_it_names_the_current_tag() {
    let f = Fixture::create().await;
    let fleet = created(&f).await;
    let rename = || {
        valid(PatchFleetRequest {
            name: Some("renamed-by-a-stale-tag".to_owned()),
            ..patch()
        })
    };

    let untagged = f
        .creations
        .patch(f.access(), &fleet.id, None, &rename())
        .await
        .expect_err("a patch that names no tag is refused");
    let stale = f
        .creations
        .patch(
            f.access(),
            &fleet.id,
            Some("\"not-the-fleets-tag\""),
            &rename(),
        )
        .await
        .expect_err("a tag the fleet does not hold is refused");

    assert_eq!(untagged.code(), error_code::FLEET_PRECONDITION);
    assert_eq!(untagged.etag(), None);
    assert_eq!(stale.code(), error_code::FLEET_STALE);
    assert_eq!(stale.etag(), Some(fleet.etag.as_str()));
    let read = f
        .creations
        .read(f.access(), &fleet.id)
        .await
        .expect("the fleet reads");
    assert_eq!((read.name, read.etag), (fleet.name, fleet.etag));
    f.cleanup().await;
}

// Value: protects=a write the database refuses for a reason other than a taken
// name is answered as a datastore failure and changes nothing; fails_when=the
// refusal is mistaken for a name clash or swallowed; seam=`Creations::patch`
// over a database of its own whose fleet table rejects one rename.
#[tokio::test]
async fn a_rename_the_database_refuses_for_another_reason_changes_nothing() {
    let f = Fixture::isolated().await;
    let fleet = created(&f).await;
    let owner = f.owner_db().await;
    let mut connection = owner.acquire().await.expect("the lane owner's connection");
    for statement in [
        "CREATE FUNCTION fleet.refuse_rename() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'rename refused' USING ERRCODE = 'P0001'; END $$",
        "CREATE TRIGGER refuse_rename BEFORE UPDATE OF name ON fleet.fleets \
         FOR EACH ROW EXECUTE FUNCTION fleet.refuse_rename()",
    ] {
        sqlx::query(statement)
            .execute(&mut *connection)
            .await
            .expect("the injected refusal installs");
    }
    drop(connection);
    let rename = PatchFleetRequest {
        name: Some("renamed-into-a-refusal".to_owned()),
        ..patch()
    };

    let refused = f
        .creations
        .patch(f.access(), &fleet.id, Some(&fleet.etag), &valid(rename))
        .await
        .expect_err("the database refuses the rename");

    assert_eq!(refused.code(), error_code::INTERNAL_DB_QUERY);
    let read = f
        .creations
        .read(f.access(), &fleet.id)
        .await
        .expect("the fleet reads");
    assert_eq!((read.name, read.etag), (fleet.name, fleet.etag));
    owner.close().await;
    f.cleanup().await;
}

// Value: protects=an archived fleet takes no further change, and a rename onto
// a name another fleet holds is refused; fails_when=either patch writes the
// row; seam=`Creations::patch` over live Postgres.
#[tokio::test]
async fn an_archived_fleet_and_a_taken_name_change_nothing() {
    let f = Fixture::create().await;
    let (taken, fleet) = (created(&f).await, created(&f).await);
    let rename = |name: &str| PatchFleetRequest {
        name: Some(name.to_owned()),
        ..patch()
    };

    let clash = f
        .creations
        .patch(
            f.access(),
            &fleet.id,
            Some(&fleet.etag),
            &valid(rename(&taken.name)),
        )
        .await
        .expect_err("another fleet holds the name");
    let archive = PatchFleetRequest {
        status: Some(PatchStatus::Archived),
        ..patch()
    };
    let archived = f
        .creations
        .patch(f.access(), &fleet.id, Some(&fleet.etag), &valid(archive))
        .await
        .expect("the owner archives the fleet");
    let late = f
        .creations
        .patch(
            f.access(),
            &fleet.id,
            Some(&archived.etag),
            &valid(rename("support-triage")),
        )
        .await
        .expect_err("an archived fleet is final");

    assert_eq!(clash.code(), error_code::AGENTSFLEET_NAME_EXISTS);
    assert_eq!(late.code(), error_code::AGENTSFLEET_ARCHIVED);
    assert_eq!(
        archived.name, fleet.name,
        "the clashing rename wrote nothing"
    );
    f.cleanup().await;
}

// Value: protects=a person's network toggle opens the fleet and closes it
// again; fails_when=the closing patch leaves the fleet public;
// seam=`Creations::patch` over live Postgres.
#[tokio::test]
async fn a_network_toggle_opens_and_closes_the_fleet() {
    let f = Fixture::create().await;
    let fleet = created(&f).await;
    assert_eq!(fleet.http_egress, HttpEgress::Public);
    let toggle = |egress| PatchFleetRequest {
        http_egress: Some(egress),
        ..patch()
    };

    let closed = f
        .creations
        .patch(
            f.access(),
            &fleet.id,
            Some(&fleet.etag),
            &valid(toggle(HttpEgress::Restricted)),
        )
        .await
        .expect("the owner closes the fleet");
    let opened = f
        .creations
        .patch(
            f.access(),
            &fleet.id,
            Some(&closed.etag),
            &valid(toggle(HttpEgress::Public)),
        )
        .await
        .expect("the owner opens it again");

    assert_eq!(closed.http_egress, HttpEgress::Restricted);
    assert_eq!(opened.http_egress, HttpEgress::Public);
    f.cleanup().await;
}
