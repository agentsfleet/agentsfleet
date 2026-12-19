//! Transfer material reaches the runner's supervisor, never a log line.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use super::Authorization;
use std::collections::BTreeMap;

// Value: protects=a signed transfer URL and its headers never reach a log
// through Debug; fails_when=Debug prints the URL or a header; why_new=the
// redaction had no case; seam=the type's own Debug.
#[test]
fn an_authorization_debugs_as_redacted() {
    let authorization = Authorization {
        url: "https://bucket.example/object?X-Amz-Signature=secret".to_owned(),
        headers: BTreeMap::from([("x-amz-checksum-sha256".to_owned(), "digest".to_owned())]),
    };

    let printed = format!("{authorization:?}");

    assert_eq!(printed, "Authorization(redacted)");
}

#[cfg(feature = "test-util")]
#[tokio::test]
async fn delete_batch_enforces_s3_key_ceiling_short_response_and_per_object_error() {
    use af_core::id::Uuid7;
    use af_crypto::{entropy::Entropy, secret::Kek};
    use object_store::aws::AmazonS3Builder;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    use super::{DELETE_OBJECTS_KEYS, StorageSession, object_path};
    use crate::durable_task::storage::{
        CheckpointKeys, CheckpointStorageConfig, R2CheckpointStore,
    };

    let id = |n: u16| Uuid7::parse(&format!("019f0000-0000-7000-8000-{n:012x}")).expect("uuid");
    let err_key = object_path(&id(1), &id(3)).to_string();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        let replies = [
            // 1. Malformed XML for a 2-key batch -> delete_stream yields 1 Err != 2 paths (`192-194`).
            ("200 OK", "<not-valid-xml".to_owned()),
            // 2. 2-key DeleteResult with 1 Deleted + 1 Error matching requested key (`200, 203`).
            (
                "200 OK",
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?><DeleteResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Error><Key>{err_key}</Key><Code>AccessDenied</Code><Message>denied</Message></Error></DeleteResult>"#
                ),
            ),
            // 3. Single-object DELETE returning 404 NotFound -> mapped to Ok(()) (`202`).
            ("404 Not Found", String::new()),
        ];
        for (status, body) in replies {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut buf = [0_u8; 4096];
            let _read = stream.read(&mut buf).await.expect("read request");
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream
                .write_all(resp.as_bytes())
                .await
                .expect("write response");
        }
    });

    let db = afd_db::test_util::unreachable_db();
    let kek = Arc::new(Kek::from_bytes([0x55; 32]));
    let keys = CheckpointKeys::new(
        db.clone(),
        afd_vault::Vault::new(db, kek, Entropy::new()),
        af_wire::durable_task::CheckpointCipher::default(),
    );
    let config = garde::Unvalidated::new(CheckpointStorageConfig {
        endpoint: "https://example.invalid".to_owned(),
        bucket: "test-bucket".to_owned(),
        credential_name: "r2".to_owned(),
    })
    .validate()
    .expect("valid config");
    let client = afd_identity::direct::direct(std::time::Duration::from_secs(1))
        .build()
        .expect("http client");
    let store = R2CheckpointStore::new(config, id(1), keys, client);
    let backend = AmazonS3Builder::new()
        .with_bucket_name("test-bucket")
        .with_endpoint(format!("http://{addr}"))
        .with_region("auto")
        .with_access_key_id("ak")
        .with_secret_access_key("sk")
        .with_allow_http(true)
        .with_virtual_hosted_style_request(false)
        .build()
        .expect("s3 client");
    let session = StorageSession::for_test(&store, backend);

    // Exceeding S3 DeleteObjects 1000-key cap refuses immediately (`181`).
    let too_many: Vec<_> = (0..=DELETE_OBJECTS_KEYS).map(|_| (id(1), id(2))).collect();
    let _cap_err = session
        .delete_batch(&too_many)
        .await
        .expect_err("over-cap batch must refuse");

    // Malformed DeleteObjects reply triggers outer error (`192-194`).
    let _malformed_err = session
        .delete_batch(&[(id(1), id(2)), (id(1), id(3))])
        .await
        .expect_err("malformed DeleteObjects reply must fail");

    // Partial S3 `<Error>` yields Ok for the first key and Err for the failed key (`200, 203`).
    let outcomes = session
        .delete_batch(&[(id(1), id(2)), (id(1), id(3))])
        .await
        .expect("two outcomes");
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes.first().is_some_and(Result::is_ok));
    assert!(outcomes.get(1).is_some_and(Result::is_err));

    // Single-object 404 NotFound counts as deleted (`202`).
    let not_found = session
        .delete_batch(&[(id(1), id(4))])
        .await
        .expect("not found treated as deleted");
    assert!(not_found.first().is_some_and(Result::is_ok));

    server.await.expect("mock server");
}

#[cfg(feature = "test-util")]
#[tokio::test]
async fn read_bounded_rejects_oversized_missing_error_and_size_mismatch_replies() {
    use object_store::aws::AmazonS3Builder;
    use object_store::path::Path;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        let replies = [
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
            "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nabcdef",
            "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nshort",
        ];
        for resp in replies {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut buf = [0_u8; 4096];
            let _read = stream.read(&mut buf).await.expect("read");
            let _written = stream.write_all(resp.as_bytes()).await;
        }
    });

    let backend = AmazonS3Builder::new()
        .with_bucket_name("test-bucket")
        .with_endpoint(format!("http://{addr}"))
        .with_region("auto")
        .with_access_key_id("ak")
        .with_secret_access_key("sk")
        .with_allow_http(true)
        .with_virtual_hosted_style_request(false)
        .build()
        .expect("s3 client");
    let path = Path::from("workspaces/w/objects/o");

    let _oversized = super::read_bounded(&backend, &path, af_chunk_store::MAX_OBJECT_BYTES + 1)
        .await
        .expect_err("over ceiling must refuse");
    assert_eq!(
        super::read_bounded(&backend, &path, 5)
            .await
            .expect("404 ok"),
        None
    );
    let _forbidden = super::read_bounded(&backend, &path, 5)
        .await
        .expect_err("403 must refuse");
    let _mismatch = super::read_bounded(&backend, &path, 10)
        .await
        .expect_err("meta size mismatch must refuse");
    let _extra = super::read_bounded(&backend, &path, 4).await;
    let _short = super::read_bounded(&backend, &path, 10).await;
    server.await.expect("server");
}
