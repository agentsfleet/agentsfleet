//! The sandbox-side tools in a real microVM: each trial calls the tool a
//! run's model calls, built as the runner builds a run's tools, over the
//! guest's agent.

use afr_engine::Engine as _;
use afr_guest_client::{AgentSlot, GuestAgent};
use afr_tools::catalog::{MANAGE_PROCESS, RUN_COMMAND};
use afr_tools::{Backends, Run, ToolContext};
use guffbolt::{CallRef, ToolOutput};
use libtest_mimic::Failed;
use serde_json::{Value, json};

use crate::lane::{Lane, id_of, isolated};
use crate::run::{REACH_OUT, UNREACHABLE, expect, runtime, within};

/// A command that prints and then fails.
const EXIT_THREE: &str = "echo hi; exit 3";
/// The status that command fails with.
const THREE: i32 = 3;
/// Two sleeps in one process group, the shell waiting on the second.
const SLEEP_TWICE: &str = "sleep 60 & sleep 60";
/// How long the sleeping command is given before its group is killed.
const SHORT_TIMEOUT_MS: u64 = 500;
/// Prints how many `sleep` processes still live, zombies aside, giving a
/// killed group two seconds to go.
const SLEEPERS_LEFT: &str = "for _ in 1 2 3 4 5 6 7 8 9 10; do \
     n=$(cat /proc/[0-9]*/stat 2>/dev/null | grep -c '(sleep) [^Z]'); \
     [ \"$n\" = 0 ] && break; sleep 0.2; done; echo \"$n\"";
/// What that count reads when the whole group is gone.
const NONE_LEFT: &str = "0";
/// `outputs` as exactly `N` answers.
pub(crate) fn answers<const N: usize>(outputs: &[ToolOutput]) -> Result<&[ToolOutput; N], Failed> {
    outputs
        .try_into()
        .map_err(|_wrong_count| format!("{N} answers, got {outputs:?}").into())
}

/// `run_command`'s arguments: `command_line`, with `wait_ms_before_async` when given.
pub(crate) fn shell(command: &str, wait_ms: Option<u64>) -> Value {
    json!({"command_line": command, "wait_ms_before_async": wait_ms})
}

/// Calls `name` with `arguments` at step `step`, the tool built as a run
/// builds it over the sandbox `agent` serves, and lent the call the way
/// the router lends a sandbox-side one.
pub(crate) async fn called(
    agent: &dyn GuestAgent,
    run: &Run<'_>,
    step: u64,
    name: &str,
    arguments: &Value,
) -> Result<ToolOutput, Failed> {
    let slot = AgentSlot::ready(agent);
    let backends = Backends::new(run, &slot, None);
    let tools = backends.tools(&[name])?;
    let tool = tools.tool(name).ok_or("the run builds it")?;
    let call_ref = CallRef {
        step,
        index: 0,
        call_id: format!("call-{step}"),
    };
    let context = ToolContext {
        agent: Some(agent),
        run,
        call_ref: &call_ref,
    };
    Ok(tool.call(arguments, context).await)
}

/// Makes `calls` to `shell`, one after another, in one fresh sandbox, through
/// the tool a run builds; what each answered, in order.
pub(crate) fn shell_calls(
    lane: &Lane,
    run_id: &str,
    calls: &[Value],
) -> Result<Vec<ToolOutput>, Failed> {
    runtime().block_on(async {
        let engine = lane.microvms()?;
        let id = id_of(run_id);
        let request = isolated(&engine, &id)?;
        let sandbox = engine.prepare(request).await?;
        within(sandbox, async |sandbox| {
            let run = Run::default();
            let mut outputs = Vec::with_capacity(calls.len());
            for (step, arguments) in (1_u64..).zip(calls) {
                let agent = sandbox.agent();
                outputs.push(called(agent, &run, step, RUN_COMMAND.name(), arguments).await?);
            }
            Ok(outputs)
        })
        .await
    })
}

/// `shell` runs inside the sandbox, and the call carries the exit status and
/// leads with the output the thread's cell shows.
pub(crate) fn shell_exit_code(lane: &Lane) -> Result<(), Failed> {
    let outputs = shell_calls(lane, "shell-exit", &[shell(EXIT_THREE, None)])?;
    let [ran] = answers(&outputs)?;
    expect(
        ran.exit_code == Some(THREE) && ran.error_code.is_none(),
        format!("exit status {THREE} and no code, got {ran:?}"),
    )?;
    expect(
        ran.text.starts_with("hi\n"),
        format!("the output leads, got {:?}", ran.text),
    )
}

/// A backgrounded command killed via `manage_process(kill)` eliminates its whole tree.
pub(crate) fn shell_timeout(lane: &Lane) -> Result<(), Failed> {
    runtime().block_on(async {
        let engine = lane.microvms()?;
        let id = id_of("shell-timeout");
        let request = isolated(&engine, &id)?;
        let sandbox = engine.prepare(request).await?;
        within(sandbox, async |sandbox| {
            let run = Run::default();
            let agent = sandbox.agent();
            let bg = called(
                agent,
                &run,
                1,
                RUN_COMMAND.name(),
                &shell(SLEEP_TWICE, Some(SHORT_TIMEOUT_MS)),
            )
            .await?;
            expect(
                bg.text.contains("process_id "),
                format!("backgrounded, got {bg:?}"),
            )?;
            let pid_str: String = bg
                .text
                .split_once("process_id ")
                .map_or_default(|(_, rest)| {
                    rest.chars().take_while(char::is_ascii_digit).collect()
                });
            let process_id: u64 = pid_str
                .parse()
                .map_err(|failure| format!("expected a numeric process_id in {bg:?}: {failure}"))?;
            let killed = called(
                agent,
                &run,
                2,
                MANAGE_PROCESS.name(),
                &json!({"action": "kill", "process_id": process_id}),
            )
            .await?;
            expect(
                killed.error_code.is_none(),
                format!("killed, got {killed:?}"),
            )?;
            let left = called(
                agent,
                &run,
                3,
                RUN_COMMAND.name(),
                &shell(SLEEPERS_LEFT, None),
            )
            .await?;
            expect(
                left.text.trim() == NONE_LEFT,
                format!("no sleep outlives its sub-cgroup, got {:?}", left.text),
            )
        })
        .await
    })
}

/// A process `shell` starts cannot leave loopback.
pub(crate) fn shell_inherits_sandbox(lane: &Lane) -> Result<(), Failed> {
    let calls = [shell(REACH_OUT, None)];
    let outputs = shell_calls(lane, "shell-confined", &calls)?;
    let [reach] = answers(&outputs)?;
    expect(
        reach.text.contains(UNREACHABLE),
        format!("no route out, got {:?}", reach.text),
    )
}

/// Core Git workflows use the packaged executable without Perl. Remotes stay local.
pub(crate) const GIT_WORKFLOWS: &str = r"
python3 -I - <<'PY'
import json, os, shutil, subprocess, tempfile
from pathlib import Path

assert os.statvfs('/usr').f_flag & os.ST_RDONLY
ENV = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
ENV.update(GIT_CONFIG_NOSYSTEM='1', GIT_TERMINAL_PROMPT='0',
           GIT_AUTHOR_NAME='Fixture', GIT_AUTHOR_EMAIL='fixture@example.invalid',
           GIT_COMMITTER_NAME='Fixture', GIT_COMMITTER_EMAIL='fixture@example.invalid',
           GIT_AUTHOR_DATE='2026-01-01T00:00:00Z', GIT_COMMITTER_DATE='2026-01-01T00:00:00Z',
           GIT_ALLOW_PROTOCOL='file')
def git(directory, *args):
    result = subprocess.run(['git', *args], cwd=directory, env=ENV, capture_output=True, text=True)
    assert result.returncode == 0, (args, result.returncode, result.stdout, result.stderr)
    return result.stdout.strip()
def commit(directory, subject):
    git(directory, 'add', '.')
    git(directory, 'commit', '-qm', subject)
    return git(directory, 'rev-parse', 'HEAD')

assert shutil.which('perl') is None
assert not Path('/usr/bin/perl').exists()
with tempfile.TemporaryDirectory(dir='/workspace', prefix='git-no-perl-') as temporary:
    root = Path(temporary)
    seed = root/'seed'; seed.mkdir()
    git(seed, 'init', '-q', '-b', 'main')
    (seed/'README').write_text('base\n')
    base = commit(seed, 'Base')
    git(seed, 'branch', 'topic')
    git(seed, 'switch', '-q', 'topic')
    (seed/'café.txt').write_text('Unicode payload\n')
    (seed/'run.sh').write_text('#!/bin/sh\nprintf done\n'); (seed/'run.sh').chmod(0o755)
    topic = commit(seed, 'Topic')
    assert '+Unicode payload' in git(seed, 'diff', base, topic, '--', 'café.txt')
    assert '100755' in git(seed, 'ls-tree', 'HEAD', 'run.sh')
    git(seed, 'switch', '-q', 'main')
    git(seed, 'merge', '--no-ff', '-qm', 'Merge topic', 'topic')
    assert len(git(seed, 'rev-list', '--parents', '-n', '1', 'HEAD').split()) == 3
    remote = root/'remote.git'
    git(root, 'clone', '-q', '--bare', str(seed), str(remote))
    work = root/'work'; peer = root/'peer'
    git(root, 'clone', '-q', str(remote), str(work))
    git(root, 'clone', '-q', str(remote), str(peer))
    assert git(work, 'config', '--get', 'remote.origin.url') == str(remote)
    git(work, 'switch', '-qc', 'local')
    (work/'local.txt').write_text('local\n'); original_local = commit(work, 'Local')
    (peer/'remote.txt').write_text('remote\n'); remote_commit = commit(peer, 'Remote')
    git(peer, 'push', '-q', 'origin', 'main')
    git(work, 'fetch', '-q', 'origin')
    git(work, 'rebase', 'origin/main')
    rebased = git(work, 'rev-parse', 'HEAD')
    assert rebased != original_local
    assert git(work, 'rev-parse', 'HEAD^') == remote_commit
    assert (work/'remote.txt').read_text() == 'remote\n'
    git(work, 'switch', '-q', 'main')
    git(work, 'pull', '--ff-only', 'origin', 'main')
    assert git(work, 'rev-parse', 'HEAD') == remote_commit
    git(work, 'merge', '--ff-only', 'local')
    git(work, 'push', '-q', 'origin', 'main')
    assert git(root, '--git-dir', str(remote), 'rev-parse', 'main') == rebased
    assert git(work, 'log', '-2', '--format=%s').splitlines() == ['Local', 'Remote']
    assert git(work, 'status', '--porcelain') == ''
    git(work, 'tag', '-a', 'proof', '-m', 'Proof')
    assert git(work, 'rev-parse', 'proof^{}') == rebased
    linked = root/'linked'
    git(work, 'worktree', 'add', '--detach', str(linked), 'HEAD')
    assert (linked/'café.txt').read_text() == 'Unicode payload\n'
    assert git(linked, 'status', '--porcelain') == ''
    git(work, 'worktree', 'remove', str(linked))
    git(work, 'switch', '-qc', 'conflict')
    (work/'README').write_text('conflicting change\n'); commit(work, 'Conflict')
    git(work, 'switch', '-q', 'main')
    (work/'README').write_text('main change\n'); commit(work, 'Main change')
    result = subprocess.run(['git','merge','conflict'], cwd=work, env=ENV, capture_output=True, text=True)
    assert result.returncode == 1 and 'UU README' in git(work,'status','--porcelain'), result
    git(work, 'merge', '--abort')
    assert (work/'README').read_text() == 'main change\n'
    assert git(work,'status','--porcelain') == ''
    (work/'README').write_text('main change\nstaged\n')
    result = subprocess.run(['git','add','-p','README'], cwd=work, env=ENV, input='y\n', capture_output=True, text=True)
    assert result.returncode == 0 and '+staged' in git(work,'diff','--cached'), result
    git(work,'commit','-qm','Interactive staging')
    git(work,'gc','--prune=now')
    git(work,'fsck','--full')
    assert git(work,'show','--format=%s','--no-patch','HEAD') == 'Interactive staging'
    assert git(work,'show','HEAD:local.txt') == 'local'
    print(json.dumps({'git':git(work,'--version'), 'perl':shutil.which('perl'),
        'passed':['init','clone','add','commit','diff','branch','switch','merge','rebase',
                  'fetch','pull','push','config','status','log','show','tag','worktree',
                  'merge conflict and abort','interactive staging','gc','fsck','Unicode and executable files']}))
PY
";
