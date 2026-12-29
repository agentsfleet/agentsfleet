# Build a release assistant with Guffbolt

A release check failed.
Was the export file invalid, or did the test run out of time?
This guide walks through the five steps to build a Rust agent harness that answers that question.

1. [Connect a model](#1-connect-a-model)
2. [Send text and a file](#2-send-text-and-a-file)
3. [Add a tool](#3-add-a-tool)
4. [Run the loop](#4-run-the-loop)
5. [Observe it](#5-observe-it)

<a id="install"></a>

## 1. Connect a model

Use Rust 1.100.1 or later.
Create a binary crate, then add its dependencies.

1. Add the loop and its built-in tools.

   ```bash
   cargo add guffbolt --features tools
   ```

   ```text
         Adding guffbolt v<varies> to dependencies
   ```

2. Add the model side, with one provider.

   ```bash
   cargo add guffbolt-ai --features minimax
   ```

   ```text
         Adding guffbolt-ai v<varies> to dependencies
   ```

3. Add the runtime.

   ```bash
   cargo add tokio --features macros,rt
   ```

   ```text
         Adding tokio v<varies> to dependencies
   ```

4. Add the crates the examples use.

   ```bash
   cargo add bytes serde_json tracing
   ```

   ```text
         Adding bytes v<varies> to dependencies
         Adding serde_json v<varies> to dependencies
         Adding tracing v<varies> to dependencies
   ```

`guffbolt` runs the conversation loop and tools.
The `minimax` feature adds MiniMax to `guffbolt-ai`.
`Models::connect` reads `MINIMAX_API_KEY` from your environment, and `connect_with_key` takes a key directly.

```rust
use guffbolt::{Kind, Model as _};
use guffbolt_ai::{Models, providers};

fn main() -> guffbolt_ai::Result<()> {
    let models = Models::new().with(providers::minimax());
    let model = models.connect_with_key("minimax", "MiniMax-M3.1-Flash", "demo-key")?;
    assert!(model.inputs().contains(Kind::Text));
    assert!(model.inputs().contains(Kind::Image));
    Ok(())
}
```

For a custom conversation, set the level on each request that should use it.
See [reasoning effort in guffbolt-ai](../guffbolt-ai/README.md#reasoning-effort).

## 2. Send text and a file

Every user message and tool result holds a list of `Part` values.
A part is either `Part::Text` or `Part::Media` with a closed `MediaType`, raw bytes, and an optional file name.
When a model's `inputs()` omits a kind, `guffbolt-ai` replaces that part with a single not-sent text line.

Use `guffbolt::tools::files::image::message_image` to inspect picture bytes from disk or uploads.
It detects the image format from magic bytes, resizes oversized photos to 2048 pixels, and checks the 5 MiB limit.

```rust
use bytes::Bytes;
use guffbolt::tools::files::image::message_image;
use guffbolt::{Media, MediaType, Message, Part};

let report = Media::new(MediaType::Pdf, Bytes::from_static(b"%PDF-1.4"))
    .with_name("release-notes.pdf");
let message = Message::user_parts(vec![
    Part::text("Check the attached Portable Document Format (PDF) release notes."),
    Part::media(report),
]);
assert!(matches!(message, Message::User { ref parts } if parts.len() == 2));

let refused = message_image(Bytes::from_static(b"%PDF-1.4"));
assert!(refused.is_err());
```

<a id="quick-start"></a>

## 3. Add a tool

Give the assistant only the tools its task requires.
Implement `Describe` to declare the tool's name, purpose, and JavaScript Object Notation (JSON) input schema.
Implement `Tool` to check arguments and return a `ToolOutput`.

| Situation | Tool response |
| --- | --- |
| The build failed and the log explains why | `ToolOutput::succeeded(log)` |
| A tool captured a picture for the model | `ToolOutput::succeeded("Attached").with_media(media)` |
| The log service refused the lookup | `ToolOutput::failed(ErrorCode::new("access_denied"), "Request build access.")` |
| A person must choose which build to inspect | `ToolOutput::asks("Which build should I check?")` |
| Your app scheduled a future check | `ToolOutput::yield_turn("Waiting for the next build.")` |

> [!IMPORTANT]
> `Tools::hold` hides a tool from the initial list, but a call by name can still reach it.
> Keep permission checks inside the tool itself.

### Use built-in tools

Turn on the `tools` feature, and build the tools with `Tools::builder()` or, for your own machine, `Local::builder()`.
Each built-in tool takes a `tools::Context`, so `Chat` cannot hold one.
[The coding agent in the README](README.md#use-the-built-in-tools) runs them under a `Conversation`.

Supply a backend for each built-in tool group you turn on.
If you name a tool without its backend, the builder returns `BuildError::MissingBackend`.
If a config entry offers a name that two added tools share, the builder returns `BuildError::DuplicateTool`.

| Task | Backend to supply |
| --- | --- |
| Read files | `LocalEnv` for the working directory. Your app enforces isolation. Give commands a `PATH` or `HOME` with `LocalEnv::with_variable`. |
| Run or follow a command | `LocalEnv` and `Sessions` for `run_command` and `manage_process`. Poll `Sessions::has_pending_work` and `Sessions::next_event` for wake-ups. Call `Sessions::close_all` when the run ends, so no background command outlives it. |
| Check another build later | `LocalScheduler` for jobs on disk. Your app calls `due` to collect ready jobs, and `message_arrived` when a message comes, so a timer that waits for a reply is retired. |
| Connect an external tool | `tools::mcp::Server` for the Model Context Protocol (MCP) over standard input and output or Hypertext Transfer Protocol (HTTP). |

`Server::tools` lists what an MCP server offers.
It leaves out tools of one server that would share a name, counts them and names the first few in a warning, and keeps the rest.
Add each tool with `ToolsBuilder::with_tool`, and offer the server's tools with a pattern such as `mcp__docs__*` in `ToolsConfig`.

Give a server's credential to `LocalOutbound::with_bearer` or `with_sign_in`, and the model reads `[masked]` wherever the server repeats it.
Give a header that is no secret to `with_header`.

<a id="ask-a-model"></a>

## 4. Run the loop

Put this program in `src/main.rs`.
The default path runs `read_build_log` locally without an Application Programming Interface (API) key.
Pass `--live` with `MINIMAX_API_KEY` set to send the question and tool results to MiniMax.

```rust
use guffbolt::{
    Chat, Describe, Ending, ErrorCode, Tool, ToolFuture, ToolOutput, ToolSpec, Tools,
};
use guffbolt_ai::{Models, providers};
use serde_json::{Value, json};

#[derive(Debug)]
struct BuildLog {
    parameters: Value,
}

impl Describe for BuildLog {
    fn spec(&self) -> ToolSpec<'_> {
        ToolSpec {
            name: "read_build_log",
            description: "Read the failed export check for this release.",
            parameters: &self.parameters,
        }
    }
}

impl Tool<()> for BuildLog {
    fn call<'a>(&'a self, args: &'a Value, _: ()) -> ToolFuture<'a>
    where
        (): 'a,
    {
        Box::pin(async move {
            if args != &json!({}) {
                return ToolOutput::failed(ErrorCode::new("bad_input"), "Pass an empty object.");
            }
            ToolOutput::succeeded("export: 50,000 rows timed out after 30 seconds")
        })
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let log = BuildLog {
        parameters: json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
    };
    let tools: Tools<dyn Tool<()>> = Tools::new(vec![Box::new(log)]);

    if std::env::args().nth(1).as_deref() != Some("--live") {
        let result = tools.dispatch("read_build_log", &json!({}), ()).await;
        if result.error_code.is_some() {
            return Err(result.text.into());
        }
        assert_eq!(result.text, "export: 50,000 rows timed out after 30 seconds");
        return Ok(());
    }

    let models = Models::new().with(providers::minimax());
    let model = models.connect("minimax", "MiniMax-M3.1-Flash")?;
    let mut chat = Chat::new(model, "Read the build log first. Cite the evidence.")
        .with_tools(tools);

    match chat.prompt("Why did the export check fail?").await {
        Ending::Answered(text) => println!("{text}"),
        Ending::Failed(error) => return Err(error.into()),
        Ending::Waiting(prompt) => println!("{}", prompt.question),
        Ending::Sleeping(task) => println!("{}", task.summary),
        Ending::Stopped => eprintln!("Chat stopped."),
    }
    Ok(())
}
```

<a id="chat-reference"></a>

### Handle every ending

Reuse the same `Chat` for follow-up questions.
Each call to `prompt` adds to the transcript.

| Result of `prompt` | What your application does next |
| --- | --- |
| `Ending::Answered(text)` | Display the answer or send a follow-up. |
| `Ending::Waiting(prompt)` | Display `prompt.question` and pass the reply to the next `prompt` call. |
| `Ending::Sleeping(task)` | Save `task.summary` and start the next turn when the timer fires. |
| `Ending::Stopped` | Start a fresh chat if the caller wants to retry. |
| `Ending::Failed(error)` | Inspect the provider failure before retrying. |

<a id="your-own-conversation"></a>

### Write a custom conversation

Implement `Conversation` when you need built-in tools, custom storage, context compaction, or shared tool state.
[The coding agent in the README](README.md#use-the-built-in-tools) is a complete one.

1. Keep a `Transcript` and deliver new messages through `take_input`.
2. Supply a `Model`, a cancellation token, and an `Observe` implementation (or `Unobserved`).
3. List offered tools in `offered`, build each `Request` in `request`, and route calls in `dispatch`.
4. Start with `DriveState::default()` and run `drive(&mut conversation, &mut Plain, &mut state).await`.
5. Keep the same `state` for the next message, and call `state.begin_turn()` before you run `drive` again.
6. When `state.waiting()` holds a question, pass the reply to `state.resume(&mut transcript, reply)` before you run `drive` again.

`Plain` adds no time limit.
Implement `Extension` to add budgets, goal checks, or checkpoints between steps.

## 5. Observe it

Add `.on_text(|chunk| print!("{chunk}"))` to `Chat` to stream answer text as it arrives.
Clone `chat.stop()` before calling `prompt` to cancel an in-flight turn from another task.

On a custom `Conversation`, implement `Observe` and `Listen` to record every model step, streamed chunk, and tool call.
Every tool call opens in `call_started` and closes once in `call_ended`, even on cancellation.
Keep observer callbacks fast and move slow input and output off the stream task.

```rust
use guffbolt::{Call, CallEnd, CallOutcome, Listen, Observe, TextKind, Unobserved, Usage};
use tracing::Span;

struct Audit;

impl Listen for Audit {
    fn text(&self, _kind: TextKind, _text: &str) {}
    fn usage(&self, _usage: Usage) {}
}

impl Observe<std::io::Error> for Audit {
    type Call = String;

    fn call_started(&self, call: &Call) -> (Self::Call, Span) {
        (call.name.clone(), Span::none())
    }

    fn call_ended(&self, _kept: Self::Call, end: CallEnd<'_>) {
        let _outcome: CallOutcome = end.outcome();
    }
}

let _silent = Unobserved;
let _audit = Audit;
```

<a id="sessions-save-and-resume"></a>

## Save and resume a session

When `drive` returns `Ending::Waiting`, save `transcript.messages()` and `DriveState` in one write.
Load both values together, rebuild history with `Transcript::resumed(messages)`, and call `state.resume(&mut transcript, answer)`.
Pass the restored transcript and state back to `drive`.

A stop or a spent budget can end the run after a call asked a question and before anyone saw it.
`drive` then returns `Ending::Stopped`, and `state.waiting()` still holds the question.

Show it to the person, or call `state.resume` with a note that nobody was asked.
Otherwise the next message you pass to `state.resume` becomes the answer.

Use `Extension::before_model` to save progress and `after_step` to record calls before they run.
Give every external write a stable idempotency key derived from the run identifier and `CallRef`.

## Sub-agents

A child agent is a loop of its own, polled beside the root in the same process.

1. Create the registry with `Agents::new(caps)`, which also returns the `Requests` its children are started through.
2. Give the registry to `ToolsBuilder::with_agents`, and offer `spawn_agent`, `wait_agent` and the others you need.
3. Implement `agents::Raise`. Its `child` builds the `Conversation` one child runs over.
4. Create `Children::new(requests)`, and run the root with `children.beside(&raise, drive(&mut root, &mut Plain, &mut state)).await`.
5. Call `children.end_all(&agents)` once the root ends.

Without `beside`, `spawn_agent` returns an identifier and the child never runs.

To save a run with children, pass the pause that `end_all` returns to `agents.save(&pause, &mut state)`.
`Agents::restored` brings them back from that state.

`agents.pause()` and `agents.quiet()` are for a hook inside the running loop.
Only `beside` answers them, so neither returns if you call it after `beside` has.

A child's turn ends with its answer, even while a command it started still runs.
The root hears that command end when both use the same `Sessions`.
Let only the root call `drain_events`: a child that does takes the root's events too.

For children in separate processes, configure `ToolsBuilder::with_subagents` with a `SubagentBackend`.
Enable the sub-agent tools your workflow uses: `define_subagent`, `invoke_subagent`, `send_message`, and `manage_subagents`.

## Your own provider

Choose a [provider feature](../guffbolt-ai/README.md#connect-a-provider) and register it with `Models`.
For custom servers, choose the layer that matches your endpoint.

| Server | What to implement |
| --- | --- |
| OpenAI-compatible chat completions | Use `Provider::openai_compatible` and add specs with `Provider::with_spec`. |
| Another supported wire | Build a `Route`, then construct `Connected` and set `.with_inputs(...)` or `.with_transport(...)`. |
| A custom protocol | Implement `Model` (`measure`, `stream`, and `inputs`). |

To route traffic through a proxy, build a `reqwest::Client` with your proxy and `reqwest::redirect::Policy::none()`.
Pass that client to `Models::with_client`.
Web tools use a separate `Outbound` backend on `ToolsBuilder`.
