//! The scripted model the loop's suites drive: turns played in order through
//! a lock-free cursor, every request sent back over a channel.

#![expect(
    clippy::expect_used,
    reason = "test fixture: a fixture that cannot be built is a broken test"
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};

use af_providers::{Connect, Provider};
use af_wire::policy::ExecutionPolicy;
use af_wire::run::RunPayload;
use futures_util::StreamExt as _;
use futures_util::stream::BoxStream;
use guffbolt::{
    Call, Chunk, End, Inputs, Message, Model, ReasoningEffort, Request, TextKind, Usage,
};

use super::RECEIVER_HELD;

/// What one request the provider was sent carried.
#[derive(Debug, Clone)]
pub(crate) struct Sent {
    pub(crate) tools: Vec<String>,
    pub(crate) instructions: String,
    pub(crate) messages: Vec<Message>,
    /// The key the provider's prompt cache was asked to file the request
    /// under.
    pub(crate) cache_key: String,
    /// Whether it asked to be sent once, whatever refuses it.
    pub(crate) single_attempt: bool,
    /// The most it let the model write.
    pub(crate) max_output_tokens: Option<u32>,
    pub(crate) reasoning_effort: Option<ReasoningEffort>,
}

/// One scripted turn: the chunks it streams, then the failure it ends on.
#[derive(Debug)]
struct Turn {
    chunks: Vec<Chunk>,
    failure: Option<fn() -> af_providers::Error>,
}

impl Turn {
    fn replay(&self) -> Vec<af_providers::Result<Chunk>> {
        let chunks = self.chunks.iter().cloned().map(Ok);
        chunks
            .chain(self.failure.map(|failure| Err(failure())))
            .collect()
    }
}

/// The turns a script plays, in order, read lock-free through a cursor.
#[derive(Debug)]
struct Turns {
    turns: Vec<Turn>,
    next: AtomicUsize,
}

/// A scripted model the test drives and reads back. The loop gets a
/// [`Replay`]; the requests it sends come back over a channel.
///
/// Both halves sit behind a lock so a test may hold `&Script` across an
/// `.await` and its future stays `Send`.
#[derive(Debug)]
pub(crate) struct Script {
    replay: Replay,
    received: Mutex<mpsc::Receiver<Sent>>,
    seen: Mutex<Vec<Sent>>,
}

impl Script {
    /// A model whose turns are `turns`, in order.
    pub(crate) fn new(turns: impl IntoIterator<Item = Vec<Chunk>>) -> Self {
        let turns = turns.into_iter().map(|chunks| Turn {
            chunks,
            failure: None,
        });
        Self::playing(turns.collect())
    }

    /// A model whose one turn streams `chunks`, then fails with `failure()`.
    pub(crate) fn failing(chunks: Vec<Chunk>, failure: fn() -> af_providers::Error) -> Self {
        Self::playing(vec![Turn {
            chunks,
            failure: Some(failure),
        }])
    }

    /// The same model, its turn at `index` refused instead of answered.
    pub(crate) fn refusing(mut self, index: usize, failure: fn() -> af_providers::Error) -> Self {
        let turns = Arc::get_mut(&mut self.replay.turns).expect("no provider holds the turns yet");
        let turn = turns.turns.get_mut(index).expect("a scripted turn");
        turn.failure = Some(failure);
        self
    }

    /// The same model, reading text alone.
    pub(crate) fn text_only(mut self) -> Self {
        self.replay.inputs = Inputs::TEXT;
        self
    }

    /// The same model, silent for `delay` before each turn.
    pub(crate) fn slowed(mut self, delay: std::time::Duration) -> Self {
        self.replay.delay = Some(delay);
        self
    }

    /// The same model, declaring custom `inputs`.
    pub(crate) fn with_inputs(mut self, inputs: Inputs) -> Self {
        self.replay.inputs = inputs;
        self
    }

    fn playing(turns: Vec<Turn>) -> Self {
        let (sent, received) = mpsc::channel();
        let turns = Arc::new(Turns {
            turns,
            next: AtomicUsize::new(0),
        });
        Self {
            replay: Replay {
                turns,
                sent,
                inputs: Inputs::TEXT_AND_IMAGE,
                delay: None,
            },
            received: Mutex::new(received),
            seen: Mutex::default(),
        }
    }

    /// The provider the loop drives; every one plays the same turns.
    pub(crate) fn replay(&self) -> Replay {
        self.replay.clone()
    }

    /// Every request sent so far.
    pub(crate) fn sent(&self) -> Vec<Sent> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let received = self.received.lock().unwrap_or_else(PoisonError::into_inner);
        seen.extend(received.try_iter());
        seen.clone()
    }
}

/// The provider side of a [`Script`].
#[derive(Debug, Clone)]
pub(crate) struct Replay {
    turns: Arc<Turns>,
    sent: mpsc::Sender<Sent>,
    /// The input kinds the scripted model reads.
    inputs: Inputs,
    /// How long it stays silent before each turn.
    delay: Option<std::time::Duration>,
}

impl Connect for Replay {
    fn admit(&self, _policy: &ExecutionPolicy<'_>) -> af_providers::Result<()> {
        Ok(())
    }

    fn connect(&self, _run: &RunPayload<'_>) -> af_providers::Result<Box<Provider>> {
        Ok(Box::new(self.clone()))
    }
}

/// A model no run can reach: admitted, then refused at connect with `404`.
#[derive(Debug)]
pub(crate) struct Unreachable;

/// The status [`Unreachable`] refuses with.
pub(crate) const UNREACHABLE_STATUS: u16 = 404;

impl Connect for Unreachable {
    fn admit(&self, _policy: &ExecutionPolicy<'_>) -> af_providers::Result<()> {
        Ok(())
    }

    fn connect(&self, _run: &RunPayload<'_>) -> af_providers::Result<Box<Provider>> {
        Err(af_providers::Error::refused(UNREACHABLE_STATUS))
    }
}

impl Model for Replay {
    type Error = af_providers::Error;

    fn measure(&self, request: Request<'_>) -> af_providers::Result<u64> {
        af_providers::testing::measure(request)
    }

    fn stream<'a>(&'a self, request: Request<'a>) -> BoxStream<'a, af_providers::Result<Chunk>> {
        let sent = Sent {
            tools: request
                .tools
                .iter()
                .map(|spec| spec.name.to_owned())
                .collect(),
            instructions: request.instructions.to_owned(),
            messages: request.messages.to_vec(),
            cache_key: request.cache_key.to_owned(),
            single_attempt: request.single_attempt,
            max_output_tokens: request.max_output_tokens,
            reasoning_effort: request.reasoning_effort,
        };
        self.sent.send(sent).expect(RECEIVER_HELD);
        let index = self.turns.next.fetch_add(1, Ordering::Relaxed);
        let turn = self.turns.turns.get(index).map(Turn::replay);
        let answer = futures_util::stream::iter(turn.unwrap_or_default());
        match self.delay {
            None => answer.boxed(),
            Some(delay) => futures_util::stream::once(async move {
                tokio::time::sleep(delay).await;
                answer
            })
            .flatten()
            .boxed(),
        }
    }

    fn inputs(&self) -> Inputs {
        self.inputs
    }
}

/// A call to `name` with `arguments`, under provider id `id`.
pub(crate) fn call(id: &str, name: &str, arguments: serde_json::Value) -> Chunk {
    Chunk::Call(Call {
        id: id.to_owned(),
        name: name.to_owned(),
        arguments,
    })
}

/// Answer text.
pub(crate) fn say(text: &str) -> Chunk {
    Chunk::Text {
        kind: TextKind::Answer,
        text: text.to_owned(),
    }
}

/// What a turn spent.
pub(crate) fn spent(input: u64, cached_input: u64, output: u64) -> Chunk {
    Chunk::Usage(Usage {
        input,
        cached_input,
        output,
        ..Usage::default()
    })
}

/// What a turn spent, besides `written` prompt tokens it wrote to the
/// provider's cache for five minutes.
pub(crate) fn spent_caching(input: u64, cached_input: u64, written: u64, output: u64) -> Chunk {
    Chunk::Usage(Usage {
        input,
        cached_input,
        cache_write_5m: written,
        output,
        ..Usage::default()
    })
}

/// How a turn ended: `cut` when it stopped at its output limit.
pub(crate) fn ended(cut: bool) -> Chunk {
    Chunk::End(End {
        cut,
        ..End::default()
    })
}
