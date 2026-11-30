#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::io;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_core::env::{LOG_LEVEL_VAR, MapEnv};
use af_wire::runner::Kvm;
use afr_engine::{HostProbe, REQUIRED_CONTROLLERS};
use afr_supervisor::config::{ENV_API_URL, ENV_RUNNER_TOKEN, ENV_STORAGE_HOME, ENV_STREAM_URL};
use clap::Parser as _;
use tokio::signal::unix::{SignalKind, signal};
use tracing::Level;
use tracing_subscriber::Registry;
use tracing_subscriber::layer::{Context, Layer};

use super::engine::EngineChoice;
use super::host::Host;
use super::idle::Idle;
use super::probe::answer;
use super::{Cli, Command, RunArgs, log_filter, serve_host};

/// A microVM's first process is `agentsfleet-guest`, never this binary: the
/// runner has no `guest` entry, so clap refuses the word and the guest
/// entry's own flags after it.
#[test]
fn the_runner_has_no_guest_entry() {
    let entry = af_guest_wire::GuestEntry::new(4096, 37, af_guest_wire::Sizes::DEFAULT);
    let argv = ["agentsfleet-runner", "guest"]
        .into_iter()
        .map(std::ffi::OsString::from)
        .chain(entry.arguments());

    let refused = Cli::try_parse_from(argv).unwrap_err();

    assert_eq!(refused.kind(), clap::error::ErrorKind::InvalidSubcommand);
}

#[test]
fn every_entry_parses_and_nothing_else_does() {
    for (word, entry) in [
        ("run", Command::Run(RunArgs::default())),
        ("probe", Command::Probe),
    ] {
        assert_eq!(
            Cli::try_parse_from(["agentsfleet-runner", word])
                .unwrap()
                .command,
            entry
        );
    }
    for refused in [
        &["agentsfleet-runner", "serve"][..],
        &["agentsfleet-runner"][..],
    ] {
        assert!(
            Cli::try_parse_from(refused).err().is_some(),
            "{refused:?} parsed"
        );
    }
}

/// `run` builds a Firecracker microVM per run unless told otherwise, and
/// `--engine firecracker` says so; the engine states itself as a hardware
/// wall.
#[test]
fn run_selects_firecracker_by_default() {
    for args in [
        &["agentsfleet-runner", "run"][..],
        &["agentsfleet-runner", "run", "--engine", "firecracker"][..],
    ] {
        let Command::Run(run) = Cli::try_parse_from(args).unwrap().command else {
            unreachable!("the run entry");
        };
        assert_eq!(run.engine, EngineChoice::Firecracker);
    }
    let stated = afr_engine_firecracker::FIRECRACKER_CAPABILITIES;
    assert_eq!(stated.engine, af_wire::runner::SandboxEngine::Firecracker);
    assert_eq!(stated.isolation, af_wire::runner::Isolation::HardwareVm);
}

/// bubblewrap is no engine: `--engine bubblewrap` is refused as an invalid
/// value, and so is every name but Firecracker.
#[test]
fn test_bubblewrap_is_not_an_engine() {
    for refused in ["bubblewrap", "unknown", ""] {
        let error =
            Cli::try_parse_from(["agentsfleet-runner", "run", "--engine", refused]).unwrap_err();
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::InvalidValue,
            "{refused}"
        );
    }
    let choices: Vec<String> = <EngineChoice as clap::ValueEnum>::value_variants()
        .iter()
        .filter_map(clap::ValueEnum::to_possible_value)
        .map(|value| value.get_name().to_owned())
        .collect();
    assert_eq!(choices, ["firecracker"]);
}

/// An unreadable level falls back rather than refusing: a typo in a debugging
/// aid must not stop a runner starting.
///
/// Read off the filter the subscriber is built with, never off
/// `LevelFilter::current()`: that is a process-wide hint over every live
/// subscriber, and another test's scoped subscriber raises it while it runs.
#[test]
fn the_log_level_comes_from_the_environment_or_the_default() {
    let unreadable = MapEnv::from_pairs([(LOG_LEVEL_VAR, "loud")]);

    let filter = log_filter(&unreadable);
    super::install_logs(&unreadable, None);

    assert!(filter.would_enable("agentsfleet_runner", &Level::INFO));
    assert!(
        !filter.would_enable("agentsfleet_runner", &Level::DEBUG),
        "the default, {}, and nothing below it",
        super::DEFAULT_LEVEL
    );
}

// An operator debugging at trace must still not journal a model's raw reply,
// which the model library traces whole before the loop scrubs it.
#[test]
fn the_log_filter_holds_the_model_library_to_its_warnings_at_any_level() {
    let env = MapEnv::from_pairs([(LOG_LEVEL_VAR, "trace")]);

    let filter = log_filter(&env);

    assert!(filter.would_enable("agentsfleet_runner", &Level::TRACE));
    assert!(!filter.would_enable("rig::completions", &Level::TRACE));
    assert!(filter.would_enable("rig::completions", &Level::WARN));
}

/// A journal a test reads back.
#[derive(Debug, Clone, Default)]
struct Journal(Arc<Mutex<Vec<u8>>>);

impl Journal {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl io::Write for Journal {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A span layer that counts the spans it is shown.
#[derive(Debug)]
struct Spans(Arc<AtomicUsize>);

impl Layer<Registry> for Spans {
    fn on_new_span(
        &self,
        _attrs: &tracing::span::Attributes<'_>,
        _id: &tracing::span::Id,
        _ctx: Context<'_, Registry>,
    ) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// An operator quieting the journal quiets the journal and nothing else: at
/// `error`, the span layer still sees an info span, and the journal keeps the
/// error and drops the info record.
#[test]
fn a_quiet_log_level_quiets_the_journal_and_never_the_spans() {
    let env = MapEnv::from_pairs([(LOG_LEVEL_VAR, "error")]);
    let seen = Arc::new(AtomicUsize::new(0));
    let journal = Journal::default();
    let written = journal.clone();
    let subscriber = super::subscriber(&env, Some(Box::new(Spans(Arc::clone(&seen)))), move || {
        written.clone()
    });

    tracing::subscriber::with_default(subscriber, || {
        let run = tracing::info_span!("runner.run");
        let _entered = run.enter();
        tracing::info!(event = "an_info_line");
        tracing::error!(event = "an_error_line");
    });

    assert_eq!(
        seen.load(Ordering::SeqCst),
        1,
        "the span layer saw the run at `error`"
    );
    let text = journal.text();
    assert!(
        text.contains("an_error_line") && !text.contains("an_info_line"),
        "{text}"
    );
}

/// A host with every mechanism the Firecracker engine needs, or with none.
fn host(capable: bool) -> HostProbe {
    HostProbe {
        cgroup_controllers: REQUIRED_CONTROLLERS
            .iter()
            .map(|&controller| controller.to_owned())
            .collect(),
        kvm: if capable { Kvm::Usable } else { Kvm::Absent },
        toolbox_filesystem: capable,
        workspace_direct_io: None,
        egress: capable,
    }
}

/// `probe` answers with the whole report on either host, and succeeds only
/// where a sandbox can be built.
#[test]
fn the_probe_answer_succeeds_only_where_a_sandbox_can_be_built() {
    for (capable, status) in [
        (true, std::process::ExitCode::SUCCESS),
        (false, std::process::ExitCode::FAILURE),
    ] {
        let mut out = Vec::new();

        let answered = answer(
            &host(capable),
            &afr_engine_firecracker::FIRECRACKER_CAPABILITIES,
            &mut out,
        );

        assert_eq!(answered, status, "capable: {capable}");
        let text = String::from_utf8(out).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(
            parsed
                .get("checks")
                .is_some_and(serde_json::Value::is_array),
            "{text}"
        );
        assert!(text.ends_with("}\n"), "one closing newline");
    }
}

/// A writer that takes nothing, as stdout redirected to a full disk does.
struct Full;

impl io::Write for Full {
    fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::StorageFull.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A probe that cannot write its answer fails even on a capable host.
#[test]
fn a_probe_answer_that_cannot_be_written_fails() {
    assert_eq!(
        answer(
            &host(true),
            &afr_engine_firecracker::FIRECRACKER_CAPABILITIES,
            &mut Full
        ),
        std::process::ExitCode::FAILURE
    );
}

/// Sends SIGINT to this process, through `kill(1)`: this test crate writes no
/// unsafe code and declares no `libc`.
fn interrupt_self() {
    let sent = std::process::Command::new("kill")
        .args(["-INT", &std::process::id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success(), "SIGINT was delivered to this process");
}

/// A host serves until the process is asked to stop: its daemon unreachable,
/// it still announces its engine, pools sandboxes, and on the interrupt
/// drains, lets go of its engine and pool, and ends in success.
///
/// The interrupt is re-sent until the host returns, since one sent before the
/// host listens is lost; a guard registered first replaces the default
/// disposition, which would terminate this process, and tokio never removes
/// a handler once installed.
#[test]
fn a_host_serves_until_the_process_is_interrupted_and_then_ends_in_success() {
    let storage = tempfile::tempdir().unwrap();
    let storage_home = storage.path().to_str().unwrap();
    let token = format!("{}test", af_wire::paths::RUNNER_TOKEN_PREFIX);
    let env = MapEnv::from_pairs([
        (ENV_API_URL, "http://127.0.0.1:9/"),
        (ENV_STREAM_URL, "https://localhost:9"),
        (ENV_RUNNER_TOKEN, token.as_str()),
        (ENV_STORAGE_HOME, storage_home),
    ]);
    let (config, home) = afr_supervisor::boot(&env).unwrap();
    let settings = crate::config::read(&MapEnv::from_pairs([])).unwrap();
    let host = Host {
        engine: Box::new(Idle(None)),
        probe: host(true),
        resources: None,
        warm_pool: 1,
    };
    let listening = tokio::runtime::Runtime::new().unwrap();
    let _guard = listening.block_on(async { signal(SignalKind::interrupt()).unwrap() });
    let served = Arc::new(AtomicBool::new(false));
    let interrupting = {
        let served = Arc::clone(&served);
        std::thread::spawn(move || {
            while !served.load(Ordering::SeqCst) {
                interrupt_self();
                std::thread::sleep(Duration::from_millis(100));
            }
        })
    };

    let ended = serve_host(host, &config, home, &settings);
    served.store(true, Ordering::SeqCst);
    interrupting.join().unwrap();

    assert_eq!(ended, Ok(std::process::ExitCode::SUCCESS));
}
