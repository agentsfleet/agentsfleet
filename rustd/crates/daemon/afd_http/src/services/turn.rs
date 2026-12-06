//! The HTTP seam the event-history routes act through.
//!
//! One trait over both listings and the single read, because they are one
//! store and a suite that stubbed them apart would be stubbing an
//! implementation detail.
//!
//! # Why the workspace listing takes an optional fleet
//!
//! The console's Live Wall drills from a workspace into one fleet without
//! changing endpoint, and the per-fleet route answers the same question with
//! the fleet fixed. Both bind the same argument to one statement, so the two
//! cannot disagree about a fleet's history — which two statements would
//! eventually do.

use af_core::id::Uuid7;
use afd_api_wire::tail::TailFrame;
use afd_db::Precondition;
use afd_turns::Unheld;
use afd_turns::view::stop::Stopped;
use afd_turns::view::{
    CallAddress, Cursor, Filter, FleetSteer, FleetSteered, History, Result as EventResult, Steer,
    Steered, ToolCallRow, TurnDetailRow, TurnRow,
};

/// Everything the event-history routes act through.
pub trait WorkspaceTurns: Send + Sync + std::fmt::Debug + 'static {
    /// One page of a workspace's history, newest first.
    ///
    /// `fleet` narrows the page to one fleet without changing the statement.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, or a row this build cannot
    /// read. The cursor and the window are resolved by the handler, so nothing
    /// here is the caller's fault.
    fn page_for_workspace(
        &self,
        workspace: &Uuid7,
        fleet: Option<&Uuid7>,
        filter: &Filter,
        cursor: Option<&Cursor>,
        limit: i64,
    ) -> impl Future<Output = EventResult<Vec<TurnRow>>> + Send;

    /// One page of `actor`'s events in a single fleet, newest first, matched
    /// exactly: a schedule's runs, under `cron:<schedule_id>`.
    ///
    /// # Errors
    /// As [`Self::page_for_workspace`].
    fn page_of_actor(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        actor: &str,
        cursor: Option<&Cursor>,
        limit: i64,
    ) -> impl Future<Output = EventResult<Vec<TurnRow>>> + Send;

    /// One page of a fleet's chat thread, newest first, bodies included.
    ///
    /// The caller asks for one row more than it will serve — see
    /// [`afd_turns::view::History::thread_page`] on why has-more is a fact here and
    /// not a guess.
    ///
    /// # Errors
    /// As [`Self::page_for_workspace`].
    fn thread_for_fleet(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        cursor: Option<&Cursor>,
        limit: i64,
        event_type: Option<&str>,
    ) -> impl Future<Output = EventResult<Vec<TurnDetailRow>>> + Send;

    /// One event, inside this workspace and fleet, bodies included.
    ///
    /// [`TurnDetailRow`] rather than the listing's row, because this is the
    /// only read that carries `request_json` and `response_text`. A page of up
    /// to two hundred rows would pay for both on every one of them; an expanded
    /// row is asked for one.
    ///
    /// # Errors
    /// Reports a datastore that would not answer. An event belonging to
    /// another workspace is `Ok(None)`, indistinguishable from one that never
    /// existed — the scope is an authorization, not a filter.
    fn one(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn_id: &Uuid7,
    ) -> impl Future<Output = EventResult<Option<TurnDetailRow>>> + Send;

    /// Stops one turn of a fleet, inside this workspace: the turn and every
    /// turn its live run serves are cancelled, and the run is marked. The runs
    /// it marked are the caller's to announce once this answers.
    ///
    /// # Errors
    /// Reports a datastore that would not answer. A turn of another
    /// workspace is `Ok(None)`, as an unknown turn is.
    fn stop(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn_id: &Uuid7,
    ) -> impl Future<Output = EventResult<Option<Stopped>>> + Send;

    /// One tool call's kept record, inside this workspace, fleet and event.
    ///
    /// # Errors
    /// Reports a datastore that would not answer. A record of another
    /// workspace's fleet is `Ok(None)`, as an unknown call is.
    fn tool_call(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn_id: &Uuid7,
        call: CallAddress,
    ) -> impl Future<Output = EventResult<Option<ToolCallRow>>> + Send;
}

/// The production reader answers each directly.
impl WorkspaceTurns for History {
    fn page_for_workspace(
        &self,
        workspace: &Uuid7,
        fleet: Option<&Uuid7>,
        filter: &Filter,
        cursor: Option<&Cursor>,
        limit: i64,
    ) -> impl Future<Output = EventResult<Vec<TurnRow>>> + Send {
        Self::page_for_workspace(self, workspace, fleet, filter, cursor, limit)
    }

    fn page_of_actor(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        actor: &str,
        cursor: Option<&Cursor>,
        limit: i64,
    ) -> impl Future<Output = EventResult<Vec<TurnRow>>> + Send {
        Self::page_of_actor(self, workspace, fleet, actor, cursor, limit)
    }

    fn thread_for_fleet(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        cursor: Option<&Cursor>,
        limit: i64,
        event_type: Option<&str>,
    ) -> impl Future<Output = EventResult<Vec<TurnDetailRow>>> + Send {
        Self::filtered_thread_page(self, workspace, fleet, cursor, limit, event_type)
    }

    fn one(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn_id: &Uuid7,
    ) -> impl Future<Output = EventResult<Option<TurnDetailRow>>> + Send {
        Self::detail(self, workspace, fleet, turn_id)
    }

    fn stop(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn_id: &Uuid7,
    ) -> impl Future<Output = EventResult<Option<Stopped>>> + Send {
        Self::stop(self, workspace, fleet, turn_id)
    }

    fn tool_call(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn_id: &Uuid7,
        call: CallAddress,
    ) -> impl Future<Output = EventResult<Option<ToolCallRow>>> + Send {
        Self::tool_call(self, workspace, fleet, turn_id, call)
    }
}

/// What the steer verb acts through.
///
/// Its own trait rather than a method on [`WorkspaceTurns`], because it is
/// its own store: the reads hold a Postgres pool, and this holds the turn
/// ledger and the bus it notifies through — which is exactly the seam a suite
/// proving the refusal matrix must not have to construct.
pub trait FleetSteering: Send + Sync + std::fmt::Debug + 'static {
    /// Puts one message on the fleet's stream, answering with its event id and
    /// whether an earlier send of the same operation id already admitted it.
    ///
    /// `operation_id` is the CALLER's name for this operation, repeated across
    /// its retries, or `None` when it has none — see [`afd_turns::view::Steer`].
    ///
    /// # Errors
    /// Reports a queue that would not take the append.
    fn append(
        &self,
        fleet: &Uuid7,
        workspace: &Uuid7,
        actor: &str,
        request_json: &str,
        operation_id: Option<&str>,
    ) -> impl Future<Output = EventResult<Steered>> + Send;

    /// Puts one fleet's message on another fleet's stream, behind `guard`:
    /// the sender's run, proved again inside the turn's transaction.
    ///
    /// # Errors
    /// As [`afd_turns::view::Steer::append_from_fleet`]: a guard that does not
    /// hold answers `Ok(Err(Unheld))` with nothing written.
    fn append_from_fleet(
        &self,
        steer: FleetSteer<'_>,
        guard: &dyn Precondition,
    ) -> impl Future<Output = EventResult<Result<FleetSteered, Unheld>>> + Send;

    /// Puts `frame` on `fleet`'s live tail, best-effort — no answer, because
    /// a frame the queue refuses must not change the steer's.
    fn announce(&self, fleet: &str, frame: &TailFrame<'_>) -> impl Future<Output = ()> + Send;
}

/// The production ingress answers directly.
impl FleetSteering for Steer {
    fn append(
        &self,
        fleet: &Uuid7,
        workspace: &Uuid7,
        actor: &str,
        request_json: &str,
        operation_id: Option<&str>,
    ) -> impl Future<Output = EventResult<Steered>> + Send {
        Self::append_with_model(
            self,
            fleet,
            workspace,
            actor,
            request_json,
            operation_id,
            Some(&ImageModels),
        )
    }

    fn append_from_fleet(
        &self,
        steer: FleetSteer<'_>,
        guard: &dyn Precondition,
    ) -> impl Future<Output = EventResult<Result<FleetSteered, Unheld>>> + Send {
        Self::append_from_fleet(self, steer, guard)
    }

    fn announce(&self, fleet: &str, frame: &TailFrame<'_>) -> impl Future<Output = ()> + Send {
        Self::announce(self, fleet, frame)
    }
}

struct ImageModels;

impl afd_turns::ImageModelLookup for ImageModels {
    fn refusing_model<'a>(
        &self,
        connection: &'a mut sqlx::PgConnection,
        tenant: &'a Uuid7,
        tenant_model_id: Option<&'a Uuid7>,
    ) -> std::pin::Pin<Box<dyn Future<Output = afd_turns::Result<Option<String>>> + Send + 'a>>
    {
        Box::pin(async move {
            let reference =
                tenant_model_id.map_or(afd_credential::provider::PLATFORM_MODEL_REF, Uuid7::as_str);
            let model = afd_credential::provider::runtime_model(connection, tenant, reference)
                .await
                .map_err(|source| {
                    let code = source.code();
                    let unavailable = source.is_datastore_unavailable();
                    afd_turns::Error::image_model_lookup(source, code, unavailable)
                })?;
            Ok(match model {
                Some(model) if model.inference.api != af_wire::inference::InferenceApi::Chat => {
                    None
                }
                Some(model) => Some(model.model),
                None => Some(reference.to_owned()),
            })
        })
    }
}

#[cfg(test)]
mod integration_image_models {
    use afd_db::DbRole;
    use afd_db::test_util::{TestDatabase, mint_id};
    use afd_turns::ImageModelLookup as _;
    use sqlx::Connection as _;

    use super::ImageModels;

    #[tokio::test]
    async fn image_admission_distinguishes_a_missing_model_from_a_failed_lookup()
    -> Result<(), Box<dyn std::error::Error>> {
        let database = TestDatabase::shared().open(DbRole::Api, &[]).await;
        let mut connection = database.acquire().await?;
        let owner = mint_id();
        let reference = mint_id();
        assert_eq!(
            ImageModels
                .refusing_model(&mut connection, &owner, Some(&reference))
                .await?,
            Some(reference.as_str().to_owned()),
        );

        // A read-only transaction cannot lock the selected catalogue generation.
        // Its failure must not tell the person their model lacks image support.
        let mut transaction = connection.begin().await?;
        sqlx::query("SET TRANSACTION READ ONLY")
            .execute(&mut *transaction)
            .await?;
        let refusal = ImageModels
            .refusing_model(&mut transaction, &owner, Some(&reference))
            .await;
        let failure = refusal
            .err()
            .ok_or("model lookup on a read-only transaction unexpectedly returned a capability")?;
        assert_eq!(failure.code(), af_core::error_code::INTERNAL_DB_QUERY);
        assert_eq!(failure.detail(), af_core::error::DETAIL_DATABASE_ERROR);
        assert_eq!(failure.image_model(), None);
        transaction.rollback().await?;
        Ok(())
    }
}
