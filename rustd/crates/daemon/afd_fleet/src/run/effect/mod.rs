//! A runner effect lands once per turn and call: a message, a schedule write,
//! a run-now.
//!
//! ```text
//!   request ─► key(turn, tool, call) ─► lock key ─► this call's item? ──yes─► its answer
//!                                                          │ no
//!                                                          ▼
//!                       a dead run's same ask beyond this run's? ──yes─► its answer, copied
//!                                                          │ no
//!                                                          ▼
//!                                    effect ─► item written with key and answer ─► commit
//! ```
//!
//! The key is the digest of the run's turn, the tool and the call as every
//! run of the turn would ask it: the request less its fence, item and call
//! number, which differ between runs. A retry of one call (its run, its
//! number) reads the answer it stored. A new call is a new write, unless a
//! dead run of the turn asked the same call more often than this run has: the
//! replacement's nth such ask reads the dead run's nth answer, so the
//! effect's destination sees one request. A transaction-scoped advisory lock
//! on the key holds while the effect runs, so a retry sent while the first is
//! in flight waits for it, then reads the answer the first stored and does
//! nothing again. An effect that failed
//! writes no item, so its retry runs it. The lock touches no row: the run's
//! renewals and settlement never wait on a post.
//!
//! The item outlives the run that wrote it until the turn settles, so a run
//! that takes a dead run's turn over reads what it finished
//! ([`Runs::finished_calls`]).

mod finished;

use af_core::id::Uuid7;
use af_wire::tool_detail::{ItemKind, ItemStatus};
use sqlx::{Postgres, Transaction};

use crate::error::{Result, query};
use crate::run::pull::RunService;
use crate::run::sql::effect as statement;
use crate::run::standing::Standing;

/// Statement name, for the context a query failure carries.
const CONTEXT_CLAIM: &str = "claim an effect's item";

/// Statement name, for the context a query failure carries.
const CONTEXT_RECORD: &str = "record an effect's item";

/// A retried call found its item and answered what the first stored.
const EVENT_DEDUPLICATED: &str = "effect_deduplicated";

/// One effect a run asks for, named by its call.
#[derive(Debug, Clone, Copy)]
pub struct Effect<'a> {
    /// The item the runner minted for the call.
    pub item_id: &'a Uuid7,
    /// The call's number within its run.
    pub call_number: u64,
    /// The fence the request presented, which the item keeps.
    pub fencing_token: u64,
    /// What the effect is, as the item names its tool.
    pub tool: &'static str,
    /// What the call asks for, as every run of the turn would send it.
    pub call: &'a str,
    /// Whether a dead run's same ask answers this run's.
    pub landing: Landing,
}

/// Whether a replacement run's ask is answered by what a dead run of the turn
/// stored for the same ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landing {
    /// Once per turn: a replacement's nth ask reads a dead run's nth answer,
    /// so the destination sees one request. A message, a create, a run-now.
    OncePerTurn,
    /// Once per call: only a retry of this run's own call reads its answer.
    /// An edit that sets state, which a replacement's deliberate repeat must
    /// set again: a replayed pause after an unpause leaves the state wrong.
    OncePerCall,
}

/// The body fields that differ between runs asking the same call.
const PER_RUN: [&str; 3] = ["fencing_token", "item_id", "call_number"];

/// What a call asks for, as every run of its turn would ask it.
///
/// `body` less its fence, item and call number, then the members its path
/// names: a replacement run asking what a dead run did names the same call.
#[must_use]
pub fn asked(body: &[u8], members: &[&str]) -> String {
    let mut asked: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    if let Some(fields) = asked.as_object_mut() {
        for field in PER_RUN {
            fields.remove(field);
        }
    }
    let mut call = asked.to_string();
    for member in members {
        call.push('\n');
        call.push_str(member);
    }
    call
}

impl Effect<'_> {
    /// The key the effect lands once under within `turn`.
    fn key(&self, turn: &Uuid7) -> String {
        key(turn, self.tool, self.call)
    }
}

/// The key `call` of `tool` lands once under within `turn`: what an effect's
/// item and a web call's receipt are both found by.
pub(crate) fn key(turn: &Uuid7, tool: &str, call: &str) -> String {
    let named = format!("{}\n{}\n{}", turn.as_str(), tool, call);
    af_core::etag::sha256_hex(named.as_bytes())
}

/// What claiming a call's item found.
#[derive(Debug)]
pub enum Claim {
    /// No item yet: run the effect, then [`Claimed::record`] its answer.
    Fresh(Box<Claimed>),
    /// The call already landed; this is the answer it stored.
    Done(String),
}

/// A call no item answers yet, held until its answer is recorded or it is
/// dropped, which lets a retry run the effect.
#[derive(Debug)]
pub struct Claimed {
    transaction: Transaction<'static, Postgres>,
    standing: Standing,
    item_id: Uuid7,
    sequence: i64,
    fence: i64,
    tool: &'static str,
    key: String,
}

impl Claimed {
    /// Writes the call's item with what the effect did, `arguments` (an
    /// object, its secret values masked), and what it answered, then lets a
    /// waiting retry read it.
    ///
    /// # Errors
    /// Reports arguments that do not serialize and a datastore that would not
    /// answer; the item is then not written, and a retry runs the effect again.
    pub async fn record<A: serde::Serialize + Sync>(
        mut self,
        arguments: &A,
        output: &str,
    ) -> Result<()> {
        let arguments =
            serde_json::to_string(arguments).map_err(af_core::json::Unreadable::from)?;
        self.write(&arguments, output).await?;
        self.transaction
            .commit()
            .await
            .map_err(query(CONTEXT_RECORD))
    }

    /// Writes the call's item, keyed, inside the claim's transaction.
    async fn write(&mut self, arguments: &str, output: &str) -> Result<()> {
        let lines = i64::try_from(output.lines().count()).unwrap_or(i64::MAX);
        sqlx::query(statement::INSERT_ITEM)
            .bind(&self.item_id)
            .bind(&self.standing.workspace_id)
            .bind(&self.standing.fleet_id)
            .bind(&self.standing.run_id)
            .bind(&self.standing.turn_id)
            .bind(self.fence)
            .bind(self.sequence)
            .bind(ItemKind::ToolCall.as_str())
            .bind(self.tool)
            .bind(ItemStatus::Succeeded.as_str())
            .bind(arguments)
            .bind(output)
            .bind(lines)
            .bind(&self.key)
            .execute(&mut *self.transaction)
            .await
            .map_err(query(CONTEXT_RECORD))?;
        Ok(())
    }

    /// Answers the call with what a dead run's same ask stored, writing it as
    /// this run's item too, so this run's next ask alike counts past it.
    async fn repeat(mut self, arguments: &str, output: String) -> Result<String> {
        self.write(arguments, &output).await?;
        self.transaction
            .commit()
            .await
            .map_err(query(CONTEXT_CLAIM))?;
        Ok(output)
    }
}

/// What `select_effect_replay.sql` found for an effect: either this run's own
/// stored answer (`same_run = true`) or a dead run's landed answer
/// (`same_run = false`) ready to be copied onto this run's item.
#[derive(sqlx::FromRow)]
struct EffectReplay {
    same_run: bool,
    arguments: Option<String>,
    output: String,
}

/// Checks for an existing answer on `connection`: `SELECT_EFFECT_REPLAY` for
/// once-per-turn effects, or `SELECT_ITEM_OUTPUT` alone for once-per-call.
async fn find_replay_on(
    connection: &mut sqlx::PgConnection,
    standing: &Standing,
    sequence: i64,
    key: &str,
    fence: i64,
    landing: Landing,
) -> Result<Option<EffectReplay>> {
    match landing {
        Landing::OncePerCall => {
            let output: Option<String> = sqlx::query_scalar(statement::SELECT_ITEM_OUTPUT)
                .bind(&standing.run_id)
                .bind(sequence)
                .fetch_optional(connection)
                .await
                .map_err(query(CONTEXT_CLAIM))?;
            Ok(output.map(|output| EffectReplay {
                same_run: true,
                arguments: None,
                output,
            }))
        }
        Landing::OncePerTurn => sqlx::query_as(statement::SELECT_EFFECT_REPLAY)
            .bind(&standing.run_id)
            .bind(sequence)
            .bind(key)
            .bind(fence)
            .fetch_optional(connection)
            .await
            .map_err(query(CONTEXT_CLAIM)),
    }
}

impl RunService {
    /// Checks without holding a transaction whether `effect` has already landed
    /// on this run or (for [`Landing::OncePerTurn`]) on a dead run of the same
    /// turn, so handlers with pre-claim vendor lookups replay the stored answer
    /// without re-running external I/O.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn replayed_effect(
        &self,
        standing: &Standing,
        effect: Effect<'_>,
    ) -> Result<Option<String>> {
        let sequence = i64::try_from(effect.call_number).unwrap_or(i64::MAX);
        let key = (effect.landing == Landing::OncePerTurn).then(|| effect.key(&standing.turn_id));
        let fence = i64::try_from(effect.fencing_token).unwrap_or(i64::MAX);
        let mut connection = self.runs.pool().acquire().await?;
        let found = find_replay_on(
            &mut connection,
            standing,
            sequence,
            key.as_deref().unwrap_or(""),
            fence,
            effect.landing,
        )
        .await?;
        drop(connection);
        if let Some(replay) = found {
            if replay.same_run {
                return Ok(Some(replay.output));
            }
            if let Claim::Done(output) = self.claim_effect(standing, effect).await? {
                return Ok(Some(output));
            }
        }
        Ok(None)
    }

    /// Claims the item `effect` names for the run `standing` proved: the
    /// answer it stored, the answer a dead run of the turn stored for the
    /// same ask, or the hold under which the effect runs once.
    ///
    /// The caller proves the run's standing first, so a superseded holder is
    /// refused before any item is read.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn claim_effect(&self, standing: &Standing, effect: Effect<'_>) -> Result<Claim> {
        let sequence = i64::try_from(effect.call_number).unwrap_or(i64::MAX);
        let key = effect.key(&standing.turn_id);
        let fence = i64::try_from(effect.fencing_token).unwrap_or(i64::MAX);
        let connection = self.runs.pool().acquire().await?;
        let mut transaction = Transaction::begin(connection, None)
            .await
            .map_err(query(CONTEXT_CLAIM))?;
        // Separate statement before the replay read so Read Committed takes
        // its snapshot after waiting on the advisory lock.
        sqlx::query(statement::LOCK_ITEM)
            .bind(&key)
            .execute(&mut *transaction)
            .await
            .map_err(query(CONTEXT_CLAIM))?;
        let replay = find_replay_on(
            &mut transaction,
            standing,
            sequence,
            &key,
            fence,
            effect.landing,
        )
        .await?;
        let claimed = Claimed {
            transaction,
            standing: standing.clone(),
            item_id: effect.item_id.clone(),
            sequence,
            fence,
            tool: effect.tool,
            key,
        };
        let output = match replay {
            Some(found) if found.same_run => {
                let _rolled_back = claimed.transaction.rollback().await;
                found.output
            }
            Some(found) => {
                let arguments = found.arguments.as_deref().unwrap_or("{}");
                claimed.repeat(arguments, found.output).await?
            }
            None => return Ok(Claim::Fresh(Box::new(claimed))),
        };
        let (run_id, item_id) = (standing.run_id.as_str(), effect.item_id.as_str());
        let (effect_kind, event) = (effect.tool, EVENT_DEDUPLICATED);
        tracing::info!(run_id, item_id, effect_kind, event);
        Ok(Claim::Done(output))
    }
}

#[cfg(test)]
mod tests;
