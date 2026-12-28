//! The scripted reads: a model that asks once, a board that notes what each
//! call did and holds the ones a case names, and the drive that watches both.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};
use guffbolt::{
    Call, CallEnd, CallOutcome, CallRef, Chunk, Conversation, DriveState, End, Ending, Input,
    Inputs, Listen, Message, Model, Observe, Part, Plain, Request, TextKind, ToolFuture,
    ToolOutput, ToolSpec, Transcript, Window, drive,
};
use serde_json::{Value, json};
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;
use tracing::Span;

use crate::script::Failure;

/// How long a case may take before it is called stuck. A batch that waits on
/// its slow call before it starts the next one never ends on its own.
pub(super) const GUARD: Duration = Duration::from_secs(5);

/// A read-only call tagged `tag`, with the id `id`.
pub(super) fn read(id: &str, tag: &str) -> Call {
    Call {
        id: id.to_owned(),
        name: "file_read".to_owned(),
        arguments: json!({"tag": tag}),
    }
}

/// A call that writes, tagged `tag`.
pub(super) fn write(tag: &str) -> Call {
    Call {
        id: tag.to_owned(),
        name: "file_write".to_owned(),
        arguments: json!({"tag": tag}),
    }
}

/// What a call's arguments tag it.
pub(super) fn tag_of(call: &Call) -> &str {
    call.arguments
        .get("tag")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// What the call tagged `tag` answers: long enough that a byte lost or lent
/// to another call shows.
pub(super) fn answer_of(tag: &str) -> String {
    format!("{tag}:{}", tag.repeat(512))
}

/// A model that asks for one step of calls, ids as written, then answers.
#[derive(Debug)]
pub(super) struct Asks(Mutex<VecDeque<Vec<Call>>>);

impl Model for Asks {
    type Error = Failure;

    fn measure(&self, _request: Request<'_>) -> Result<u64, Failure> {
        Ok(0)
    }

    fn stream<'a>(&'a self, _request: Request<'a>) -> BoxStream<'a, Result<Chunk, Failure>> {
        let answer = || {
            vec![Ok(Chunk::Text {
                kind: TextKind::Answer,
                text: "done".to_owned(),
            })]
        };
        let asked = held(&self.0).pop_front();
        let chunks: Vec<Result<Chunk, Failure>> = asked.map_or_else(answer, |calls| {
            calls.into_iter().map(Chunk::Call).map(Ok).collect()
        });
        stream::iter(chunks)
            .chain(stream::iter([Ok(Chunk::End(End::default()))]))
            .boxed()
    }

    fn inputs(&self) -> Inputs {
        Inputs::TEXT
    }
}

pub(super) fn held<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the calls did, the gate the held ones wait at, and what the observer
/// heard of each.
#[derive(Debug)]
pub(super) struct Board {
    /// `start <tag>` and `end <tag>`, in the order they happened.
    lines: Mutex<Vec<String>>,
    /// Woken at every line, so a case waits for one without polling.
    wrote: Notify,
    running: AtomicUsize,
    pub(super) peak: AtomicUsize,
    /// The tags that wait at `gate` before they answer.
    waits: Vec<&'static str>,
    pub(super) gate: Semaphore,
    /// Each call the observer heard start.
    pub(super) started: Mutex<Vec<String>>,
    /// Each call the observer heard end: its tag, its place in the step and
    /// how it ended.
    pub(super) ended: Mutex<Vec<(String, u64, CallOutcome)>>,
}

impl Board {
    pub(super) fn holding(waits: &[&'static str]) -> Arc<Self> {
        Arc::new(Self {
            lines: Mutex::new(Vec::new()),
            wrote: Notify::new(),
            running: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            waits: waits.to_vec(),
            gate: Semaphore::new(0),
            started: Mutex::new(Vec::new()),
            ended: Mutex::new(Vec::new()),
        })
    }

    fn note(&self, line: String) {
        held(&self.lines).push(line);
        self.wrote.notify_waiters();
    }

    pub(super) fn lines(&self) -> Vec<String> {
        held(&self.lines).clone()
    }

    /// Where `line` sits among the lines, when it was written.
    pub(super) fn at(&self, line: &str) -> Option<usize> {
        held(&self.lines).iter().position(|written| written == line)
    }

    /// Returns once every one of `lines` was written. The cases run on one
    /// thread, so no line is written between the look and the wait.
    pub(super) async fn wrote_all(&self, lines: &[&str]) {
        while !lines.iter().all(|line| self.at(line).is_some()) {
            self.wrote.notified().await;
        }
    }

    /// One call's work: noted, counted, and held at the gate when its tag
    /// waits there.
    async fn work(&self, tag: &str) -> ToolOutput {
        self.note(format!("start {tag}"));
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        if self.waits.contains(&tag) {
            // Closed by no case, so the permit always comes.
            drop(self.gate.acquire().await);
        } else {
            tokio::task::yield_now().await;
        }
        self.running.fetch_sub(1, Ordering::SeqCst);
        self.note(format!("end {tag}"));
        ToolOutput::succeeded(answer_of(tag))
    }
}

impl Listen for Board {}

impl Observe<Failure> for Board {
    type Call = String;

    fn call_started(&self, call: &Call) -> (String, Span) {
        let tag = tag_of(call).to_owned();
        held(&self.started).push(tag.clone());
        (tag, Span::none())
    }

    fn call_ended(&self, kept: String, end: CallEnd<'_>) {
        let outcome = end.outcome();
        held(&self.ended).push((kept, end.at.index, outcome));
    }
}

/// A conversation whose one step is `calls`, each doing its board's work.
pub(super) struct Gated {
    model: Asks,
    transcript: Transcript,
    pub(super) stop: CancellationToken,
    board: Arc<Board>,
}

impl Gated {
    pub(super) fn asking(calls: Vec<Call>, board: &Arc<Board>) -> Self {
        let mut transcript = Transcript::default();
        transcript.push(Message::user("read them"));
        Self {
            model: Asks(Mutex::new(VecDeque::from([calls]))),
            transcript,
            stop: CancellationToken::new(),
            board: Arc::clone(board),
        }
    }

    /// Each tool result kept, in order: the call id it answers and its text.
    pub(super) fn results(&self) -> Vec<(String, String)> {
        let kept = self.transcript.messages().iter();
        kept.filter_map(|message| match message {
            Message::ToolResult { call_id, parts } => {
                let text: String = parts.iter().filter_map(Part::as_text).collect();
                Some((call_id.clone(), text))
            }
            _other => None,
        })
        .collect()
    }
}

impl Conversation for Gated {
    type Failure = Failure;
    type Model = Asks;
    type Observer = Board;

    fn transcript(&mut self) -> &mut Transcript {
        &mut self.transcript
    }
    fn take_input(&mut self) -> impl Future<Output = Vec<Input>> {
        std::future::ready(Vec::new())
    }
    fn model(&self) -> &Asks {
        &self.model
    }
    fn observer(&self) -> &Board {
        &self.board
    }
    fn offered(&self) -> Vec<ToolSpec<'_>> {
        Vec::new()
    }
    fn request<'a>(&'a self, window: &'a Window, tools: &'a [ToolSpec<'a>]) -> Request<'a> {
        Request {
            model: "asks",
            instructions: "test",
            messages: &window.messages,
            tools,
            cache_key: "refill",
            max_output_tokens: None,
            reasoning_effort: None,
            single_attempt: false,
        }
    }
    fn dispatch<'a>(&'a self, call: &'a Call, _call_ref: &'a CallRef) -> ToolFuture<'a> {
        Box::pin(self.board.work(tag_of(call)))
    }
    fn stop(&self) -> &CancellationToken {
        &self.stop
    }
    fn silent(&self, cut: bool) -> Failure {
        Failure::Silent(cut)
    }
}

/// Drives `conversation` to its end while `direct` watches the board and
/// opens the gate or stops the loop. A case that gets stuck fails here.
pub(super) async fn played(
    conversation: &mut Gated,
    direct: impl Future<Output = ()>,
) -> Ending<Failure> {
    let mut state = DriveState::default();
    let mut plain = Plain;
    let driven = drive(conversation, &mut plain, &mut state);
    let both = async { tokio::join!(driven, direct).0 };
    tokio::time::timeout(GUARD, both)
        .await
        .expect("the batch ends without waiting on a call it has no place for")
}
