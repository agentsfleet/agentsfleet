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
const DETAIL_INVALID_MULTIPART: &str = "Request body is not valid multipart/form-data";
const DETAIL_MALFORMED_MULTIPART: &str = "Malformed multipart/form-data body";
const DETAIL_FRAMING_TOO_LARGE: &str = "Multipart part header exceeds the maximum size";
const DETAIL_REQUEST_FIRST: &str = "Multipart body must begin with a request part";
const DETAIL_ONLY_FILES_FOLLOW: &str =
    "Multipart body accepts only a leading request part followed by file parts";
const DETAIL_REQUEST_TOO_LARGE: &str = "Request part exceeds the maximum size";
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

    fn consume(&self, len: usize) -> bool {
        let current = self.remaining.load(Ordering::SeqCst);
        if current == usize::MAX {
            return true;
        }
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

/// Multipart stream carrying its framing header budget across sequential parts.
#[derive(Debug)]
pub struct MultipartParts {
    inner: Multipart,
    framing: FramingBudget,
}

/// Bounds `multer`'s `poll_stream` loop to one body chunk per poll so a fast or
/// pre-buffered stream never drains subsequent `file` parts before the current
/// part is stored or rejected, and bounds preamble/part-header bytes.
struct OneChunkPerPoll<S> {
    inner: Pin<Box<S>>,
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
        match self.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(chunk))) => {
                if !self.framing.consume(chunk.len()) {
                    return Poll::Ready(Some(Err(axum::Error::new(std::io::Error::other(
                        DETAIL_FRAMING_TOO_LARGE,
                    )))));
                }
                self.yield_once = true;
                Poll::Ready(Some(Ok(chunk)))
            }
            Poll::Ready(Some(Err(err))) => Poll::Ready(Some(Err(axum::Error::new(err)))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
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
    on_part_header()?;
    let name = field.file_name().map(str::to_owned);
    let declared_media_type = field.content_type().map(str::to_owned);
    let max_bytes = usize::try_from(MAX_UPLOAD_BYTES).unwrap_or(usize::MAX);
    let bytes = read_field_bounded(field, max_bytes, DETAIL_FILE_TOO_LARGE).await?;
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
mod tests {
    use std::convert::Infallible;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::body::{Body, Bytes};
    use futures_util::{StreamExt as _, stream};
    use http::{HeaderMap, HeaderValue, Request, StatusCode, header};
    use tokio::sync::Notify;

    use super::{is_multipart, next_file_part, open_multipart, read_bounded_body};

    #[test]
    fn multipart_content_type_detection_matches_case_insensitively() {
        let mut headers = HeaderMap::new();
        assert!(!is_multipart(&headers));
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        assert!(!is_multipart(&headers));
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("Multipart/Form-Data; boundary=abc"),
        );
        assert!(is_multipart(&headers));
    }

    #[tokio::test]
    async fn read_bounded_body_refuses_one_byte_past_the_ceiling_with_413() {
        let ok = read_bounded_body(Body::from(vec![b'a'; 16]), 16).await;
        assert_eq!(ok.map(|b| b.len()).ok(), Some(16));
        let err = read_bounded_body(Body::from(vec![b'a'; 17]), 16).await;
        assert_eq!(
            err.err().map(|r| r.status()),
            Some(StatusCode::PAYLOAD_TOO_LARGE)
        );
        let broken = Body::from_stream(stream::once(async {
            Err::<Bytes, std::io::Error>(std::io::Error::other("stream reset"))
        }));
        let bad = read_bounded_body(broken, 16).await;
        assert_eq!(bad.err().map(|r| r.status()), Some(StatusCode::BAD_REQUEST));
    }

    #[expect(
        clippy::expect_used,
        reason = "test fixture request builder fails loudly on invalid headers"
    )]
    fn two_file_request(part2_bytes_read: Arc<AtomicUsize>) -> Request<Body> {
        let chunks: Vec<(Bytes, bool)> = vec![
            (
                Bytes::from_static(
                    b"--B\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n",
                ),
                false,
            ),
            (Bytes::from_static(b"{\"message\":\"\"}\r\n--B\r\n"), false),
            (
                Bytes::from_static(
                    b"Content-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\n\r\n",
                ),
                false,
            ),
            (Bytes::from_static(b"first-"), false),
            (Bytes::from_static(b"file\r\n--B\r\n"), false),
            (
                Bytes::from_static(
                    b"Content-Disposition: form-data; name=\"file\"; filename=\"b.txt\"\r\n\r\n",
                ),
                true,
            ),
            (Bytes::from_static(b"second-file-bytes\r\n--B--\r\n"), true),
        ];
        let body = Body::from_stream(stream::iter(chunks).map(move |(data, is_part2)| {
            if is_part2 {
                part2_bytes_read.fetch_add(data.len(), Ordering::SeqCst);
            }
            Ok::<Bytes, Infallible>(data)
        }));
        Request::builder()
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
            .body(body)
            .expect("request")
    }

    #[tokio::test]
    #[expect(
        clippy::expect_used,
        reason = "test asserts multipart streaming invariants"
    )]
    async fn each_file_is_stored_before_the_next_is_read() {
        let part2_bytes_read = Arc::new(AtomicUsize::new(0));
        let req = two_file_request(Arc::clone(&part2_bytes_read));
        let (parsed, mut multipart) = open_multipart(req, |raw| Ok(raw.to_vec()))
            .await
            .expect("open_multipart");
        assert_eq!(parsed, br#"{"message":""}"#);

        let first_paused = Arc::new(Notify::new());
        let resume = Arc::new(Notify::new());
        let reader = tokio::spawn({
            let (first_paused, resume) = (Arc::clone(&first_paused), Arc::clone(&resume));
            async move {
                let first = next_file_part(&mut multipart, || Ok(()))
                    .await
                    .expect("part 1")
                    .expect("expected part 1");
                assert_eq!(first.bytes, b"first-file");
                first_paused.notify_one();
                resume.notified().await;
                let second = next_file_part(&mut multipart, || Ok(()))
                    .await
                    .expect("part 2")
                    .expect("expected part 2");
                assert_eq!(second.bytes, b"second-file-bytes");
                assert!(
                    next_file_part(&mut multipart, || Ok(()))
                        .await
                        .expect("eof")
                        .is_none()
                );
            }
        });

        first_paused.notified().await;
        assert_eq!(part2_bytes_read.load(Ordering::SeqCst), 0);
        resume.notify_one();
        reader.await.expect("reader task");
        assert!(part2_bytes_read.load(Ordering::SeqCst) > 0);
    }

    #[tokio::test]
    #[expect(
        clippy::expect_used,
        reason = "test asserts bounded multipart preamble refuses oversize framing"
    )]
    async fn unbounded_preamble_without_boundary_is_refused_with_413() {
        let pulled = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&pulled);
        let chunks = stream::iter((0..32).map(move |_| {
            counter.fetch_add(8192, Ordering::SeqCst);
            Ok::<Bytes, Infallible>(Bytes::from(vec![b'x'; 8192]))
        }));
        let req = Request::builder()
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=NEVER")
            .body(Body::from_stream(chunks))
            .expect("request");
        let refusal = open_multipart(req, |raw| Ok(raw.to_vec()))
            .await
            .expect_err("oversize preamble must fail");
        assert_eq!(refusal.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert!(
            pulled.load(Ordering::SeqCst) <= 80 * 1024,
            "stream must stop near the 64 KiB cap without draining all 256 KiB"
        );
    }
}
