//! Streaming `multipart/form-data` ingress for file-carrying messages and fleet creation.
//!
//! Enforces strict part ordering (`request` first, bounded by `TEXT_BODY_BYTES_MAX`,
//! then zero or more `file` parts bounded at 20 MiB each), reading one part at a time
//! so the handler stores each file before pulling bytes from the next.

use std::pin::Pin;
use std::task::{Context, Poll};

use af_core::error_code;
use afd_fleet::upload::MAX_UPLOAD_BYTES;
use axum::body::{Body, Bytes};
use axum::extract::{FromRequest as _, Multipart, Request};
use futures_util::Stream;
use http::{HeaderMap, header};

use super::Refusal;
use super::setup_input::TEXT_BODY_BYTES_MAX;

const PART_REQUEST: &str = "request";
const PART_FILE: &str = "file";
const DETAIL_INVALID_MULTIPART: &str = "Request body is not valid multipart/form-data";
const DETAIL_MALFORMED_MULTIPART: &str = "Malformed multipart/form-data body";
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
        if err.to_string().contains("length limit exceeded") {
            Refusal::coded(error_code::PAYLOAD_TOO_LARGE, DETAIL_BODY_TOO_LARGE)
        } else {
            Refusal::malformed(DETAIL_BODY_UNREADABLE)
        }
    })
}

/// Bounds `multer`'s `poll_stream` loop to one body chunk per poll so a fast or
/// pre-buffered stream never drains subsequent `file` parts before the current
/// part is stored or rejected.
struct OneChunkPerPoll<S> {
    inner: Pin<Box<S>>,
    yield_once: bool,
}

impl<S, T, E> Stream for OneChunkPerPoll<S>
where
    S: Stream<Item = Result<T, E>> + Send,
{
    type Item = Result<T, E>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.yield_once {
            self.yield_once = false;
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        let item = self.inner.as_mut().poll_next(cx);
        if matches!(item, Poll::Ready(Some(Ok(_)))) {
            self.yield_once = true;
        }
        item
    }
}

/// Opens a `multipart/form-data` request and parses its leading `request` part.
///
/// The `request` part is bounded by [`TEXT_BODY_BYTES_MAX`]; the returned
/// [`Multipart`] stream is positioned before the first `file` part.
///
/// # Errors
/// Returns `400 UZ-REQ-001` if the multipart envelope is malformed or does not begin
/// with `request`, `413 UZ-REQ-002` if `request` exceeds [`TEXT_BODY_BYTES_MAX`],
/// or whatever refusal `parse_request` returns.
pub async fn open_multipart<T, F>(
    request: Request,
    parse_request: F,
) -> Result<(T, Multipart), Refusal>
where
    F: FnOnce(&[u8]) -> Result<T, Refusal>,
{
    let (parts, body) = request.into_parts();
    let throttled = Body::from_stream(OneChunkPerPoll {
        inner: Box::pin(body.into_data_stream()),
        yield_once: false,
    });
    let request = Request::from_parts(parts, throttled);
    let mut multipart = Multipart::from_request(request, &())
        .await
        .map_err(|_bad| Refusal::malformed(DETAIL_INVALID_MULTIPART))?;
    let Some(first) = multipart
        .next_field()
        .await
        .map_err(|_bad| Refusal::malformed(DETAIL_MALFORMED_MULTIPART))?
    else {
        return Err(Refusal::malformed(DETAIL_REQUEST_FIRST));
    };
    if first.name() != Some(PART_REQUEST) {
        return Err(Refusal::malformed(DETAIL_REQUEST_FIRST));
    }
    let bytes = read_field_bounded(first, TEXT_BODY_BYTES_MAX, DETAIL_REQUEST_TOO_LARGE).await?;
    let parsed = parse_request(&bytes)?;
    Ok((parsed, multipart))
}

/// Reads the next `file` part from `multipart`, checking `on_part_header` before
/// buffering bytes and refusing the first byte past [`MAX_UPLOAD_BYTES`] with `413`.
///
/// # Errors
/// Returns `400 UZ-REQ-001` on malformed multipart framing or any part name other
/// than `file`, `413 UZ-REQ-002` when a file exceeds 20 MiB, or any refusal from
/// `on_part_header`.
pub async fn next_file_part<F>(
    multipart: &mut Multipart,
    on_part_header: F,
) -> Result<Option<UploadedPart>, Refusal>
where
    F: FnOnce() -> Result<(), Refusal>,
{
    let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_bad| Refusal::malformed(DETAIL_MALFORMED_MULTIPART))?
    else {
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
    }

    #[tokio::test]
    #[expect(
        clippy::expect_used,
        reason = "test asserts multipart streaming invariants"
    )]
    async fn each_file_is_stored_before_the_next_is_read() {
        let part2_bytes_read = Arc::new(AtomicUsize::new(0));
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
        let counter = Arc::clone(&part2_bytes_read);
        let body = Body::from_stream(stream::iter(chunks).map(move |(data, is_part2)| {
            if is_part2 {
                counter.fetch_add(data.len(), Ordering::SeqCst);
            }
            Ok::<Bytes, Infallible>(data)
        }));
        let req = Request::builder()
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
            .body(body)
            .expect("request");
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
        assert_eq!(
            part2_bytes_read.load(Ordering::SeqCst),
            0,
            "zero bytes of part 2 may be read while part 1's store is paused"
        );
        resume.notify_one();
        reader.await.expect("reader task");
        assert!(part2_bytes_read.load(Ordering::SeqCst) > 0);
    }
}
