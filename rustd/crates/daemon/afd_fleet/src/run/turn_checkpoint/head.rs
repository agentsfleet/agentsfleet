//! Absence permits a clean start; present but incompatible state is an error.

use af_wire::run::TurnResume;

use super::{TurnCheckpoints, TurnRun, allocation, guard::TurnRunGuard, row::Plan, transaction};
use crate::{
    Result,
    durable_task::{
        checkpoint::StoredObject,
        storage::{CheckpointKeys, Held},
    },
    error::query,
    run::Runs,
};

impl TurnCheckpoints {
    /// Resolve the event's last committed generation under the newly issued run.
    ///
    /// A head whose workspace key is missing, will not open or did not seal it
    /// is no checkpoint: the workspace's generations are retired and the run
    /// starts from its original message.
    ///
    /// # Errors
    /// Refuses stale authority or incompatible present state; datastore failures
    /// never become a missing checkpoint or permission to start a fresh model run.
    pub async fn resume(&self, runs: &Runs, run: TurnRun<'_>) -> Result<Option<TurnResume>> {
        self.resume_with_owner(runs, run)
            .await
            .map(|(_turn_id, descriptor)| descriptor)
    }

    /// Resolve both the daemon-owned root turn (`loops.root_asking_turn`) and
    /// its last committed generation under the newly issued run.
    ///
    /// # Errors
    /// Same as [`Self::resume`].
    pub async fn resume_with_owner(
        &self,
        runs: &Runs,
        run: TurnRun<'_>,
    ) -> Result<(af_core::id::Uuid7, Option<TurnResume>)> {
        let mut connection = transaction::acquire(runs.pool()).await?;
        let (checkpoint_turn_id, descriptor, retire_workspace) = self
            .resume_with_owner_on(runs, &mut connection, run)
            .await?;
        transaction::recycle(connection);
        if let Some(workspace) = retire_workspace {
            self.retire_workspace(&workspace).await?;
        }
        Ok((checkpoint_turn_id, descriptor))
    }

    /// Runs [`Self::resume_with_owner`] over a caller-held connection on the same pool,
    /// returning any workspace whose unusable checkpoint generations must be retired
    /// after releasing the connection.
    ///
    /// # Errors
    /// Same as [`Self::resume`].
    pub(crate) async fn resume_with_owner_on(
        &self,
        runs: &Runs,
        connection: &mut sqlx::PgConnection,
        run: TurnRun<'_>,
    ) -> Result<(
        af_core::id::Uuid7,
        Option<TurnResume>,
        Option<af_core::id::Uuid7>,
    )> {
        let mut owner = TurnRunGuard::lock(runs, connection, run).await?;
        let checkpoint_turn_id = owner.current.turn_id.clone();
        let Some(id) = allocation::head(&mut owner).await? else {
            owner.commit_checked().await?;
            return Ok((checkpoint_turn_id, None, None));
        };
        let plan = Plan::load(&mut owner, &id).await?;
        let workspace = owner.current.workspace_id.clone();
        let descriptor = if self.readable(&mut owner, &plan).await? {
            Some(plan.descriptor(&owner)?)
        } else {
            None
        };
        owner.commit().await?;
        let retire = descriptor.is_none().then_some(workspace);
        Ok((checkpoint_turn_id, descriptor, retire))
    }

    /// Retires unusable checkpoint generations for `workspace` on a connection of its own.
    ///
    /// # Errors
    /// Reports datastore failures during retirement.
    pub(crate) async fn retire_workspace(&self, workspace: &af_core::id::Uuid7) -> Result<()> {
        self.keys.retire(workspace).await?;
        Ok(())
    }

    /// Whether the workspace's present key sealed this generation, judged by
    /// one of its objects' identities; a generation with no files is judged
    /// when its root is opened.
    async fn readable(&self, owner: &mut TurnRunGuard<'_>, plan: &Plan) -> Result<bool> {
        let workspace = owner.current.workspace_id.clone();
        let Held::Usable(key) = self.keys.for_restore(&mut owner.tx, &workspace).await? else {
            return Ok(false);
        };
        let object: Option<StoredObject> = sqlx::query_as(include_str!("sql/head_object.sql"))
            .bind(&plan.id)
            .bind(&workspace)
            .fetch_optional(&mut *owner.tx)
            .await
            .map_err(query("read one object of the turn recovery head"))?;
        let sealed = object.is_none_or(|object| object.sealed_under(&key));
        if !sealed {
            CheckpointKeys::mismatched(&workspace);
        }
        Ok(sealed)
    }
}
