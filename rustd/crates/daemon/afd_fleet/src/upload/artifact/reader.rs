//! One bounded GET per download. Authenticate a whole part before yielding any of it.
use super::{Result, Uploads, count, multipart::storage, query, unavailable};
use af_core::id::Uuid7;
use af_wire::artifact::part_bytes;
use bytes::Bytes;
use futures_util::{Stream, StreamExt as _, TryStreamExt as _, stream};
use tokio::io::AsyncReadExt as _;
use tokio_util::io::StreamReader;

/// One immutable, authorized version of a generated file.
#[derive(Debug)]
pub struct ArtifactReader {
    /// Original link destination.
    pub reference: String,
    /// Full verified file length.
    pub size: usize,
    store: Uploads,
    workspace: Uuid7,
    id: Uuid7,
    hashes: Vec<String>,
}

impl ArtifactReader {
    /// Read an exclusive range, rounding the storage request to verification boundaries.
    ///
    /// # Errors
    /// The bucket, length or first digest could not be verified.
    pub async fn stream(
        self,
        start: usize,
        end: usize,
    ) -> Result<impl Stream<Item = Result<Bytes>> + Send> {
        let size = self.size;
        if start > end || end > size {
            return Err(unavailable());
        }
        let width = usize::try_from(part_bytes(size as u64)).map_err(|_invalid| unavailable())?;
        let first = start / width;
        let last = end.div_ceil(width).max(1);
        let range = (first * width) as u64..(last * width).min(size) as u64;
        let store = self.store.storage.as_ref().ok_or_else(unavailable)?;
        let session = store.session().await.map_err(storage)?;
        let result = session
            .object(&self.workspace, &self.id)
            .read(size as u64, range)
            .await
            .map_err(storage)?
            .ok_or_else(unavailable)?;
        let reader = StreamReader::new(result.into_stream().map_err(std::io::Error::other));
        let mut parts = self.hashes.into_iter().skip(first);
        let mut body = Box::pin(stream::try_unfold(
            (reader, first),
            move |(mut reader, index)| {
                let expected = parts.next();
                async move {
                    if index >= last {
                        return Ok(None);
                    }
                    let at = index * width;
                    let mut data = vec![0; width.min(size - at)];
                    reader
                        .read_exact(&mut data)
                        .await
                        .map_err(|_io| unavailable())?;
                    if expected.ok_or_else(unavailable)? != af_core::etag::sha256_hex(&data) {
                        return Err(unavailable());
                    }
                    let bytes = Bytes::from(data);
                    let slice = bytes.slice(start.saturating_sub(at)..bytes.len().min(end - at));
                    Ok(Some((slice, (reader, index + 1))))
                }
            },
        ));
        // A corrupt first part must fail before the HTTP success headers go out.
        let head = body.try_next().await?.ok_or_else(unavailable)?;
        Ok(stream::once(async move { Ok(head) }).chain(body))
    }
}

impl Uploads {
    /// Open a verified attachment for this workspace, fleet and successful answer only.
    ///
    /// # Errors
    /// The database or storage location could not be verified.
    pub async fn artifact(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn: &Uuid7,
        id: &Uuid7,
    ) -> Result<Option<ArtifactReader>> {
        let row: Option<(String, i64, String, Vec<String>)> =
            sqlx::query_as(include_str!("../sql/read_artifact.sql"))
                .bind(workspace)
                .bind(fleet)
                .bind(turn)
                .bind(id)
                .fetch_optional(&mut *self.database.acquire().await?)
                .await
                .map_err(query("read generated file"))?;
        let Some((reference, size, bucket, hashes)) = row else {
            return Ok(None);
        };
        if self
            .storage
            .as_ref()
            .is_none_or(|s| s.bucket_reference() != bucket)
        {
            return Err(unavailable());
        }
        Ok(Some(ArtifactReader {
            reference,
            size: usize::try_from(count(size)?).map_err(|_invalid| unavailable())?,
            store: self.clone(),
            workspace: workspace.clone(),
            id: id.clone(),
            hashes,
        }))
    }
}
