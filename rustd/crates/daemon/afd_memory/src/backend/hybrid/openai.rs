//! OpenAI-compatible HTTP calls for semantic embeddings and single-call fact
//! reconciliation (`ADD` / `UPDATE` / `DELETE` / `NONE`).

use std::fmt::Write as _;
use std::time::Duration;

use af_crypto::secret::SecretString;
use http::StatusCode;
use serde::{Deserialize, Serialize};

use super::HybridConfig;
use crate::backend::{BackendError, ScrubbedTurn};

/// Expected embedding vector width matching `memory.entries.embedding public.vector(1536)`.
pub(super) const EMBEDDING_DIM: usize = 1536;

/// One existing semantic fact presented to the reconciler under a short numeric index.
#[derive(Debug, Clone)]
pub(super) struct ExistingFact {
    pub id: af_core::id::Uuid7,
    pub content: String,
}

/// One reconciled fact mutation decided by the extraction model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReconcileAction {
    Add { text: String },
    Update { index: usize, text: String },
    Delete { index: usize },
}

const RECONCILE_SYSTEM_PROMPT: &str = "\
You maintain durable operational memory for an autonomous software engineering agent.\n\
Given existing numbered memories and a new user/assistant turn, extract ONLY durable, \
reusable facts (decisions, infrastructure locations, preferences, incidents, conventions). \
Ignore greetings, transient status chatter, and secrets/redacted placeholders.\n\
Reconcile extracted facts against the existing numbered memories:\n\
- ADD: genuinely new durable fact not already covered.\n\
- UPDATE: supersedes or refines an existing numbered memory (set `id` to its integer index).\n\
- DELETE: explicitly contradicted or invalidated by the new turn (set `id` to its integer index).\n\
Return strict JSON: {\"actions\":[{\"op\":\"ADD\"|\"UPDATE\"|\"DELETE\",\"id\":0,\"text\":\"...\"}]}.\n\
If nothing durable changed, return {\"actions\":[]}.";

#[derive(Serialize)]
struct EmbedRequest<'a> {
    model: &'a str,
    input: &'a [String],
}

#[derive(Deserialize)]
struct EmbedResponse {
    data: Vec<EmbedItem>,
}

#[derive(Deserialize)]
struct EmbedItem {
    index: usize,
    embedding: Vec<f32>,
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    temperature: f32,
    response_format: ResponseFormat<'a>,
    messages: [ChatMessage<'a>; 2],
}

#[derive(Serialize)]
struct ResponseFormat<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Deserialize)]
struct ChatChoiceMessage {
    content: Option<String>,
}

#[derive(Deserialize)]
struct RawActions {
    #[serde(default)]
    actions: Vec<RawAction>,
}

#[derive(Deserialize)]
struct RawAction {
    op: String,
    #[serde(default)]
    id: Option<usize>,
    #[serde(default)]
    text: Option<String>,
}

/// Computes embeddings for `inputs` in one HTTP call, ordered to match `inputs`.
pub(super) async fn embed_batch(
    client: &reqwest::Client,
    config: &HybridConfig,
    api_key: &SecretString,
    inputs: &[String],
    timeout: Duration,
) -> Result<Vec<String>, BackendError> {
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let url = endpoint(&config.openai_base_url, "/embeddings");
    let body = EmbedRequest {
        model: &config.embed_model,
        input: inputs,
    };
    let parsed: EmbedResponse = post_json(client, api_key, &url, &body, timeout).await?;
    let mut ordered = vec![None; inputs.len()];
    for item in parsed.data {
        if let Some(slot) = ordered.get_mut(item.index) {
            *slot = Some(format_vector(&item.embedding)?);
        }
    }
    ordered
        .into_iter()
        .map(|slot| slot.ok_or_else(|| BackendError::BadResponse("missing embedding slot".into())))
        .collect()
}

/// Computes one query embedding as a pgvector text literal (`"[v1,v2,...]"`).
pub(super) async fn embed_one(
    client: &reqwest::Client,
    config: &HybridConfig,
    api_key: &SecretString,
    text: &str,
    timeout: Duration,
) -> Result<String, BackendError> {
    let inputs = [text.to_owned()];
    let mut batch = embed_batch(client, config, api_key, &inputs, timeout).await?;
    batch
        .pop()
        .ok_or_else(|| BackendError::BadResponse("empty embeddings response".into()))
}

/// Extracts and reconciles durable facts from `turn` against `existing` in one LLM call.
pub(super) async fn reconcile_facts(
    client: &reqwest::Client,
    config: &HybridConfig,
    api_key: &SecretString,
    existing: &[ExistingFact],
    turn: &ScrubbedTurn,
    timeout: Duration,
) -> Result<Vec<ReconcileAction>, BackendError> {
    let user_prompt = build_reconcile_prompt(existing, turn);
    let url = endpoint(&config.openai_base_url, "/chat/completions");
    let body = ChatRequest {
        model: &config.llm_model,
        temperature: 0.0,
        response_format: ResponseFormat {
            kind: "json_object",
        },
        messages: [
            ChatMessage {
                role: "system",
                content: RECONCILE_SYSTEM_PROMPT,
            },
            ChatMessage {
                role: "user",
                content: &user_prompt,
            },
        ],
    };
    let parsed: ChatResponse = post_json(client, api_key, &url, &body, timeout).await?;
    let raw_content = parsed
        .choices
        .into_iter()
        .next()
        .and_then(|choice| choice.message.content)
        .unwrap_or_default();
    parse_actions(&raw_content, existing.len())
}

fn build_reconcile_prompt(existing: &[ExistingFact], turn: &ScrubbedTurn) -> String {
    let mut prompt = String::from("Existing memories:\n");
    if existing.is_empty() {
        prompt.push_str("(none)\n");
    } else {
        for (idx, fact) in existing.iter().enumerate() {
            if writeln!(prompt, "{idx}: {}", fact.content).is_err() {
                break;
            }
        }
    }
    prompt.push_str("\nNew turn:\nUser: ");
    prompt.push_str(turn.user_message());
    prompt.push_str("\nAssistant: ");
    prompt.push_str(turn.assistant_message());
    prompt
}

pub(super) fn parse_actions(
    raw: &str,
    existing_len: usize,
) -> Result<Vec<ReconcileAction>, BackendError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let stripped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|rest| rest.strip_suffix("```"))
        .map_or(trimmed, str::trim);
    let parsed: RawActions = serde_json::from_str(stripped)
        .map_err(|err| BackendError::BadResponse(format!("reconcile JSON parse failed: {err}")))?;
    let mut out = Vec::new();
    for action in parsed.actions {
        let text = action.text.unwrap_or_default().trim().to_owned();
        match action.op.trim().to_ascii_uppercase().as_str() {
            "ADD" if !text.is_empty() => out.push(ReconcileAction::Add { text }),
            "UPDATE" if !text.is_empty() => {
                if let Some(index) = action.id.filter(|&i| i < existing_len) {
                    out.push(ReconcileAction::Update { index, text });
                }
            }
            "DELETE" => {
                if let Some(index) = action.id.filter(|&i| i < existing_len) {
                    out.push(ReconcileAction::Delete { index });
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

pub(super) fn format_vector(values: &[f32]) -> Result<String, BackendError> {
    if values.len() != EMBEDDING_DIM {
        return Err(BackendError::BadResponse(format!(
            "embedding dimension mismatch: got {}, expected {EMBEDDING_DIM}",
            values.len()
        )));
    }
    let mut out = String::with_capacity(values.len() * 10 + 2);
    out.push('[');
    for (idx, val) in values.iter().enumerate() {
        if !val.is_finite() {
            return Err(BackendError::BadResponse(
                "non-finite embedding value".into(),
            ));
        }
        if idx > 0 {
            out.push(',');
        }
        if write!(out, "{val}").is_err() {
            return Err(BackendError::BadResponse("vector format failed".into()));
        }
    }
    out.push(']');
    Ok(out)
}

fn endpoint(base_url: &str, path: &str) -> String {
    format!("{}{path}", base_url.trim_end_matches('/'))
}

async fn post_json<Req, Resp>(
    client: &reqwest::Client,
    api_key: &SecretString,
    url: &str,
    body: &Req,
    timeout: Duration,
) -> Result<Resp, BackendError>
where
    Req: Serialize + Sync + ?Sized,
    Resp: for<'de> Deserialize<'de>,
{
    let request = client
        .post(url)
        .bearer_auth(api_key.expose())
        .json(body)
        .send();
    let response = tokio::time::timeout(timeout, request)
        .await
        .map_err(|_elapsed| BackendError::Timeout)?
        .map_err(|err| BackendError::Unavailable(err.to_string()))?;
    classify_status(response.status())?;
    tokio::time::timeout(timeout, response.json::<Resp>())
        .await
        .map_err(|_elapsed| BackendError::Timeout)?
        .map_err(|err| BackendError::BadResponse(err.to_string()))
}

pub(super) fn classify_status(status: StatusCode) -> Result<(), BackendError> {
    if status.is_success() {
        return Ok(());
    }
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        return Err(BackendError::Unauthorized);
    }
    if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
        return Err(BackendError::Unavailable(format!(
            "HTTP {}",
            status.as_u16()
        )));
    }
    Err(BackendError::BadResponse(format!(
        "HTTP {}",
        status.as_u16()
    )))
}
