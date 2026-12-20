#![expect(
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "unit tests connect to a closed loopback port using a plain client"
)]

use std::time::Duration;

use af_crypto::secret::SecretString;
use reqwest::{Client, Url};
use serde_json::json;
use tokio::net::TcpListener;

use super::{WebFailure, post};

#[tokio::test]
async fn post_maps_unreachable_endpoint_to_transport_failure() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(listener);

    let client = Client::builder().build().expect("client");
    let endpoint = Url::parse(&format!("http://{addr}/search")).expect("url");
    let key = SecretString::new("test-key".to_owned());

    let result: Result<serde_json::Value, WebFailure> =
        post(&client, &endpoint, &key, json!({}), Duration::from_secs(2)).await;
    assert_eq!(result, Err(WebFailure::Transport));
}
