//! An uncertain daemon publication reply is exposed as failed until reconciled.
use super::publication_fixture::{Publisher, publisher, repaired};
use super::*;
use afr_tools::sandbox::ScriptedGuest;

#[derive(Debug)]
struct Uncertain {
    native: Publisher,
    prior: bool,
    failure: Failure,
}

#[derive(Debug, Clone, Copy)]
enum Failure {
    Unknown,
    LostReply,
    RefusedRead,
    /// The daemon answers the publication with this, having written nothing.
    Answered(Unanswered),
    /// GitHub took the change for refused, and this is why.
    Refused(&'static str),
}

#[async_trait::async_trait]
impl RunVerbs for Uncertain {
    async fn schedules(&self, _: ScheduleCall<'_>) -> Result<String, Unanswered> {
        Err(Unanswered::Unreachable)
    }
    async fn message(&self, _: u64, _: &str, _: Option<&str>) -> Result<bool, Unanswered> {
        Err(Unanswered::Unreachable)
    }
    async fn durable_task_inputs(
        &self,
        query: DurableTaskInputsQuery,
    ) -> Result<DurableTaskInputsResponse<'static>, Unanswered> {
        self.native.durable_task_inputs(query).await
    }
    async fn durable_task_decision(
        &self,
        input: DecisionReservationInput,
    ) -> Result<DecisionEvaluation, Unanswered> {
        self.native.durable_task_decision(input).await
    }
    async fn durable_task_effects(
        &self,
        query: DurableTaskEffectsQuery,
    ) -> Result<DurableTaskEffectsPage, Unanswered> {
        if matches!(self.failure, Failure::RefusedRead) && query.limit == 1 {
            return Err(Unanswered::Unreachable);
        }
        if self.prior && query.limit == 1 {
            let mut effect = Publisher::receipt();
            effect.state = DurableTaskEffectState::Unknown;
            effect.commit = None;
            return Ok(DurableTaskEffectsPage {
                effects: vec![effect],
                next_cursor: None,
            });
        }
        self.native.durable_task_effects(query).await
    }
    async fn durable_task_publish(
        &self,
        input: DurableTaskEffectInput,
    ) -> Result<DurableTaskEffect, Unanswered> {
        if let Failure::Answered(reason) = self.failure {
            return Err(reason);
        }
        if let Failure::Refused(refusal) = self.failure {
            let mut receipt = Publisher::receipt();
            receipt.state = DurableTaskEffectState::Refused;
            receipt.commit = None;
            receipt.refusal = Some(refusal.to_owned());
            return Ok(receipt);
        }
        let mut receipt = self.native.durable_task_publish(input).await?;
        if matches!(self.failure, Failure::LostReply) {
            return Err(Unanswered::Unreachable);
        }
        receipt.state = DurableTaskEffectState::Unknown;
        receipt.commit = None;
        Ok(receipt)
    }
}

#[tokio::test]
async fn prior_unreconciled_effect_prevents_capture_and_new_publication() -> crate::Result<()> {
    let native = Uncertain {
        native: publisher(),
        prior: true,
        failure: Failure::Unknown,
    };
    let script = Script::new([vec![publication_guards::publication_call(), ended(false)]]);
    let agent = ScriptedGuest::new([]);
    let output =
        publication_guards::execute(&script, &native, native.native.goals.inputs.clone(), &agent)
            .await?;
    assert_eq!(agent.spawned().len(), 0);
    publication_guards::refusal(
        &native.native,
        output,
        "previous publication must be reconciled",
    )?;
    Ok(())
}

#[tokio::test]
async fn uncertain_publication_reply_does_not_claim_confirmed_tool_success() -> crate::Result<()> {
    let (checkout, native) = repaired().await;
    let native = Uncertain {
        native,
        prior: false,
        failure: Failure::Unknown,
    };
    let script = Script::new([vec![publication_guards::publication_call(), ended(false)]]);
    let output = publication_guards::execute(
        &script,
        &native,
        native.native.goals.inputs.clone(),
        &checkout.agent,
    )
    .await?;
    assert_uncertain_outcome(&native, output, "unknown")
}

#[tokio::test]
async fn refused_receipt_read_never_starts_validation_or_publication() -> crate::Result<()> {
    let native = Uncertain {
        native: publisher(),
        prior: false,
        failure: Failure::RefusedRead,
    };
    let script = Script::new([vec![publication_guards::publication_call(), ended(false)]]);
    let agent = ScriptedGuest::new([]);
    let output =
        publication_guards::execute(&script, &native, native.native.goals.inputs.clone(), &agent)
            .await?;
    assert_eq!(agent.spawned().len(), 0);
    publication_guards::refusal(
        &native.native,
        output,
        "Publication receipts could not be reconciled",
    )
}

#[tokio::test]
async fn lost_publication_reply_is_reconciled_without_another_physical_write() -> crate::Result<()>
{
    let (checkout, native) = repaired().await;
    let native = Uncertain {
        native,
        prior: false,
        failure: Failure::LostReply,
    };
    let script = Script::new([vec![publication_guards::publication_call(), ended(false)]]);
    let output = publication_guards::execute(
        &script,
        &native,
        native.native.goals.inputs.clone(),
        &checkout.agent,
    )
    .await?;
    assert_uncertain_outcome(&native, output, "confirmed")
}

// Value: protects=a fleet reads what became of its change, and is told to
// reconcile only what nobody knows yet; fails_when=a refusal reads as an
// unconfirmed result, or a lost one as a refusal; seam=the daemon's answer to
// the publication, through the root tool's own output.
#[tokio::test]
async fn a_refused_publication_says_why_and_only_an_unknown_one_asks_to_reconcile()
-> crate::Result<()> {
    use af_core::error_code;
    const UNCONFIRMED: &str = "[agentsfleetd_refused] The publication has no confirmed result, so it must be reconciled before another attempt. ";
    const GITHUB: &str = "GitHub refused this change: Resource not accessible by integration. Nothing was published.";
    let refused = |code| Failure::Answered(Unanswered::Refused(Some(code)));
    for (failure, unconfirmed, says) in [
        (Failure::Refused(GITHUB), false, GITHUB),
        (
            refused(error_code::DURABLE_TASK_STALE_STATE),
            false,
            "UZ-DT-002",
        ),
        (
            refused(error_code::DURABLE_TASK_EFFECT_UNCERTAIN),
            true,
            "UZ-DT-010",
        ),
        (
            refused(error_code::INTERNAL_DB_UNAVAILABLE),
            true,
            "UZ-INTERNAL-001",
        ),
        (
            Failure::Answered(Unanswered::Refused(None)),
            true,
            "refused",
        ),
        (Failure::Answered(Unanswered::Unreachable), true, ""),
    ] {
        let (checkout, native) = repaired().await;
        let native = Uncertain {
            native,
            prior: false,
            failure,
        };
        let script = Script::new([vec![publication_guards::publication_call(), ended(false)]]);
        let inputs = native.native.goals.inputs.clone();
        let output = publication_guards::execute(&script, &native, inputs, &checkout.agent).await?;
        let read = &output.records.first().expect("the call's record").output;
        assert_eq!(read.starts_with(UNCONFIRMED), unconfirmed, "{read}");
        assert!(read.contains(says), "{read}");
    }
    Ok(())
}

fn assert_uncertain_outcome(
    native: &Uncertain,
    output: crate::RunOutput,
    recorded_state: &str,
) -> crate::Result<()> {
    let trace = output
        .trace
        .as_ref()
        .ok_or_else(crate::decision::unavailable)?;
    assert_eq!(trace.calls.len(), 1);
    let call = trace
        .calls
        .first()
        .ok_or_else(crate::decision::unavailable)?;
    assert_eq!(call.name, "propose_change");
    assert_eq!(call.status, af_wire::tool_trace::ToolCallStatus::Failed);
    let record = output
        .records
        .first()
        .ok_or_else(crate::decision::unavailable)?;
    assert_eq!(
        record.output.split_once(' ').map(|(code, _)| code),
        Some("[agentsfleetd_refused]")
    );
    assert_eq!(
        native
            .native
            .published
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        1
    );
    assert_eq!(
        output
            .task
            .ok_or_else(crate::decision::unavailable)?
            .effect_watermark,
        1
    );
    assert_reconciled_evidence(native, recorded_state)
}

fn assert_reconciled_evidence(native: &Uncertain, recorded_state: &str) -> crate::Result<()> {
    let requests = native
        .native
        .goals
        .requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let evidence = requests
        .first()
        .ok_or_else(crate::decision::unavailable)?
        .evidence
        .to_string();
    assert!(evidence.contains(recorded_state));
    assert!(evidence.contains("native_publication_receipt"));
    Ok(())
}
