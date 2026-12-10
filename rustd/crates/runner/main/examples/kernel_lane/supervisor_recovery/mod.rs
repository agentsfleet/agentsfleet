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
            calls: vec![call(
                "progress",
                "run_command",
                json!({"command_line": command}),
            )],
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
    captured_file(observed, mode)?;
    expect(
        !report.to_string().contains("\"messages\""),
        "private conversation is not embedded in report",
    )
}

fn captured_file(observed: &Observed, mode: Mode) -> Result<(), Failed> {
    let (path, content) = if mode == Mode::Api {
        ("progress.txt", "captured progress\n")
    } else {
        ("widget/README.md", "first\ncaptured progress\n")
    };
    let digest = af_core::etag::sha256_hex(content.as_bytes());
    let expected_len = u64::try_from(content.len())?;
    let entry = observed.received.iter().find_map(|request| {
        request
            .body
            .pointer("/contents/entries")
            .and_then(Value::as_array)
            .and_then(|entries| {
                entries.iter().find(|entry| {
                    entry.get("path") == Some(&json!(path))
                        && entry.get("size") == Some(&json!(expected_len))
                })
            })
    });
    let entry = entry.ok_or("manifest binds the tool-written path and length")?;
    let registered_file = observed.received.iter().any(|request| {
        request
            .body
            .get("objects")
            .and_then(Value::as_array)
            .is_some_and(|objects| object_registered(objects, entry, expected_len, &digest))
    });
    expect(
        registered_file,
        "actual tool-written bytes enter object registration",
    )
}

fn object_registered(objects: &[Value], entry: &Value, expected_len: u64, digest: &str) -> bool {
    if entry.pointer("/content/storage").and_then(Value::as_str) != Some("packed") {
        return objects
            .iter()
            .any(|object| object.get("sha256") == Some(&json!(digest)));
    }
    let length = entry
        .pointer("/content/length")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let offset = entry
        .pointer("/content/offset")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    length == expected_len
        && objects.iter().any(|object| {
            object.get("kind") == Some(&json!("file"))
                && object
                    .get("size")
                    .and_then(Value::as_u64)
                    .is_some_and(|size| {
                        size >= offset.saturating_add(length)
                            && (size != expected_len
                                || object.get("sha256") == Some(&json!(digest)))
                    })
        })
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
    let valid = if mode == Mode::Api {
        !modes.is_empty() && modes.iter().all(|kind| *kind == "incremental")
    } else {
        modes.len() >= 2
            && modes.first() == Some(&"retain_base")
            && modes
                .get(1..)
                .is_some_and(|rest| rest.iter().all(|kind| *kind == "incremental"))
    };
    expect(valid, format!("capture order {modes:?}"))
}
