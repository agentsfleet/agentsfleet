# guffbolt guide

The release build passed every check except one. The summary says “export failed.” Was the file wrong, or did the test run out of time?

Build a small Rust program that can answer from the log. First you’ll call the tool yourself. Then you can give a model the same tool.

## Install

Use Rust 1.100.1 or later. Open a terminal outside any existing Rust workspace. Create a crate for the command-line program.

```sh
cargo new release-scout
cd release-scout
```

Add these lines under the existing `[dependencies]` heading in `Cargo.toml`.
Cargo fetches both Guffbolt crates from GitHub. The example uses Tokio to run asynchronous code.

```toml
guffbolt = { git = "https://github.com/agentsfleet/agentsfleet" }
guffbolt-ai = { git = "https://github.com/agentsfleet/agentsfleet", features = ["minimax"] }
serde_json = "1"
tokio = { version = "1", features = ["macros", "rt"] }
```

## Quick start

Replace `src/main.rs` with the program below. The tool can read one sample log. It has no way to push code or deploy a release.

`Describe` tells the model what the tool accepts. `Tool::call` checks the arguments and returns the evidence.
The tool accepts only `{}`, an empty object.

Look for `dispatch` in `main`. That line lets you try the tool before connecting a model.

```rust
use guffbolt::{Chat, Describe, Ending, ErrorCode, Tool, ToolFuture, ToolOutput, ToolSpec, Tools};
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
        parameters: json!({"type": "object", "properties": {}, "additionalProperties": false}),
    };
    let tools: Tools<dyn Tool<()>> = Tools::new(vec![Box::new(log)]);

    // Try the tool directly unless the caller asked for a model.
    if std::env::args().nth(1).as_deref() != Some("--live") {
        let result = tools.dispatch("read_build_log", &json!({}), ()).await;
        println!("{}", result.text);
        return Ok(());
    }

    // The model gets the same tool you just tested.
    let models = Models::new().with(providers::minimax());
    let model = models.connect("minimax", "MiniMax-M3.1-Flash")?;
    let mut chat = Chat::new(model, "Read the build log first. Cite the evidence.")
        .with_tools(tools);
    match chat.prompt("Why did the export check fail?").await {
        Ending::Answered(text) => println!("{text}"),
        Ending::Failed(error) => return Err(error.into()),
        Ending::Waiting(waiting) => println!("{}", waiting.question),
        Ending::Sleeping(sleeping) => println!("{}", sleeping.summary),
        Ending::Stopped => eprintln!("The caller stopped the check."),
    }
    Ok(())
}
```

Run `cargo run`. Once Cargo has the dependencies, this path works offline. You should see this line.

```text
export: 50,000 rows timed out after 30 seconds
```

That line proves the tool works. It tells you when the test stopped. It leaves the cause of the slowdown open.

## Ask a model

Set `MINIMAX_API_KEY` in your environment. Run `cargo run -- --live` to send the prompt and any requested tool result to MiniMax.
Your provider may charge for this run.

A useful answer cites the row count and the time limit.
Try changing the question to “Which smaller export last passed?”
The log doesn’t say, so a good answer should point out the missing evidence.

For a real build, replace the sample line in `BuildLog::call` with a lookup in your build service.
Check the caller’s access first. Return only the lines the model needs and remove any secrets.

## Chat reference

Reuse the same `Chat` for the next question. Each `prompt` can use earlier messages and tool results.
For example, call `chat.prompt("What would you measure next?").await` after the first answer.

| When you receive | What your app can do |
| --- | --- |
| `Ending::Answered(text)` | Show the complete answer. |
| `Ending::Waiting(waiting)` | Show `waiting.question`. Pass the person’s reply to the next `prompt`. |
| `Ending::Sleeping(sleeping)` | Save the summary. Arrange for the app to run again when the expected event arrives. |
| `Ending::Stopped` | Start a new chat if the person wants to try again. |
| `Ending::Failed(error)` | Show the error. Check the provider and the request before retrying. |

To stream the answer, add `.on_text(|text| print!("{text}"))` when you build the chat.
The callback runs during the model call. Keep it short and avoid printing the final answer twice.

To cancel a prompt, clone `chat.stop()` before you start it. Call `cancel()` on the clone from another task.
A cancelled chat stays stopped.

## Tools

Use `Chat::with_tools` for tools like the log reader. The `()` in `Tool<()>` means Guffbolt passes no extra state to the call.
The tool can hold its own client and the approved build ID.

- Return `ToolOutput::succeeded` with the result, even when the result describes a failed build.
- Return `ToolOutput::failed` when the tool itself fails. Give the model a short reason it can act on.
- Use `ToolOutput::asks` for a question that needs a person’s answer.
- Arrange a future wake-up before returning `ToolOutput::yield_turn`. Your app owns the timer.

### Choose what the agent can do

A release scout can explain a failed check without permission to push.
Leave the push tool out of its tool set. Check permissions inside each tool that can change something.

`Tools::hold` hides a tool from the first list the model sees. A call by name can still reach it.
Use this feature for tool search and keep access checks in your application.

### Use built-in tools

Enable the `tools` feature on `guffbolt`. List the tools you want in `ToolsConfig` and supply their backends to `ToolsBuilder`.

| Task | What your app supplies |
| --- | --- |
| Work with files or commands | A `LocalEnv` with a working directory. Your app sets the limits on what commands may do. |
| Follow a long command | `Sessions` for `run_command` and `manage_process`. A `SessionsEventSource` can wake the loop when a process reports a change. |
| Check a build later | A `LocalScheduler` to store jobs on disk. Call `due` to collect jobs when their time arrives. |
| Connect an external tool | A `tools::mcp::Server` for the Model Context Protocol (MCP). Connect over standard input and output or HTTP. |

## Your own conversation

Suppose a new commit arrives while the agent reads the old log. Your app can deliver that news before the loop finishes.
Implement [`Conversation`](src/conversation.rs) when you need this control or want to use your own storage.

1. Keep a `Transcript` of the messages. Return new messages from `take_input`.
2. Supply the model, a cancellation token and an observer. Use `Unobserved` if you need no reports.
3. Name the available tools in `offered`. Build the model request in `request` and handle calls in `dispatch`.
4. Call `drive(&mut conversation, &mut Plain, &mut state).await` with a fresh `DriveState::default()` for a new job.

The current model call finishes first. The next call can read the new commit.

If the history grows too large, use `window` to select what fits in one request. Keep the full transcript for later.

Start with `Plain`. Implement `Extension` when you need a time limit, a goal check or a place to save progress.
The [public API tests](tests/public_api/plain/mod.rs) show a working conversation and a tool that shares state.

## Events

Use `Observe` to record when model calls and tool calls start and finish.
Use `Listen` to follow the stream, including any reasoning and usage data the provider sends.
Move slow work out of these callbacks so the next piece of text can reach the reader.

## Sessions: save and resume

An agent asks, “Should I retry the export?” You want the answer to reach that question even if the app restarts overnight.

1. When `drive` returns `Ending::Waiting`, save `Transcript::messages()` and the matching `DriveState` together.
2. Restore the messages with `Transcript::resumed(messages)`. Reload the state from the same save.
3. Call `state.resume(&mut transcript, answer)`. A return value of `None` means there was no pending question.
4. Give the conversation the restored transcript. Call `drive` again with that state.

If you call `drive` before supplying the answer, the loop returns the same question.
With `Chat`, the next `prompt` handles this step for you.

### Durable tasks

Imagine the agent opened an issue just before your service restarted. A retry should find the same issue.

Use `Extension::before_model` to save progress and `after_step` to record the calls the model requested.
Give each write a stable key for the operation, such as the job ID and the saved call reference.
Have the receiving service recognize that key and return the earlier result on a retry.

## Sub-agents and media

One agent can inspect the export code while another checks earlier builds.
Supply `agents::Raise` to create child runs. The parent can send a message, wait for a reply or stop a child.

What if your app needs to restart while a child is still reading the log?
From the root agent, call `agents.pause().await`. It returns `None` if a child is working or waiting to start.

Only the root should wait for the children with `agents.quiet().await`.
Give the caller a way to cancel that wait in case a child never finishes.

Once you have a pause token, call `agents.save(&pause, &mut state)` with the root’s `DriveState`.
Check that it returned `true` before saving the checkpoint. The [resume test](tests/public_api/resume.rs) shows how to restore the children and their messages.

For agents that run in a separate process, supply a `SubagentBackend` through `ToolsBuilder::with_subagents`.
The model can use `define_subagent`, `invoke_subagent`, `send_message` and `manage_subagents` when you enable those tools.

The `input` module accepts text, images, audio, video and documents.
Use a `MediaReader` to turn unsupported media into text. `Model::accepts_images` tells the loop whether to pass images from tools directly.

## Your own provider

Use [`guffbolt-ai`](../guffbolt-ai/README.md) for a supported provider.
For a server with a chat completions endpoint, start with `Provider::openai_compatible`.
Give each model an ID and limits with `Provider::with_spec`.

For another supported API, use `Route` for the endpoint and `Connected` for the key and transport.
Implement `Model` if your app sends requests and decodes responses itself.

`stream` takes a `Request` and returns a stream of `Chunk` values. Finish a successful stream with `Chunk::End`.
Keep any provider data needed to continue the conversation.

Use `measure` to report how much of the model’s input limit a request uses.

## Through a proxy

Build a `reqwest::Client` with your proxy and `reqwest::redirect::Policy::none()`.
Pass it to `Models::with_client` to share the connection pool across providers.
For web tools, set the `Outbound` backend on `ToolsBuilder`.
