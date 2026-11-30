//! The quiesce pause over the workspace's own volume: a running tenant process
//! is frozen for the quiesce alone, the thaw runs whether or not the quiesce was
//! taken, and a call in flight skips the save before anything is frozen.

use super::{QuiesceSource, Quiescing, quiesce_sandbox, release};
use crate::recovery::ChangeSource as _;
use crate::staging::Staging;
use crate::test_support::{FakeEngine, Parking};
use af_chunk_store::Change;
use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use afr_agent::RecoverySkip;
use afr_engine::{
    GuestQuiesce, GuestVolume, Paused, PausedWork, Quiesced, Resumed, Sandbox, WorkspaceVolume,
    quiesce,
};
use futures_util::StreamExt as _;
use futures_util::stream::BoxStream;
use tokio::sync::mpsc;

type Checked<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// How one save's pause ended: the skip, if it skipped; each step in order;
/// the quiesce files held while it was quiesced, and those left once released.
#[derive(Debug, PartialEq, Eq)]
struct Saved {
    skipped: Option<RecoverySkip>,
    order: Vec<&'static str>,
    held: usize,
    left: usize,
}

/// The workspace's own volume, reporting its quiesce on the channel the fake
/// sandbox reports its quiescence, freeze and thaw on.
struct Ordered<'a> {
    inner: GuestVolume<'a>,
    steps: mpsc::UnboundedSender<&'static str>,
}

#[async_trait::async_trait]
impl WorkspaceVolume for Ordered<'_> {
    type Quiesce = GuestQuiesce;

    async fn pause(&self) -> afr_engine::Result<()> {
        self.inner.pause().await
    }

    async fn quiesce_under(
        &self,
        paused: &Paused,
        parent: Option<&Uuid7>,
    ) -> afr_engine::Result<GuestQuiesce> {
        let quiesce = self.inner.quiesce_under(paused, parent).await;
        let _reader_gone = self.steps.send(if quiesce.is_ok() {
            "walk"
        } else {
            "walk refused"
        });
        quiesce
    }

    async fn resume(&self) -> afr_engine::Result<()> {
        self.inner.resume().await
    }

    fn changes<'a>(
        &'a self,
        quiesce: &'a Resumed<GuestQuiesce>,
    ) -> BoxStream<'a, afr_engine::Result<Change>> {
        self.inner.changes(quiesce)
    }

    fn paused_work(&self, quiesce: &Resumed<GuestQuiesce>) -> PausedWork {
        self.inner.paused_work(quiesce)
    }

    fn parent<'a>(&self, quiesce: &'a Resumed<GuestQuiesce>) -> Option<&'a Uuid7> {
        self.inner.parent(quiesce)
    }

    async fn release(
        &self,
        quiesce: Resumed<GuestQuiesce>,
        committed: Option<&Uuid7>,
    ) -> afr_engine::Result<()> {
        self.inner.release(quiesce, committed).await
    }
}

/// One save's pause over a sandbox `parking` as told, whose guest agent
/// freezes when `freezes` and serves `workspace` when it has one.
async fn paused(
    parking: Parking,
    freezes: bool,
    workspace: Option<&std::path::Path>,
) -> Checked<Saved> {
    let (steps, mut recorded) = mpsc::unbounded_channel();
    let engine = FakeEngine {
        workspace: workspace.map(ToOwned::to_owned),
        toolbox: Some("b".repeat(64)),
        steps: Some(steps.clone()),
        parking,
        freezes,
        ..FakeEngine::default()
    };
    let sandbox = engine.sandbox().await?;
    let staged = tempfile::tempdir()?;
    let staging = Staging::new(staged.path().to_owned());
    let inner = GuestVolume::new(sandbox.as_ref(), staging.root());
    let volume = Ordered { inner, steps };
    let quiesced = async {
        let held = quiesce(&volume, None).await?;
        Ok(Box::new(held) as Box<dyn Quiesced + '_>)
    };
    let (skipped, held) = match quiesce_sandbox(sandbox.as_ref() as &dyn Sandbox, quiesced).await? {
        Quiescing::Skipped(reason) => (Some(reason), spooled(staged.path())?),
        Quiescing::Quiesced(quiesce) => {
            let held = spooled(staged.path())?;
            release(quiesce, None).await;
            (None, held)
        }
    };
    let mut order = Vec::new();
    while let Ok(step) = recorded.try_recv() {
        order.push(step);
    }
    let left = spooled(staged.path())?;
    Ok(Saved {
        skipped,
        order,
        held,
        left,
    })
}

/// The quiesce files under `staged`.
fn spooled(staged: &std::path::Path) -> Checked<usize> {
    let mut found = 0;
    for entry in std::fs::read_dir(staged)? {
        found += usize::from(
            entry?
                .path()
                .extension()
                .is_some_and(|ext| ext == "quiesce"),
        );
    }
    Ok(found)
}

#[tokio::test]
async fn a_running_tenant_is_frozen_for_the_quiesce_and_thawed_after_it() -> Checked {
    let workspace = tempfile::tempdir()?;
    std::fs::write(workspace.path().join("kept"), b"kept")?;

    let saved = paused(Parking::BusyTenant, true, Some(workspace.path())).await?;

    assert_eq!(
        saved,
        Saved {
            skipped: None,
            order: vec!["quiesce", "freeze", "walk", "thaw"],
            held: 1,
            left: 0,
        }
    );
    Ok(())
}

/// The quiesce fails while the tenant is frozen, and the thaw still runs: the
/// save skips, and no tenant process is left held.
#[tokio::test]
async fn a_quiesce_that_fails_still_thaws_the_tenant() -> Checked {
    let saved = paused(Parking::BusyTenant, true, None).await?;

    assert_eq!(
        saved,
        Saved {
            skipped: Some(RecoverySkip::Unavailable),
            order: vec!["quiesce", "freeze", "walk refused", "thaw"],
            held: 0,
            left: 0,
        }
    );
    Ok(())
}

/// A call still in flight skips the save before the tenant is read, frozen
/// or quiesced.
#[tokio::test]
async fn a_call_in_flight_skips_the_save_before_any_freeze_or_quiesce() -> Checked {
    let workspace = tempfile::tempdir()?;

    let saved = paused(Parking::BusyAgent, true, Some(workspace.path())).await?;

    assert_eq!(
        saved,
        Saved {
            skipped: Some(RecoverySkip::BusyAgent),
            order: vec![],
            held: 0,
            left: 0,
        }
    );
    Ok(())
}

/// Where nothing can freeze it, a running tenant process still skips the
/// save, and no quiesce is taken.
#[tokio::test]
async fn a_tenant_no_leaf_can_freeze_skips_the_save_unquiesced() -> Checked {
    let workspace = tempfile::tempdir()?;

    let saved = paused(Parking::BusyTenant, false, Some(workspace.path())).await?;

    assert_eq!(saved.skipped, Some(RecoverySkip::BusyProcesses));
    assert!(
        !saved.order.iter().any(|step| step.starts_with("walk")),
        "{:?}",
        saved.order
    );
    assert_eq!((saved.held, saved.left), (0, 0));
    Ok(())
}

/// A quiesce the host can no longer read and the guest agent will not
/// release.
struct Spoiled;

#[async_trait::async_trait]
impl Quiesced for Spoiled {
    fn changes(&self) -> BoxStream<'_, afr_engine::Result<Change>> {
        futures_util::stream::once(std::future::ready(Err(std::io::Error::other(
            "the spool is gone",
        )
        .into())))
        .boxed()
    }

    fn parent(&self) -> Option<&Uuid7> {
        None
    }

    fn paused_work(&self) -> PausedWork {
        PausedWork::default()
    }

    async fn release(self: Box<Self>, _committed: Option<&Uuid7>) -> afr_engine::Result<()> {
        Err(std::io::Error::other("the quiesce would not release").into())
    }
}

#[tokio::test]
async fn a_quiesce_whose_changes_cannot_be_read_fails_the_save_that_reads_it() -> Checked {
    let mut read = QuiesceSource(&Spoiled).changes();

    let failure = read
        .next()
        .await
        .ok_or("the quiesce yielded nothing")?
        .err()
        .ok_or("a spoiled quiesce was read")?;

    assert!(
        matches!(failure.kind(), crate::error::ErrorKind::Boundary { detail, .. }
            if *detail == "a quiesce's changes could not be read"),
        "{failure:?}"
    );
    assert!(read.next().await.is_none(), "one failure ends the read");
    Ok(())
}

#[tokio::test]
async fn a_quiesce_that_will_not_release_is_logged_and_the_save_still_answers() {
    let capture = Capture::install();

    release(Box::new(Spoiled), None).await;

    let logged = capture.only("checkpoint_quiesce_release_failed");
    assert_eq!(
        logged.field("error_code"),
        Some(af_core::error_code::INTERNAL_OPERATION_FAILED.as_str())
    );
}
