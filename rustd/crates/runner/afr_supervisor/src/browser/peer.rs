//! Typed `DevTools` commands over the guest's byte stream.

use std::fmt;

use af_guest_wire::AgentStream;
use async_tungstenite::WebSocketStream;
use async_tungstenite::tokio::{TokioAdapter, client_async};
use async_tungstenite::tungstenite::Message as Frame;
use chromiumoxide_types::{CallId, Command, Message, MethodCall, Response};
use futures_util::StreamExt as _;
use guffbolt::tools::Refusal;
use serde::Deserialize;

use super::{closed, unavailable};

#[derive(Debug, Deserialize)]
pub(super) struct Event {
    pub(super) method: String,
    #[serde(rename = "sessionId")]
    pub(super) session: Option<String>,
    pub(super) params: serde_json::Value,
}

pub(super) struct Peer {
    socket: WebSocketStream<TokioAdapter<Box<dyn AgentStream>>>,
    next_id: usize,
}

impl fmt::Debug for Peer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Peer").finish_non_exhaustive()
    }
}

impl Peer {
    pub(super) async fn connect(
        stream: Box<dyn AgentStream>,
        path: String,
    ) -> Result<Self, Refusal> {
        if !path.starts_with("/devtools/browser/") {
            return Err(unavailable(
                "The browser announced an invalid DevTools address.",
            ));
        }
        // This URL supplies the WebSocket handshake only. All bytes already
        // have a route to this guest and the runner opens no TCP connection.
        let (socket, _) = client_async(format!("ws://127.0.0.1{path}"), stream)
            .await
            .map_err(|error| {
                tracing::debug!(error = %error, "guest DevTools handshake failed");
                closed()
            })?;
        Ok(Self { socket, next_id: 0 })
    }

    pub(super) async fn send<C: Command>(
        &mut self,
        session: Option<&str>,
        command: C,
    ) -> Result<CallId, Refusal> {
        let id = CallId::new(self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        let call = MethodCall {
            id,
            method: command.identifier(),
            session_id: session.map(str::to_owned),
            params: serde_json::to_value(command).map_err(|error| invalid_message(&error))?,
        };
        let text = serde_json::to_string(&call).map_err(|error| invalid_message(&error))?;
        self.socket.send(Frame::text(text)).await.map_err(|error| {
            tracing::debug!(error = %error, "could not write a DevTools command");
            closed()
        })?;
        Ok(id)
    }

    pub(super) async fn next(&mut self) -> Result<Message<Event>, Refusal> {
        while let Some(frame) = self.socket.next().await {
            match frame.map_err(|error| {
                tracing::debug!(error = %error, "could not read a DevTools reply");
                closed()
            })? {
                Frame::Text(text) => {
                    return serde_json::from_str(&text).map_err(|error| invalid_message(&error));
                }
                Frame::Close(_) => break,
                _other => {}
            }
        }
        Err(closed())
    }
}

pub(super) fn response<C: Command>(message: Response) -> Result<C::Response, Refusal> {
    if let Some(error) = message.error {
        tracing::debug!(code = error.code, "DevTools refused a command");
        return Err(unavailable("The browser could not complete the action."));
    }
    let value = message.result.ok_or_else(closed)?;
    C::response_from_value(value).map_err(|error| invalid_message(&error))
}

pub(super) fn invalid_message(error: &serde_json::Error) -> Refusal {
    tracing::debug!(error_class = ?error.classify(), "invalid DevTools message");
    unavailable("The browser gave an unreadable reply.")
}
