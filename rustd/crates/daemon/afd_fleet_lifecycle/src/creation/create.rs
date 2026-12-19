//! A person's first message: the fleet, its thread and its first turn, in one
//! transaction.
//!
//! The replay receipt is written first, under `<workspace>:fleet:create:<person>`,
//! so callers repeating one operation queue on its key: the first creates, and
//! every later one answers that fleet. The wake and the workspace's fleet
//! notice follow the commit; a daemon that dies between the two leaves a
//! queued turn, which the next boot's gap pass assigns.

use af_core::id::Uuid7;
use af_fleet_runtime::FleetName;
use af_wire::turn::TurnKind;
use afd_api_wire::fleet::CreateFleetRequest;
use afd_turns::{IncomingTurn, Key, Producer, Reply};
use jiff::Timestamp;
use sqlx::{Connection as _, PgConnection};

use super::{ACTIVE, CONTEXT, Creations, INITIAL_VERSION, model, read, sql};
use crate::{
    Access, Result,
    error::{
        ErrorKind, {absent, query},
    },
    person::{self, Person},
    replay,
    types::CreatedFleet,
};

/// What a name the person did not choose starts with.
const DERIVED_NAME_PREFIX: &str = "fleet-";
/// How many trailing hex digits of the fleet's id a derived name carries:
/// the random tail of a version 7 identifier.
const DERIVED_NAME_DIGITS: usize = 12;
/// The operator line a committed create writes.
const EVENT_CREATED: &str = "fleet_created";

/// What one try at the create came to.
enum Attempt {
    /// The fleet exists: this call's, or an earlier call's with the same key.
    Done(Box<CreatedFleet>),
    /// The derived name was taken, so nothing was written.
    DerivedNameTaken,
}

/// The fields of one create every step reads.
struct Create<'a> {
    access: Access<'a>,
    request: &'a CreateFleetRequest,
    operation: Uuid7,
    digest: String,
    now: Timestamp,
}

impl Creations {
    /// Creates an active fleet, its thread and its first turn from `request`.
    ///
    /// # Errors
    /// `UZ-FLEET-004` for a key another body or person used, `UZ-FLEET-006`
    /// for a key whose fleet was deleted, `UZ-FLEET-005` when no model
    /// resolves, `UZ-AGT-006` for a name the workspace holds, an invalid
    /// name, a caller who is not a current member, a spent turn ceiling, and
    /// datastore failures. Every refusal writes nothing.
    pub async fn create(
        &self,
        access: Access<'_>,
        request: &garde::Valid<CreateFleetRequest>,
        now: Timestamp,
    ) -> Result<CreatedFleet> {
        self.refuse_system_workspace(access.workspace)?;
        if let Some(name) = &request.name {
            FleetName::parse(name)?;
        }
        let digest = replay::digest(&(&request.message, &request.model_ref, &request.name, false))?;
        let create = Create {
            access,
            request,
            operation: Uuid7::parse(&request.operation_id)?,
            digest,
            now,
        };
        // A derived name meets a taken one only when the random tail of two
        // identifiers collides, so a second try with a fresh one settles it.
        match self.attempt(&create).await? {
            Attempt::Done(created) => Ok(*created),
            Attempt::DerivedNameTaken => match self.attempt(&create).await? {
                Attempt::Done(created) => Ok(*created),
                Attempt::DerivedNameTaken => Err(ErrorKind::NameExists.into()),
            },
        }
    }

    async fn attempt(&self, create: &Create<'_>) -> Result<Attempt> {
        let id = self.mint(create.now)?;
        let name = create
            .request
            .name
            .clone()
            .unwrap_or_else(|| derived_name(&id));
        let key = turn_key(&id, &create.operation);
        let payload = serde_json::json!({ "message": create.request.message }).to_string();
        let actor = afd_turns::view::steer_actor(create.access.subject);
        // Read before the transaction opens: the ledger's ceiling sample may
        // take a connection of its own.
        let prepared = self
            .turns
            .prepare(IncomingTurn {
                producer: Producer::Steer,
                key: Key::Repeated(&key),
                fleet: &id,
                workspace: create.access.workspace,
                actor: &actor,
                event_type: TurnKind::Chat,
                request_json: &payload,
                reply: Reply::None,
                sender_id: None,
            })
            .await?;
        let mut connection = self.database.acquire().await?;
        let mut tx = connection.begin().await.map_err(query(CONTEXT))?;
        let person = person::current(&mut tx, create.access).await?;
        let scope = format!("{}:fleet:create:{}", create.access.workspace, person.id);
        if let Some(existing) = self.receipt(&mut tx, create, &scope, &person).await? {
            tx.commit().await.map_err(query(CONTEXT))?;
            drop(connection);
            return self.replay_attempt(create, &existing).await;
        }
        let model =
            model::resolve(&mut tx, &person.owner, create.request.model_ref.as_deref()).await?;
        let reserved = replay::reserve(
            &mut tx,
            replay::Reservation {
                person: &person,
                scope: &scope,
                operation: &create.operation,
                digest: &create.digest,
                resource: &id,
                window: self.tuning.replay_window,
            },
        )
        .await?;
        if !reserved {
            let existing = self
                .receipt(&mut tx, create, &scope, &person)
                .await?
                .ok_or(ErrorKind::Replay)?;
            tx.commit().await.map_err(query(CONTEXT))?;
            drop(connection);
            return self.replay_attempt(create, &existing).await;
        }
        self.finish_insert(tx, create, &id, &person, &name, model.as_ref(), prepared)
            .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "commits the already-reserved fleet insert and its first turn in one transaction"
    )]
    async fn finish_insert(
        &self,
        mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
        create: &Create<'_>,
        id: &Uuid7,
        person: &Person,
        name: &str,
        model: Option<&Uuid7>,
        prepared: afd_turns::PreparedTurn<'_>,
    ) -> Result<Attempt> {
        let inserted = insert(
            &mut tx,
            id,
            create.access.workspace,
            person,
            name,
            model,
        )
        .await?;
        if !inserted {
            tx.rollback().await.map_err(query(CONTEXT))?;
            return match create.request.name {
                Some(_) => Err(ErrorKind::NameExists.into()),
                None => Ok(Attempt::DerivedNameTaken),
            };
        }
        let admitted = self.turns.stage(&mut tx, prepared).await?;
        let row = read::stored(&mut tx, create.access.workspace, id).await?;
        tx.commit().await.map_err(query(CONTEXT))?;
        self.announce_created(create.access.workspace, id).await;
        Ok(Attempt::Done(Box::new(CreatedFleet {
            fleet: read::project(row, Vec::new(), Vec::new())?,
            turn_id: admitted.stored.id,
            replayed: false,
        })))
    }

    async fn replay_attempt(&self, create: &Create<'_>, existing: &Uuid7) -> Result<Attempt> {
        self.replayed(create, existing)
            .await
            .map(|created| Attempt::Done(Box::new(created)))
    }

    /// The fleet an earlier call with this key created, when one did.
    async fn receipt(
        &self,
        connection: &mut PgConnection,
        create: &Create<'_>,
        scope: &str,
        person: &Person,
    ) -> Result<Option<Uuid7>> {
        replay::find(
            connection,
            scope,
            &create.operation,
            &person.id,
            &create.digest,
            self.tuning.replay_window,
        )
        .await
    }

    /// The answer to a repeat: the first call's fleet and turn, as they read now.
    async fn replayed(&self, create: &Create<'_>, fleet: &Uuid7) -> Result<CreatedFleet> {
        let turn = {
            let mut connection = self.database.acquire().await?;
            first_turn(
                &mut connection,
                create.access.workspace,
                fleet,
                &turn_key(fleet, &create.operation),
            )
            .await?
        };
        let fleet = self
            .read(create.access, fleet)
            .await
            .map_err(gone_when_missing)?;
        Ok(CreatedFleet {
            fleet,
            turn_id: turn,
            replayed: true,
        })
    }

    /// Rings the new fleet's wake and tells the workspace's open walls.
    pub(super) async fn announce_created(&self, workspace: &Uuid7, fleet: &Uuid7) {
        let streams = self.turns.streams();
        afd_bus::wake::publish(&streams, fleet.clone()).await;
        afd_turns::view::activity::fleets_changed(&streams, workspace).await;
        let event = EVENT_CREATED;
        tracing::info!(event);
    }
}

/// The name a fleet gets when the person names none.
pub(super) fn derived_name(id: &Uuid7) -> String {
    let raw = id.as_str();
    let tail = raw
        .rsplit('-')
        .next()
        .filter(|segment| segment.len() == DERIVED_NAME_DIGITS)
        .unwrap_or(raw);
    format!("{DERIVED_NAME_PREFIX}{tail}")
}

/// The first turn's ledger key: the fleet and the create's operation, as a
/// steer with that operation would be keyed on that fleet.
pub(super) fn turn_key(fleet: &Uuid7, operation: &Uuid7) -> String {
    format!("{fleet}:{operation}")
}

/// A fleet a receipt named, deleted after the receipt was read.
pub(super) fn gone_when_missing(error: crate::Error) -> crate::Error {
    if matches!(error.kind(), ErrorKind::NotFound) {
        ErrorKind::Gone.into()
    } else {
        error
    }
}

/// Writes the fleet and its thread; `false` when the workspace holds `name`.
pub(super) async fn insert(
    connection: &mut PgConnection,
    id: &Uuid7,
    workspace: &Uuid7,
    person: &Person,
    name: &str,
    model: Option<&Uuid7>,
) -> Result<bool> {
    let thread: Option<Uuid7> = sqlx::query_scalar(sql::INSERT)
        .bind(id)
        .bind(workspace)
        .bind(&person.owner)
        .bind(name)
        .bind(ACTIVE)
        .bind(model)
        .bind(af_fleet_runtime::config::HttpEgress::Public.as_str())
        .bind(false)
        .bind(INITIAL_VERSION)
        .bind(af_core::lane::lane_type::CHAT)
        .bind(af_core::lane::status::IDLE)
        .fetch_optional(connection)
        .await
        .map_err(query(CONTEXT))?;
    Ok(thread.is_some())
}

async fn first_turn(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
    key: &str,
) -> Result<Uuid7> {
    let turn: Option<Uuid7> = sqlx::query_scalar(sql::FIRST_TURN)
        .bind(fleet)
        .bind(Producer::Steer.as_str())
        .bind(key)
        .bind(workspace)
        .fetch_optional(connection)
        .await
        .map_err(query(CONTEXT))?;
    // The turn committed with the fleet, so a missing one is a stored fault.
    turn.ok_or_else(|| absent("producer_key"))
}

#[cfg(test)]
#[path = "create_tests.rs"]
mod tests;
