#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use af_core::test_util::trace::Capture;
use af_wire::credentials::MintCredentialResponse;
use af_wire::policy::{RepositoryAccess, RepositoryBinding};
use af_wire::run::RunPayload;
use afr_tools::catalog::{FILE_READ, GIT, HTTP_REQUEST};
use afr_tools::sandbox::CREDENTIAL_GITHUB;

use super::{EVENT_CHECKOUT_COMPLETED, EVENT_CHECKOUT_STARTED};
use crate::client::{Call, Verb};
use crate::test_support::{
    Answer, Behaviour, FIRST_README, FIXTURE_BRANCH, FLEET_ID, FakeAgent, FakeEngine,
    GRANTED_UNTIL, OUTCOME, PROCESSED, RUN_ID, Rig, daemon, git, payload, position, reported,
    repository,
};

pub(super) const REPOSITORY: &str = "acme/widget";
const NAME: &str = "widget";
pub(super) const WORKSPACE_ID: &str = "01890a5d-ac96-774b-bcce-b302099a805a";
const TOKEN: &str = "ghs_runTokenNeverInTheWorkspace";

/// A run offering `tools`, bound to [`REPOSITORY`] at the fixture branch.
pub(super) fn bound(tools: &[&str], workspace_id: &str) -> RunPayload<'static> {
    let mut payload = payload(RUN_ID, FLEET_ID);
    payload.event.workspace_id = workspace_id.to_owned().into();
    payload.policy.tools = tools.iter().map(|tool| (*tool).to_owned().into()).collect();
    payload.policy.repository_binding = Some(RepositoryBinding {
        repositories: vec![REPOSITORY.into()],
        access: RepositoryAccess::Write,
        bases: std::collections::BTreeMap::from([(REPOSITORY.into(), FIXTURE_BRANCH.into())]),
        providers: std::collections::BTreeMap::new(),
        origins: std::collections::BTreeMap::new(),
        repair_branch: None,
    });
    payload
}

/// A rig whose daemon mints [`TOKEN`] unless `mint` answers first, and whose
/// sandboxes offer `workspace` to the host.
pub(super) fn rig(workspace: Option<PathBuf>, mint: fn(&Call) -> Option<Answer>) -> Rig {
    let answers = move |call: &Call| match call.verb {
        Verb::Mint => Some(mint(call).unwrap_or_else(|| {
            crate::test_support::json(&MintCredentialResponse {
                token: TOKEN.into(),
                expires_at: GRANTED_UNTIL,
            })
        })),
        _other => None,
    };
    let engine = FakeEngine {
        workspace,
        ..FakeEngine::default()
    };
    Rig::new(daemon(answers), engine, FakeAgent::new(Behaviour::Answer))
}

/// The rig's origin for [`REPOSITORY`], made with one commit.
pub(super) fn served(rig: &Rig) -> PathBuf {
    let remote = rig.origins().join(format!("{REPOSITORY}.git"));
    repository(&remote);
    remote
}

pub(super) fn mints(calls: &[Call]) -> usize {
    calls.iter().filter(|call| call.verb == Verb::Mint).count()
}

pub(super) fn is_empty(dir: &Path) -> bool {
    fs::read_dir(dir).unwrap().next().is_none()
}

#[tokio::test]
async fn a_run_offering_git_has_its_repository_checked_out_before_the_turn() {
    let capture = Capture::install();
    let workspace = tempfile::tempdir().unwrap();
    let mut rig = rig(Some(workspace.path().to_owned()), |_| None);
    let remote = served(&rig);

    rig.run(&bound(&[GIT.name()], WORKSPACE_ID)).await.unwrap();

    let copy = workspace.path().join(NAME);
    assert_eq!(
        fs::read_to_string(copy.join("README.md")).unwrap(),
        FIRST_README
    );
    assert_eq!(
        git(&copy, &["rev-parse", "HEAD"]),
        git(&remote, &["rev-parse", FIXTURE_BRANCH])
    );
    let calls = rig.calls();
    let mint = &calls[position(&calls, Verb::Mint).unwrap()];
    let asked: serde_json::Value = serde_json::from_slice(mint.body.as_ref().unwrap()).unwrap();
    assert_eq!(asked["integration"], CREDENTIAL_GITHUB);
    assert_eq!(mints(&calls), 1, "one token for the run");
    assert_eq!(reported(&calls)[OUTCOME], PROCESSED);
    assert_eq!(rig.runs.load(Ordering::SeqCst), 1);
    let started = capture.only(EVENT_CHECKOUT_STARTED);
    assert_eq!(started.field("repository"), Some(REPOSITORY));
    let completed = capture.only(EVENT_CHECKOUT_COMPLETED);
    assert_eq!(completed.field("repository"), Some(REPOSITORY));
    assert_eq!(completed.field("fetched"), Some("cloned"));
    assert!(
        rig.home
            .mirrors()
            .join(WORKSPACE_ID)
            .join("github")
            .join("acme")
            .join(format!("{NAME}.git"))
            .is_dir(),
        "the mirror is kept under the workspace's id and provider"
    );
}

/// A run of file tools alone works in the workspace, so it reads the
/// repository there, not an empty directory.
#[tokio::test]
async fn a_run_offering_only_file_tools_has_its_repository_checked_out() {
    let workspace = tempfile::tempdir().unwrap();
    let mut rig = rig(Some(workspace.path().to_owned()), |_| None);
    served(&rig);

    rig.run(&bound(&[FILE_READ.name()], WORKSPACE_ID))
        .await
        .unwrap();

    let calls = rig.calls();
    assert_eq!(mints(&calls), 1);
    assert_eq!(
        fs::read_to_string(workspace.path().join(NAME).join("README.md")).unwrap(),
        FIRST_README
    );
    assert_eq!(reported(&calls)[OUTCOME], PROCESSED);
}

#[tokio::test]
async fn a_run_with_no_tool_in_the_sandbox_checks_nothing_out() {
    let workspace = tempfile::tempdir().unwrap();
    let mut rig = rig(Some(workspace.path().to_owned()), |_| None);
    served(&rig);

    rig.run(&bound(&[HTTP_REQUEST.name()], WORKSPACE_ID))
        .await
        .unwrap();

    let calls = rig.calls();
    assert_eq!(mints(&calls), 0);
    assert!(is_empty(workspace.path()));
    assert_eq!(reported(&calls)[OUTCOME], PROCESSED);
}

#[tokio::test]
async fn every_bound_repository_is_checked_out_with_one_token() {
    const GADGET: &str = "acme/gadget";
    let workspace = tempfile::tempdir().unwrap();
    let mut rig = rig(Some(workspace.path().to_owned()), |_| None);
    served(&rig);
    repository(&rig.origins().join(format!("{GADGET}.git")));
    let mut run = bound(&[GIT.name()], WORKSPACE_ID);
    run.policy.repository_binding.as_mut().unwrap().repositories =
        vec![REPOSITORY.into(), GADGET.into()];

    rig.run(&run).await.unwrap();

    for name in [NAME, "gadget"] {
        let readme = workspace.path().join(name).join("README.md");
        assert_eq!(fs::read_to_string(readme).unwrap(), FIRST_README, "{name}");
    }
    let calls = rig.calls();
    assert_eq!(mints(&calls), 1, "one token for every repository");
    assert_eq!(reported(&calls)[OUTCOME], PROCESSED);
}

/// A parked sandbox serves its fleet's next run with the clone exactly as the
/// last run left it: no token is minted and nothing is fetched or written,
/// so an edit the fleet has not committed is still there. The host never
/// writes into a working copy a tenant has had write access to.
#[tokio::test]
async fn test_reuse_leaves_the_clone_untouched() {
    const NEXT_RUN_ID: &str = "01890a5d-ac96-774b-bcce-b302099a805b";
    const UNCOMMITTED: &str = "an edit the fleet has not committed";
    let workspace = tempfile::tempdir().unwrap();
    let mut rig = rig(Some(workspace.path().to_owned()), |_| None);
    served(&rig);
    rig.lessee.parks.resize(2);

    rig.run(&bound(&[GIT.name()], WORKSPACE_ID)).await.unwrap();
    let edited = workspace.path().join(NAME).join("README.md");
    fs::write(&edited, UNCOMMITTED).unwrap();
    let mut next = bound(&[GIT.name()], WORKSPACE_ID);
    next.run_id = NEXT_RUN_ID.into();
    next.resume_park = true;
    rig.run(&next).await.unwrap();

    let calls = rig.calls();
    assert_eq!(mints(&calls), 1, "only the first run mints a token");
    assert_eq!(fs::read_to_string(&edited).unwrap(), UNCOMMITTED);
    assert_eq!(
        rig.prepared.load(Ordering::SeqCst),
        1,
        "one sandbox for both"
    );
    assert_eq!(reported(&calls)[OUTCOME], PROCESSED);
}
