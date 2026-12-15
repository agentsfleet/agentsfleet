//! A durable run's sandbox is never parked: when its history cannot be saved
//! the task is blocked, and the sandbox is killed for its release.

use super::*;
use crate::run_loop::park::{Fate, Kept};
use af_wire::durable_task::{DecisionDurableTaskVersion, DurableTaskReport};

/// The fixture's run, ended with history to save and a waiting task.
fn ending(fixture: &Fixture) -> Result<Ending> {
    let task = fixture
        .prepared
        .inputs
        .current_durable_task
        .clone()
        .ok_or_else(|| error::config("fixture task missing"))?;
    let mut output = test_support::answer();
    output.task = Some(DurableTaskReport {
        durable_task: DecisionDurableTaskVersion {
            durable_task_id: task.durable_task_id.to_string(),
            generation: task.generation,
        },
        disposition: DurableTaskDisposition::Waiting,
        decision_call_id: Some(ID.to_owned()),
        checkpoint_id: None,
        covered_input_sequence: 7,
        effect_watermark: 5,
    });
    output.recovery = Some(DurableTaskRecovery {
        task,
        history: Zeroizing::new(b"saved conversation".to_vec()),
        moved_head: None,
    });
    Ok(Ending::Ran {
        output: Box::new(output),
        first_chunk: None,
    })
}

fn kept(fixture: &Fixture, sandbox: Box<dyn Sandbox>) -> Result<Kept> {
    Ok(Kept {
        recovery: Some(State {
            history: None,
            turn: None,
            base: None,
            base_paths: Vec::new(),
            base_walk: None,
            saved: None,
        }),
        sandbox,
        key: ParkKey {
            fleet: Uuid7::parse(&fixture.run.event.fleet_id)?,
            workspace: ID.to_owned(),
            limits: Limits::default(),
            policy: BuiltUnder::with_network(af_wire::policy::NetworkPolicy::default()),
        },
    })
}

#[tokio::test]
async fn a_durable_sandbox_that_cannot_save_its_history_is_killed_and_blocks_the_durable_task()
-> Result<()> {
    for fault in ["interrupted", "busy guest agent", "busy tenant"] {
        let mut fixture = Fixture::new(|_| None)?;
        let root = tempfile::tempdir()?;
        let parking = match fault {
            "busy guest agent" => Parking::BusyAgent,
            "busy tenant" => Parking::BusyTenant,
            _ => Parking::Works,
        };
        let (engine, sandbox) = sandbox(root.path(), parking).await?;
        let mut ending = ending(&fixture)?;
        let kept = kept(&fixture, sandbox)?;
        let run = fixture.run()?;
        if fault == "interrupted" {
            run.interrupt.cancel();
        }

        let fate = run.keep(Some(kept), &mut ending).await;

        assert!(
            matches!(fate, Fate::Killed(_)),
            "{fault}: killed, not parked"
        );
        let Ending::Ran { output, .. } = &ending else {
            return Err(error::config("the run no longer ran"));
        };
        assert!(output.recovery.is_none(), "{fault}: history is released");
        let task = output
            .task
            .as_ref()
            .ok_or_else(|| error::config("task report missing"))?;
        assert_eq!(task.disposition, DurableTaskDisposition::Blocked, "{fault}");
        assert_eq!(task.checkpoint_id, None, "{fault}");
        assert_eq!(
            engine.parked.load(Ordering::SeqCst),
            0,
            "{fault}: nothing is parked"
        );
        drop(run);
        assert_eq!(fixture.rig.calls().len(), 0, "{fault}: nothing is saved");
    }
    Ok(())
}
