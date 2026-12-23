//! Assemble file reads and directory listings from host filesystem results.

use std::io;
use std::path::Path;

use bytes::Bytes;
use futures_util::{Stream, TryStreamExt as _};
use tokio::fs::DirEntry;
use tokio::io::{AsyncRead, AsyncReadExt as _};

use super::failed;
use crate::tools::env::error::Result;
use crate::tools::env::{self, EntryKind, EnvError, EnvErrorKind, FileContent, Listing};

/// Refuses `path`, whose place on the host is `full`, when what is there is
/// not a regular file: opening a named pipe waits for its other end, which
/// may never come. A path with nothing there passes, since a write makes the
/// file and a read's own open says it is missing.
pub(super) async fn regular(full: &Path, path: &str) -> Result<()> {
    match tokio::fs::metadata(full).await {
        Ok(metadata) if !metadata.is_file() => Err(EnvError::new(
            EnvErrorKind::Unavailable,
            format!("{path} is not a regular file"),
        )),
        _regular_or_absent => Ok(()),
    }
}

pub(super) async fn read(
    file: impl AsyncRead + Send + Unpin,
    length: io::Result<u64>,
    max_bytes: u64,
) -> Result<FileContent> {
    let length = length.map_err(failed)?;
    let mut data = Vec::new();
    file.take(max_bytes)
        .read_to_end(&mut data)
        .await
        .map_err(failed)?;
    Ok(FileContent {
        data: Bytes::from(data),
        truncated: length > max_bytes,
    })
}

pub(super) async fn list(entries: impl Stream<Item = io::Result<DirEntry>>) -> Result<Listing> {
    let mut entries = std::pin::pin!(entries);
    let mut listing = Listing::default();
    while let Some(entry) = entries.try_next().await.map_err(failed)? {
        let metadata = match tokio::fs::symlink_metadata(entry.path()).await {
            Ok(metadata) => metadata,
            // Removed since the directory named it, so it is not in it.
            Err(gone) if gone.kind() == io::ErrorKind::NotFound => continue,
            Err(failure) => return Err(failed(failure)),
        };
        let kind = if metadata.is_symlink() {
            EntryKind::Symlink
        } else if metadata.is_dir() {
            EntryKind::Directory
        } else if metadata.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        };
        listing.entries.push(env::DirEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            kind,
            size: metadata.len(),
        });
    }
    Ok(listing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_stat_returns_the_host_error_instead_of_file_content() {
        let length = Err(io::Error::other("file metadata unavailable"));
        let outcome = read(tokio::io::empty(), length, 32).await;

        assert_eq!(
            outcome.err().map(|error| (error.kind(), error.to_string())),
            Some((
                EnvErrorKind::Unavailable,
                "file metadata unavailable".to_owned()
            ))
        );
    }

    #[tokio::test]
    #[expect(
        clippy::expect_used,
        reason = "the file must exist before exercising disappearance"
    )]
    async fn a_listing_reports_a_failed_read_and_leaves_out_an_entry_removed_meanwhile() {
        let root = tempfile::tempdir().expect("a scratch directory");
        let file = root.path().join("entry");
        tokio::fs::write(&file, b"test")
            .await
            .expect("fixture file");
        let mut directory = tokio::fs::read_dir(root.path())
            .await
            .expect("directory opens");
        let entry = directory
            .next_entry()
            .await
            .expect("lookup succeeds")
            .expect("one entry");
        let entries = futures_util::stream::iter(vec![
            Ok(entry),
            Err(io::Error::other("directory iteration failed")),
        ]);
        let failed_iteration = list(entries).await;

        assert_eq!(
            failed_iteration
                .err()
                .map(|error| (error.kind(), error.to_string())),
            Some((
                EnvErrorKind::Unavailable,
                "directory iteration failed".to_owned()
            ))
        );

        let mut directory = tokio::fs::read_dir(root.path())
            .await
            .expect("directory reopens");
        let entry = directory
            .next_entry()
            .await
            .expect("lookup succeeds")
            .expect("one entry");
        tokio::fs::remove_file(&file)
            .await
            .expect("fixture entry disappears");
        let entries = futures_util::stream::iter(vec![Ok(entry)]);
        let without_it = list(entries).await;

        assert_eq!(without_it.ok(), Some(Listing::default()));
    }

    #[cfg(unix)]
    #[tokio::test]
    #[expect(
        clippy::expect_used,
        reason = "the listing fixture must have all Unix entry kinds"
    )]
    async fn directory_stream_preserves_files_directories_links_and_sockets() {
        let root = tempfile::tempdir().expect("a scratch directory");
        tokio::fs::write(root.path().join("file"), b"test")
            .await
            .expect("fixture file");
        tokio::fs::create_dir(root.path().join("dir"))
            .await
            .expect("fixture directory");
        tokio::fs::symlink("file", root.path().join("link"))
            .await
            .expect("fixture symlink");
        let _socket = std::os::unix::net::UnixListener::bind(root.path().join("socket"))
            .expect("fixture socket");
        let mut directory = tokio::fs::read_dir(root.path())
            .await
            .expect("directory opens");
        let mut entries = Vec::new();
        while let Some(entry) = directory.next_entry().await.expect("directory advances") {
            entries.push(Ok(entry));
        }

        let listing = list(futures_util::stream::iter(entries))
            .await
            .expect("entries can be read");

        let mut kinds: Vec<_> = listing
            .entries
            .into_iter()
            .map(|entry| (entry.name, entry.kind))
            .collect();
        kinds.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        assert_eq!(
            kinds,
            [
                ("dir".to_owned(), EntryKind::Directory),
                ("file".to_owned(), EntryKind::File),
                ("link".to_owned(), EntryKind::Symlink),
                ("socket".to_owned(), EntryKind::Other)
            ]
        );
    }
}
