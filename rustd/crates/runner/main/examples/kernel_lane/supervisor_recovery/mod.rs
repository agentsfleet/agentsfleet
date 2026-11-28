//! Genuine kernel recovery orchestration over a scripted external checkpoint service.
//! Reused object receipts prove capture/manifest ownership, not remote ciphertext persistence.
use crate::{
    lane::Lane,
    run::expect,
    supervisor::{Case, Observed},
    supervisor_model::call,
};
use af_wire::{durable_task::DurableTaskTarget, run::RunPayload};
use libtest_mimic::Failed;
use serde_json::{Value, json};
mod archive;
mod wire;
pub(crate) use archive::Archive;
pub(super) const TASK: &str = "019f0000-0000-7000-8000-000000000101";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Api,
    Repository,
    WrongHead,
}
#[derive(Debug, Clone)]
pub(crate) struct Config {
    pub(super) mode: Mode,
    pub(super) head: String,
    pub(super) toolbox: String,
    tree: String,
}
impl Config {
    #[expect(
        clippy::literal_string_with_formatting_args,
        reason = "`HEAD^{tree}` is a git revision spec, not a format string"
    )]
    pub(crate) fn new(
        mode: Mode,
        head: &[u8],
        toolbox: &str,
        root: &std::path::Path,
    ) -> Result<Self, Failed> {
        let output = std::process::Command::new("git")
            .current_dir(root.join("origins/acme/widget.git"))
            .args(["rev-parse", "HEAD^{tree}"])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()?;
        expect(output.status.success(), "isolated fixture origin tree")?;
        let tree = String::from_utf8(output.stdout)?.trim().to_owned();
        expect(
            tree.len() == 40 && tree.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "fixture tree object identifier",
        )?;
        Ok(Self {
            mode,
            head: String::from_utf8(head.to_vec())?.trim().to_owned(),
            toolbox: toolbox.to_owned(),
            tree,
        })
    }

    pub(crate) fn target(&self) -> DurableTaskTarget {
        if self.mode == Mode::Api {
            return DurableTaskTarget::ApiOnly;
        }
        DurableTaskTarget::ExistingPr {
            repository: "acme/widget".to_owned(),
            repository_id: 1,
            number: 1,
            branch: "main".to_owned(),
            base: "main".to_owned(),
            head: if self.mode == Mode::WrongHead {
                "0".repeat(40)
            } else {
                self.head.clone()
            },
            tree: self.tree.clone(),
            url: "https://github.com/acme/widget/pull/1".to_owned(),
            workflows: vec![],
        }
    }
    /// Binds `run` to the recovery task, judged by the fixture's decision
    /// profile: a task-bound run is the one that prepares as a task.
    pub(crate) fn configure(&self, run: &mut RunPayload<'_>) -> Result<(), Failed> {
        run.durable_task = Some(wire::task(self));
        run.decision = Some(Box::new(wire::assignment()?));
        Ok(())
    }
}
pub(crate) fn api(lane: &Lane) -> Result<(), Failed> {
    exercise(lane, Mode::Api)
}
pub(crate) fn repository(lane: &Lane) -> Result<(), Failed> {
    exercise(lane, Mode::Repository)
}
pub(crate) fn wrong_head(lane: &Lane) -> Result<(), Failed> {
    exercise(lane, Mode::WrongHead)
}
fn exercise(lane: &Lane, mode: Mode) -> Result<(), Failed> {
    let command = if mode == Mode::Api {
        "printf 'captured progress\\n' > progress.txt; cat progress.txt"
    } else {
        "printf 'captured progress\\n' >> widget/README.md; cat widget/README.md"
    };
    let observed = crate::supervisor::run(
        lane,
        Case {
            calls: vec![call("progress", "shell", json!({"command":command}))],
            repository: mode != Mode::Api,
            recovery: Some(mode),
            ..Case::default()
        },
    )?;
    expect(observed.prepared == 1, "one actual microVM preparation")?;
    expect(
        observed.origin_unchanged,
        "capture does not publish to the source repository",
    )?;
    let report = crate::supervisor_checks::report(&observed)?;
    if mode == Mode::WrongHead {
        expect(
            report.get("outcome") == Some(&json!("fleet_error")),
            "moved checkout cannot execute accepted work",
        )?;
        expect(
            !observed
                .received
                .iter()
                .any(|request| request.path.ends_with("/checkpoints")),
            "head mismatch prevents every capture plan",
        )?;
        return expect(
            report.get("durable_task").is_none_or(Value::is_null),
            "failed build has no task completion proof",
        );
    }
    completed(&observed, report, mode)
}
fn completed(observed: &Observed, report: &Value, mode: Mode) -> Result<(), Failed> {
    expect(
        report.pointer("/durable_task/disposition") == Some(&json!("waiting")),
        format!("saved task report: {report}"),
    )?;
    expect(
        report
            .pointer("/durable_task/checkpoint_id")
            .and_then(Value::as_str)
            .is_some(),
        "incremental checkpoint reaches report",
    )?;
    capture_order(observed, mode)?;
    expect(
        observed.received.iter().any(|request| {
            request
                .body
                .pointer("/contents/history_objects")
                .and_then(Value::as_array)
                .is_some_and(|items| !items.is_empty())
        }),
        "actual private history enters the checkpoint manifest",
    )?;
    let commit = observed.received.iter().rposition(|request| {
        request.method == "PATCH" && request.path.contains("/durable_tasks/checkpoints/")
    });
    let report_at = observed
        .received
        .iter()
        .position(crate::supervisor_checks::is_report);
    expect(
        matches!((commit,report_at),(Some(commit),Some(report)) if commit<report),
        "checkpoint commits before report",
    )?;
    captured_volume(observed, mode)?;
    expect(
        !report.to_string().contains("\"messages\""),
        "private conversation is not embedded in report",
    )
}

/// The chunks each manifest page a save wrote lists, by place and digest, in
/// the order the pages were written; a page that lists none is left out.
fn written_chunks(observed: &Observed) -> Vec<Vec<(u64, String)>> {
    let pages = observed.received.iter().filter_map(|request| {
        let blocks = request.body.pointer("/contents/blocks")?.as_array()?;
        let listed = blocks.iter().filter_map(|block| {
            let index = block.get("index")?.as_u64()?;
            Some((index, block.get("sha256")?.as_str()?.to_owned()))
        });
        Some(listed.collect::<Vec<_>>())
    });
    pages.filter(|page| !page.is_empty()).collect()
}

/// A microVM's workspace is a volume, so a task's saves map its chunks: no
/// page lists a file, every chunk a page names was registered, and an
/// increment over a retained base names every chunk the base does.
fn captured_volume(observed: &Observed, mode: Mode) -> Result<(), Failed> {
    let pages = written_chunks(observed);
    let (Some(first), Some(last)) = (pages.first(), pages.last()) else {
        return Err("a task's manifest maps the chunks of its volume".into());
    };
    let files = observed.received.iter().any(|request| {
        let entries = request.body.pointer("/contents/entries");
        entries
            .and_then(Value::as_array)
            .is_some_and(|entries| !entries.is_empty())
    });
    expect(!files, "no page of a volume's task lists a file")?;
    let registered: Vec<&str> = observed
        .received
        .iter()
        .filter_map(|request| request.body.get("objects")?.as_array())
        .flatten()
        .filter_map(|object| object.get("sha256")?.as_str())
        .collect();
    let named = pages.iter().flatten();
    expect(
        named
            .clone()
            .all(|(_, digest)| registered.contains(&digest.as_str())),
        "every chunk a manifest names was registered",
    )?;
    let covered = first
        .iter()
        .all(|(index, _)| last.iter().any(|(place, _)| place == index));
    expect(
        mode != Mode::Repository || (pages.len() > 1 && covered),
        "an increment names every chunk its retained base does",
    )
}

fn capture_order(observed: &Observed, mode: Mode) -> Result<(), Failed> {
    let plans: Vec<_> = observed
        .received
        .iter()
        .filter(|request| request.path.ends_with("/checkpoints"))
        .collect();
    let modes: Vec<_> = plans
        .iter()
        .filter_map(|request| request.body.get("mode").and_then(Value::as_str))
        .collect();
    expect(
        modes
            == if mode == Mode::Api {
                vec!["incremental"]
            } else {
                vec!["retain_base", "incremental"]
            },
        format!("capture order {modes:?}"),
    )
}
