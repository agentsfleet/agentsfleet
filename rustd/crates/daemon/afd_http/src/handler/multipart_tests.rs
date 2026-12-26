//! Unit tests for streaming multipart ingress, backpressure, and framing bounds.
#![expect(
    clippy::expect_used,
    reason = "test module asserts multipart streaming and framing invariants loudly"
)]

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::{Body, Bytes};
use futures_util::{StreamExt as _, stream};
use http::{HeaderMap, HeaderValue, Request, StatusCode, header};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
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

fn two_file_request(part2_bytes_read: Arc<AtomicUsize>) -> Request<Body> {
    let chunks: Vec<(Bytes, bool)> = vec![
        (
            Bytes::from_static(b"--B\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n"),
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
async fn a_valid_single_chunk_upload_larger_than_the_framing_cap_succeeds() {
    let payload = vec![b'k'; 128 * 1024];
    let mut raw = Vec::new();
    raw.extend_from_slice(
        b"--B\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n{\"message\":\"\"}\r\n",
    );
    raw.extend_from_slice(
        b"--B\r\nContent-Disposition: form-data; name=\"file\"; filename=\"big.bin\"\r\n\r\n",
    );
    raw.extend_from_slice(&payload);
    raw.extend_from_slice(b"\r\n--B--\r\n");

    let req = Request::builder()
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
        .body(Body::from(raw))
        .expect("request");
    let (parsed, mut multipart) = open_multipart(req, |raw| Ok(raw.to_vec()))
        .await
        .expect("single-chunk upload > 64 KiB must succeed");
    assert_eq!(parsed, br#"{"message":""}"#);
    let file = next_file_part(&mut multipart, || Ok(()))
        .await
        .expect("file part")
        .expect("expected file");
    assert_eq!(file.name.as_deref(), Some("big.bin"));
    assert_eq!(file.bytes.len(), payload.len());
    assert!(
        next_file_part(&mut multipart, || Ok(()))
            .await
            .expect("eof")
            .is_none()
    );
}

#[tokio::test]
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

#[tokio::test]
async fn malformed_multipart_headers_empty_form_and_unexpected_part_are_refused() {
    let no_boundary = Request::builder()
        .header(header::CONTENT_TYPE, "multipart/form-data")
        .body(Body::empty())
        .expect("req");
    assert_eq!(
        open_multipart(no_boundary, |raw| Ok(raw.to_vec()))
            .await
            .expect_err("missing boundary")
            .status(),
        StatusCode::BAD_REQUEST
    );
    let empty_form = Request::builder()
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
        .body(Body::from(Bytes::from_static(b"--B--\r\n")))
        .expect("req");
    assert_eq!(
        open_multipart(empty_form, |raw| Ok(raw.to_vec()))
            .await
            .expect_err("empty form")
            .status(),
        StatusCode::BAD_REQUEST
    );
    let bad_part = Request::builder()
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
        .body(Body::from(Bytes::from_static(
            b"--B\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n{}\r\n\
              --B\r\nContent-Disposition: form-data; name=\"other\"\r\n\r\nx\r\n--B--\r\n",
        )))
        .expect("req");
    let (_, mut parts) = open_multipart(bad_part, |raw| Ok(raw.to_vec()))
        .await
        .expect("open");
    assert_eq!(
        next_file_part(&mut parts, || Ok(()))
            .await
            .expect_err("non-file part")
            .status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn stream_errors_during_header_or_part_read_are_refused() {
    let broken_header = Request::builder()
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
        .body(Body::from_stream(stream::once(async {
            Err::<Bytes, std::io::Error>(std::io::Error::other("reset"))
        })))
        .expect("req");
    assert_eq!(
        open_multipart(broken_header, |raw| Ok(raw.to_vec()))
            .await
            .expect_err("stream reset on header")
            .status(),
        StatusCode::BAD_REQUEST
    );
    let broken_body = Request::builder()
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
        .body(Body::from_stream(stream::iter(vec![
            Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"--B\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n{",
            )),
            Err(std::io::Error::other("mid-part reset")),
        ])))
        .expect("req");
    assert_eq!(
        open_multipart(broken_body, |raw| Ok(raw.to_vec()))
            .await
            .expect_err("stream reset mid-part")
            .status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn pending_and_empty_chunks_pass_through_one_chunk_per_poll() {
    let mut yielded_pending = false;
    let mut chunks = vec![
        Bytes::new(),
        Bytes::from_static(b"--B\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n{\"ok\":1}\r\n--B--\r\n"),
    ]
    .into_iter();
    let body_stream = stream::poll_fn(move |cx| {
        if !yielded_pending {
            yielded_pending = true;
            cx.waker().wake_by_ref();
            return std::task::Poll::Pending;
        }
        std::task::Poll::Ready(chunks.next().map(Ok::<Bytes, std::io::Error>))
    });
    let req = Request::builder()
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
        .body(Body::from_stream(body_stream))
        .expect("req");
    let (parsed, mut parts) = open_multipart(req, |raw| Ok(raw.to_vec()))
        .await
        .expect("open");
    assert_eq!(parsed, br#"{"ok":1}"#);
    assert!(
        next_file_part(&mut parts, || Ok(()))
            .await
            .expect("eof")
            .is_none()
    );
}

/// Reads every part of an upload, as the routes that take files do.
async fn take_files(request: Request<Body>) -> Result<StatusCode, crate::handler::Refusal> {
    let (_message, mut parts) = open_multipart(request, |raw| Ok(raw.to_vec())).await?;
    while next_file_part(&mut parts, || Ok(())).await?.is_some() {}
    Ok(StatusCode::ACCEPTED)
}

/// Over a real connection: a sender that is still sending when its file passes
/// the limit gets to send the rest, and then reads the sentence. A second file
/// after the large one changes nothing.
#[tokio::test]
async fn a_file_past_the_limit_is_answered_not_reset() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let address = listener.local_addr().expect("the bound port");
    let app = axum::Router::new()
        .route("/files", axum::routing::post(take_files))
        .layer(axum::extract::DefaultBodyLimit::disable());
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let part = |name: &str, bytes: usize| {
        let head = format!(
            "--B\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"f\"\r\n\r\n"
        );
        [head.into_bytes(), vec![b'z'; bytes], b"\r\n".to_vec()].concat()
    };
    let body = [
        part("request", 2),
        part("file", 30 * 1024 * 1024),
        part("file", 5 * 1024 * 1024),
        b"--B--\r\n".to_vec(),
    ]
    .concat();
    let head = format!(
        "POST /files HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\
         Content-Type: multipart/form-data; boundary=B\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );

    let mut sender = tokio::net::TcpStream::connect(address)
        .await
        .expect("a connection");
    sender.write_all(head.as_bytes()).await.expect("the head");
    sender.write_all(&body).await.expect("the whole upload");
    let mut answer = String::new();
    sender
        .read_to_string(&mut answer)
        .await
        .expect("the answer");

    assert!(answer.starts_with("HTTP/1.1 413"), "{answer}");
    assert!(
        answer.contains("Uploaded file exceeds the 20 MiB limit"),
        "{answer}"
    );
    server.abort();
}
