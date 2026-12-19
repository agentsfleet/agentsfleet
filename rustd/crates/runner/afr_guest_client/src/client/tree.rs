//! Direct streaming `import_stream`, tar-to-stream `import`, `export`, and
//! quiesce walks crossing the guest link in bounded frames.

use std::borrow::Cow;
use std::io::{self, Read};

use bytes::Bytes;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::mpsc;

use super::Client;
use af_guest_wire::Imported;
use af_guest_wire::error::Result;
use af_guest_wire::protocol::{
    ExportChunk, ExportOpenParams, ExportReadParams, ImportEntryKind, ImportStreamParams,
    METHOD_EXPORT_OPEN, METHOD_EXPORT_READ, METHOD_IMPORT_STREAM, METHOD_QUIESCE_RELEASE,
    METHOD_QUIESCE_WALK, METHOD_TRANSFER_DROP, QuiesceReleaseParams, QuiesceWalkParams,
    QuiesceWalked, TransferOpened, TransferParams, transfer_chunk_bytes,
};
use af_guest_wire::tree::{TarStreamItem, feed_tar_stream};

/// Why an export's chunk is not one a stream ends or goes on with: an empty
/// chunk that is not the last moves the offset nowhere, and asking again
/// would ask for it again.
const EMPTY_CHUNK: &str = "the guest agent answered an empty chunk before the export's end";
/// Raw read buffer size when streaming a tar archive into `fs/import_stream`.
const TAR_READ_BYTES: usize = 64 * 1024;

impl Client {
    /// The most of a tree one frame of this link carries.
    fn chunk_bytes(&self) -> usize {
        transfer_chunk_bytes(self.sizes.max_frame_bytes)
    }

    /// Opens a direct streaming import under `at`.
    pub(super) async fn import_stream_open(&self, at: &str, clean_target: bool) -> Result<u64> {
        let open = ImportStreamParams::Open {
            at: Cow::Borrowed(at),
            clean_target,
        };
        let TransferOpened { transfer_id } = self.fetch(METHOD_IMPORT_STREAM, &open).await?;
        Ok(transfer_id)
    }

    /// Declares one entry in an open streaming import.
    pub(super) async fn import_stream_entry(
        &self,
        transfer_id: u64,
        path: &str,
        mode: u32,
        entry: ImportEntryKind<'_>,
    ) -> Result<()> {
        let frame = ImportStreamParams::Entry {
            transfer_id,
            path: Cow::Borrowed(path),
            mode,
            entry,
        };
        self.order(METHOD_IMPORT_STREAM, &frame).await
    }

    /// Appends data bytes to the currently open file in a streaming import.
    pub(super) async fn import_stream_chunk(&self, transfer_id: u64, data: Bytes) -> Result<()> {
        let frame = ImportStreamParams::Chunk { transfer_id, data };
        self.order(METHOD_IMPORT_STREAM, &frame).await
    }

    /// Advances the currently open file in a streaming import by `bytes` sparse zeros.
    pub(super) async fn import_stream_hole(&self, transfer_id: u64, bytes: u64) -> Result<()> {
        let frame = ImportStreamParams::Hole { transfer_id, bytes };
        self.order(METHOD_IMPORT_STREAM, &frame).await
    }

    /// Commits a streaming import and returns its totals.
    pub(super) async fn import_stream_commit(&self, transfer_id: u64) -> Result<Imported> {
        let frame = ImportStreamParams::Commit { transfer_id };
        self.fetch(METHOD_IMPORT_STREAM, &frame).await
    }

    /// Aborts a streaming import and wipes partial writes on the guest.
    pub(super) async fn import_stream_abort(&self, transfer_id: u64) -> Result<()> {
        let frame = ImportStreamParams::Abort { transfer_id };
        self.order(METHOD_IMPORT_STREAM, &frame).await
    }

    /// Streams tar archive `tree` directly into `fs/import_stream` without any
    /// host or guest archive spool; aborts and removes partial writes on error.
    pub(super) async fn import_tree(
        &self,
        at: &str,
        tree: &mut (dyn AsyncRead + Send + Unpin),
    ) -> Result<Imported> {
        let transfer_id = self.import_stream_open(at, false).await?;
        let chunk_limit = self.chunk_bytes();
        let outcome = self.stream_tar(transfer_id, tree, chunk_limit).await;
        match outcome {
            Ok(()) => self.import_stream_commit(transfer_id).await,
            Err(failure) => {
                let _aborted = self.import_stream_abort(transfer_id).await;
                Err(failure)
            }
        }
    }

    async fn stream_tar(
        &self,
        transfer_id: u64,
        tree: &mut (dyn AsyncRead + Send + Unpin),
        chunk_limit: usize,
    ) -> Result<()> {
        let (raw_tx, raw_rx) = mpsc::channel::<io::Result<Bytes>>(2);
        let (item_tx, item_rx) = mpsc::channel::<Result<TarStreamItem>>(2);
        let parser = tokio::task::spawn_blocking(move || {
            let reader = ChannelReader {
                rx: raw_rx,
                buf: Bytes::new(),
            };
            let parsed = feed_tar_stream(reader, chunk_limit, |item| {
                item_tx
                    .blocking_send(Ok(item))
                    .map_err(|_gone| io::Error::from(io::ErrorKind::BrokenPipe).into())
            });
            if let Err(failure) = parsed {
                let _sent = item_tx.blocking_send(Err(failure));
            }
        });

        let stop_feeder = tokio_util::sync::CancellationToken::new();
        let feeder_stop = stop_feeder.clone();
        let feeder = async {
            let mut buf = vec![0_u8; TAR_READ_BYTES];
            loop {
                let read = tokio::select! {
                    biased;
                    () = feeder_stop.cancelled() => break,
                    res = tree.read(&mut buf) => res,
                };
                match read {
                    Ok(0) => break,
                    Ok(read) => {
                        let chunk = Bytes::copy_from_slice(buf.get(..read).unwrap_or_default());
                        if raw_tx.send(Ok(chunk)).await.is_err() {
                            break;
                        }
                    }
                    Err(failure) => {
                        let _sent = raw_tx.send(Err(failure)).await;
                        break;
                    }
                }
            }
            drop(raw_tx);
        };

        let sender = async {
            let mut item_rx = item_rx;
            let outcome = async {
                while let Some(item) = item_rx.recv().await {
                    match item? {
                        TarStreamItem::Entry { path, mode, entry } => {
                            self.import_stream_entry(transfer_id, &path, mode, entry)
                                .await?;
                        }
                        TarStreamItem::Chunk(data) => {
                            self.import_stream_chunk(transfer_id, data).await?;
                        }
                        TarStreamItem::Hole(bytes) => {
                            self.import_stream_hole(transfer_id, bytes).await?;
                        }
                    }
                }
                Ok::<(), af_guest_wire::Error>(())
            }
            .await;
            stop_feeder.cancel();
            outcome
        };

        let ((), sent) = tokio::join!(feeder, sender);
        match parser.await {
            Ok(()) => sent,
            Err(joined) => {
                sent?;
                Err(io::Error::other(format!("tar stream parser stopped: {joined}")).into())
            }
        }
    }

    /// Packs `paths` on the guest agent and copies the stream into `into` a
    /// chunk at a time, until the guest agent says it ended.
    pub(super) async fn export_tree(
        &self,
        paths: &[&str],
        into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> Result<()> {
        let open = ExportOpenParams {
            paths: paths.iter().copied().map(Cow::Borrowed).collect(),
        };
        let TransferOpened { transfer_id } = self.fetch(METHOD_EXPORT_OPEN, &open).await?;
        self.read_export(transfer_id, into).await
    }

    /// Walks the workspace for a save's quiesce and copies the export of what
    /// changed into `into`. An export that fails releases the quiesce, as
    /// committing nothing, so the guest agent keeps no identities for it.
    pub(super) async fn walk_quiesce(
        &self,
        parent: Option<&str>,
        into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> Result<QuiesceWalked> {
        let walk = QuiesceWalkParams {
            parent: parent.map(str::to_owned),
        };
        let walked: QuiesceWalked = self.fetch(METHOD_QUIESCE_WALK, &walk).await?;
        if let Err(failure) = self.read_export(walked.transfer_id, into).await {
            let release = QuiesceReleaseParams {
                quiesce: walked.quiesce,
                generation: None,
            };
            // The caller already has the failure that ended the save.
            let _released = self.order(METHOD_QUIESCE_RELEASE, &release).await;
            return Err(failure);
        }
        Ok(walked)
    }

    /// Copies export `transfer_id` into `into` a chunk at a time, until the
    /// guest agent says it ended; an empty chunk before the end is refused.
    async fn read_export(
        &self,
        transfer_id: u64,
        into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> Result<()> {
        const MAX_EXPORT_BYTES: u64 = 16 * 1024 * 1024 * 1024;
        const MAX_EXPORT_CHUNKS: u64 = 1_000_000;
        let mut offset = 0_u64;
        let mut chunks = 0_u64;
        loop {
            let read = ExportReadParams {
                transfer_id,
                offset,
            };
            let ExportChunk { data, end } = self.fetch(METHOD_EXPORT_READ, &read).await?;
            chunks = chunks.saturating_add(1);
            let next_offset = offset.saturating_add(u64::try_from(data.len()).unwrap_or(u64::MAX));
            if chunks > MAX_EXPORT_CHUNKS || next_offset > MAX_EXPORT_BYTES {
                if !end {
                    self.give_up(transfer_id).await;
                }
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "guest export stream exceeded runner safety limit",
                )
                .into());
            }
            if data.is_empty() && !end {
                self.give_up(transfer_id).await;
                return Err(io::Error::new(io::ErrorKind::InvalidData, EMPTY_CHUNK).into());
            }
            if let Err(failure) = into.write_all(&data).await {
                if !end {
                    self.give_up(transfer_id).await;
                }
                return Err(failure.into());
            }
            if end {
                return Ok(into.flush().await?);
            }
            offset = next_offset;
        }
    }

    /// Tells the guest agent to forget a transfer this client will not finish.
    async fn give_up(&self, transfer_id: u64) {
        let forget = TransferParams { transfer_id };
        let _forgotten = self.order(METHOD_TRANSFER_DROP, &forget).await;
    }
}

/// Adapts a bounded async byte channel into a synchronous [`Read`] for `tar`.
struct ChannelReader {
    rx: mpsc::Receiver<io::Result<Bytes>>,
    buf: Bytes,
}

impl Read for ChannelReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.buf.is_empty() {
            match self.rx.blocking_recv() {
                Some(Ok(bytes)) => self.buf = bytes,
                Some(Err(failure)) => return Err(failure),
                None => return Ok(0),
            }
        }
        let copied = self.buf.len().min(buf.len());
        buf.get_mut(..copied)
            .unwrap_or_default()
            .copy_from_slice(self.buf.get(..copied).unwrap_or_default());
        let _taken = self.buf.split_to(copied);
        Ok(copied)
    }
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
