//! One turn's request in rig's terms.
//!
//! The system prompt leads, then the conversation, with each call's id kept so
//! its result answers it, then the function tools. Two things rig needs that
//! the seam does not carry are rebuilt here: a tool result's tool name, taken
//! from the call it answers, and the reasoning a provider asked to have back,
//! ahead of the turn's text and calls.

use std::collections::{HashMap, VecDeque};

use rig_core::completion::{CacheRetention, CompletionRequest, ToolAnnotations, ToolDefinition};
use rig_core::message::{
    AssistantContent, AssistantMessage, CallId, Message as RigMessage, ToolCall, ToolFunction,
    ToolName, ToolResultContent, UserContent,
};

use super::media::{self, Encoded};
use super::route::{Api as Wire, Route};
use crate::error::Result;
use crate::{Call, Error, Inputs, Kind, Media, Message, Part, Request};

mod reasoning;
mod replay;

/// The Responses field naming a conversation's prompt cache.
const FIELD_PROMPT_CACHE_KEY: &str = "prompt_cache_key";

/// `request` as rig sends it over `route`, carrying only kinds allowed by
/// `inputs` and encodable by `route`.
///
/// # Errors
/// A call names no tool, or a result answers no call earlier in the
/// conversation.
pub(crate) fn request(
    route: &Route,
    inputs: Inputs,
    request: &Request<'_>,
) -> Result<CompletionRequest> {
    build_request(route, inputs, request, false)
}

/// Like [`request`], emitting [`super::media::PROBE_BASE64`] directly for media.
pub(crate) fn request_for_measure(
    route: &Route,
    inputs: Inputs,
    request: &Request<'_>,
) -> Result<CompletionRequest> {
    build_request(route, inputs, request, true)
}

fn build_request(
    route: &Route,
    inputs: Inputs,
    request: &Request<'_>,
    probe_media: bool,
) -> Result<CompletionRequest> {
    let filter = Some(MediaFilter {
        route,
        model: request.model,
        inputs: inputs.intersect(route.inputs(request.model)),
    });
    let history = Conversation {
        tools: HashMap::new(),
        filter,
        probe_media,
    }
    .map(request.messages)?;
    let built = assemble(route.api(), request, history)?;
    Ok(reasoning::apply(route, request.reasoning_effort, built))
}

#[cfg(test)]
pub(crate) fn canonical(request: &Request<'_>) -> Result<CompletionRequest> {
    assemble(
        Wire::Chat,
        request,
        Conversation::default().map(request.messages)?,
    )
}

/// `request` in canonical chat shape with [`super::media::PROBE_BASE64`] media.
pub(crate) fn canonical_for_measure(request: &Request<'_>) -> Result<CompletionRequest> {
    let history = Conversation {
        probe_media: true,
        ..Conversation::default()
    }
    .map(request.messages)?;
    assemble(Wire::Chat, request, history)
}

fn assemble(
    wire: Wire,
    request: &Request<'_>,
    history: Vec<RigMessage>,
) -> Result<CompletionRequest> {
    let tools = request
        .tools
        .iter()
        .map(|spec| {
            Ok(ToolDefinition {
                name: ToolName::new(spec.name)
                    .map_err(|source| Error::unnamed(spec.name, source))?,
                description: spec.description.to_owned(),
                parameters: spec.parameters.clone(),
                annotations: ToolAnnotations::default(),
                strict: None,
                provenance: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut built = CompletionRequest::new(RigMessage::user(String::new()));
    built.chat_history = history.into_iter().map(std::sync::Arc::new).collect();
    match wire {
        // Messages keeps the top-level breakpoint the provider moves along the
        // conversation, beside the markers on its static prefix.
        Wire::Messages => built = built.cache(CacheRetention::Short),
        Wire::Responses => {
            if !request.cache_key.is_empty() {
                built.additional_params =
                    Some(serde_json::json!({ FIELD_PROMPT_CACHE_KEY: request.cache_key }));
            }
        }
        // Chat gateways refuse a field they do not know; the native Gemini and
        // Ollama wires take no explicit cache control.
        Wire::Chat | Wire::Gemini | Wire::Ollama => {}
    }
    built.max_tokens = request.max_output_tokens.map(u64::from);
    Ok(built.preamble(request.instructions).tools(tools))
}

#[derive(Clone, Copy)]
struct MediaFilter<'a> {
    route: &'a Route,
    model: &'a str,
    inputs: Inputs,
}

/// The conversation as it is mapped: by each id, the tools and the identities
/// of the last step's calls under it, in order, so a result names both
/// without a second check. A model may write one id twice; results answer in
/// the order of the calls.
#[derive(Default)]
struct Conversation<'a> {
    tools: HashMap<&'a str, VecDeque<(ToolName, CallId)>>,
    filter: Option<MediaFilter<'a>>,
    probe_media: bool,
}

impl<'a> Conversation<'a> {
    /// `messages` as rig's history: consecutive user content, a turn's tool
    /// results and the user message after them, kept as one user turn.
    fn map(mut self, messages: &'a [Message]) -> Result<Vec<RigMessage>> {
        let mut history: Vec<RigMessage> = Vec::new();
        for message in messages {
            match message {
                Message::User { parts } => {
                    for part in parts {
                        user(&mut history, self.user_part(part));
                    }
                }
                Message::Assistant {
                    text,
                    calls,
                    replay,
                } => {
                    let content = self.assistant(text, calls)?;
                    let turn = replay::restore(&replay::original(replay)?, text, content);
                    self.identify(&turn);
                    if !turn.content.is_empty() {
                        history.push(RigMessage::Assistant(turn));
                    }
                }
                Message::ToolResult { call_id, parts } => {
                    let result = self.result(call_id, parts)?;
                    user(&mut history, result);
                }
            }
        }
        Ok(history)
    }

    fn user_part(&self, part: &Part) -> UserContent {
        match part {
            Part::Text(text) => UserContent::text(text.clone()),
            Part::Media(media) => self.user_media(media),
        }
    }

    fn user_media(&self, media: &Media) -> UserContent {
        let Some(filter) = self.filter else {
            return if self.probe_media {
                Encoded::probe(media.media_type).into_user_content()
            } else {
                Encoded::from_media(media).into_user_content()
            };
        };
        if !filter.inputs.contains(media.kind()) {
            return UserContent::text(media::not_sent(media));
        }
        let probe = Encoded::probe(media.media_type);
        if filter.route.encodes_user(filter.model, &probe) {
            if self.probe_media {
                probe.into_user_content()
            } else {
                Encoded::from_media(media).into_user_content()
            }
        } else {
            UserContent::text(media::not_sent(media))
        }
    }

    /// An assistant turn: the reasoning handed back first, then the text, then
    /// each call under the id its result echoes.
    fn assistant(&mut self, text: &str, calls: &'a [Call]) -> Result<Vec<AssistantContent>> {
        let mut content = Vec::new();
        if !text.is_empty() {
            content.push(AssistantContent::text(text.to_owned()));
        }
        for call in calls {
            self.tools.remove(call.id.as_str());
        }
        for call in calls {
            let name = ToolName::new(call.name.clone())
                .map_err(|source| Error::unnamed(&call.id, source))?;
            let id = CallId::from_wire(call.id.clone());
            let named = self.tools.entry(&call.id).or_default();
            named.push_back((name.clone(), id.clone()));
            let function = ToolFunction::new(name, call.arguments.clone());
            content.push(AssistantContent::ToolCall(ToolCall::new(id, function)));
        }
        Ok(content)
    }

    /// Keeps the identity each call of `turn` is sent under. A call its
    /// provider gave no id replays under the one rig issued it, which no id
    /// read back from the conversation equals, and a result under any other
    /// identity answers nothing: rig sends a placeholder in its place.
    fn identify(&mut self, turn: &AssistantMessage) {
        for block in &turn.content {
            if let AssistantContent::ToolCall(call) = block
                && let Some(named) = self.tools.get_mut(call.id.wire().as_ref())
                && let [(_, id)] = named.make_contiguous()
            {
                id.clone_from(&call.id);
            }
        }
    }

    /// One call's result, under the tool its call named: each text part and
    /// each picture part the wire carries, with unsupported media downgraded
    /// to its not-sent line.
    fn result(&mut self, call_id: &str, parts: &[Part]) -> Result<UserContent> {
        let named = self.tools.get_mut(call_id);
        let named = named.ok_or_else(|| Error::unsendable(call_id))?;
        let (name, id) = if named.len() > 1 {
            named.pop_front()
        } else {
            named.front().cloned()
        }
        .ok_or_else(|| Error::unsendable(call_id))?;
        let content = parts
            .iter()
            .map(|part| match part {
                Part::Text(text) => ToolResultContent::text(text.clone()),
                Part::Media(media) => self.tool_media(media),
            })
            .collect();
        Ok(UserContent::tool_result(id, name, content))
    }

    fn tool_media(&self, media: &Media) -> ToolResultContent {
        let Some(filter) = self.filter else {
            let image = if self.probe_media {
                media::probe_tool_image(media)
            } else {
                media::tool_image(media)
            };
            return image.map_or_else(
                || ToolResultContent::text(media::not_sent(media)),
                ToolResultContent::Image,
            );
        };
        if !filter.inputs.contains(Kind::Image) {
            return ToolResultContent::text(media::not_sent(media));
        }
        let Some(probe) = media::probe_tool_image(media) else {
            return ToolResultContent::text(media::not_sent(media));
        };
        if filter.route.encodes_tool_image(filter.model, &probe) {
            if self.probe_media {
                return ToolResultContent::Image(probe);
            }
            if let Some(image) = media::tool_image(media) {
                return ToolResultContent::Image(image);
            }
        }
        ToolResultContent::text(media::not_sent(media))
    }
}

/// Adds `content` to the user turn the history ends on, or opens one.
fn user(history: &mut Vec<RigMessage>, content: UserContent) {
    if let Some(RigMessage::User { content: open }) = history.last_mut() {
        open.push(content);
    } else {
        history.push(RigMessage::User {
            content: vec![content],
        });
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod media_tests;

/// Encode one complete source group as quoted data, including opaque replay.
///
/// # Errors
/// A tool result lacks its assistant call, or the group cannot be encoded.
pub fn context_document(messages: &[Message]) -> Result<String> {
    serde_json::to_string(&Conversation::default().map(messages)?).map_err(Error::unreadable)
}

#[cfg(test)]
#[test]
fn the_context_document_keeps_user_messages_in_order() -> Result<()> {
    let messages = [
        Message::user("first question"),
        Message::user("second question"),
    ];
    let document = context_document(&messages)?;
    let decoded: serde_json::Value = serde_json::from_str(&document)?;
    assert!(decoded.is_array());
    let positions = (
        document.find("first question"),
        document.find("second question"),
    );
    assert!(matches!(positions, (Some(first), Some(second)) if first < second));
    Ok(())
}
