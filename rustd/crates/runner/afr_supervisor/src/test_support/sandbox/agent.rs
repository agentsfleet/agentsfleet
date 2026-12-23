//! A fake guest agent has explicit recovery proof and no hidden host work.

use super::{AGENT_GONE, FREEZE, Parking, THAW};
use af_guest_wire::protocol::{ImportEntryKind, QuiesceWalked};
use af_guest_wire::tree::{Quiesces, SecondNames, StreamUnpacker};
use af_guest_wire::{DirEntry, EntryKind, FileContent, Imported, Listing, Sizes};
use afr_guest_client::{GuestAgent, Process, ProcessId, Spawn};
use bytes::Bytes;
use cap_std::ambient_authority;
use cap_std::fs::Dir;
use std::collections::HashMap;
use std::io::{Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::mpsc;

/// A guest agent that refuses to spawn, reports the files written into it,
/// imports and exports over its workspace directory with the guest agent's own
/// tree functions, and answers everything else emptily, until its sandbox's
/// parking says not.
#[derive(Debug, Default)]
pub(super) struct FakeGuest {
    pub(super) written: Option<mpsc::UnboundedSender<(String, Bytes)>>,
    /// The directory it serves `import` and `export` over.
    pub(super) workspace: Option<PathBuf>,
    /// What its sandbox does when resumed.
    pub(super) parking: Parking,
    /// Whether its sandbox was resumed.
    pub(super) resumed: AtomicBool,
    /// Whether a turn listed a directory through it: the last of the calls
    /// a fake turn makes.
    pub(super) served: AtomicBool,
    /// Whether it has a tenant leaf to freeze.
    pub(super) freezes: bool,
    /// Where it reports each freeze and thaw.
    pub(super) steps: Option<mpsc::UnboundedSender<&'static str>>,
    /// Each save quiesce's identities, kept as the guest agent keeps them: a
    /// test seeds them by walking and releasing a quiesce through it.
    pub(super) quiesces: Arc<Mutex<Quiesces>>,
    /// Active streaming imports backed by [`StreamUnpacker`].
    pub(super) import_streams: Mutex<HashMap<u64, StreamUnpacker>>,
    pub(super) next_import_stream: AtomicU64,
    pub(super) exports: Arc<AtomicUsize>,
    pub(super) import_streams_opened: Arc<AtomicUsize>,
    pub(super) walked: super::Walked,
}

#[async_trait::async_trait]
impl GuestAgent for FakeGuest {
    async fn recovery_idle(&self) -> af_guest_wire::Result<bool> {
        assert!(
            self.parking != Parking::AgentPanics,
            "the fake guest agent panics when asked whether it is idle"
        );
        if self.parking == Parking::AgentUnproved {
            return Err(std::io::Error::other(AGENT_GONE).into());
        }
        Ok(self.parking != Parking::BusyAgent)
    }

    /// Its calls are what the busy-agent parking holds; a tenant process
    /// is its sandbox's to report.
    async fn calls_idle(&self) -> af_guest_wire::Result<bool> {
        self.recovery_idle().await
    }

    async fn freeze_tenant(&self) -> af_guest_wire::Result<()> {
        self.leaf(FREEZE)
    }

    async fn thaw_tenant(&self) -> af_guest_wire::Result<()> {
        self.leaf(THAW)
    }

    /// The forks it refused: none, unless its sandbox's parking leaves it
    /// unable to say.
    async fn pids_refused(&self) -> af_guest_wire::Result<u64> {
        if self.parking == Parking::AgentUnproved {
            return Err(std::io::Error::other(AGENT_GONE).into());
        }
        Ok(0)
    }

    async fn spawn(&self, _spawn: &Spawn) -> af_guest_wire::Result<Process> {
        Err(std::io::Error::other("no processes here").into())
    }

    async fn write(&self, _process: ProcessId, _data: Bytes) -> af_guest_wire::Result<()> {
        Ok(())
    }

    async fn kill(&self, _process: ProcessId) -> af_guest_wire::Result<()> {
        Ok(())
    }

    async fn read_artifact(
        &self,
        path: &str,
        offset: u64,
        max_bytes: u64,
    ) -> af_guest_wire::Result<af_guest_wire::protocol::ArtifactBlock> {
        assert!(path.starts_with("report-"));
        let data = match path {
            "report-large" | "report-changed" => Bytes::from(vec![42; 9 * 1024 * 1024 + 1]),
            "report-secret" => {
                let mut bytes = vec![0; 1024 * 1024 - 5];
                bytes.extend_from_slice(b"PRIVATE KEY-----");
                Bytes::from(bytes)
            }
            "report-13.csv" => Bytes::from_static(b"PRIVATE KEY-----"),
            "report-14.csv" => Bytes::from_static(b"changed after writing"),
            "report-15.csv" => return Err(af_guest_wire::error::path_refused()),
            _ => Bytes::from_static(b"hello"),
        };
        let size = u64::try_from(data.len()).unwrap_or_default();
        let start = usize::try_from(offset.min(size)).unwrap_or_default();
        let end = usize::try_from(offset.saturating_add(max_bytes).min(size)).unwrap_or_default();
        Ok(af_guest_wire::protocol::ArtifactBlock {
            content: data.slice(start..end),
            version: af_guest_wire::protocol::ArtifactVersion {
                identity: [1, 1],
                changed: [1, i64::from(path == "report-changed" && offset > 0)],
                size: size + u64::from(path == "report-16.csv"),
            },
        })
    }

    async fn read_file(&self, _path: &str, _max_bytes: u64) -> af_guest_wire::Result<FileContent> {
        Ok(FileContent {
            data: Bytes::new(),
            truncated: false,
        })
    }

    async fn write_file(&self, path: &str, data: Bytes) -> af_guest_wire::Result<()> {
        if let Some(written) = &self.written {
            let _reader_gone = written.send((path.to_owned(), data));
        }
        Ok(())
    }

    async fn list_dir(&self, _path: &str) -> af_guest_wire::Result<Listing> {
        self.served.store(true, Ordering::SeqCst);
        let resumed = self.resumed.load(Ordering::SeqCst);
        if resumed && self.parking == Parking::ResumesSilent {
            std::future::pending::<()>().await;
        }
        if resumed && self.parking == Parking::ResumesBroken {
            return Err(std::io::Error::other(AGENT_GONE).into());
        }
        Ok(Listing {
            entries: self.listed()?,
            truncated: false,
        })
    }

    async fn import(
        &self,
        at: &str,
        tree: &mut (dyn AsyncRead + Send + Unpin),
    ) -> af_guest_wire::Result<Imported> {
        let root = self.served()?;
        let mut spool = tokio::fs::File::from_std(tempfile::tempfile()?);
        tokio::io::copy(tree, &mut spool).await?;
        let spool = spool.into_std().await;
        let dir = Dir::open_ambient_dir(root, ambient_authority())?;
        af_guest_wire::tree::unpack(&dir, Path::new(at), &spool)
    }

    async fn import_stream_open(&self, at: &str, clean_target: bool) -> af_guest_wire::Result<u64> {
        self.import_streams_opened.fetch_add(1, Ordering::SeqCst);
        let dir = Dir::open_ambient_dir(self.served()?, ambient_authority())?;
        let unpacker = StreamUnpacker::open(dir, PathBuf::from(at), clean_target, Arc::default())?;
        let id = self.next_import_stream.fetch_add(1, Ordering::SeqCst);
        self.import_streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, unpacker);
        Ok(id)
    }

    async fn import_stream_entry(
        &self,
        transfer_id: u64,
        path: &str,
        mode: u32,
        entry: ImportEntryKind<'_>,
    ) -> af_guest_wire::Result<()> {
        let mut guard = self
            .import_streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let outcome = guard
            .get_mut(&transfer_id)
            .ok_or_else(|| {
                af_guest_wire::error::invalid_params("no transfer with that identifier")
            })?
            .entry(path, mode, entry);
        if outcome.is_err() {
            guard.remove(&transfer_id);
        }
        outcome
    }

    async fn import_stream_chunk(
        &self,
        transfer_id: u64,
        data: Bytes,
    ) -> af_guest_wire::Result<()> {
        let mut guard = self
            .import_streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let outcome = guard
            .get_mut(&transfer_id)
            .ok_or_else(|| {
                af_guest_wire::error::invalid_params("no transfer with that identifier")
            })?
            .chunk(&data);
        if outcome.is_err() {
            guard.remove(&transfer_id);
        }
        outcome
    }

    async fn import_stream_hole(&self, transfer_id: u64, bytes: u64) -> af_guest_wire::Result<()> {
        let mut guard = self
            .import_streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let outcome = guard
            .get_mut(&transfer_id)
            .ok_or_else(|| {
                af_guest_wire::error::invalid_params("no transfer with that identifier")
            })?
            .hole(bytes);
        if outcome.is_err() {
            guard.remove(&transfer_id);
        }
        outcome
    }

    async fn import_stream_commit(&self, transfer_id: u64) -> af_guest_wire::Result<Imported> {
        let unpacker = self
            .import_streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&transfer_id)
            .ok_or_else(|| {
                af_guest_wire::error::invalid_params("no transfer with that identifier")
            })?;
        unpacker.commit()
    }

    async fn import_stream_abort(&self, transfer_id: u64) -> af_guest_wire::Result<()> {
        let unpacker = self
            .import_streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&transfer_id);
        if let Some(unpacker) = unpacker {
            unpacker.abort();
        }
        Ok(())
    }

    async fn export(
        &self,
        paths: &[&str],
        into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> af_guest_wire::Result<()> {
        self.exports.fetch_add(1, Ordering::SeqCst);
        let dir = Dir::open_ambient_dir(self.served()?, ambient_authority())?;
        let spool = tempfile::tempfile()?;
        let inside: Vec<_> = paths.iter().map(Path::new).collect();
        af_guest_wire::tree::pack(&dir, &inside, SecondNames::Linked, &spool)?;
        let mut rewind = &spool;
        rewind.seek(SeekFrom::Start(0))?;
        tokio::io::copy(&mut tokio::fs::File::from_std(spool), into).await?;
        Ok(into.flush().await?)
    }

    /// Walks its workspace with the guest agent's own quiesce record and packs
    /// what changed into `into`.
    async fn quiesce_walk(
        &self,
        parent: Option<&str>,
        into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> af_guest_wire::Result<QuiesceWalked> {
        let dir = Dir::open_ambient_dir(self.served()?, ambient_authority())?;
        let walked = self
            .quiesces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .walk(&dir, parent, Sizes::DEFAULT.max_frame_bytes)?;
        self.walked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((parent.map(str::to_owned), walked.roots.clone()));
        let spool = tempfile::tempfile()?;
        let roots: Vec<_> = walked.roots.iter().map(PathBuf::as_path).collect();
        af_guest_wire::tree::pack(&dir, &roots, SecondNames::Whole, &spool)?;
        let mut rewind = &spool;
        rewind.seek(SeekFrom::Start(0))?;
        tokio::io::copy(&mut tokio::fs::File::from_std(spool), into).await?;
        into.flush().await?;
        Ok(QuiesceWalked {
            quiesce: walked.quiesce,
            transfer_id: walked.quiesce,
            delta: walked.delta,
            removed: walked.removed,
            entries: walked.entries,
            changed_bytes: walked.changed_bytes,
        })
    }

    async fn quiesce_release(
        &self,
        quiesce: u64,
        generation: Option<&str>,
    ) -> af_guest_wire::Result<()> {
        assert!(
            self.parking != Parking::ReleasePanics,
            "the fake guest agent panics when a quiesce is released"
        );
        self.quiesces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .release(quiesce, generation)
    }
}

impl FakeGuest {
    /// Reports `step` on its tenant leaf, or refuses it as a guest agent with
    /// none does.
    fn leaf(&self, step: &'static str) -> af_guest_wire::Result<()> {
        if !self.freezes {
            return Err(af_guest_wire::error::no_tenant_leaf_refused());
        }
        if let Some(steps) = &self.steps {
            let _reader_gone = steps.send(step);
        }
        Ok(())
    }

    /// The names at the top of the workspace it serves; none when it serves
    /// none.
    fn listed(&self) -> af_guest_wire::Result<Vec<DirEntry>> {
        let Some(root) = &self.workspace else {
            return Ok(Vec::new());
        };
        std::fs::read_dir(root)?
            .map(|entry| {
                Ok(DirEntry {
                    name: entry?.file_name().to_string_lossy().into_owned(),
                    kind: EntryKind::Other,
                    size: 0,
                })
            })
            .collect()
    }

    /// The directory it serves, or the refusal a guest agent with no file
    /// calls answers.
    fn served(&self) -> af_guest_wire::Result<&Path> {
        self.workspace
            .as_deref()
            .ok_or_else(|| std::io::Error::other("this fake serves no workspace").into())
    }
}
