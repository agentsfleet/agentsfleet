# guffbolt guide

`guffbolt` runs the conversation. You choose the model, the instructions, and the tools it can call. Use `guffbolt-ai` to connect a provider, or implement `Model` to use your own.

## Install

Add both crates to a Rust project. This example uses the MiniMax provider and Tokio to run the async code.

```toml
[dependencies]
guffbolt = { git = "https://github.com/agentsfleet/agentsfleet" }
guffbolt-ai = { git = "https://github.com/agentsfleet/agentsfleet", features = ["minimax"] }
tokio = { version = "1", features = ["macros", "rt"] }
```

## Quick start

Set `MINIMAX_API_KEY` in the environment before running this example. `on_text` receives each piece of answer text as the provider sends it. The callback runs during `prompt`, so keep it short.

```rust,no_run
use std::io::{self, Write as _};

use guffbolt::{Chat, Ending};
use guffbolt_ai::{Models, providers};

#[tokio::main(flavor = "current_thread")]
async fn main() -> guffbolt_ai::Result<()> {
    let models = Models::new().with(providers::minimax());
    let model = models.connect("minimax", "MiniMax-M3.1-Flash")?;
    let mut chat = Chat::new(model, "Answer in one sentence.").on_text(|text| {
        print!("{text}");
        let _ = io::stdout().flush();
    });

    match chat.prompt("Which crate parses TOML in Rust?").await {
        Ending::Answered(_) => println!(),
        Ending::Failed(error) => eprintln!("{error}"),
        Ending::Waiting(waiting) => println!("{}", waiting.question),
        Ending::Stopped | Ending::Sleeping(_) => {}
    }
    Ok(())
}
```

## Chat reference

A second prompt uses the messages and tool results from earlier prompts. `Ending::Answered` contains the complete answer to the latest prompt. Use that value if you only need the finished answer.

Add tools with `Chat::with_tools`. To cancel a prompt, clone the token from `Chat::stop()` and cancel it. A cancelled chat stays stopped.

If a tool returns `ToolOutput::asks`, the prompt ends with `Ending::Waiting`. Pass the person's answer to the next `prompt` to continue. A tool can also return `ToolOutput::yield_turn` after arranging a wakeup. The prompt then ends with `Ending::Sleeping`.

## Your own conversation

Implement `Conversation` and call `drive` when your app needs to receive input during a run, fit the history to a model's context window, or give its tools shared state. `Conversation` supplies the model, transcript, tools, and cancellation token. `DriveState` keeps progress between calls to `drive`.

Use `Plain` for the usual loop. Implement `Extension` to add a time budget, check whether an answer meets a goal, or save progress at a fixed point in the loop.

## Events

`Chat::on_text` receives answer text. Implement `Observe` and `Listen` when you also need streamed reasoning, token usage, or the start and end of tool calls. Keep these methods short. The loop calls them while work is in progress.

## Tools

A tool describes its name and JSON arguments in `Describe`. Its `Tool::call` method receives the arguments and returns a `ToolOutput`. Return a tool error when a call cannot finish. The model sees that result and can try another call.

Enable `guffbolt`'s `tools` feature to use `ToolsBuilder`. It builds named tools for files, commands, search, web requests, schedules, and more. Choose the tools your model needs in `ToolsConfig` and give the builder the backends those tools use.

- `LocalEnv` runs file and command tools in a directory you choose.
- `Sessions` backs `run_command` and `manage_process`, auto-backgrounding long commands and surfacing reactive `ProcessEvent` wakeups through `EventWaitSource` / `SessionsEventSource`.
- `LocalScheduler` stores scheduled jobs on disk. Call `due` to take jobs whose time has arrived.
- `tools::mcp::Server` opens a Model Context Protocol server over standard input and output or HTTP. Its tools can be added to a builder.
- `Tools::hold` lets a loop keep tools out of the first request and offer them when a tool search finds them.

## Sessions: save and resume

Save the messages from `Transcript` and the `DriveState` together. Load the messages with `Transcript::resumed`, then pass the saved state to `drive`. This keeps call numbers, pending questions, and child runs in sync.

When an app drives its own conversation and receives `Ending::Waiting`, show the question to the person. Feed the answer to `DriveState::resume` before calling `drive` again.

### Durable tasks

Save a checkpoint in `Extension::before_model`. Use `after_step` to record calls before they run. Give each external change a stable key based on the call reference. Use that key when writing the change and its result so a retry can return the same result without repeating the change.

## Sub-agents and media

A conversation can supply a child-run factory through `agents::Raise`. The parent can start a child, send it a message, wait for it, or stop it. `DriveState` stores each child's progress and unread `Child.inbox` queue. Embedders running cross-turn async subagents outside the current process can supply a `SubagentBackend` via `ToolsBuilder::with_subagents` to offer `define_subagent`, `invoke_subagent`, `send_message`, and `manage_subagents` while keeping `guffbolt` standalone.

The `input` module represents text, image, audio, video, and document parts. A `MediaReader` can turn a part into text the model can read. A provider's `Model::accepts_images` tells the loop whether to pass images from tool results directly.

## Your own provider

Use `Provider::openai_compatible` for a server with a chat-completions endpoint. Add each model's ID and limits with `Provider::with_spec`. For another supported API, `Route` describes the endpoint and `Connected` adds its key and transport.

Implement `Model` when you supply the transport and decoding yourself. `stream` takes one `Request` and yields `Chunk`s. End a successful stream with `Chunk::End`, which can carry replay data for the next request. `measure` reports the input size for the loop's context window.

[Provider setup and examples](../guffbolt-ai/README.md)

## Through a proxy

Build a `reqwest::Client` with your proxy and `reqwest::redirect::Policy::none()`. Pass it to `Models::with_client` so your providers share its connection pool. For web tools, set their `Outbound` backend on `ToolsBuilder`.
