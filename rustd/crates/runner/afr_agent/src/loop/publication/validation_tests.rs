//! How a validation command's ending reads to the fleet, and how long it may
//! run.

#![expect(
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::time::Duration;

use af_core::test_util::trace::Capture;
use af_guest_wire::Ending;
use afr_guest_client::ProcessId;
use afr_tools::sandbox::{ScriptedGuest, ScriptedProcess};
use tokio_util::sync::CancellationToken;

use super::{Invocation, validate};
use crate::fixture::losing::{Losing, Lost};

const LEFT: Duration = Duration::from_secs(480);

fn asking(timeout_seconds: Option<u32>) -> Invocation {
    Invocation {
        validation: vec!["make".to_owned(), "test".to_owned()],
        timeout_seconds,
    }
}

/// What one scripted command, asked to run `timeout_seconds`, reads as.
async fn read(process: ScriptedProcess, timeout_seconds: Option<u32>) -> Result<String, String> {
    let agent = ScriptedGuest::new([process]);
    let stop = CancellationToken::new();
    validate(&agent, "project", &asking(timeout_seconds), LEFT, &stop)
        .await
        .map_err(|refused| refused.text)
}

// Value: protects=the command may use every second the run still works, and no
// second more; seam=the limit the sandbox ends it at.
#[tokio::test]
async fn a_command_gets_the_time_it_names_within_what_the_run_has_left() {
    for (asked, limit) in [
        (None, LEFT),
        (Some(30), Duration::from_secs(30)),
        (Some(479), Duration::from_secs(479)),
        (Some(480), LEFT),
        (Some(u32::MAX), LEFT),
    ] {
        let agent = ScriptedGuest::new([ScriptedProcess::exits("", 0)]);
        let stop = CancellationToken::new();
        let read = validate(&agent, "project", &asking(asked), LEFT, &stop).await;
        assert!(read.is_ok(), "{asked:?}");
        let spawned = agent.spawned();
        let command = spawned.first().expect("the command was started");
        assert_eq!(command.time_limit(), Some(limit), "{asked:?}");
        assert_eq!(command.argv(), ["make", "test"]);
        assert_eq!(command.working_directory(), Some("project"));
    }
}

// Value: protects=a long failing log shows its end, where the failure is, and
// says how much of its middle is not shown; fails_when=only its start is kept.
#[tokio::test]
async fn a_failed_command_shows_both_ends_of_its_output_and_marks_the_cut() {
    let log = format!("first line\n{}\nassertion failed", "x".repeat(100_000));

    let refused = read(ScriptedProcess::exits(&log, 101), None)
        .await
        .expect_err("a failed command");

    assert!(
        refused.starts_with(
            "[agentsfleetd_refused] Validation failed, so nothing was published. Process exited with code 101.\nfirst line\n"
        ),
        "{}",
        refused.get(..200).unwrap_or(&refused)
    );
    assert!(refused.ends_with("x\nassertion failed"));
    assert!(
        refused.contains("... 60028 bytes omitted ..."),
        "the cut is marked"
    );
}

#[tokio::test]
async fn a_passing_command_whose_output_was_left_open_says_so() {
    let left_open = ScriptedProcess::ends_abandoned("checks passed", Ending::Exited(0));
    assert_eq!(
        read(left_open, None).await,
        Ok("checks passed\n... the process ended with its output still open; what was written after is not shown ...".to_owned())
    );
}

// Value: protects=a command ended by the clock says whose clock it was, so the
// fleet knows whether a longer time or an earlier start helps.
#[tokio::test]
async fn a_command_ended_by_the_clock_says_whether_it_or_the_run_ran_out() {
    let ran_out = || ScriptedProcess::ends("40 of 90 passed", Ending::TimedOut);
    assert_eq!(
        read(ran_out(), Some(30)).await,
        Err("[timed_out] Validation was still running after the 30 seconds it was given, so it was stopped and nothing was published.\n40 of 90 passed".to_owned())
    );
    assert_eq!(
        read(ran_out(), Some(600)).await,
        Err("[timed_out] Validation was still running when this run's working time ended, so it was stopped and nothing was published. It had 480 seconds. Ask for the publication at the start of the task's next run, or give a shorter command.\n40 of 90 passed".to_owned())
    );
}

// Value: a sandbox that never reports the ending does not hold the run.
#[tokio::test(start_paused = true)]
async fn a_command_whose_ending_never_comes_is_given_up_after_its_time() {
    let started = tokio::time::Instant::now();

    let refused = read(ScriptedProcess::stays_open("started"), Some(30))
        .await
        .expect_err("no ending");

    assert!(refused.starts_with("[timed_out] Validation was still running after the 30 seconds"));
    assert!(started.elapsed() < Duration::from_secs(36));
}

#[tokio::test]
async fn a_command_that_was_killed_vanished_or_never_started_publishes_nothing() {
    assert_eq!(
        read(ScriptedProcess::ends("", Ending::OutOfMemory), None).await,
        Err("[agentsfleetd_refused] Validation failed, so nothing was published. Process killed: out of memory.\n".to_owned())
    );
    assert_eq!(
        read(ScriptedProcess::vanishes("partial"), None).await,
        Err("[interrupted] The task's workspace went away before its change was read and validated, so nothing was published.".to_owned())
    );
    let agent = ScriptedGuest::new([]);
    let stop = CancellationToken::new();
    let refused = validate(&agent, "project", &asking(None), LEFT, &stop).await;
    assert_eq!(
        refused.expect_err("no process").text,
        "[sandbox_unavailable] The validation command could not be started in the task's workspace, so nothing was published."
    );
}

#[tokio::test]
async fn a_stop_kills_the_command() {
    let agent = ScriptedGuest::new([ScriptedProcess::stays_open("started")]);
    let stop = CancellationToken::new();
    let input = asking(None);
    let (read, ()) = tokio::join!(validate(&agent, "project", &input, LEFT, &stop), async {
        while agent.spawned().is_empty() {
            tokio::task::yield_now().await;
        }
        stop.cancel();
    });
    assert_eq!(
        read.expect_err("stopped").text,
        "[interrupted] The run was stopped before its change was read and validated, so nothing was published."
    );
    assert_eq!(agent.killed(), [ProcessId::new(1)]);
}

#[tokio::test]
async fn a_command_a_stop_could_not_kill_is_recorded() {
    let scripted = ScriptedGuest::new([ScriptedProcess::stays_open("started")]);
    let agent = Losing {
        agent: &scripted,
        lost: Lost::Kill,
    };
    let stop = CancellationToken::new();
    let input = asking(None);
    let records = Capture::install();
    let (read, ()) = tokio::join!(validate(&agent, "project", &input, LEFT, &stop), async {
        while scripted.spawned().is_empty() {
            tokio::task::yield_now().await;
        }
        stop.cancel();
    });

    assert!(read.is_err(), "stopped");
    let record = records.only("publication_command_kill_failed");
    assert_eq!(record.field("error_code"), Some("UZ-INTERNAL-003"));
    assert!(record.field("reason").is_some(), "{record:?}");
}

#[tokio::test]
async fn a_command_that_names_no_program_starts_nothing() {
    let agent = ScriptedGuest::new([]);
    let stop = CancellationToken::new();
    let input = Invocation {
        validation: Vec::new(),
        timeout_seconds: None,
    };

    let read = validate(&agent, "project", &input, LEFT, &stop).await;

    assert_eq!(
        read.expect_err("no program").text,
        "[invalid_arguments] `validation` needs a program and no empty argument, and `timeout_seconds` must be at least 1."
    );
    assert_eq!(agent.spawned().len(), 0);
}
