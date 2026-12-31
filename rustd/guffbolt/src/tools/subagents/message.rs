//! `send_message`: send an asynchronous message to a lane in this conversation tree.

use schemars::JsonSchema;
use serde::Deserialize;

use super::{SendMessageRequest, SubagentBackend, answered, is_text};
use crate::tool::ToolOutput;
use crate::tools::{Context, Handler, code};

const DETAIL_RECIPIENT: &str = "recipient must be a conversation_id with no NUL";
const DETAIL_MESSAGE: &str = "message must be text with no NUL";

/// Arguments accepted by `send_message`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendMessageArguments {
    /// Exact `conversation_id` of your own lane, a parent, a child, or a peer.
    pub recipient: String,
    /// Message content delivered to the recipient's inbox.
    pub message: String,
}

backed! {
    /// Sends an asynchronous message to a lane in this conversation tree.
    SendMessage over SubagentBackend
}

impl Handler for SendMessage<'_> {
    const NAME: &'static str = "send_message";
    const DESCRIPTION: &'static str = "Send a message to a lane in this conversation tree \
        (your own, parent, child, or peer). Each message queues a turn and wakes an idle lane.";
    const GUIDANCE: &'static str = "The current lane ID addresses yourself. A child has a \
        separate parent_lane_id. Recipient IDs also appear in invoke_subagent results, \
        manage_subagents listings and incoming messages. Never guess or fabricate a conversation_id.";
    const EXAMPLES: &'static [&'static str] = &[
        r#"{"recipient":"0199f3c2-7a1b-7c3d-8e4f-0123456789ab","message":"Also cover empty input edge cases."}"#,
    ];
    type Arguments = SendMessageArguments;

    async fn run(&self, arguments: SendMessageArguments, context: Context<'_>) -> ToolOutput {
        let recipient = arguments.recipient.trim();
        if !is_text(recipient) {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_RECIPIENT);
        }
        let message = arguments.message.trim();
        if !is_text(message) {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_MESSAGE);
        }
        let request = SendMessageRequest { recipient, message };
        answered(self.backend.send_message(context.call_ref, request).await)
    }
}
