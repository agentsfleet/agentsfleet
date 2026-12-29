//! Three-step file-carrying fleet creation: ensure fleet + thread + receipt,
//! let the handler store uploads sequentially, then admit the first turn.
//!
//! If the request is cut after step 1 or step 2, the fleet exists with no turn
//! and retrying with the same `operation_id` reuses the fleet and finishes the
//! first turn cleanly.

use af_core::id::Uuid7;
use af_fleet_runtime::FleetName;
use af_wire::turn::TurnKind;
use afd_api_wire::fleet::CreateFleetRequest;
use afd_turns::{IncomingTurn, Key, Producer, Reply};
use jiff::Timestamp;
use sqlx::Connection as _;

use super::create::{canonical_repositories, derived_name, gone_when_missing, insert, turn_key};
use super::{CONTEXT, Creations, model};
use crate::{
    Access, Result,
    error::{ErrorKind, query},
    person, replay,
    types::CreatedFleet,
};

enum ShellAttempt {
    Done(Uuid7, bool),
    DerivedNameTaken,
}

impl Creations {
    /// Checks for an existing unexpired replay receipt matching `request`'s
    /// exact multipart digest before committing a new fleet shell.
    ///
    /// Returns `Ok(Some(fleet_id))` on exact replay, `Err(Replay)` on digest
    /// mismatch (`409 UZ-FLEET-004`), or `Ok(None)` when no live receipt exists.
    ///
    /// # Errors
    /// Propagates membership, digest conflict, or datastore failures.
    pub async fn try_replay_shell(
        &self,
        access: Access<'_>,
        request: &garde::Valid<CreateFleetRequest>,
    ) -> Result<Option<Uuid7>> {
        self.refuse_system_workspace(access.workspace)?;
        if let Some(name) = &request.name {
            FleetName::parse(name)?;
        }
        let operation = Uuid7::parse(&request.operation_id)?;
        let canonical_repos = canonical_repositories(&request.repositories);
        let digest = replay::digest(&(
            &request.message,
            &request.model_ref,
            request.reasoning_effort,
            &request.name,
            true,
            &canonical_repos,
        ))?;
        let mut connection = self.database.acquire().await?;
        let person = person::current(&mut connection, access).await?;
        let scope = format!("{}:fleet:create:{}", access.workspace, person.id);
        replay::find(
            &mut connection,
            &scope,
            &operation,
            &person.id,
            &digest,
            self.tuning.replay_window,
        )
        .await
    }

    /// Step 1 of file-carrying creation: commits fleet, thread, and replay
    /// receipt (or returns the existing fleet on retry).
    ///
    /// Returns `(fleet_id, replayed_shell)`.
    ///
    /// # Errors
    /// Same creation refusals as [`Self::create`].
    pub async fn ensure_fleet(
        &self,
        access: Access<'_>,
        request: &garde::Valid<CreateFleetRequest>,
        now: Timestamp,
    ) -> Result<(Uuid7, bool)> {
        self.refuse_system_workspace(access.workspace)?;
        if let Some(name) = &request.name {
            FleetName::parse(name)?;
        }
        let operation = Uuid7::parse(&request.operation_id)?;
        let canonical_repos = canonical_repositories(&request.repositories);
        let digest = replay::digest(&(
            &request.message,
            &request.model_ref,
            request.reasoning_effort,
            &request.name,
            true,
            &canonical_repos,
        ))?;
        match self
            .try_ensure_shell(access, request, &operation, &digest, now)
            .await?
        {
            ShellAttempt::Done(id, replayed) => Ok((id, replayed)),
            ShellAttempt::DerivedNameTaken => {
                match self
                    .try_ensure_shell(access, request, &operation, &digest, now)
                    .await?
                {
                    ShellAttempt::Done(id, replayed) => Ok((id, replayed)),
                    ShellAttempt::DerivedNameTaken => Err(ErrorKind::NameExists.into()),
                }
            }
        }
    }

    /// Step 3 of file-carrying creation: admits the first turn referencing the
    /// stored uploads, announces creation if newly admitted, and reads the fleet.
    ///
    /// # Errors
    /// Returns `UZ-FLEET-004` if a retry changed the uploaded file set,
    /// `UZ-FLEET-006` if the fleet was deleted before reading, or datastore/turn errors.
    pub async fn finish_first_turn(
        &self,
        access: Access<'_>,
        fleet_id: &Uuid7,
        operation: &Uuid7,
        replayed_shell: bool,
        message: &str,
        upload_ids: &[Uuid7],
    ) -> Result<CreatedFleet> {
        {
            let mut connection = self.database.acquire().await?;
            person::unlocked(&mut connection, access).await?
        };
        let key = turn_key(fleet_id, operation);
        let payload = if upload_ids.is_empty() {
            serde_json::json!({ "message": message }).to_string()
        } else {
            serde_json::json!({ "message": message, "uploads": upload_ids }).to_string()
        };
        let actor = afd_turns::view::steer_actor(access.subject);
        let turn = IncomingTurn {
            producer: Producer::Steer,
            key: Key::Repeated(&key),
            fleet: fleet_id,
            workspace: access.workspace,
            actor: &actor,
            event_type: TurnKind::Chat,
            request_json: &payload,
            reply: Reply::None,
            sender_id: None,
        };
        let expected_digest = turn.payload_digest();
        let admitted = self.turns.admit(turn).await?;
        if admitted.replayed && admitted.stored.digest != expected_digest {
            return Err(ErrorKind::Replay.into());
        }
        if !admitted.replayed {
            self.announce_created(access.workspace, fleet_id).await;
        }
        let fleet = self
            .read(access, fleet_id)
            .await
            .map_err(gone_when_missing)?;
        Ok(CreatedFleet {
            fleet,
            turn_id: admitted.stored.id,
            replayed: replayed_shell && admitted.replayed,
        })
    }

    async fn try_ensure_shell(
        &self,
        access: Access<'_>,
        request: &CreateFleetRequest,
        operation: &Uuid7,
        digest: &str,
        now: Timestamp,
    ) -> Result<ShellAttempt> {
        let id = self.mint(now)?;
        let name = request.name.clone().unwrap_or_else(|| derived_name(&id));
        let mut connection = self.database.acquire().await?;
        let mut tx = connection.begin().await.map_err(query(CONTEXT))?;
        let person = person::current(&mut tx, access).await?;
        let scope = format!("{}:fleet:create:{}", access.workspace, person.id);
        let window = self.tuning.replay_window;
        if let Some(existing) =
            replay::find(&mut tx, &scope, operation, &person.id, digest, window).await?
        {
            tx.commit().await.map_err(query(CONTEXT))?;
            return Ok(ShellAttempt::Done(existing, true));
        }
        let model = model::resolve(&mut tx, &person.owner, request.model_ref.as_deref()).await?;
        let reserved = replay::reserve(
            &mut tx,
            replay::Reservation {
                person: &person,
                scope: &scope,
                operation,
                digest,
                resource: &id,
                window,
            },
        )
        .await?;
        if !reserved {
            let existing = replay::find(&mut tx, &scope, operation, &person.id, digest, window)
                .await?
                .ok_or(ErrorKind::Replay)?;
            tx.commit().await.map_err(query(CONTEXT))?;
            return Ok(ShellAttempt::Done(existing, true));
        }
        let inserted = insert(
            &mut tx,
            &id,
            access.workspace,
            &person,
            &name,
            model.as_ref(),
            request.reasoning_effort,
        )
        .await?;
        if !inserted {
            tx.rollback().await.map_err(query(CONTEXT))?;
            drop(connection);
            return match request.name {
                Some(_) => Err(ErrorKind::NameExists.into()),
                None => Ok(ShellAttempt::DerivedNameTaken),
            };
        }
        let _ = self
            .insert_initial_repositories(&mut tx, access.workspace, &id, &request.repositories, now)
            .await?;
        tx.commit().await.map_err(query(CONTEXT))?;
        Ok(ShellAttempt::Done(id, false))
    }
}
