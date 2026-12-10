//! Edge-case coverage for host-to-guest `fs/import_stream` streaming and fake guest streams.

#![expect(
    clippy::unwrap_used,
    reason = "test module: panicking on broken fixture setup fails loudly"
)]

use std::fs;
use std::io;
use std::os::unix::net::UnixListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use af_guest_wire::error::Result;
use af_guest_wire::protocol::ImportEntryKind;
use af_guest_wire::{Imported, Sizes};
use afr_guest_client::{GuestAgent, Process, ProcessId, Spawn};
use bytes::Bytes;
use cap_std::ambient_authority;
use cap_std::fs::Dir;

use super::import_dir;
use crate::test_support::FakeEngine;

#[derive(Debug, Default)]
struct FailingStreamAgent {
    fail_on_entry: usize,
    entries_seen: AtomicUsize,
    aborted: AtomicBool,
    holes_seen: AtomicUsize,
}

#[async_trait::async_trait]
impl GuestAgent for FailingStreamAgent {
    fn sizes(&self) -> Sizes {
        Sizes {
            max_frame_bytes: 8 * 1024,
            ..Sizes::DEFAULT
        }
    }

    async fn spawn(&self, _: &Spawn) -> Result<Process> {
        unreachable!()
    }

    async fn write(&self, _: ProcessId, _: Bytes) -> Result<()> {
        unreachable!()
    }

    async fn kill(&self, _: ProcessId) -> Result<()> {
        unreachable!()
    }

    async fn import_stream_open(&self, _at: &str, _clean_target: bool) -> Result<u64> {
        Ok(77)
    }

    async fn import_stream_entry(
        &self,
        _transfer_id: u64,
        _path: &str,
        _mode: u32,
        _entry: ImportEntryKind<'_>,
    ) -> Result<()> {
        let seen = self.entries_seen.fetch_add(1, Ordering::SeqCst) + 1;
        if self.fail_on_entry > 0 && seen >= self.fail_on_entry {
            return Err(io::Error::other("injected stream entry failure").into());
        }
        Ok(())
    }

    async fn import_stream_chunk(&self, _transfer_id: u64, _data: Bytes) -> Result<()> {
        Ok(())
    }

    async fn import_stream_hole(&self, _transfer_id: u64, _bytes: u64) -> Result<()> {
        self.holes_seen.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn import_stream_commit(&self, _transfer_id: u64) -> Result<Imported> {
        Ok(Imported {
            entries: 0,
            bytes: 0,
        })
    }

    async fn import_stream_abort(&self, transfer_id: u64) -> Result<()> {
        assert_eq!(transfer_id, 77);
        self.aborted.store(true, Ordering::SeqCst);
        Ok(())
    }
}

#[tokio::test]
async fn import_dir_streams_hardlinks_sparse_holes_skips_sockets_and_aborts_on_failure() {
    let root = tempfile::Builder::new()
        .prefix("afrs")
        .tempdir_in("/tmp")
        .unwrap();
    let src = root.path().join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a_original.txt"), b"shared-payload").unwrap();
    fs::hard_link(src.join("a_original.txt"), src.join("b_hardlink.txt")).unwrap();

    // Leading zero block + non-zero data block + trailing zero block exercises mid + trailing holes.
    let mut sparse = vec![0_u8; 64 * 1024];
    sparse.extend_from_slice(&vec![0x5A; 8 * 1024]);
    sparse.extend_from_slice(&vec![0_u8; 64 * 1024]);
    fs::write(src.join("c_sparse.bin"), &sparse).unwrap();

    // Unix socket is non-regular/non-dir/non-symlink and skipped cleanly.
    let _sock = UnixListener::bind(src.join("d_skip.sock")).unwrap();
    // Extra files ensure the walker hits channel closure (`BrokenPipe`) when aborted early.
    for i in 0..12 {
        fs::write(src.join(format!("z_extra_{i:02}.txt")), b"extra").unwrap();
    }

    // 1. Happy path into FakeEngine workspace exercises FakeGuest import_stream_hole + hardlinks.
    let dst = root.path().join("dst");
    fs::create_dir_all(&dst).unwrap();
    let engine = FakeEngine {
        workspace: Some(dst.clone()),
        ..FakeEngine::default()
    };
    let sandbox = engine.sandbox().await.unwrap();
    let dir = Dir::open_ambient_dir(&src, ambient_authority()).unwrap();
    import_dir(dir, sandbox.agent(), ".").await.unwrap();
    assert_eq!(
        fs::read(dst.join("b_hardlink.txt")).unwrap(),
        b"shared-payload"
    );
    assert_eq!(fs::read(dst.join("c_sparse.bin")).unwrap(), sparse);
    assert!(!dst.join("d_skip.sock").exists());

    // 2. Failing agent aborts transfer cleanly and stops the walker.
    let failing = Arc::new(FailingStreamAgent {
        fail_on_entry: 1,
        ..FailingStreamAgent::default()
    });
    let dir2 = Dir::open_ambient_dir(&src, ambient_authority()).unwrap();
    import_dir(dir2, failing.as_ref(), ".").await.unwrap_err();
    assert!(failing.aborted.load(Ordering::SeqCst));

    // 3. Unknown transfer IDs on FakeGuest return invalid_params, and abort is idempotent.
    let agent = sandbox.agent();
    agent
        .import_stream_entry(999, "x", 0o644, ImportEntryKind::Directory)
        .await
        .unwrap_err();
    agent
        .import_stream_chunk(999, Bytes::from_static(b"x"))
        .await
        .unwrap_err();
    agent.import_stream_hole(999, 16).await.unwrap_err();
    agent.import_stream_commit(999).await.unwrap_err();
    let tid = agent.import_stream_open(".", false).await.unwrap();
    agent.import_stream_abort(tid).await.unwrap();
    agent.import_stream_abort(999).await.unwrap();
}
