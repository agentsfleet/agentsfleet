//! One turn's request in rig's terms.
//!
//! The system prompt leads, then the conversation, with each call's id kept so
//! its result answers it, then the function tools. Two things rig needs that the seam does not carry are rebuilt here:
//! a tool result's tool name, taken from the call it answers, and the
//! reasoning a provider asked to have back, ahead of the turn's text and
//! calls.

use std::collections::HashMap;

use crate::{Call, Image, Message, Request};
use rig_core::completion::{CacheRetention, CompletionRequest, ToolAnnotations, ToolDefinition};
use rig_core::message::{
    AssistantContent, CallId, Message as RigMessage, ToolCall, ToolFunction, ToolName,
    ToolResultContent, UserContent,
};

use super::image;
use super::route::Api as Wire;
use crate::Error;
use crate::error::Result;

mod replay;

/// The Responses field naming a conversation's prompt cache.
const FIELD_PROMPT_CACHE_KEY: &str = "prompt_cache_key";

/// `request` as rig sends it over `wire`.
///
/// # Errors
/// A call names no tool, or a result answers no call earlier in the
/// conversation.
pub(crate) fn request(wire: Wire, request: &Request<'_>) -> Result<CompletionRequest> {
    let history = Conversation {
        strip_user_images: !wire.carries_images(),
        ..Conversation::default()
    }
    .map(request.messages)?;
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
    Ok(built
        .model(request.model)
        .preamble(request.instructions)
        .tools(tools))
}

/// The conversation as it is mapped: every call's tool by its id, the id
/// borrowed from the conversation and the name already checked, so a result
/// names it without a second check.
#[derive(Debug, Default)]
struct Conversation<'a> {
    tools: HashMap<&'a str, ToolName>,
    strip_user_images: bool,
}

impl<'a> Conversation<'a> {
    /// `messages` as rig's history: consecutive user content, a turn's tool
    /// results and the user message after them, kept as one user turn.
    fn map(mut self, messages: &'a [Message]) -> Result<Vec<RigMessage>> {
        let mut history: Vec<RigMessage> = Vec::new();
        for message in messages {
            match message {
                Message::User(text) => user(&mut history, UserContent::text(text.clone())),
                Message::UserImages { text, images } => {
                    user(&mut history, UserContent::text(text.clone()));
                    if !self.strip_user_images {
                        for picture in images {
                            user(&mut history, UserContent::Image(image::encoded(picture)));
                        }
                    }
                }
                Message::Assistant {
                    text,
                    calls,
                    replay,
                } => {
                    let content = self.assistant(text, calls)?;
                    let turn = replay::restore(&replay::original(replay)?, text, content);
                    if !turn.content.is_empty() {
                        history.push(RigMessage::Assistant(turn));
                    }
                }
                Message::ToolResult {
                    call_id,
                    output,
                    image,
                } => {
                    let result = self.result(call_id, output, image.as_ref())?;
                    user(&mut history, result);
                }
            }
        }
        Ok(history)
    }

    /// An assistant turn: the reasoning handed back first, then the text, then
    /// each call under the id its result echoes.
    fn assistant(&mut self, text: &str, calls: &'a [Call]) -> Result<Vec<AssistantContent>> {
        let mut content = Vec::new();
        if !text.is_empty() {
            content.push(AssistantContent::text(text.to_owned()));
        }
        for call in calls {
            let name = ToolName::new(call.name.clone())
                .map_err(|source| Error::unnamed(&call.id, source))?;
            self.tools.insert(&call.id, name.clone());
            let function = ToolFunction::new(name, call.arguments.clone());
            let id = CallId::from_wire(call.id.clone());
            content.push(AssistantContent::ToolCall(ToolCall::new(id, function)));
        }
        Ok(content)
    }

    /// One call's result, under the tool its call named: its text, then the
    /// image it read, when it read one.
    fn result(&self, call_id: &str, output: &str, image: Option<&Image>) -> Result<UserContent> {
        let name = self
            .tools
            .get(call_id)
            .cloned()
            .ok_or_else(|| Error::unsendable(call_id))?;
        let mut content = vec![ToolResultContent::text(output.to_owned())];
        content.extend(image.map(image::content));
        Ok(UserContent::tool_result(
            CallId::from_wire(call_id.to_owned()),
            name,
            content,
        ))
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
mod image_tests;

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
        Message::User("first question".into()),
        Message::User("second question".into()),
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
