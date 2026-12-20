use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

struct ResumeFails {
    quiesce_fails: bool,
    released: AtomicBool,
}

#[async_trait::async_trait]
impl WorkspaceVolume for ResumeFails {
    type Quiesce = ();

    async fn pause(&self) -> Result<()> {
        Ok(())
    }

    async fn quiesce_under(&self, _paused: &Paused, _parent: Option<&Uuid7>) -> Result<()> {
        if self.quiesce_fails {
            Err(std::io::Error::other("quiesce failed").into())
        } else {
            Ok(())
        }
    }

    async fn resume(&self) -> Result<()> {
        Err(std::io::Error::other("resume failed").into())
    }

    fn changes<'a>(&'a self, _quiesce: &'a Resumed<()>) -> BoxStream<'a, Result<Change>> {
        Box::pin(futures_util::stream::empty())
    }

    fn paused_work(&self, _quiesce: &Resumed<()>) -> PausedWork {
        PausedWork::default()
    }

    fn parent<'a>(&self, _quiesce: &'a Resumed<()>) -> Option<&'a Uuid7> {
        None
    }

    async fn release(&self, _quiesce: Resumed<()>, _committed: Option<&Uuid7>) -> Result<()> {
        self.released.store(true, Ordering::SeqCst);
        Ok(())
    }
}

#[tokio::test]
async fn quiesce_paused_releases_quiesce_when_resume_fails() {
    let held = ResumeFails {
        quiesce_fails: false,
        released: AtomicBool::new(false),
    };
    assert!(quiesce_paused(&held, None).await.err().is_some());
    assert!(held.released.load(Ordering::SeqCst));

    let unheld = ResumeFails {
        quiesce_fails: true,
        released: AtomicBool::new(false),
    };
    assert!(quiesce_paused(&unheld, None).await.err().is_some());
    assert!(!unheld.released.load(Ordering::SeqCst));
}
