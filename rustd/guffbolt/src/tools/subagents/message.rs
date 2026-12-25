//! `send_message`: send an asynchronous message to a parent, child, or peer subagent lane.

use schemars::JsonSchema;
use serde::Deserialize;

use super::{SendMessageRequest, SubagentBackend, answered, is_text};
use crate::tool::ToolOutput;
use crate::tools::{Context, Handler, code};

const DETAIL_RECIPIENT: &str =
    "recipient must be a conversation_id from a prior tool result or message, with no NUL";
const DETAIL_MESSAGE: &str = "message must be text with no NUL";

/// Arguments accepted by `send_message`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendMessageArguments {
    /// Exact `conversation_id` of the parent, child, or peer lane to message.
    pub recipient: String,
    /// Message content delivered to the recipient's inbox.
    pub message: String,
}

backed! {
    /// Sends an asynchronous message to a parent, child, or peer subagent lane.
    SendMessage over SubagentBackend
}

impl Handler for SendMessage<'_> {
    const NAME: &'static str = "send_message";
    const DESCRIPTION: &'static str = "Send a message to another lane in this conversation tree \
        (parent, child, or peer), waking it automatically if idle. Not a channel to the human user.";
    const GUIDANCE: &'static str = "Pass only a real recipient conversation_id observed in a \
        prior invoke_subagent result, manage_subagents(action: \"list\") result, or incoming \
        subagent message; never guess or fabricate a conversation_id.";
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
