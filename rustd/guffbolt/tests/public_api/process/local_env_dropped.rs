//! A `LocalEnv` that is dropped while a process it started still runs.

#![cfg(unix)]

use rustix::process::{Pid, Signal, kill_process_group};

use super::*;

/// How long a process may run on after its environment was dropped before
/// the test calls it left behind.
const LEFT_BEHIND: Duration = Duration::from_secs(3);
/// A shell that leaves a job in the background holding its output, says its
/// own number, which is its group's, then becomes a second job. It starts
/// nothing after it speaks: a kill signals the processes then in a group,
/// and one being started at that instant can miss it.
const BACKGROUNDED: &str = "sleep 60 & echo $$; exec sleep 60";

/// The process number `process` says on its first line.
async fn first_number(process: &mut Process) -> Option<Pid> {
    let mut said = String::new();
    while !said.ends_with('\n') {
        let Some(ProcessEvent::Output { data, .. }) = process.events.recv().await else {
            break;
        };
        said.push_str(&String::from_utf8_lossy(&data));
    }
    said.trim().parse().ok().and_then(Pid::from_raw)
}

/// How `process` ended, and whether its output was still held open then.
async fn ending(process: &mut Process) -> Option<(Ending, bool)> {
    while let Some(event) = process.events.recv().await {
        if let ProcessEvent::Ended {
            ending,
            output_abandoned,
        } = event
        {
            return Some((ending, output_abandoned));
        }
    }
    None
}

/// The background job holds the shell's output open. An ending that comes
/// with the output closed, rather than given up on, shows the job ended with
/// the shell: the whole group was killed.
#[tokio::test]
async fn dropping_a_local_env_ends_every_process_it_still_tracks() {
    let (_directory, env) = local();
    let spawn = Spawn::program("/bin/sh").arg("-c").arg(BACKGROUNDED);
    let mut process = env.spawn(&spawn).await.expect("started");
    let group = first_number(&mut process)
        .await
        .expect("the shell said its number");

    drop(env);
    let ended = tokio::time::timeout(LEFT_BEHIND, ending(&mut process)).await;
    let ended = ended.ok().flatten();
    if ended != Some((Ending::Signaled(9), false)) {
        // Not left behind past the test: a member still runs, so the group's
        // number is still its own.
        let _killed = kill_process_group(group, Signal::KILL);
    }

    assert_eq!(ended, Some((Ending::Signaled(9), false)));
}
