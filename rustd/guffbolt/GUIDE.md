# Build a release assistant with Guffbolt

A release check failed. Was the export file invalid, or did the test run out of time?

Build a Rust program that reads one log line and lets a model explain it. First, run the log reader locally without an API key. Then give the same tool to a chat.

[Install](#install) · [Run locally](#quick-start) · [Ask a model](#ask-a-model) · [Handle replies](#chat-reference) · [Choose tools](#tools) · [Save and resume](#sessions-save-and-resume)

## Install

Use Rust 1.100.1 or later. Cargo needs network access to fetch the dependencies on the first build.

1. Open a terminal outside any Rust workspace and create the project.

   ```bash
   cargo new release-scout
   ```

   ```text
   Creating binary (application) `release-scout` package
   <varies>
   ```

2. Open the new directory. A successful directory change prints nothing.

   ```bash
   cd release-scout
   ```

3. Add these entries under the existing `[dependencies]` heading in `Cargo.toml`.

   ```toml
   guffbolt = { git = "https://github.com/agentsfleet/agentsfleet" }
   guffbolt-ai = { git = "https://github.com/agentsfleet/agentsfleet", features = ["minimax"] }
   serde_json = "1"
   tokio = { version = "1", features = ["macros", "rt"] }
   ```

`guffbolt` runs the conversation and its tools. The `minimax` feature adds the optional provider connection to `guffbolt-ai`. Tokio runs asynchronous calls, and `serde_json` builds the tool's input schema.

## Quick start

Replace `src/main.rs` with this program. The default path calls `read_build_log` directly. Only `--live` connects to a provider.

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
        println!("{}", result.text);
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

Run the local check.

```bash
cargo run --quiet
```

```text
export: 50,000 rows timed out after 30 seconds
```

The reader found the log, so the tool succeeded even though the export failed. The log confirms a timeout. It leaves the cause of the slowdown open.

### How the tool works

| Part | Role in the example |
| --- | --- |
| `Describe::spec` | Tells the model the tool's name, purpose and expected arguments. |
| `Tool::call` | Checks the actual arguments and reads the sample log. The only valid input is an empty JSON object, `{}`. |
| `Tools::dispatch` | Finds the tool by name and calls it. The final `()` supplies no extra state. |
| `Chat::with_tools` | Gives the model access to the same reader you tested locally. |

To test the input check, replace `&json!({})` in `dispatch` with `&json!({"file": "other.log"})`. Run the local check again. The reader rejects the extra field.

```text
Error: "[bad_input] Pass an empty object."
```

Restore `&json!({})` before continuing.

## Ask a model

Set `MINIMAX_API_KEY` in your environment using a key from MiniMax. Keep it out of the source file.

> [!NOTE]
> The live run sends the question and any requested tool results to MiniMax. The provider may charge for the call.

```bash
cargo run --quiet -- --live
```

A typical answer cites both numbers. The wording varies.

```text
The 50,000-row export exceeded the 30-second timeout.
```

Try asking which smaller export last passed. The sample log contains no earlier results, so the assistant should explain what evidence it needs.

### Troubleshooting

| Symptom | What to check |
| --- | --- |
| The program prints the raw log | The default path bypasses the model. Pass `--live` after Cargo's `--` separator. |
| The provider rejects the connection | Check that the process can read `MINIMAX_API_KEY` and that the account can use `MiniMax-M3.1-Flash`. |
| The model receives `[bad_input]` | Compare the actual arguments with the schema. This tool accepts only `{}`. |
| The model guesses a cause | Ask it to quote the log. Add a separate lookup for timing details if the log lacks them. |

## Chat reference

Reuse the same `Chat` for follow-up questions. Each call to `prompt` adds to its transcript. Start a new chat to discard that context.

| Result of `prompt` | What your application does next |
| --- | --- |
| `Ending::Answered(text)` | Display the answer or send a follow-up. |
| `Ending::Waiting(prompt)` | Display `prompt.question`. Pass the person's reply to the next `prompt` call. |
| `Ending::Sleeping(task)` | Save `task.summary`. Start the next turn when the scheduled event arrives. |
| `Ending::Stopped` | Start a fresh chat if the caller wants to try again. |
| `Ending::Failed(error)` | Inspect the provider failure or empty response before retrying. |

### Stream or cancel a reply

Add `.on_text(|part| print!("{part}"))` after `.with_tools(tools)` to display answer text as it arrives. Keep the callback short. Skip the final `println!` in the `Answered` branch to avoid printing the answer twice.

Before calling `prompt`, clone the cancellation token with `let stop = chat.stop().clone();`. Call `stop.cancel()` from another task. Later prompts on that chat also return `Ending::Stopped`.

## Tools

Give the assistant only the tools its job requires. The release scout has no tool to push code or deploy a patch.

When you replace the sample log with a real lookup, check the caller's access inside the tool. Read only the approved build and remove secrets before returning any text.

> [!IMPORTANT]
> `Tools::hold` hides a tool from the initial list. A call by name can still reach it. Keep permission checks inside the tool.

### Return the right result

| Situation | Tool response |
| --- | --- |
| The build failed and the log explains why | `ToolOutput::succeeded(log)` |
| The log service refused the lookup | `ToolOutput::failed(ErrorCode::new("access_denied"), "Request build access.")` |
| A person must choose which build to inspect | `ToolOutput::asks("Which build should I check?")` |
| Your app has scheduled a future check | `ToolOutput::yield_turn("Waiting for the next build.")` |

Schedule the wake-up before yielding. Your application owns the timer.

### Use built-in tools

Enable the `tools` feature on the existing `guffbolt` dependency to use `Tools::builder()`.

```toml
guffbolt = { git = "https://github.com/agentsfleet/agentsfleet", features = ["tools"] }
```

Create an `examples` directory in the project. Save this test of the `ask_user` tool as `examples/ask.rs`.

```rust
use guffbolt::{CallRef, Tools};
use guffbolt::tools::{Context, ToolsConfig};
use serde_json::json;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = ToolsConfig::new(["ask_user"])?;
    let tools = Tools::builder().build(&config)?;
    let call = CallRef { step: 1, index: 0, call_id: "build-choice".into() };
    let context = Context { call_ref: &call, run_id: "release-scout", wake: None };
    let args = json!({"question": "Which build should I check?"});
    let result = tools.dispatch("ask_user", &args, context).await;
    assert_eq!(result.asks.as_deref(), Some("Which build should I check?"));
    Ok(())
}
```

Run the example to check the question. The program exits silently if the assertion passes.

```bash
cargo run --quiet --example ask
```

Built-in tools borrow a `Context` for each call. A [custom conversation](#your-own-conversation) can supply the call reference, run identifier and optional wake signal.

| Task | Backend to supply |
| --- | --- |
| Read files | `LocalEnv` for the working directory. Your app enforces isolation. |
| Run or follow a command | `LocalEnv` and `Sessions` for `run_command` and `manage_process`. A `SessionsEventSource` can wake the loop on a change. |
| Check another build later | `LocalScheduler` for jobs on disk. Your app calls `due` to collect ready jobs. |
| Connect an external tool | `tools::mcp::Server` for the Model Context Protocol (MCP) over standard input and output or HTTP. |

If you name a built-in tool without its required backend, the builder returns `MissingBackend`. A wildcard such as `memory_*` skips tools that lack a backend.

## Your own conversation

Implement [`Conversation`](src/conversation.rs) to control storage, incoming messages or the context tools receive. Use the [working example](tests/public_api/plain/mod.rs) to see a tool that shares state with its caller.

1. Keep a `Transcript` and deliver new messages through `take_input`.
2. Supply a model, a cancellation token and an observer. Choose `Unobserved` to skip event reporting.
3. List tools in `offered`, build the model request in `request` and route calls in `dispatch`.
4. Start a new job with `DriveState::default()`. Run `drive(&mut conversation, &mut Plain, &mut state).await`.

If a commit arrives while the model reads a log, the current call finishes first. The next call can see the new commit. Use `window` to limit what each request sends while retaining the full transcript.

### Events and time limits

Use `Observe` to record the start and end of model and tool calls. Use `Listen` for streaming text, reasoning and usage data that the provider sends. Move slow work outside these callbacks.

`Plain` adds no time limit. Implement `Extension` to set a budget, check a goal or save progress between steps.

<a id="sessions-save-and-resume"></a>

## Save and resume a session

A tool asks which build to check, and the service restarts before anyone replies. Save the messages and the matching `DriveState` together so the reply reaches the right call.

1. When `drive` returns `Ending::Waiting`, save `transcript.messages()` and `state` in one write.
2. Load both values from that same write. Restore the history with `Transcript::resumed(messages)`.
3. Call `state.resume(&mut transcript, answer)`. If it returns `None`, no question was pending.
4. Give the conversation the restored transcript and call `drive` with the restored state.

Calling `drive` before supplying the answer returns the same question. For a chat that stays in memory, the next `Chat::prompt` handles the reply.

### Avoid duplicate writes

Suppose the assistant opens an issue just before a restart. Retrying the same call could create a second issue.

Use `Extension::before_model` to save progress and `after_step` to record requested calls before they run. Give each write a stable key, such as the job identifier and saved `CallRef`. The receiving service must recognize a repeated key and return the original result.

## Sub-agents

One child agent can inspect the export code while another checks earlier builds. Implement `agents::Raise` to start children. The parent can send messages, wait for a reply or stop a child.

Before saving a run with children, ask the root to pause them with `agents.pause().await`. A busy child, an existing pause or a finished run can return `None`.

Only the root should wait for children with `agents.quiet().await`. Let the caller cancel that wait if a child never finishes.

Call `agents.save(&pause, &mut state)` with the root's state and check for `true` before saving. The [resume test](tests/public_api/resume.rs) shows how `Agents::restored` restores the children and their messages.

For children in separate processes, use `ToolsBuilder::with_subagents` with a `SubagentBackend`. Enable `define_subagent`, `invoke_subagent`, `send_message` and `manage_subagents` as required.

## Media input

The `input` module accepts text, images, audio, video and documents. Supply a `MediaReader` to convert unsupported media to text. `Model::accepts_images` tells the loop whether a model accepts images from tools.

## Your own provider

Choose a [provider feature](../guffbolt-ai/README.md#connect-a-provider) and register the provider with `Models`. For other endpoints, choose the integration that fits your server.

| Server | What to implement |
| --- | --- |
| OpenAI-compatible chat completions | Use `Provider::openai_compatible` and add the model identifier and limits with `Provider::with_spec`. |
| Another supported API | Set the endpoint with `Route` and supply the key and transport through `Connected`. |
| A custom protocol | Implement `Model` to send requests and decode replies. |

`Model::stream` takes a `Request` and returns a stream of `Chunk` values. End a successful stream with `Chunk::End` and preserve the provider data required for follow-ups. Implement `measure` to report the request's input token count.

### Through a proxy

Build a `reqwest::Client` with your proxy and `reqwest::redirect::Policy::none()`. Pass it to `Models::with_client` to share the connection pool across providers. Web tools use a separate `Outbound` backend on `ToolsBuilder`.
