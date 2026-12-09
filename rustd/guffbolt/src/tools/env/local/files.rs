//! Assemble file reads and directory listings from host filesystem results.

use std::io;

use bytes::Bytes;
use futures_util::{Stream, TryStreamExt as _};
use tokio::fs::DirEntry;
use tokio::io::{AsyncRead, AsyncReadExt as _};

use super::failed;
use crate::tools::env::error::Result;
use crate::tools::env::{self, EntryKind, FileContent, Listing};

pub(super) async fn read(
    file: impl AsyncRead + Send + Unpin,
    length: io::Result<u64>,
    max_bytes: u64,
) -> Result<FileContent> {
    let length = length.map_err(|failure| failed(&failure))?;
    let mut data = Vec::new();
    file.take(max_bytes)
        .read_to_end(&mut data)
        .await
        .map_err(|failure| failed(&failure))?;
    Ok(FileContent {
        data: Bytes::from(data),
        truncated: length > max_bytes,
    })
}

pub(super) async fn list(entries: impl Stream<Item = io::Result<DirEntry>>) -> Result<Listing> {
    let mut entries = std::pin::pin!(entries);
    let mut listing = Listing::default();
    while let Some(entry) = entries
        .try_next()
        .await
        .map_err(|failure| failed(&failure))?
    {
        let metadata = tokio::fs::symlink_metadata(entry.path())
            .await
            .map_err(|failure| failed(&failure))?;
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
    use crate::tools::env::EnvErrorKind;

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
    async fn a_failed_directory_iteration_returns_the_host_error() {
        let entries =
            futures_util::stream::iter([Err(io::Error::other("directory iteration failed"))]);
        let outcome = list(entries).await;

        assert_eq!(
            outcome.err().map(|error| (error.kind(), error.to_string())),
            Some((
                EnvErrorKind::Unavailable,
                "directory iteration failed".to_owned()
            ))
        );
    }
}
