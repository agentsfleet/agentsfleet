//! The embedder's half of a loop: what only it knows.

use std::future::ready;

use tokio_util::sync::CancellationToken;

use crate::drive::Input;
use crate::observe::Observe;
use crate::tool::ToolFuture;
use crate::transcript::{CallRef, Transcript};
use crate::window::{Fitted, Window};
use guffbolt_ai::Call;
use guffbolt_ai::ToolSpec;
use guffbolt_ai::{Model, Request};

/// One loop's conversation, as the embedder keeps it: where its input comes
/// from, how it fits the model's window, what each call is lent, and what it
/// hides.
///
/// [`crate::drive`] calls these in a fixed order and decides nothing about
/// their content. It makes the model call itself, reads the step, runs its
/// calls and keeps the [`Transcript`]; the embedder holds the transcript and
/// hears the work through its [`Observe`]r. A failure is the embedder's own
/// type, so the loop links no model client, no tool and no secret store. An
/// embedder writes each async method as an `async fn`; its future must be
/// `Send`.
pub trait Conversation: Send + Sync {
    /// Why a model call, or fitting the window, failed.
    type Failure: Send;
    /// The model the loop calls.
    type Model: Model<Error = Self::Failure> + ?Sized;
    /// What hears the loop's work while it happens.
    type Observer: Observe<Self::Failure> + ?Sized;

    /// The conversation the loop keeps.
    fn transcript(&mut self) -> &mut Transcript;

    /// The input that arrived since the last call, each piece as the model
    /// may read it and marked with where it came from, when the embedder
    /// names that; the loop joins it onto the transcript and keeps the newest
    /// mark. Input taken after an answer follows that answer, which the loop
    /// has remembered first.
    fn take_input(&mut self) -> impl Future<Output = Vec<Input>> + Send;

    /// The final check after a step answered without tool calls, before the
    /// loop ends. Embedders that skip unnotified intermediate polls still run
    /// one authoritative check here so no message is missed.
    fn take_final_input(&mut self) -> impl Future<Output = Vec<Input>> + Send {
        self.take_input()
    }

    /// What the next model call sends of the transcript, asked once the input
    /// is taken: the whole transcript, or a copy fitted to the model's
    /// window, compacted when the transcript no longer fits. The default
    /// sends the whole transcript.
    fn window(&mut self) -> impl Future<Output = Fitted<Self::Failure>> + Send {
        ready(Fitted::Ready(Window::whole(self.transcript().messages())))
    }

    /// Whether a call that ended in `failure` is made once more, over a window
    /// [`Self::window`] fits anew: yes when the provider refused the last one
    /// as longer than its model reads and this conversation can be shortened.
    /// Asked at most once for each call. The default ends the loop.
    fn refit(&mut self, _failure: &Self::Failure) -> bool {
        false
    }

    /// The model the next call goes to.
    fn model(&self) -> &Self::Model;

    /// What hears each model call, each tool call and the loop's end.
    fn observer(&self) -> &Self::Observer;

    /// The tools the model is offered on the next call, in order.
    fn offered(&self) -> Vec<ToolSpec<'_>>;

    /// The next call's request, sending `window` and offering `tools`.
    /// The loop passes it to [`Self::instructions`] before streaming.
    fn request<'a>(&'a self, window: &'a Window, tools: &'a [ToolSpec<'a>]) -> Request<'a>;

    /// Instructions for this exact request, after the loop has narrowed its tools.
    /// Embedders that fit by token count measure the request with these instructions.
    fn instructions<'a>(&'a self, request: &Request<'a>) -> std::borrow::Cow<'a, str> {
        std::borrow::Cow::Borrowed(request.instructions)
    }

    /// Runs `call`, which sits at `call_ref`, with whatever this loop lends
    /// it; a tool whose backend acts outside the process is lent `call_ref`
    /// too, so the backend can tell a retry from a new call. A name the loop
    /// holds no tool for answers [`crate::ToolOutput::not_offered`] through
    /// [`crate::Tools::dispatch`].
    fn dispatch<'a>(&'a self, call: &'a Call, call_ref: &'a CallRef) -> ToolFuture<'a>;

    /// Hides from the transcript what must never reach a model again, such
    /// as a secret the model wrote, before a step's text and calls enter it.
    /// The calls already ran with the arguments as the model wrote them.
    fn scrub(&self, _text: &mut String, _calls: &mut [Call]) {}

    /// Cancelled when the loop is to stop. The loop races each model call and
    /// each tool call against it, and ends a call it cuts short
    /// [`crate::CallOutcome::Interrupted`].
    fn stop(&self) -> &CancellationToken;

    /// The failure a blank first step is: a model that answered nothing,
    /// `cut` when its step stopped at the output limit.
    fn silent(&self, cut: bool) -> Self::Failure;

    /// After each call that answered, before the next one runs.
    fn called(&mut self) -> impl Future<Output = ()> + Send {
        async {}
    }

    /// True when non-daemon background processes or pending runtime events
    /// should park the loop in zero-token `EventWait` instead of ending when a
    /// step has no tool calls. Only the root is asked: a child that parked would
    /// read no message its parent sends it, and would hold back a question the
    /// root has for the person.
    fn has_active_background_work(&self) -> bool {
        false
    }

    /// Waits cancel-safely for the next [`crate::RuntimeEvent`] during a
    /// zero-token `EventWait` pause. Returning `None` ends the wait so the
    /// loop can finish cleanly.
    fn next_runtime_event(&mut self) -> impl Future<Output = Option<crate::RuntimeEvent>> + Send {
        ready(None)
    }
}
