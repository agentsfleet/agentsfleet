//! Single-statement connected heartbeat renewal with best-effort write fallback.

use std::time::Duration;

use af_core::id::Uuid7;
use af_observability::producers;
use af_wire::runner::{CapabilityReport, HeartbeatRequest, ParkedFleets};
use garde::Valid;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use serde_json::value::RawValue;
use sqlx::{PgConnection, types::Json};

use super::{
    Beat, EVENT_LIVENESS_WRITE, bounded_report, cordon, host::HostColumns, persist_selftest,
    policy, report, verdict,
};
use crate::capacity::authority::{Authority, Decision, Refusal, inactive};
use crate::error::Result;
use crate::policy::{AssignmentColumns, StoredVerdict, capability};
use crate::reconcile::reconcile;
use crate::spelling::{ALL_NETWORK_POLICIES, ALL_SANDBOX_TIERS};
use crate::sql;
use crate::store::Runners;

/// Inputs bundled for connected heartbeat renewal helpers.
pub(super) struct RenewInput<'a> {
    pub(super) authority: &'a Authority,
    pub(super) beat: &'a HeartbeatRequest<'a>,
    pub(super) parked: Option<&'a Valid<ParkedFleets<'a>>>,
    pub(super) active_attempts: &'a [Uuid7],
    pub(super) now: Timestamp,
}

#[derive(sqlx::FromRow)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "sqlx FromRow mirrors the SQL projection columns of renew_connection.sql"
)]
struct RenewedRow {
    sandbox_tier: String,
    network_policy: String,
    registry_allowlist: Json<Box<RawValue>>,
    worker_count: i32,
    degraded_reason: Option<String>,
    capability_report: Option<Json<Box<RawValue>>>,
    selftest_requested: bool,
    durable_tasks_enabled: bool,
    decision_model_id: Option<Uuid7>,
    credential_matches: bool,
    active: bool,
    status: String,
    owned: Option<bool>,
    runner_accepted: bool,
    lifted: bool,
    has_parked: bool,
    heartbeat_expires_at: Option<jiff_sqlx::Timestamp>,
    cancel_attempts: Vec<Uuid7>,
}

impl RenewedRow {
    fn assignment(&self) -> AssignmentColumns {
        AssignmentColumns {
            durable_tasks_enabled: self.durable_tasks_enabled,
            decision_model_id: self.decision_model_id.clone().map(String::from),
            sandbox_tier: self.sandbox_tier.clone(),
            network_policy: self.network_policy.clone(),
            registry_allowlist_json: self.registry_allowlist.0.get().to_owned(),
            worker_count: self.worker_count,
        }
    }
}

/// Named parameters for [`sql::runner::RENEW_CONNECTION`], keeping all 25 slots aligned in one place.
struct RenewParams<'a> {
    authority: &'a Authority,
    online_event_id: &'a Uuid7,
    lift_event_id: &'a Uuid7,
    beat_healthy: bool,
    cadence_window: Duration,
    uncordon_after: Duration,
    offline_after: Duration,
    heartbeat_ttl: Duration,
    host: HostColumns,
    incoming_report_present: bool,
    active_attempts: &'a [Uuid7],
}

impl RenewParams<'_> {
    async fn execute(
        &self,
        connection: &mut PgConnection,
    ) -> std::result::Result<Option<RenewedRow>, sqlx::Error> {
        sqlx::query_as::<_, RenewedRow>(sql::runner::RENEW_CONNECTION)
            .bind(self.authority.runner())
            .bind(self.authority.digest().as_str())
            .bind(self.authority.connection())
            .bind(sql::RUNNER_STATUS_ACTIVE)
            .bind(self.online_event_id)
            .bind(sql::event_type::RUNNER_ONLINE)
            .bind(sql::meta::LAST_SEEN_AT)
            .bind(sql::NEVER_SEEN.to_sqlx())
            .bind(self.beat_healthy)
            .bind(self.cadence_window)
            .bind(self.uncordon_after)
            .bind(self.lift_event_id)
            .bind(crate::cordon::LIFTED)
            .bind(sql::meta::REASON)
            .bind(crate::cordon::REASON)
            .bind(self.offline_after)
            .bind(self.heartbeat_ttl)
            .bind(self.host.cpus)
            .bind(self.host.memory)
            .bind(self.host.free_disk)
            .bind(self.incoming_report_present)
            .bind(self.active_attempts)
            .bind(ALL_SANDBOX_TIERS)
            .bind(ALL_NETWORK_POLICIES)
            .bind(sql::RUN_STATUS_ACTIVE)
            .fetch_optional(connection)
            .await
    }
}

impl Runners {
    /// Steady-state connected heartbeat folded into one atomic SQL statement.
    /// Falls back to policy read + liveness touch + connection extension on entropy
    /// failure or best-effort write refusal (such as a refused cordon lift).
    pub(super) async fn renew_folded(&self, input: &RenewInput<'_>) -> Result<Decision<Beat>> {
        let mut connection = self.pool().acquire().await?;
        let runner = input.authority.runner();
        let (online_event_id, lift_event_id) =
            match (self.event_id(input.now), self.event_id(input.now)) {
                (Ok(online), Ok(lift)) => (online, lift),
                (Err(error), _) | (_, Err(error)) => {
                    report(EVENT_LIVENESS_WRITE, runner, &error);
                    return self.renew_fallback(&mut connection, input, None).await;
                }
            };
        let incoming = bounded_report(input.beat);
        let validated_host = HostColumns::validate(input.beat.host);
        let host = validated_host.as_ref().copied().unwrap_or_default();
        let params = RenewParams {
            authority: input.authority,
            online_event_id: &online_event_id,
            lift_event_id: &lift_event_id,
            beat_healthy: cordon::beat_inputs_healthy(input.beat, incoming),
            cadence_window: self.clock().heartbeat_interval().saturating_mul(2),
            uncordon_after: self.clock().uncordon_after(),
            offline_after: self.clock().offline_after(),
            heartbeat_ttl: self.clock().ttl(),
            host,
            incoming_report_present: incoming.is_some(),
            active_attempts: input.active_attempts,
        };
        match params.execute(&mut connection).await {
            Ok(row) => {
                self.resolve_renewed(&mut connection, input, incoming, validated_host, row)
                    .await
            }
            Err(error) => {
                self.renew_fallback(&mut connection, input, Some(&error))
                    .await
            }
        }
    }

    async fn resolve_renewed(
        &self,
        connection: &mut PgConnection,
        input: &RenewInput<'_>,
        incoming: Option<&CapabilityReport<'_>>,
        validated_host: std::result::Result<HostColumns, String>,
        row: Option<RenewedRow>,
    ) -> Result<Decision<Beat>> {
        let row = match check_authority(row) {
            Decision::Allowed(row) => row,
            Decision::Refused(refusal) => return Ok(Decision::Refused(refusal)),
        };
        let assignment = row.assignment();
        // Decoded before accepting renewal: malformed stored assignments never pass silently.
        assignment.decode()?;
        let Some(heartbeat_expires_at) = row
            .runner_accepted
            .then_some(row.heartbeat_expires_at)
            .flatten()
            .map(jiff_sqlx::Timestamp::to_jiff)
        else {
            return Ok(Decision::Refused(Refusal::Superseded));
        };
        let runner = input.authority.runner();
        if row.lifted {
            cordon::announce_lift(runner);
        }
        HostColumns::commit(self.refused_facts(), runner, validated_host);
        let beat = self
            .finish_renewed(
                connection,
                input,
                incoming,
                assignment,
                heartbeat_expires_at,
                row,
            )
            .await;
        Ok(Decision::Allowed(beat))
    }

    async fn finish_renewed(
        &self,
        connection: &mut PgConnection,
        input: &RenewInput<'_>,
        incoming: Option<&CapabilityReport<'_>>,
        assignment: AssignmentColumns,
        heartbeat_expires_at: Timestamp,
        row: RenewedRow,
    ) -> Beat {
        let runner = input.authority.runner();
        let capability_json = row.capability_report.map(|value| value.0.get().to_owned());
        let stored_verdict = StoredVerdict {
            reason: row.degraded_reason,
        };
        let stored = capability(capability_json.as_deref());
        let verdict = reconcile(incoming.or(stored.as_ref()));
        verdict::persist(
            connection,
            runner,
            Some(input.authority),
            incoming,
            stored.as_ref(),
            &stored_verdict,
            verdict,
        )
        .await;
        let reported = persist_selftest(
            connection,
            runner,
            Some(input.authority),
            input.beat.selftest.as_ref(),
        )
        .await;
        let release_parked = self
            .reconcile_parks(
                connection,
                runner,
                input.parked,
                input.beat.closing,
                row.has_parked,
            )
            .await;
        producers::fleet::runner::seen(runner.as_str(), input.now);
        Beat {
            selftest_requested: row.selftest_requested && !reported,
            release_parked,
            assignment,
            verdict,
            recovered: stored_verdict.cleared_by(verdict),
            heartbeat_expires_at: Some(heartbeat_expires_at),
            cancel_attempts: row.cancel_attempts,
        }
    }

    async fn renew_fallback(
        &self,
        connection: &mut PgConnection,
        input: &RenewInput<'_>,
        write_error: Option<&sqlx::Error>,
    ) -> Result<Decision<Beat>> {
        let runner = input.authority.runner();
        let row = match policy::read(connection, runner, Some(input.authority)).await? {
            Decision::Allowed(row) => row,
            Decision::Refused(refusal) => return Ok(Decision::Refused(refusal)),
        };
        if let Some(error) = write_error {
            cordon::write_failed(runner, error);
        }
        let mut recorded = match self
            .record_beat(
                connection,
                runner,
                input.beat,
                input.parked,
                input.now,
                row,
                true,
            )
            .await?
        {
            Decision::Allowed(recorded) => recorded,
            Decision::Refused(refusal) => return Ok(Decision::Refused(refusal)),
        };
        let Some(heartbeat_expires_at) = self
            .extend_connection_heartbeat(connection, input.authority)
            .await?
        else {
            return Ok(Decision::Refused(Refusal::Superseded));
        };
        let cancel_attempts = self
            .cancelled_attempts(connection, runner, input.active_attempts)
            .await?;
        recorded.heartbeat_expires_at = Some(heartbeat_expires_at);
        recorded.cancel_attempts = cancel_attempts;
        Ok(Decision::Allowed(recorded))
    }
}

fn check_authority(row: Option<RenewedRow>) -> Decision<RenewedRow> {
    match row {
        None
        | Some(RenewedRow {
            credential_matches: false,
            ..
        }) => Decision::Refused(Refusal::Credential),
        Some(RenewedRow {
            active: false,
            status,
            ..
        }) => Decision::Refused(inactive(&status)),
        Some(RenewedRow {
            owned: None | Some(false),
            ..
        }) => Decision::Refused(Refusal::Superseded),
        Some(row) => Decision::Allowed(row),
    }
}
