//! A guest agent whose workspace is a map: it quiesces by packing what changed
//! since the generation its last released quiesce committed, renews by emptying
//! it, and imports a tar stream back into it.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use af_core::id::Uuid7;
use af_guest_wire::protocol::{ImportEntryKind, QuiesceWalked};
use af_guest_wire::{DirEntry, EntryKind, Imported, Listing};
use afr_guest_client::{GuestAgent, Process, ProcessId, Spawn};
use bytes::Bytes;
use tar::{Archive, Builder, EntryType, Header};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

use crate::engine::{Granted, Limits, fresh_sandbox_id};
use crate::file_snapshots::FileSnapshots;

/// One entry of the fake's workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::file_snapshots) enum Node {
    Directory,
    Symlink(String),
    File {
        bytes: Vec<u8>,
        executable: bool,
    },
    /// A second name of the file named here.
    SecondName(String),
}

/// What the fake holds and what was asked of it.
#[derive(Debug, Default)]
pub(in crate::file_snapshots) struct Held {
    pub(in crate::file_snapshots) nodes: BTreeMap<String, Node>,
    pub(super) frozen: u32,
    pub(super) thawed: u32,
    /// The thaws it refused.
    pub(super) thaws_refused: u32,
    pub(super) renewed: u32,
    /// The parent each walk was asked against.
    pub(super) walked: Vec<Option<String>>,
    /// The generation each release named.
    pub(super) released: Vec<Option<String>>,
    /// Each path an import landed, in the order its stream held them.
    pub(in crate::file_snapshots) imported: Vec<String>,
    quiesces: u64,
    pending: BTreeMap<u64, BTreeMap<String, Node>>,
    committed: Option<(String, BTreeMap<String, Node>)>,
    streams: BTreeMap<u64, StagedStream>,
    next_stream: u64,
}

#[derive(Debug, Default)]
struct StagedStream {
    clean_target: bool,
    entries: Vec<(String, Node)>,
    active_file: Option<(String, bool, u64, Vec<u8>)>,
}

/// The one way a fake departs from a faithful guest agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fault {
    None,
    /// The freeze fails; the thaw after it works.
    FreezeFails,
    /// The freeze fails, and so does the thaw after it.
    Stuck,
    /// The first thaw fails; every later one works.
    ThawFailsOnce,
    /// The release fails after the guest agent recorded it.
    ReleaseFails,
    /// It has no tenant leaf, and no tenant runs.
    NoLeaf,
    /// It has no tenant leaf, and a tenant runs.
    NoLeafBusy,
    /// Its listing of the workspace holds more than it answers.
    Crowded,
}

/// The fake guest agent and the sandbox around it, with the failures a test
/// switches on.
#[derive(Debug)]
pub(in crate::file_snapshots) struct Guest {
    pub(super) held: Mutex<Held>,
    pub(super) fault: Fault,
    pub(super) id: Uuid7,
    pub(super) granted: Granted,
    /// Its snapshots, as a sandbox whose engine offers them serves them.
    pub(super) files: Option<FileSnapshots>,
    /// Whether this sandbox is still virgin (no tenant spawn, file write, or import).
    pub(super) virgin: AtomicBool,
}

impl Default for Guest {
    fn default() -> Self {
        Self::on_disk(super::DISK)
    }
}

impl Guest {
    /// A fake granted `disk_bytes` of workspace disk.
    pub(super) fn on_disk(disk_bytes: u64) -> Self {
        let limits = Limits {
            disk_bytes,
            ..Limits::DEFAULT
        };
        Self {
            held: Mutex::default(),
            fault: Fault::None,
            id: fresh_sandbox_id(),
            granted: Granted::unenforced(limits),
            files: None,
            virgin: AtomicBool::new(false),
        }
    }

    /// A fresh virgin sandbox that flips to non-virgin on its first import or spawn.
    pub(super) fn virgin(files: FileSnapshots) -> Self {
        Self {
            files: Some(files),
            virgin: AtomicBool::new(true),
            ..Self::default()
        }
    }

    pub(in crate::file_snapshots) fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts `node` at `path`.
    pub(super) fn put(&self, path: &str, node: Node) {
        self.held().nodes.insert(path.to_owned(), node);
    }
}

/// A failure the fake answers with.
fn refused() -> af_guest_wire::Error {
    std::io::Error::other("refused by the fake").into()
}

/// `nodes` packed as a walk packs them: a second name as a file of its own,
/// holding the bytes its first name has in `held`.
fn packed(
    nodes: &BTreeMap<String, Node>,
    held: &BTreeMap<String, Node>,
) -> std::io::Result<Vec<u8>> {
    let mut builder = Builder::new(Vec::new());
    for (path, node) in nodes {
        let mut header = Header::new_gnu();
        header.set_size(0);
        header.set_mode(0o644);
        let node = match node {
            Node::SecondName(first) => held.get(first).unwrap_or(node),
            named => named,
        };
        match node {
            Node::Directory => {
                header.set_entry_type(EntryType::Directory);
                builder.append_data(&mut header, path, std::io::empty())?;
            }
            Node::Symlink(target) => {
                header.set_entry_type(EntryType::Symlink);
                builder.append_link(&mut header, path, target)?;
            }
            Node::File { bytes, executable } => {
                header.set_mode(if *executable { 0o755 } else { 0o644 });
                header.set_size(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
                builder.append_data(&mut header, path, bytes.as_slice())?;
            }
            Node::SecondName(_) => {
                return Err(std::io::Error::other("a second name of no file"));
            }
        }
    }
    builder.into_inner()
}

#[async_trait::async_trait]
impl GuestAgent for Guest {
    async fn spawn(&self, _spawn: &Spawn) -> af_guest_wire::Result<Process> {
        self.virgin.store(false, Ordering::Release);
        Err(refused())
    }

    async fn write(&self, _process: ProcessId, _data: Bytes) -> af_guest_wire::Result<()> {
        Err(refused())
    }

    async fn kill(&self, _process: ProcessId) -> af_guest_wire::Result<()> {
        Err(refused())
    }

    async fn freeze_tenant(&self) -> af_guest_wire::Result<()> {
        match self.fault {
            Fault::NoLeaf | Fault::NoLeafBusy => return Err(af_guest_wire::error::no_tenant_leaf()),
            Fault::FreezeFails | Fault::Stuck => return Err(refused()),
            Fault::None | Fault::ReleaseFails | Fault::Crowded | Fault::ThawFailsOnce => {}
        }
        self.held().frozen += 1;
        Ok(())
    }

    async fn thaw_tenant(&self) -> af_guest_wire::Result<()> {
        let held = &mut *self.held();
        let refuses = match self.fault {
            Fault::Stuck => true,
            Fault::ThawFailsOnce => held.thaws_refused == 0,
            _thaws => false,
        };
        if refuses {
            held.thaws_refused += 1;
            return Err(refused());
        }
        held.thawed += 1;
        Ok(())
    }

    async fn quiesce_walk(
        &self,
        parent: Option<&str>,
        into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> af_guest_wire::Result<QuiesceWalked> {
        let (stream, walked) = {
            let held = &mut *self.held();
            held.walked.push(parent.map(str::to_owned));
            let base = held
                .committed
                .as_ref()
                .filter(|(generation, _)| Some(generation.as_str()) == parent)
                .map(|(_, nodes)| nodes.clone());
            let changed: BTreeMap<String, Node> = held
                .nodes
                .iter()
                .filter(|(path, node)| base.as_ref().and_then(|base| base.get(*path)) != Some(node))
                .map(|(path, node)| (path.clone(), node.clone()))
                .collect();
            let removed = base
                .iter()
                .flat_map(|base| base.keys())
                .filter(|path| !held.nodes.contains_key(*path))
                .cloned()
                .collect();
            held.quiesces += 1;
            held.pending.insert(held.quiesces, held.nodes.clone());
            let walked = QuiesceWalked {
                quiesce: held.quiesces,
                transfer_id: 0,
                delta: base.is_some(),
                removed,
                entries: u64::try_from(held.nodes.len()).unwrap_or(u64::MAX),
                changed_bytes: 0,
            };
            (packed(&changed, &held.nodes)?, walked)
        };
        into.write_all(&stream).await?;
        Ok(walked)
    }

    async fn quiesce_release(
        &self,
        quiesce: u64,
        generation: Option<&str>,
    ) -> af_guest_wire::Result<()> {
        let held = &mut *self.held();
        held.released.push(generation.map(str::to_owned));
        let quiesced = held.pending.remove(&quiesce);
        if let (Some(generation), Some(quiesced)) = (generation, quiesced) {
            held.committed = Some((generation.to_owned(), quiesced));
        }
        if self.fault == Fault::ReleaseFails {
            return Err(refused());
        }
        Ok(())
    }

    /// The workspace's top-level names, as a listing of `.` answers them.
    async fn list_dir(&self, _path: &str) -> af_guest_wire::Result<Listing> {
        let entries = self
            .held()
            .nodes
            .keys()
            .filter(|path| !path.contains('/'))
            .map(|name| DirEntry {
                name: name.clone(),
                kind: EntryKind::Other,
                size: 0,
            })
            .collect();
        Ok(Listing {
            entries,
            truncated: self.fault == Fault::Crowded,
        })
    }

    async fn renew(&self) -> af_guest_wire::Result<()> {
        let held = &mut *self.held();
        held.nodes.clear();
        held.renewed += 1;
        Ok(())
    }

    async fn import(
        &self,
        _at: &str,
        tree: &mut (dyn AsyncRead + Send + Unpin),
    ) -> af_guest_wire::Result<Imported> {
        self.virgin.store(false, Ordering::Release);
        let mut stream = Vec::new();
        tree.read_to_end(&mut stream).await?;
        let mut archive = Archive::new(stream.as_slice());
        let held = &mut *self.held();
        for entry in archive.entries()? {
            let mut entry = entry?;
            let path = entry
                .path()?
                .to_string_lossy()
                .trim_end_matches('/')
                .to_owned();
            let node = match entry.header().entry_type() {
                EntryType::Directory => Node::Directory,
                EntryType::Symlink => {
                    let target = entry.link_name()?.unwrap_or_default();
                    Node::Symlink(target.to_string_lossy().into_owned())
                }
                _file => {
                    let executable = entry.header().mode()? & 0o111 != 0;
                    let mut bytes = Vec::new();
                    entry.read_to_end(&mut bytes)?;
                    Node::File { bytes, executable }
                }
            };
            held.imported.push(path.clone());
            held.nodes.insert(path, node);
        }
        Ok(Imported::default())
    }

    async fn import_stream_open(
        &self,
        _at: &str,
        clean_target: bool,
    ) -> af_guest_wire::Result<u64> {
        self.virgin.store(false, Ordering::Release);
        let held = &mut *self.held();
        let id = held.next_stream;
        held.next_stream += 1;
        held.streams.insert(
            id,
            StagedStream {
                clean_target,
                ..StagedStream::default()
            },
        );
        Ok(id)
    }

    async fn import_stream_entry(
        &self,
        transfer_id: u64,
        path: &str,
        mode: u32,
        entry: ImportEntryKind<'_>,
    ) -> af_guest_wire::Result<()> {
        let held = &mut *self.held();
        let stream = held.streams.get_mut(&transfer_id).ok_or_else(refused)?;
        if let Some((f_path, exec, expected, bytes)) = stream.active_file.take() {
            if u64::try_from(bytes.len()).unwrap_or(u64::MAX) != expected {
                held.streams.remove(&transfer_id);
                return Err(refused());
            }
            stream.entries.push((
                f_path,
                Node::File {
                    bytes,
                    executable: exec,
                },
            ));
        }
        let clean_path = path.trim_end_matches('/').to_owned();
        match entry {
            ImportEntryKind::Directory => stream.entries.push((clean_path, Node::Directory)),
            ImportEntryKind::Symlink { target } => {
                stream
                    .entries
                    .push((clean_path, Node::Symlink(target.into_owned())));
            }
            ImportEntryKind::Hardlink { source } => {
                stream
                    .entries
                    .push((clean_path, Node::SecondName(source.into_owned())));
            }
            ImportEntryKind::File { size } => {
                stream.active_file = Some((clean_path, mode & 0o111 != 0, size, Vec::new()));
            }
        }
        Ok(())
    }

    async fn import_stream_chunk(
        &self,
        transfer_id: u64,
        data: Bytes,
    ) -> af_guest_wire::Result<()> {
        let held = &mut *self.held();
        let stream = held.streams.get_mut(&transfer_id).ok_or_else(refused)?;
        let Some((_, _, _, bytes)) = stream.active_file.as_mut() else {
            return Err(refused());
        };
        bytes.extend_from_slice(&data);
        Ok(())
    }

    async fn import_stream_hole(&self, transfer_id: u64, len: u64) -> af_guest_wire::Result<()> {
        let held = &mut *self.held();
        let stream = held.streams.get_mut(&transfer_id).ok_or_else(refused)?;
        let Some((_, _, _, bytes)) = stream.active_file.as_mut() else {
            return Err(refused());
        };
        let count = usize::try_from(len).map_err(|_overflow| refused())?;
        bytes.resize(bytes.len() + count, 0);
        Ok(())
    }

    async fn import_stream_commit(&self, transfer_id: u64) -> af_guest_wire::Result<Imported> {
        let held = &mut *self.held();
        let mut stream = held.streams.remove(&transfer_id).ok_or_else(refused)?;
        if let Some((f_path, exec, expected, bytes)) = stream.active_file.take() {
            if u64::try_from(bytes.len()).unwrap_or(u64::MAX) != expected {
                return Err(refused());
            }
            stream.entries.push((
                f_path,
                Node::File {
                    bytes,
                    executable: exec,
                },
            ));
        }
        if stream.clean_target {
            held.nodes.clear();
        }
        let mut imported = Imported::default();
        for (path, node) in stream.entries {
            if let Node::File { ref bytes, .. } = node {
                imported.bytes = imported
                    .bytes
                    .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
            }
            imported.entries += 1;
            held.imported.push(path.clone());
            held.nodes.insert(path, node);
        }
        Ok(imported)
    }

    async fn import_stream_abort(&self, transfer_id: u64) -> af_guest_wire::Result<()> {
        let held = &mut *self.held();
        if let Some(stream) = held.streams.remove(&transfer_id)
            && stream.clean_target
        {
            held.nodes.clear();
        }
        Ok(())
    }
}

#[path = "guest_sandbox.rs"]
mod sandbox;
