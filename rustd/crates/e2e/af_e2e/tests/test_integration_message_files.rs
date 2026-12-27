//! End-to-end verification that a Chat Completions fleet receives an uploaded
//! PNG via multipart ingress, R2 storage, signed download link, sandbox
//! placement, and multimodal `image_url` + path line delivery.
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "end-to-end test fixture and JSON assertions"
)]

use std::{
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};

use af_core::id::Uuid7;
use afd_db::test_util::{ModelSeed, mint_id};
use afr_engine::{HostProbe, REQUIRED_CONTROLLERS};
use afr_supervisor::config::{
    ENV_API_URL, ENV_RUNNER_TOKEN, ENV_STORAGE_HOME, ENV_STREAM_CA, ENV_STREAM_URL,
};
use agentsfleetd::{
    preflight::{CHECKPOINT_STORAGE_KNOB, PLATFORM_ADMIN_WORKSPACE_KNOB},
    supervisor::Supervisor,
};
use axum::{
    body::{Body, to_bytes},
    http::{Request, Response, StatusCode},
};
use base64::Engine as _;
use hyper::{body::Incoming, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::{net::TcpListener, task::JoinHandle};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};

use crate::{
    e2e::{PROVIDER, Scenario, unique_ids},
    e2e_runner_tasks::settle_initial_turn,
    e2e_seed_keys::seed_tenant_key,
    test_integration_e2e_packed_cas::{
        guest_engine::EmptyGuestEngine, s3_server::S3Server, seed::seed_s3_custody,
    },
    test_integration_tenant_registry::{mint_tenant_token, provider_granting},
};

const MODEL_HOST: &str = "chat-model.example.test";
const CHAT_MODEL: &str = "e2e-chat-vision-model";
const PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAIAAAAlC+aJAAAAb0lEQVR4nO3PAQkAAAyEwO9feoshgnABdLep8QUNyPEFDcjxBQ3I8QUNyPEFDcjxBQ3I8QUNyPEFDcjxBQ3I8QUNyPEFDcjxBQ3I8QUNyPEFDcjxBQ3I8QUNyPEFDcjxBQ3I8QUNyPEFDcjxBQ3IPanc8OLDQitxAAAAAElFTkSuQmCC";
const BOUNDARY: &str = "agentsfleet-e2e-boundary";
const SSE_REPLY: &str = concat!(
    r#"data: {"id":"chatcmpl-e2e","object":"chat.completion.chunk","created":0,"model":"e2e-chat-vision-model","choices":[{"index":0,"delta":{"role":"assistant","content":"I see the picture"},"finish_reason":null}]}"#,
    "\n\n",
    r#"data: {"id":"chatcmpl-e2e","object":"chat.completion.chunk","created":0,"model":"e2e-chat-vision-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":100,"completion_tokens":12,"total_tokens":112}}"#,
    "\n\ndata: [DONE]\n\n"
);

struct ChatModelServer {
    client: reqwest::Client,
    requests: Arc<Mutex<Vec<Value>>>,
    _worker: AbortOnDropHandle<()>,
}

impl ChatModelServer {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind model");
        let address = listener.local_addr().expect("model addr");
        let (root, tls) = afd_fleet::test_util::tls::server(MODEL_HOST);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        let worker = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let (tls, recorded) = (tls.clone(), Arc::clone(&recorded));
                tokio::spawn(async move {
                    if let Ok(stream) = tls.accept(socket).await {
                        let svc = service_fn(move |req: Request<Incoming>| {
                            let recorded = Arc::clone(&recorded);
                            async move { Ok::<_, Infallible>(serve_chat(req, recorded).await) }
                        });
                        let _served = hyper::server::conn::http1::Builder::new()
                            .serve_connection(TokioIo::new(stream), svc)
                            .await;
                    }
                });
            }
        });
        #[expect(
            clippy::disallowed_methods,
            reason = "fixture pins generated CA hostname to its ephemeral model listener"
        )]
        let client = reqwest::Client::builder()
            .no_proxy()
            .add_root_certificate(root)
            .resolve(MODEL_HOST, address)
            .timeout(Duration::from_secs(30))
            .build()
            .expect("pinned model client");
        Self {
            client,
            requests,
            _worker: AbortOnDropHandle::new(worker),
        }
    }
}

type RunnerHandle = (
    CancellationToken,
    tempfile::TempDir,
    JoinHandle<afr_supervisor::Result<()>>,
);

async fn serve_chat(req: Request<Incoming>, recorded: Arc<Mutex<Vec<Value>>>) -> Response<Body> {
    let bytes = to_bytes(Body::new(req.into_body()), 16 * 1024 * 1024)
        .await
        .expect("body");
    recorded
        .lock()
        .expect("lock")
        .push(serde_json::from_slice(&bytes).expect("chat JSON"));
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/event-stream")
        .body(Body::from(SSE_REPLY))
        .expect("sse")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_chat_model_fleet_is_shown_the_picture_it_was_sent() {
    let s3 = S3Server::start().await;
    let model_server = ChatModelServer::start().await;
    let provider = provider_granting("fleet:read fleet:write").await;
    let (admin, storage_json) = (unique_ids().0, S3Server::storage_knob_json());
    let mut supervisor = Supervisor::new();
    let scene = crate::definition_install::install_publishing(
        &mut supervisor,
        "ci-responder",
        &[
            (PLATFORM_ADMIN_WORKSPACE_KNOB, admin.as_str()),
            (CHECKPOINT_STORAGE_KNOB, storage_json.as_str()),
            ("CLERK_API_BASE", provider.as_str()),
        ],
        s3.client(),
    )
    .await;
    seed_s3_custody(&scene, &admin).await;
    settle_initial_turn(&scene).await;
    let catalogue = select_chat_vision_model(&scene).await;
    let token = mint_tenant_token();
    seed_tenant_key(&scene.booted, &scene.tenant, &token, scene.seeded_at).await;

    let (stop, _home, runner_handle) = spawn_runner(&scene, &s3, &model_server);
    let turn_id = post_picture(&scene, &token).await;
    wait_processed(&scene, &turn_id).await;
    stop.cancel();
    runner_handle.await.expect("join").expect("runner ok");

    assert!(s3.put_count() >= 1 && s3.get_count() >= 1);
    let seen = model_server.requests.lock().expect("requests").clone();
    assert_model_saw_picture(&seen);

    let mut conn = scene.booted.database.acquire().await.expect("db");
    sqlx::query("DELETE FROM model.platform_models WHERE id = $1")
        .bind(&catalogue)
        .execute(&mut *conn)
        .await
        .expect("cleanup model");
    drop(conn);
    supervisor.shutdown().await;
    scene.cleanup().await;
}

fn spawn_runner(scene: &Scenario, s3: &S3Server, model_server: &ChatModelServer) -> RunnerHandle {
    let home = tempfile::tempdir().expect("runner home");
    let home_str = home.path().to_string_lossy().into_owned();
    let stream_origin = format!(
        "https://localhost:{}",
        scene.booted.runner_stream_address.port()
    );
    let ca_file = agentsfleetd::test_util::runner_stream::root_file()
        .to_string_lossy()
        .into_owned();
    let env = af_core::env::MapEnv::from_pairs([
        (ENV_API_URL, scene.base.as_str()),
        (ENV_STREAM_URL, stream_origin.as_str()),
        (ENV_STREAM_CA, ca_file.as_str()),
        (ENV_RUNNER_TOKEN, scene.token.as_str()),
        (ENV_STORAGE_HOME, home_str.as_str()),
    ]);
    let (config, storage) = afr_supervisor::boot(&env).expect("runner config");
    let agent = afr_agent::Loop::new(
        afr_tools::Catalog::hosted(Arc::new(af_egress::Network::new().expect("egress"))),
        af_providers::Connector::with_client(model_server.client.clone()),
    );
    let stop = CancellationToken::new();
    let runner_stop = stop.clone();
    let s3_client = s3.client();
    let probe = HostProbe {
        cgroup_controllers: REQUIRED_CONTROLLERS.map(str::to_owned).to_vec(),
        kvm: af_wire::runner::Kvm::Usable,
        toolbox_filesystem: true,
        workspace_direct_io: None,
        egress: false,
    };
    let handle = tokio::spawn(async move {
        afr_supervisor::run_fetching_with_transfers(
            &config,
            storage,
            Box::new(EmptyGuestEngine::new()),
            Box::new(agent),
            probe,
            ("https://git.invalid", s3_client),
            runner_stop,
        )
        .await
    });
    (stop, home, handle)
}

async fn post_picture(scene: &Scenario, token: &str) -> Uuid7 {
    let png = base64::engine::general_purpose::STANDARD
        .decode(PNG_BASE64)
        .expect("decode png");
    let multipart = build_multipart(&mint_id(), "What colour is this?", "shot.png", &png);
    let url = format!(
        "{}/v1/workspaces/{}/fleets/{}/messages",
        scene.base, scene.workspace, scene.fleet
    );
    let posted = afd_identity::direct(Duration::from_secs(15))
        .build()
        .expect("tenant client")
        .post(&url)
        .bearer_auth(token)
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(multipart)
        .send()
        .await
        .expect("post multipart");
    assert_eq!(posted.status().as_u16(), 202);
    let body: Value = posted.json().await.expect("post json");
    Uuid7::parse(body["turn_id"].as_str().expect("turn_id")).expect("uuid7")
}

fn assert_model_saw_picture(seen: &[Value]) {
    let parts = seen.first().expect("chat model received request")["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .rfind(|m| m["role"] == "user")
        .expect("user message")["content"]
        .as_array()
        .expect("multipart user content");
    let text_part = parts
        .iter()
        .find(|p| p["type"] == "text")
        .and_then(|p| p["text"].as_str())
        .expect("text part");
    assert!(
        text_part.contains("What colour is this?")
            && text_part.contains("/workspace/.agentsfleet/uploads/")
            && text_part.contains("/shot.png"),
        "expected prompt and sandbox path line, got: {text_part}"
    );
    assert!(
        parts.iter().any(|p| p["type"] == "image_url"
            && p["image_url"]["url"]
                .as_str()
                .is_some_and(|u| u.starts_with("data:image/png;base64,"))),
        "expected data:image/png;base64 image_url part, got: {parts:?}"
    );
}

async fn wait_processed(scene: &Scenario, turn_id: &Uuid7) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let mut conn = scene.booted.database.acquire().await.expect("db");
        let status: Option<String> =
            sqlx::query_scalar("SELECT status FROM loops.done_turns WHERE id = $1")
                .bind(turn_id)
                .fetch_optional(&mut *conn)
                .await
                .expect("poll turn");
        drop(conn);
        if let Some(status) = status {
            assert_eq!(status, "processed");
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out {turn_id}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn select_chat_vision_model(scene: &Scenario) -> Uuid7 {
    let (catalogue, entry) = (mint_id(), mint_id());
    let mut conn = scene.booted.database.acquire().await.expect("db");
    let _ = sqlx::query("DELETE FROM fleet.repositories WHERE fleet_id = $1")
        .bind(&scene.fleet)
        .execute(&mut *conn)
        .await
        .expect("clear fleet repositories");
    let inference = json!({
        "api": "chat", "base_url": format!("https://{MODEL_HOST}/v1"),
        "max_output_tokens": 4096, "inputs": ["text", "image"]
    })
    .to_string();
    ModelSeed::new(&catalogue, PROVIDER, CHAT_MODEL, 200_000)
        .rates(3_000_000_000, 300_000_000, 15_000_000_000)
        .verified_at(scene.seeded_at)
        .inference(&inference)
        .insert(&mut *conn)
        .await
        .expect("chat model");
    sqlx::query(
        "INSERT INTO model.tenant_models \
         (id, tenant_id, model_name, secret_id, workspace_id, selected, created_at, updated_at) \
         SELECT $1, $2, $3, s.id, $5, false, now(), now() \
           FROM vault.secrets s WHERE s.workspace_id = $5 AND s.key_name = $4",
    )
    .bind(&entry)
    .bind(&scene.tenant)
    .bind(CHAT_MODEL)
    .bind(PROVIDER)
    .bind(&scene.workspace)
    .execute(&mut *conn)
    .await
    .expect("tenant model");
    crate::e2e_native::select_model(&mut conn, &scene.fleet, Some(&entry)).await;
    catalogue
}

fn build_multipart(op: &Uuid7, message: &str, filename: &str, data: &[u8]) -> Vec<u8> {
    let req = json!({"message": message, "operation_id": op.as_str()}).to_string();
    let head = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"request\"\r\nContent-Type: application/json\r\n\r\n{req}\r\n\
         --{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: image/png\r\n\r\n"
    );
    [
        head.as_bytes(),
        data,
        format!("\r\n--{BOUNDARY}--\r\n").as_bytes(),
    ]
    .concat()
}
