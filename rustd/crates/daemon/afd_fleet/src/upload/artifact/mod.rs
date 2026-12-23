//! A report reserves only metadata. The winning runner then delivers an immutable object.
use super::{UploadRefusal, Uploads};
use crate::{
    Error, Result,
    error::{query, rejected, stale_fence},
};
use af_core::{clock, id::Uuid7};
use af_wire::artifact::{self, Action, Artifact, Control, Manifest, Progress, State, Transfer};
use bytes::Bytes;
use std::collections::BTreeMap;
mod multipart;
mod reader;
pub use reader::ArtifactReader;

fn unavailable() -> Error {
    Uploads::refused(UploadRefusal::StorageUnavailable, None)
}

fn count(value: i64) -> Result<u64> {
    u64::try_from(value).map_err(|_invalid| unavailable())
}

#[derive(sqlx::FromRow)]
struct Binding {
    workspace_id: Uuid7,
    id: Uuid7,
    turn_id: Uuid7,
    reference: String,
    size_bytes: i64,
    sha256: String,
    received_bytes: i64,
    stored_at: Option<jiff_sqlx::Timestamp>,
    interrupted: bool,
    cancelled: bool,
    expired: bool,
    #[sqlx(default)]
    multipart_id: Option<String>,
    #[sqlx(default)]
    bucket_reference: Option<String>,
}

impl Binding {
    fn progress(&self) -> Result<Progress> {
        let state = if self.stored_at.is_some() {
            State::Ready
        } else if self.cancelled {
            State::Cancelled
        } else if self.expired {
            State::Expired
        } else if self.interrupted {
            State::Interrupted
        } else {
            State::Uploading
        };
        Ok(Progress {
            received_bytes: count(self.received_bytes)?,
            state,
        })
    }
}

impl Uploads {
    /// Reserve one set of bindings under the report's live fence, without touching R2.
    ///
    /// # Errors
    /// The database or identifier generator failed, or a manifest was malformed.
    pub async fn reserve_report(
        database: &afd_db::Db,
        entropy: &af_crypto::entropy::Entropy,
        runner: &Uuid7,
        run: &Uuid7,
        fence: u64,
        files: &[Manifest],
    ) -> Result<()> {
        use garde::Validate as _;
        let now = clock::now();
        let mut ids = Vec::with_capacity(files.len());
        for file in files {
            if file.validate().is_err() || artifact::relative(&file.reference).is_none() {
                return Err(rejected("Invalid generated file"));
            }
            ids.push(entropy.uuid7(now)?);
        }
        sqlx::query(include_str!("../sql/reserve_artifact.sql"))
            .bind(run)
            .bind(runner)
            .bind(i64::try_from(fence).map_err(|_invalid| stale_fence())?)
            .bind(&ids)
            .bind(sqlx::types::Json(files))
            .bind(jiff_sqlx::Timestamp::from(clock::after(
                now,
                af_core::timing::TURN_RETENTION,
            )))
            .execute(&mut *database.acquire().await?)
            .await
            .map_err(query("reserve reported files"))?;
        Ok(())
    }

    /// Publish a part only for the original runner and the successfully settled fence.
    ///
    /// # Errors
    /// The request is stale, invalid or cannot be stored.
    pub async fn transfer(
        &self,
        runner: &Uuid7,
        run: &Uuid7,
        input: Transfer,
        data: Bytes,
    ) -> Result<Progress> {
        let fence = i64::try_from(input.fencing_token).map_err(|_invalid| stale_fence())?;
        let slot = i64::try_from(input.slot).map_err(|_invalid| stale_fence())?;
        if matches!(input.action, Action::Probe) {
            // A concurrent scan can see a sealed file just before its report commits.
            let preparing: bool = sqlx::query_scalar(include_str!("../sql/preparing_artifact.sql"))
                .bind(run)
                .bind(runner)
                .bind(fence)
                .fetch_one(&mut *self.database.acquire().await?)
                .await
                .map_err(query("check report in flight"))?;
            if preparing {
                return Ok(Progress {
                    received_bytes: 0,
                    state: State::Preparing,
                });
            }
        }
        let row: Option<Binding> = sqlx::query_as(include_str!("../sql/artifact_transfer.sql"))
            .bind(run)
            .bind(runner)
            .bind(fence)
            .bind(slot)
            .fetch_optional(&mut *self.database.acquire().await?)
            .await
            .map_err(query("authorize generated file"))?;
        let Some(file) = row else {
            return Err(stale_fence());
        };
        let current = file.progress()?;
        match input.action {
            Action::Append(offset) if matches!(current.state, State::Ready | State::Uploading) => {
                self.append(&file, current, offset, data).await
            }
            Action::Interrupt if current.state == State::Uploading => {
                sqlx::query(include_str!("../sql/interrupt_artifact.sql"))
                    .bind(&file.id)
                    .bind(file.received_bytes)
                    .execute(&mut *self.database.acquire().await?)
                    .await
                    .map_err(query("pause generated file"))?;
                Ok(Progress {
                    state: State::Interrupted,
                    ..current
                })
            }
            _ => Ok(current),
        }
    }

    /// Apply a write-authorized action to an unfinished file on this exact turn.
    ///
    /// # Errors
    /// Returns a database error if the update fails.
    pub async fn control_artifact(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn: &Uuid7,
        id: &Uuid7,
        action: Control,
    ) -> Result<bool> {
        let cancel = matches!(action, Control::Cancel);
        let changed: bool = sqlx::query_scalar(include_str!("../sql/control_artifact.sql"))
            .bind(workspace)
            .bind(fleet)
            .bind(turn)
            .bind(id)
            .bind(cancel)
            .fetch_one(&mut *self.database.acquire().await?)
            .await
            .map_err(query("control generated file"))?;
        if changed
            && cancel
            && let Some(bus) = &self.bus
        {
            crate::durable_task::checkpoint::wake_maintenance(bus).await;
        }
        Ok(changed)
    }

    /// Batch replay the bindings for a page of settled answers.
    ///
    /// # Errors
    /// Returns a datastore error if the lookup fails.
    pub async fn artifacts(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        ids: &[Uuid7],
    ) -> Result<BTreeMap<Uuid7, Vec<Artifact>>> {
        let mut result = BTreeMap::<Uuid7, Vec<Artifact>>::new();
        if ids.is_empty() {
            return Ok(result);
        }
        let rows: Vec<Binding> = sqlx::query_as(include_str!("../sql/artifacts.sql"))
            .bind(workspace)
            .bind(fleet)
            .bind(ids)
            .fetch_all(&mut *self.database.acquire().await?)
            .await
            .map_err(query("load generated files"))?;
        for row in rows {
            let progress = row.progress()?;
            result.entry(row.turn_id).or_default().push(Artifact {
                id: row.id.to_string(),
                reference: row.reference,
                sha256: row.sha256,
                size_bytes: count(row.size_bytes)?,
                available: progress.state == State::Ready,
                progress,
            });
        }
        Ok(result)
    }
}
