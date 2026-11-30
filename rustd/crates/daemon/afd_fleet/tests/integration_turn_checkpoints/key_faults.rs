//! A workspace's checkpoint key row that cannot be used is never overwritten by
//! a save, never opens a root, and is repaired only by a rotation.

use std::time::Duration;

use super::{
    Case, Checked, error_code,
    key_fixture::{held, keys_under, save, turn_store, unusable},
    lifecycle::isolated,
    publication::{command, publish, root},
    storage::Files,
    valid,
};
use af_core::{id::Uuid7, test_util::trace::Capture};
use af_wire::{
    durable_task::{CheckpointCipher, CheckpointEntry, CheckpointTransferPurpose},
    run::{
        CheckpointOperationId, TurnCheckpointAction, TurnCheckpointAuthorize,
        TurnCheckpointPageRead, TurnCheckpointRead, TurnCheckpointRef, TurnCheckpointResponse,
        TurnResume, TurnWorkspace,
    },
};
use afd_db::config::DbRole;
use afd_fleet::run::turn_checkpoint::TurnCheckpoints;
use afd_vault::{CHECKPOINT_KEY_NAME, SecretBody, SecretName, Vault};
use serde_json::value::RawValue;

/// The file every key-fault generation holds.
const FILE: &[u8] = b"private workspace state";

/// Sixty-four hex digits that are not the key the daemon wrote.
const FOREIGN_KEY: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

/// `body` as the workspace's checkpoint key row, replacing what is there.
async fn write_key(case: &Case, body: &str) -> Checked {
    let raw = RawValue::from_string(body.to_owned())?;
    case.fixtures
        .plane()
        .vault
        .replace(
            &case.acquired.workspace_id,
            &SecretName::parse(CHECKPOINT_KEY_NAME)?,
            &SecretBody::parse(&raw)?,
        )
        .await?;
    Ok(())
}

/// The run reads `descriptor` as a replacement run would.
async fn read(
    case: &Case,
    store: &TurnCheckpoints,
    descriptor: &TurnResume,
) -> Checked<afd_fleet::Result<TurnCheckpointResponse>> {
    let read = valid(command(
        case,
        TurnCheckpointAction::Read(TurnCheckpointRead {
            descriptor: Box::new(descriptor.clone()),
        }),
    ))?;
    Ok(store.execute(&case.runs, case.run(), &read).await)
}

/// A root published without files, so the key row is its only witness.
async fn published(case: &Case, store: &TurnCheckpoints) -> Checked<Box<TurnResume>> {
    publish(case, store, &root(case, TurnWorkspace::ApiOnly)).await
}

/// Waits until a statement waits on the backend `pid`, which holds a lock.
async fn waited_on(case: &Case, pid: i32) -> Checked {
    let mut connection = case.fixtures.database.acquire().await?;
    for _ in 0..400 {
        let waiting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE $1::int = ANY(pg_blocking_pids(pid)))",
        )
        .bind(pid)
        .fetch_one(&mut *connection)
        .await?;
        if waiting {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    Err("no statement waited on the held key row".into())
}

// Value: protects=a key row that is not 64 hex digits, or holds no key, is left
// as it is and refuses every save, until a rotation writes a usable one;
// fails_when=a save overwrites the row it cannot read, or reads the damaged
// row as a key; why_new=the unusable-row refusal of a save had no case;
// seam=`CheckpointKeys::save_key` and `rotate` over live Postgres.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_damaged_key_row_refuses_every_save_until_a_rotation_replaces_it() -> Checked {
    let case = Case::new().await?;
    let workspace = case.acquired.workspace_id.clone();
    let keys = keys_under(&case.fixtures, CheckpointCipher::default())?;
    keys.save_key(&workspace).await?;
    let capture = Capture::install();

    for (damaged, fault) in [
        (r#"{"key":"not-hex"}"#, "unparsed"),
        (r#"{"note":"no key here"}"#, "missing"),
    ] {
        write_key(&case, damaged).await?;
        let refused = keys
            .save_key(&workspace)
            .await
            .err()
            .ok_or("a save cannot seal under a damaged row")?;
        assert_eq!(
            refused.code(),
            error_code::DURABLE_TASK_STORAGE_UNAVAILABLE,
            "{damaged}"
        );
        assert_eq!(unusable(&capture, fault), 1, "{damaged}");
        assert_eq!(held(&case, &workspace).await?.0, 1, "the row stays");
    }

    keys.rotate(&workspace)
        .await?
        .ok_or("the workspace exists")?;
    keys.save_key(&workspace).await?;
    drop(capture);
    case.fixtures.cleanup().await;
    Ok(())
}

// Value: protects=a first save whose workspace's key row appears damaged while
// it waits to create one is refused, not sealed under a key it cannot read;
// fails_when=the loser of a creation race seals under bytes it minted, or
// reads the winner's row as usable; why_new=the second read of a first save
// had no case; seam=`CheckpointKeys::save_key` over live Postgres, the vault
// row held uncommitted by a sibling transaction.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_first_save_that_loses_the_creation_race_to_a_damaged_row_is_refused() -> Checked {
    let case = Case::new().await?;
    let workspace = case.acquired.workspace_id.clone();
    let keys = keys_under(&case.fixtures, CheckpointCipher::default())?;
    let vault = case.fixtures.plane().vault;
    let mut connection = case.fixtures.database.acquire().await?;
    let mut sibling = sqlx::Connection::begin(&mut *connection).await?;
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *sibling)
        .await?;
    let damaged = RawValue::from_string(r#"{"key":"not-hex"}"#.to_owned())?;
    let _announcement = vault
        .create_in(
            &mut sibling,
            &workspace,
            &SecretName::parse(CHECKPOINT_KEY_NAME)?,
            &SecretBody::parse(&damaged)?,
            af_core::clock::now(),
        )
        .await?;
    let capture = Capture::install();

    let racing = tokio::spawn({
        let (keys, workspace) = (keys.clone(), workspace.clone());
        async move {
            keys.save_key(&workspace)
                .await
                .map_err(|fault| fault.code())
        }
    });
    waited_on(&case, pid).await?;
    sibling.commit().await?;
    drop(connection);

    assert_eq!(
        racing.await?.err().ok_or("the damaged row is not a key")?,
        error_code::DURABLE_TASK_STORAGE_UNAVAILABLE
    );
    assert_eq!(unusable(&capture, "unparsed"), 1);
    assert_eq!(held(&case, &workspace).await?.0, 1, "one row, the winner's");
    drop(capture);
    case.fixtures.cleanup().await;
    Ok(())
}

// Value: protects=a workspace that does not exist is given no key, and the
// vault's refusal reaches the caller; fails_when=the save reports a key for a
// workspace the vault cannot write to, or hides the refusal as an unusable
// row; why_new=a refused first create had no case; seam=`CheckpointKeys::save_key`
// over live Postgres.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_first_save_for_a_workspace_that_does_not_exist_writes_no_key() -> Checked {
    let case = Case::new().await?;
    let keys = keys_under(&case.fixtures, CheckpointCipher::default())?;
    let stranger = afd_db::test_util::mint_id();

    let refused = keys
        .save_key(&stranger)
        .await
        .err()
        .ok_or("the vault cannot write for a workspace nobody holds")?;

    assert_ne!(refused.code(), error_code::DURABLE_TASK_STORAGE_UNAVAILABLE);
    assert_eq!(held(&case, &stranger).await?.0, 0);
    case.fixtures.cleanup().await;
    Ok(())
}

// Value: protects=a rotation before any save writes the workspace's first key
// and retires nothing, so the next save seals under it; fails_when=a rotation
// of a workspace with no key row fails, or leaves it without one;
// why_new=the first-key arm of a rotation had no case; seam=
// `CheckpointKeys::rotate` over live Postgres.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_rotation_before_the_first_save_writes_the_workspaces_first_key() -> Checked {
    let case = Case::new().await?;
    let workspace = case.acquired.workspace_id.clone();
    let keys = keys_under(&case.fixtures, CheckpointCipher::default())?;
    assert_eq!(held(&case, &workspace).await?.0, 0);

    let retired = keys
        .rotate(&workspace)
        .await?
        .ok_or("the workspace exists")?;

    assert_eq!((retired.generations, retired.objects), (0, 0));
    assert_eq!(held(&case, &workspace).await?.0, 1);
    let written = keys.save_key(&workspace).await?;
    let again = keys.save_key(&workspace).await?;
    assert_eq!(written.expose(), again.expose(), "the save reads the key");
    case.fixtures.cleanup().await;
    Ok(())
}

// Value: protects=a cipher the daemon is configured with is named when its keys
// are printed, and nothing else the keys hold is; fails_when=`Debug` prints the
// vault, the pool or a key; why_new=the keys' `Debug` had no case; seam=
// `CheckpointKeys::over` as a suite builds its own plane.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn printed_checkpoint_keys_name_their_cipher_and_nothing_else() -> Checked {
    let case = Case::new().await?;
    for cipher in [CheckpointCipher::Aes256Gcm, CheckpointCipher::Plain] {
        let keys = keys_under(&case.fixtures, cipher)?;
        assert_eq!(
            format!("{keys:?}"),
            format!("CheckpointKeys {{ cipher: {cipher:?}, .. }}")
        );
    }
    case.fixtures.cleanup().await;
    Ok(())
}

// Value: protects=a root is opened only under the key that sealed it: a key
// that was replaced, deleted, sealed under another master key, or recorded
// under a cipher nobody knows reads nothing, and says so once;
// fails_when=a root opens under the wrong key, or a missing key opens as an
// empty one; why_new=the open of a sealed root had no refusal case; seam=
// `TurnCheckpoints::execute` Read over live Postgres, an API-only root.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_root_is_read_only_under_the_key_that_sealed_it() -> Checked {
    let capture = Capture::install();
    for fault in ["replaced", "absent", "unopenable"] {
        let case = Case::new().await?;
        let store = turn_store(&case)?;
        let descriptor = published(&case, &store).await?;
        let workspace = case.acquired.workspace_id.clone();
        match fault {
            "replaced" => write_key(&case, &format!(r#"{{"key":"{FOREIGN_KEY}"}}"#)).await?,
            "absent" => {
                let mut connection = case.fixtures.database.acquire().await?;
                sqlx::query("DELETE FROM vault.secrets WHERE workspace_id=$1 AND key_name=$2")
                    .bind(&workspace)
                    .bind(CHECKPOINT_KEY_NAME)
                    .execute(&mut *connection)
                    .await?;
            }
            _ => {
                let other = std::sync::Arc::new(af_crypto::secret::Kek::from_bytes([7; 32]));
                let raw = RawValue::from_string(format!(r#"{{"key":"{FOREIGN_KEY}"}}"#))?;
                Vault::new(
                    case.fixtures.database.clone(),
                    other,
                    af_crypto::entropy::Entropy::new(),
                )
                .replace(
                    &workspace,
                    &SecretName::parse(CHECKPOINT_KEY_NAME)?,
                    &SecretBody::parse(&raw)?,
                )
                .await?;
            }
        }

        let before = unusable(&capture, fault);
        let refused = read(&case, &store, &descriptor)
            .await?
            .err()
            .ok_or("the key now held did not seal this root")?;

        assert_eq!(
            refused.code(),
            error_code::RUN_CHECKPOINT_INCOMPATIBLE,
            "{fault}"
        );
        assert_eq!(unusable(&capture, fault), before + 1, "{fault}");
        case.fixtures.cleanup().await;
    }
    drop(capture);
    Ok(())
}

// Value: protects=a generation recorded under a cipher this build does not know
// is refused at its read, not opened under the configured cipher;
// fails_when=an unknown recorded cipher falls back to the configured one;
// why_new=the recorded-cipher parse had no refusal case; seam=
// `TurnCheckpoints::execute` Read over live Postgres.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_generation_recorded_under_an_unknown_cipher_is_refused_at_its_read() -> Checked {
    let case = Case::new().await?;
    let store = turn_store(&case)?;
    let descriptor = published(&case, &store).await?;
    let checkpoint = Uuid7::parse(&descriptor.checkpoint_id.0)?;
    let mut connection = case.fixtures.database.acquire().await?;
    sqlx::query("UPDATE runner.checkpoints SET cipher=$2 WHERE id=$1")
        .bind(&checkpoint)
        .bind("rot13")
        .execute(&mut *connection)
        .await?;
    drop(connection);

    let refused = read(&case, &store, &descriptor)
        .await?
        .err()
        .ok_or("no cipher of ours is named rot13")?;

    assert_eq!(refused.code(), error_code::RUN_CHECKPOINT_INCOMPATIBLE);
    case.fixtures.cleanup().await;
    Ok(())
}

/// What the reading run is asked to restore: its reader pin's reference, and
/// the objects its head's one page lists.
async fn reading(files: &mut Files) -> Checked<(TurnCheckpointRef, Vec<CheckpointOperationId>)> {
    files.case.replace().await?;
    let descriptor = files
        .store
        .resume(&files.case.runs, files.case.run())
        .await?
        .ok_or("the head is offered")?;
    let TurnCheckpointResponse::Read(saved) = files
        .execute(TurnCheckpointAction::Read(TurnCheckpointRead {
            descriptor: Box::new(descriptor.clone()),
        }))
        .await?
    else {
        return Err("reader custody".into());
    };
    let reference = TurnCheckpointRef {
        checkpoint_id: descriptor.checkpoint_id,
        pin_id: CheckpointOperationId(saved.pin.id),
    };
    let page_id = saved.page_ids.first().ok_or("the head's page")?.clone();
    let TurnCheckpointResponse::PageRead(page) = files
        .execute(TurnCheckpointAction::PageRead(TurnCheckpointPageRead {
            checkpoint: reference.clone(),
            page_id,
        }))
        .await?
    else {
        return Err("reader page".into());
    };
    let ids = page
        .entries
        .iter()
        .filter_map(|entry| match entry {
            CheckpointEntry::File(file) => Some(file.objects.clone()),
            _other => None,
        })
        .flatten()
        .map(CheckpointOperationId)
        .collect();
    Ok((reference, ids))
}

/// The run's restore frames for `ids`, as the daemon answered them.
async fn authorized(
    files: &Files,
    reference: &TurnCheckpointRef,
    ids: &[CheckpointOperationId],
) -> Checked<afd_fleet::Result<TurnCheckpointResponse>> {
    let command = valid(command(
        &files.case,
        TurnCheckpointAction::Authorize(TurnCheckpointAuthorize {
            checkpoint: reference.clone(),
            purpose: CheckpointTransferPurpose::Restore,
            object_ids: ids.to_vec(),
        }),
    ))?;
    Ok(files
        .store
        .execute(&files.case.runs, files.case.run(), &command)
        .await)
}

/// Records `cipher` as what sealed every object of the case's workspace.
async fn set_object_cipher(files: &Files, cipher: &str) -> Checked {
    let mut connection = files.case.fixtures.database.acquire().await?;
    let changed =
        sqlx::query("UPDATE runner.checkpoint_objects SET cipher=$2 WHERE workspace_id=$1")
            .bind(&files.case.acquired.workspace_id)
            .bind(cipher)
            .execute(&mut *connection)
            .await?;
    assert_eq!(changed.rows_affected(), 1);
    Ok(())
}

// Value: protects=a restore is handed frames for the chunks the workspace's
// present key sealed and for nothing it did not: an object never held is refused, an unknown recorded cipher serves none,
// a replaced key and a lost one each serve none, and each says so once;
// fails_when=a frame carries a key that cannot open its chunk, or a lost key
// is read as an empty one; why_new=the authorize arms for an object never held, an unknown cipher, a
// key that did not seal the chunks and a key that is gone had no case; seam=
// `TurnCheckpoints::execute` Authorize over live Postgres and the S3 fixture.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_restore_is_authorized_only_for_chunks_the_present_key_sealed() -> Checked {
    let mut files = Files::new().await?;
    let (_head, _sealed) = save(&files, &[b"the first generation's workspace file"], None).await?;
    let (reference, ids) = reading(&mut files).await?;
    assert_eq!(ids.len(), 1);

    let nobody = [CheckpointOperationId(
        afd_db::test_util::mint_id().to_string(),
    )];
    let unheld = authorized(&files, &reference, &nobody)
        .await?
        .err()
        .ok_or("an object the checkpoint never held is no frame")?;
    assert_eq!(unheld.code(), error_code::RUN_CHECKPOINT_CONFLICT);
    let served = authorized(&files, &reference, &ids).await?;
    assert!(
        matches!(served, Ok(TurnCheckpointResponse::Authorized(ref frames)) if frames.len() == 1)
    );

    set_object_cipher(&files, "rot13").await?;
    let unknown = authorized(&files, &reference, &ids)
        .await?
        .err()
        .ok_or("no cipher of ours is named rot13")?;
    assert_eq!(unknown.code(), error_code::RUN_CHECKPOINT_INCOMPATIBLE);
    set_object_cipher(&files, "aes_256_gcm").await?;

    let capture = Capture::install();
    write_key(&files.case, &format!(r#"{{"key":"{FOREIGN_KEY}"}}"#)).await?;
    let replaced = authorized(&files, &reference, &ids)
        .await?
        .err()
        .ok_or("the key now held did not seal the chunk")?;
    assert_eq!(replaced.code(), error_code::RUN_CHECKPOINT_INCOMPATIBLE);
    assert_eq!(unusable(&capture, "replaced"), 1);

    let mut connection = files.case.fixtures.database.acquire().await?;
    sqlx::query("DELETE FROM vault.secrets WHERE workspace_id=$1 AND key_name=$2")
        .bind(&files.case.acquired.workspace_id)
        .bind(CHECKPOINT_KEY_NAME)
        .execute(&mut *connection)
        .await?;
    drop(connection);
    let lost = authorized(&files, &reference, &ids)
        .await?
        .err()
        .ok_or("a lost key serves no frame")?;
    assert_eq!(lost.code(), error_code::RUN_CHECKPOINT_INCOMPATIBLE);
    assert_eq!(unusable(&capture, "absent"), 1);
    drop(capture);
    files.finish().await;
    Ok(())
}

/// Statements run as the lane owner on `files`' private database.
async fn as_owner(files: &Files, statements: &[&'static str]) -> Checked {
    let owner = files
        .case
        .fixtures
        .shared_lane()
        .open(DbRole::Migrator, &[])
        .await;
    let mut connection = owner.acquire().await?;
    for statement in statements {
        sqlx::query(*statement).execute(&mut *connection).await?;
    }
    drop(connection);
    owner.close().await;
    Ok(())
}

// Value: protects=a database that refuses to read the key row is an outage the
// restore reports, never a key declared unusable, so nothing the key sealed is
// retired for a read that failed; fails_when=a failed read of the key row
// retires the workspace's generations or offers a head; why_new=the outage arm
// of a key read had no case; seam=`TurnCheckpoints::resume` over a database of
// its own whose API role may no longer read the vault.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_key_read_the_database_refuses_is_an_outage_and_retires_nothing() -> Checked {
    let mut files = isolated().await?;
    let (_head, _sealed) = save(&files, &[FILE], None).await?;
    files.case.replace().await?;
    as_owner(&files, &["REVOKE SELECT ON vault.secrets FROM api_runtime"]).await?;

    let outage = files
        .store
        .resume(&files.case.runs, files.case.run())
        .await
        .err()
        .ok_or("a key the database will not read is no answer")?;

    assert_ne!(outage.code(), error_code::RUN_CHECKPOINT_INCOMPATIBLE);
    as_owner(&files, &["GRANT SELECT ON vault.secrets TO api_runtime"]).await?;
    let workspace = files.case.acquired.workspace_id.clone();
    assert_eq!(held(&files.case, &workspace).await?, (1, 1, 1, 0));
    files.finish().await;
    Ok(())
}

// Value: protects=a rotation the vault refuses changes nothing: the old key
// stays and what it sealed is not retired; fails_when=a refused write of the
// new key still retires the generations the old key sealed, or reports a
// missing key row; why_new=the refused-replace arm of a rotation had no case;
// seam=`CheckpointKeys::rotate` over a database of its own whose vault rejects
// every update of a key row.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_rotation_the_vault_refuses_keeps_the_old_key_and_retires_nothing() -> Checked {
    let files = isolated().await?;
    let workspace = files.case.acquired.workspace_id.clone();
    let keys = files.store.keys().clone();
    let (_head, _sealed) = save(&files, &[FILE], None).await?;
    let before = keys.save_key(&workspace).await?;
    assert_eq!(held(&files.case, &workspace).await?, (1, 1, 1, 0));
    as_owner(
        &files,
        &[
            "CREATE FUNCTION vault.refuse_update() RETURNS trigger LANGUAGE plpgsql AS \
             $$ BEGIN RAISE EXCEPTION 'update refused' USING ERRCODE = 'P0001'; END $$",
            "CREATE TRIGGER refuse_update BEFORE UPDATE ON vault.secrets \
             FOR EACH ROW EXECUTE FUNCTION vault.refuse_update()",
        ],
    )
    .await?;

    let refused = keys
        .rotate(&workspace)
        .await
        .err()
        .ok_or("the vault refuses the new key")?;

    assert_ne!(refused.code(), error_code::SECRET_NOT_FOUND);
    assert_eq!(held(&files.case, &workspace).await?, (1, 1, 1, 0));
    assert_eq!(keys.save_key(&workspace).await?.expose(), before.expose());
    files.finish().await;
    Ok(())
}
