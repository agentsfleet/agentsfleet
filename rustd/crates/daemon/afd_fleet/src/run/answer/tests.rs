//! What an issued run tells its runner about the sandbox the runner keeps parked.
//!
//! The assignment decides whether the keeper resumes its park; this proves the
//! decision reaches the bytes the runner reads, in both directions, so a
//! render that dropped it or spelled it constant fails here.
#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the restriction set is for the daemon"
)]

use std::borrow::Cow;

use af_wire::policy::{ContextBudget, ExecutionPolicy, NetworkPolicy};
use af_wire::run::RunUpload;
use af_wire::turn::TurnKind;
use serde_json::Value;

use super::{Context, payload};
use crate::run::envelope::Acquired;
use crate::run::installed::Installed;
use crate::run::test_dead;

/// Where the rendered answer says whether to resume the parked sandbox.
const RESUME_PARK: &str = "/run/resume_park";

/// Where the rendered answer names the fleet to its runner.
const NAME: &str = "/run/name";

/// The fixture fleet's name.
const FLEET_NAME: &str = "Support triage";

/// The fleet as the assignment read it from its row.
fn installed() -> Installed {
    Installed {
        workspace_id: test_dead::id(2),
        name: FLEET_NAME.to_owned(),
        model_ref: "platform-default".to_owned(),
        reasoning_effort: None,
        http_egress: af_fleet_runtime::config::HttpEgress::Restricted,
        package_domains: false,
    }
}

/// A policy granting nothing, which the render copies through untouched.
fn policy() -> ExecutionPolicy<'static> {
    ExecutionPolicy {
        effort_fallback: None,
        reasoning_effort: None,
        inference: None,
        model_context_tokens: 0,
        network_policy: NetworkPolicy::default(),
        tools: Vec::new(),
        secrets_map: None,
        mintable: Vec::new(),
        mcp_servers: Vec::new(),
        provider: Cow::Borrowed("anthropic"),
        api_key: Cow::Borrowed("fixture-key"),
        inference_host: Cow::Borrowed("api.example"),
        base_url: None,
        repository_binding: None,
        context: ContextBudget {
            memory_checkpoint_every: 5,
            stage_chunk_threshold: 0.75,
            model: Cow::Borrowed("model"),
            context_cap_tokens: 0,
        },
    }
}

/// The answer a runner reads for an assignment that did, or did not, find its park
/// live.
fn rendered(resume_park: bool) -> Value {
    rendered_with(resume_park, false)
}

/// The same answer, from a replica that does or does not resume a dead run's
/// ordinary turn from its save.
fn rendered_with(resume_park: bool, resume_from_checkpoint: bool) -> Value {
    rendered_with_uploads(resume_park, resume_from_checkpoint, Vec::new())
}

fn rendered_with_uploads(
    resume_park: bool,
    resume_from_checkpoint: bool,
    uploads: Vec<RunUpload>,
) -> Value {
    let acquired = Acquired {
        addressed: false,
        predecessor_run_id: None,
        resume_park,
        ..test_dead::acquired()
    };
    let installed = installed();
    let run_id = test_dead::id(4);
    let run = payload(
        &run_id,
        &acquired,
        TurnKind::Chat,
        &installed,
        policy(),
        Context {
            turn_resume: None,
            checkpoint_turn_id: None,
            history: Vec::new(),
            finished_calls: Vec::new(),
            memory: None,
            compaction: None,
            decision: None,
            task: None,
            task_source: None,
            expires_at: acquired.held_until,
            unfinished_tasks: Vec::new(),
            completed_tasks: Vec::new(),
            resume_from_checkpoint,
            subagent: None,
            share_overlays: Vec::new(),
            workspace_capabilities: None,
            uploads,
        },
    );
    serde_json::to_value(af_wire::protocol::Down::Run {
        run: af_wire::run::TaggedRun::Fleet(Box::new(run)),
    })
    .expect("an assignment renders")
}

#[test]
fn a_rendered_run_names_its_fleet() {
    assert_eq!(
        rendered(false).pointer(NAME),
        Some(&Value::String(FLEET_NAME.to_owned()))
    );
}

#[test]
fn test_a_rendered_run_says_whether_the_assignment_resumes_the_park() {
    for resume_park in [true, false] {
        assert_eq!(
            rendered(resume_park).pointer(RESUME_PARK),
            Some(&Value::Bool(resume_park)),
            "the assignment's resume_park is {resume_park}"
        );
    }
}

// Value: protects=the runner learns whether its turn's save can ever be read;
// fails_when=the flag is dropped or fixed, so a runner saves turns nothing
// resumes; why_new=the assignment did not carry the replica's setting;
// seam=the issued assignment as the runner reads it.
#[test]
fn a_rendered_run_says_whether_a_save_can_resume_its_turn() {
    for resume in [true, false] {
        assert_eq!(
            rendered_with(false, resume).pointer("/run/resume_from_checkpoint"),
            Some(&Value::Bool(resume)),
            "the assignment's resume_from_checkpoint is {resume}"
        );
    }
}

#[test]
fn a_rendered_run_carries_its_uploads() {
    let upload = RunUpload {
        id: "019a0000-0000-7000-8000-000000000099".to_owned(),
        name: Some("report.pdf".to_owned()),
        media_type: "application/pdf".to_owned(),
        size_bytes: 512,
        sha256: "ab".repeat(32),
        url: Some("https://bucket.example.test/obj".to_owned()),
    };
    let rendered = rendered_with_uploads(false, false, vec![upload]);
    assert_eq!(
        rendered.pointer("/run/uploads/0/name"),
        Some(&Value::String("report.pdf".to_owned()))
    );
    assert_eq!(
        rendered.pointer("/run/uploads/0/url"),
        Some(&Value::String("https://bucket.example.test/obj".to_owned()))
    );
}
