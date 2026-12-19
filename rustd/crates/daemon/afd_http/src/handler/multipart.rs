//! Streaming `multipart/form-data` ingress for file-carrying messages and fleet creation.
//!
//! Enforces strict part ordering (`request` first, bounded by `TEXT_BODY_BYTES_MAX`,
//! then zero or more `file` parts bounded at 20 MiB each), reading one part at a time
//! so the handler stores each file before pulling bytes from the next.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Poll};

use af_core::error_code;
use afd_fleet::upload::MAX_UPLOAD_BYTES;
use axum::body::{Body, Bytes};
use axum::extract::{FromRequest as _, Multipart, Request};
use futures_util::Stream;
use http::{HeaderMap, header};
use http_body_util::LengthLimitError;

use super::Refusal;
use super::setup_input::TEXT_BODY_BYTES_MAX;

const PART_REQUEST: &str = "request";
const PART_FILE: &str = "file";
/// Maximum bytes `multer` may scan per preamble or part header block (64 KiB).
const PART_FRAMING_BYTES_MAX: usize = 64 * 1024;
/// Maximum slice yielded per poll while `FramingBudget` is armed so a single large
/// upstream chunk containing short headers plus file bytes is never charged whole.
const FRAMING_SLICE_BYTES: usize = 4 * 1024;
const DETAIL_INVALID_MULTIPART: &str = "Request body is not valid multipart/form-data";
const DETAIL_MALFORMED_MULTIPART: &str = "Malformed multipart/form-data body";
const DETAIL_FRAMING_TOO_LARGE: &str = "Multipart part header exceeds the maximum size";
const DETAIL_REQUEST_FIRST: &str = "Multipart body must begin with a request part";
const DETAIL_ONLY_FILES_FOLLOW: &str =
    "Multipart body accepts only a leading request part followed by file parts";
const DETAIL_REQUEST_TOO_LARGE: &str = "Request part exceeds the maximum size";
/// Maximum `file` parts accepted in a single multipart request.
pub const MAX_UPLOAD_FILES_PER_REQUEST: usize = 20;
/// Maximum cumulative raw file bytes accepted in a single multipart request (100 MiB).
pub const MAX_TOTAL_UPLOAD_BYTES_PER_REQUEST: u64 = 100 * 1024 * 1024;
const DETAIL_TOO_MANY_FILES: &str = "Multipart request exceeds the 20 file attachment limit";
const DETAIL_TOTAL_FILES_TOO_LARGE: &str =
    "Multipart request exceeds the 100 MiB total attachment limit";
const DETAIL_FILE_TOO_LARGE: &str = "Uploaded file exceeds the 20 MiB limit";
const DETAIL_BODY_TOO_LARGE: &str = "The request body exceeds this endpoint's size limit";
const DETAIL_BODY_UNREADABLE: &str = "Request body could not be read";

/// One streamed `file` part validated to fit within [`MAX_UPLOAD_BYTES`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadedPart {
    /// Original file name as supplied in `Content-Disposition`, kept verbatim.
    pub name: Option<String>,
    /// Client-declared media type, treated as a hint only by the upload store.
    pub declared_media_type: Option<String>,
    /// Exact raw bytes of the uploaded file.
    pub bytes: Vec<u8>,
}

/// Whether `headers` declare a `multipart/form-data` request body.
#[must_use]
pub fn is_multipart(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("multipart/form-data"))
}

/// Reads a bounded non-multipart body on routes whose `DefaultBodyLimit` is disabled.
///
/// # Errors
/// Returns `413 UZ-REQ-002` when the body exceeds `max_bytes`, or `400 UZ-REQ-001`
/// if the body stream cannot be read.
pub async fn read_bounded_body(body: Body, max_bytes: usize) -> Result<Bytes, Refusal> {
    axum::body::to_bytes(body, max_bytes).await.map_err(|err| {
        if is_length_limit_error(&err) {
            Refusal::coded(error_code::PAYLOAD_TOO_LARGE, DETAIL_BODY_TOO_LARGE)
        } else {
            Refusal::malformed(DETAIL_BODY_UNREADABLE)
        }
    })
}

fn is_length_limit_error(err: &(dyn std::error::Error + 'static)) -> bool {
    let mut current: Option<&dyn std::error::Error> = Some(err);
    while let Some(source) = current {
        if source.is::<LengthLimitError>() {
            return true;
        }
        current = source.source();
    }
    false
}

/// Shared framing byte budget active while `multer::Multipart::next_field` scans
/// preambles and part headers (`usize::MAX` disables budgeting during body reads).
#[derive(Clone, Debug)]
struct FramingBudget {
    remaining: Arc<AtomicUsize>,
    exceeded: Arc<AtomicBool>,
}

impl FramingBudget {
    fn new() -> Self {
        Self {
            remaining: Arc::new(AtomicUsize::new(PART_FRAMING_BYTES_MAX)),
            exceeded: Arc::new(AtomicBool::new(false)),
        }
    }

    fn arm(&self) {
        self.exceeded.store(false, Ordering::SeqCst);
        self.remaining
            .store(PART_FRAMING_BYTES_MAX, Ordering::SeqCst);
    }

    fn disarm(&self) {
        self.remaining.store(usize::MAX, Ordering::SeqCst);
    }

    fn is_armed(&self) -> bool {
        self.remaining.load(Ordering::SeqCst) != usize::MAX
    }

    fn consume(&self, len: usize) -> bool {
        let current = self.remaining.load(Ordering::SeqCst);
        if len > current {
            self.remaining.store(0, Ordering::SeqCst);
            self.exceeded.store(true, Ordering::SeqCst);
            return false;
        }
        self.remaining.store(current - len, Ordering::SeqCst);
        true
    }

    fn was_exceeded(&self) -> bool {
        self.exceeded.load(Ordering::SeqCst)
    }
}

/// Multipart stream carrying its framing header and cumulative file budgets across parts.
#[derive(Debug)]
pub struct MultipartParts {
    inner: Multipart,
    framing: FramingBudget,
    files_read: usize,
    total_file_bytes: u64,
}

/// Bounds `multer`'s `poll_stream` loop to one body chunk per poll so a fast or
/// pre-buffered stream never drains subsequent `file` parts before the current
/// part is stored or rejected, and bounds preamble/part-header bytes.
struct OneChunkPerPoll<S> {
    inner: Pin<Box<S>>,
    pending: Bytes,
    yield_once: bool,
    framing: FramingBudget,
}

impl<S, E> Stream for OneChunkPerPoll<S>
where
    S: Stream<Item = Result<Bytes, E>> + Send,
    E: Into<axum::BoxError>,
{
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.yield_once {
            self.yield_once = false;
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        if self.pending.is_empty() {
            match self.inner.as_mut().poll_next(cx) {
                Poll::Ready(Some(Ok(chunk))) if chunk.is_empty() => {
                    return Poll::Ready(Some(Ok(chunk)));
                }
                Poll::Ready(Some(Ok(chunk))) => self.pending = chunk,
                Poll::Ready(Some(Err(err))) => {
                    return Poll::Ready(Some(Err(axum::Error::new(err))));
                }
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Pending => return Poll::Pending,
            }
        }
        let slice = if self.framing.is_armed() {
            let take = self.pending.len().min(FRAMING_SLICE_BYTES);
            let next = self.pending.split_to(take);
            if !self.framing.consume(next.len()) {
                return Poll::Ready(Some(Err(axum::Error::new(std::io::Error::other(
                    DETAIL_FRAMING_TOO_LARGE,
                )))));
            }
            next
        } else {
            std::mem::take(&mut self.pending)
        };
        self.yield_once = true;
        Poll::Ready(Some(Ok(slice)))
    }
}

/// Opens a `multipart/form-data` request and parses its leading `request` part.
///
/// The `request` part is bounded by [`TEXT_BODY_BYTES_MAX`]; the returned
/// [`MultipartParts`] stream is positioned before the first `file` part.
///
/// # Errors
/// Returns `400 UZ-REQ-001` if the multipart envelope is malformed or does not begin
/// with `request`, `413 UZ-REQ-002` if `request` or framing headers exceed limits,
/// or whatever refusal `parse_request` returns.
pub async fn open_multipart<T, F>(
    request: Request,
    parse_request: F,
) -> Result<(T, MultipartParts), Refusal>
where
    F: FnOnce(&[u8]) -> Result<T, Refusal>,
{
    let framing = FramingBudget::new();
    let (parts, body) = request.into_parts();
    let throttled = Body::from_stream(OneChunkPerPoll {
        inner: Box::pin(body.into_data_stream()),
        pending: Bytes::new(),
        yield_once: false,
        framing: framing.clone(),
    });
    let request = Request::from_parts(parts, throttled);
    let mut multipart = Multipart::from_request(request, &())
        .await
        .map_err(|_bad| Refusal::malformed(DETAIL_INVALID_MULTIPART))?;
    framing.arm();
    let first = next_field_bounded(&mut multipart, &framing).await?;
    let Some(first) = first else {
        return Err(Refusal::malformed(DETAIL_REQUEST_FIRST));
    };
    if first.name() != Some(PART_REQUEST) {
        return Err(Refusal::malformed(DETAIL_REQUEST_FIRST));
    }
    let bytes = read_field_bounded(first, TEXT_BODY_BYTES_MAX, DETAIL_REQUEST_TOO_LARGE).await?;
    let parsed = parse_request(&bytes)?;
    Ok((
        parsed,
        MultipartParts {
            inner: multipart,
            framing,
            files_read: 0,
            total_file_bytes: 0,
        },
    ))
}

/// Reads the next `file` part from `multipart`, checking `on_part_header` before
/// buffering bytes and refusing the first byte past [`MAX_UPLOAD_BYTES`] with `413`.
///
/// # Errors
/// Returns `400 UZ-REQ-001` on malformed multipart framing or any part name other
/// than `file`, `413 UZ-REQ-002` when a file or part header exceeds limits, or any
/// refusal from `on_part_header`.
pub async fn next_file_part<F>(
    multipart: &mut MultipartParts,
    on_part_header: F,
) -> Result<Option<UploadedPart>, Refusal>
where
    F: FnOnce() -> Result<(), Refusal>,
{
    multipart.framing.arm();
    let Some(field) = next_field_bounded(&mut multipart.inner, &multipart.framing).await? else {
        return Ok(None);
    };
    if field.name() != Some(PART_FILE) {
        return Err(Refusal::malformed(DETAIL_ONLY_FILES_FOLLOW));
    }
    if multipart.files_read >= MAX_UPLOAD_FILES_PER_REQUEST {
        return Err(Refusal::coded(
            error_code::PAYLOAD_TOO_LARGE,
            DETAIL_TOO_MANY_FILES,
        ));
    }
    let remaining_total =
        MAX_TOTAL_UPLOAD_BYTES_PER_REQUEST.saturating_sub(multipart.total_file_bytes);
    if remaining_total == 0 {
        return Err(Refusal::coded(
            error_code::PAYLOAD_TOO_LARGE,
            DETAIL_TOTAL_FILES_TOO_LARGE,
        ));
    }
    on_part_header()?;
    let name = field.file_name().map(str::to_owned);
    let declared_media_type = field.content_type().map(str::to_owned);
    let per_file_cap = MAX_UPLOAD_BYTES.min(remaining_total);
    let max_bytes = usize::try_from(per_file_cap).unwrap_or(usize::MAX);
    let too_large_detail = if remaining_total < MAX_UPLOAD_BYTES {
        DETAIL_TOTAL_FILES_TOO_LARGE
    } else {
        DETAIL_FILE_TOO_LARGE
    };
    let bytes = read_field_bounded(field, max_bytes, too_large_detail).await?;
    multipart.files_read = multipart.files_read.saturating_add(1);
    multipart.total_file_bytes = multipart
        .total_file_bytes
        .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
    Ok(Some(UploadedPart {
        name,
        declared_media_type,
        bytes,
    }))
}

async fn next_field_bounded<'a>(
    multipart: &'a mut Multipart,
    framing: &FramingBudget,
) -> Result<Option<axum::extract::multipart::Field<'a>>, Refusal> {
    let result = multipart.next_field().await;
    framing.disarm();
    result.map_err(|_bad| {
        if framing.was_exceeded() {
            Refusal::coded(error_code::PAYLOAD_TOO_LARGE, DETAIL_FRAMING_TOO_LARGE)
        } else {
            Refusal::malformed(DETAIL_MALFORMED_MULTIPART)
        }
    })
}

async fn read_field_bounded(
    mut field: axum::extract::multipart::Field<'_>,
    max_bytes: usize,
    too_large_detail: &'static str,
) -> Result<Vec<u8>, Refusal> {
    let mut bytes = Vec::new();
    while let Some(chunk) = field
        .chunk()
        .await
        .map_err(|_bad| Refusal::malformed(DETAIL_MALFORMED_MULTIPART))?
    {
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err(Refusal::coded(
                error_code::PAYLOAD_TOO_LARGE,
                too_large_detail,
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
#[path = "multipart_tests.rs"]
mod tests;
