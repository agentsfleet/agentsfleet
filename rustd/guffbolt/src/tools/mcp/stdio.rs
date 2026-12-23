//! An MCP server's standard input and output, through the run's
//! environment: one JSON-RPC message per line each way.

use std::sync::Arc;

use bytes::Bytes;
use rmcp::RoleClient;
use rmcp::service::{RxJsonRpcMessage, TxJsonRpcMessage};
use rmcp::transport::Transport;

use crate::tools::env::{Env, EnvError, EnvErrorKind, Process, ProcessEvent, Stream};

/// What ends one message.
const NEWLINE: u8 = b'\n';
/// Output of a server this run read too slowly to keep whole.
const EVENT_OUTPUT_LOST: &str = "mcp_server_output_lost";
/// What the model reads when a message to the server would not serialize.
const UNWRITABLE: &str = "a message to the MCP server would not serialize";

/// A server process the environment runs, spoken to over its pipes.
#[derive(Debug)]
pub(super) struct EnvStdio {
    env: Arc<dyn Env>,
    process: Process,
    /// What the server wrote that is not yet a whole line.
    pending: Vec<u8>,
    /// How much of `pending` was searched for a line's end already.
    searched: usize,
}

impl EnvStdio {
    pub(super) fn new(env: Arc<dyn Env>, process: Process) -> Self {
        Self {
            env,
            process,
            pending: Vec::new(),
            searched: 0,
        }
    }

    /// The next whole line the server wrote, if one is waiting.
    fn line(&mut self) -> Option<Vec<u8>> {
        let fresh = self.pending.get(self.searched..).unwrap_or_default();
        let Some(end) = fresh.iter().position(|byte| *byte == NEWLINE) else {
            self.searched = self.pending.len();
            return None;
        };
        let end = self.searched + end;
        self.searched = 0;
        let mut line: Vec<u8> = self.pending.drain(..=end).collect();
        line.pop();
        Some(line)
    }
}

/// The environment's failure for a message that would not serialize, caused
/// by `failure`.
fn unwritable(failure: serde_json::Error) -> EnvError {
    EnvError::new(EnvErrorKind::Unavailable, UNWRITABLE).caused_by(failure)
}

impl Transport<RoleClient> for EnvStdio {
    type Error = EnvError;

    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        let env = Arc::clone(&self.env);
        let id = self.process.id;
        let line = serde_json::to_vec(&item).map(|mut line| {
            line.push(NEWLINE);
            Bytes::from(line)
        });
        async move { env.write(id, line.map_err(unwritable)?).await }
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleClient>> {
        loop {
            while let Some(line) = self.line() {
                // A line that is not a message, such as a server's own log
                // line, is passed over.
                if let Ok(message) = serde_json::from_slice(&line) {
                    return Some(message);
                }
            }
            match self.process.events.recv().await? {
                ProcessEvent::Output {
                    stream: Stream::Stdout | Stream::Terminal,
                    data,
                } => self.pending.extend_from_slice(&data),
                ProcessEvent::Output {
                    stream: Stream::Stderr,
                    ..
                } => {}
                // The line cut here is no longer a message, so the call it
                // answered waits out its timeout.
                ProcessEvent::Omitted { bytes } => {
                    let (event, session_id) = (EVENT_OUTPUT_LOST, self.process.id.get());
                    tracing::warn!(event, session_id, bytes);
                }
                ProcessEvent::Ended { .. } => return None,
            }
        }
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        self.env.kill(self.process.id).await
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use super::*;
    use crate::tools::env::{LocalEnv, ProcessId, pipe};

    #[test]
    fn a_message_that_will_not_serialize_is_unavailable_with_its_cause() {
        let failure = serde_json::from_str::<serde_json::Value>("{").err();

        let refused = failure.map(unwritable);

        assert_eq!(
            refused
                .as_ref()
                .map(|refused| (refused.kind(), refused.message())),
            Some((EnvErrorKind::Unavailable, UNWRITABLE))
        );
        assert!(refused.as_ref().is_some_and(|refused| {
            refused
                .source()
                .is_some_and(<dyn std::error::Error>::is::<serde_json::Error>)
        }));
    }

    #[tokio::test]
    async fn a_message_split_across_reads_is_one_line_and_its_bytes_are_searched_once()
    -> std::io::Result<()> {
        let (_feed, events) = pipe();
        let process = Process {
            id: ProcessId::new(1),
            events: Box::new(events),
        };
        let mut stdio = EnvStdio::new(Arc::new(LocalEnv::new(".")?), process);

        for (chunk, searched, line) in [
            (&b"{\"id\""[..], 5, None),
            (b":1", 7, None),
            (b"}\n{", 0, Some(&b"{\"id\":1}"[..])),
            (b"}", 2, None),
        ] {
            stdio.pending.extend_from_slice(chunk);
            assert_eq!(stdio.line().as_deref(), line);
            assert_eq!(stdio.searched, searched);
        }
        Ok(())
    }
}
