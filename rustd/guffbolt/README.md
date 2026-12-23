# Guffbolt

<img src="assets/guffy.webp" width="124" height="124" align="right" alt="Guffy, the fleet coordinator, wearing a headset." />

Guffbolt is a Rust library for building agent harnesses.
You give it a model, instructions and tools.
It calls the model, runs each tool the model asks for, and feeds the results back until the model answers.

Your application decides what each tool may read or change.
Guffbolt decides the order of the steps and when the loop ends.

## How the loop works

```text
 your program ── prompt ──► Chat
                              │
                              ▼
              ┌──────────► model call ──── an answer ────► Ending::Answered(text)
              │               │
              │               │ tool calls
              │               ▼
              └─ results ◄─ your tools
```

| Piece | What it does | Where it comes from |
| --- | --- | --- |
| `Model` | Streams one model call as chunks: text, tool calls, usage, the end | [`guffbolt-ai`](../guffbolt-ai/README.md), or your own type |
| `Describe` and `Tool` | Tell the model what a tool takes, then do its work | Your code, or the `tools` feature |
| `Chat` | Holds a model, instructions, tools and the transcript, and runs the loop | This crate |
| `Conversation` and `drive` | The loop itself, for your own storage, context fitting and budgets | This crate |

## Install

Guffbolt needs Rust 1.100.1 or later and a Tokio runtime.

```bash
cargo add guffbolt
cargo add guffbolt-ai --features minimax
cargo add tokio --features macros,rt
cargo add serde_json futures-util
```

```text
      Adding guffbolt v<varies> to dependencies
      Adding guffbolt-ai v<varies> to dependencies
      Adding tokio v<varies> to dependencies
      Adding serde_json v<varies> to dependencies
      Adding futures-util v<varies> to dependencies
```

`guffbolt-ai` connects a model provider.
Pick the feature for yours from [its provider table](../guffbolt-ai/README.md#connect-a-provider).

## Build an agent in one file

This program is a whole agent: a model, one tool and the loop.
Its model is scripted, so the program runs with no network and no key.
Copy it into `src/main.rs` and run it with `cargo run`.

```rust
use std::convert::Infallible;

use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};
use guffbolt::{
    Call, Chat, Chunk, Describe, End, Ending, ErrorCode, Inputs, Message, Model, Part, Request,
    TextKind, Tool, ToolFuture, ToolOutput, ToolSpec, Tools,
};
use serde_json::{Value, json};

/// A model with a script in place of a provider. It asks for the build log,
/// then answers with what the tool returned.
#[derive(Debug)]
struct Scripted;

impl Model for Scripted {
    type Error = Infallible;

    fn measure(&self, _request: Request<'_>) -> Result<u64, Infallible> {
        Ok(0)
    }

    fn stream<'a>(&'a self, request: Request<'a>) -> BoxStream<'a, Result<Chunk, Infallible>> {
        let step = match request.messages.last() {
            Some(Message::ToolResult { parts, .. }) => {
                let log: String = parts.iter().filter_map(Part::as_text).collect();
                Chunk::Text {
                    kind: TextKind::Answer,
                    text: format!("The check failed: {log}."),
                }
            }
            _ => Chunk::Call(Call {
                id: "call-1".into(),
                name: "read_build_log".into(),
                arguments: json!({}),
            }),
        };
        stream::iter([Ok(step), Ok(Chunk::End(End::default()))]).boxed()
    }

    fn inputs(&self) -> Inputs {
        Inputs::TEXT
    }
}

/// A tool the model may call. It holds the schema of its arguments.
#[derive(Debug)]
struct BuildLog {
    parameters: Value,
}

impl Describe for BuildLog {
    fn spec(&self) -> ToolSpec<'_> {
        ToolSpec {
            name: "read_build_log",
            description: "Read the failed export check.",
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
            ToolOutput::succeeded("export timed out after 30 seconds")
        })
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), String> {
    let log = BuildLog {
        parameters: json!({"type": "object", "properties": {}, "additionalProperties": false}),
    };
    let tools: Tools<dyn Tool<()>> = Tools::new(vec![Box::new(log)]);
    let mut chat = Chat::new(Scripted, "Read the build log before you answer.").with_tools(tools);

    match chat.prompt("Why did the export check fail?").await {
        Ending::Answered(text) => {
            assert_eq!(text, "The check failed: export timed out after 30 seconds.");
            println!("{text}");
            Ok(())
        }
        other => Err(format!("the loop ended {}", other.kind())),
    }
}
```

The loop did three things to produce that answer.

1. `Chat` sent the prompt, and the model streamed a `Chunk::Call` for `read_build_log`.
2. `Chat` ran the tool and added its `ToolOutput` to the transcript as a tool result.
3. `Chat` called the model again, and the model streamed its answer as `Chunk::Text`.

## Connect a real model

Replace `Scripted` with a model from `guffbolt-ai`, and the rest of the agent stays the same.
`connect` reads the provider's key from its environment variable, here `MINIMAX_API_KEY`.
`connect_with_key` takes the key from your code.

This program checks its wiring by default and calls MiniMax when you pass `--live`.

```rust
use guffbolt::{Chat, Ending};
use guffbolt_ai::{Models, providers};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let models = Models::new().with(providers::minimax());
    if std::env::args().nth(1).as_deref() != Some("--live") {
        let model = models.connect_with_key("minimax", "MiniMax-M3.1-Flash", "demo-key")?;
        let _chat = Chat::new(model, "Answer in one sentence.");
        return Ok(());
    }

    let model = models.connect("minimax", "MiniMax-M3.1-Flash")?;
    let mut chat = Chat::new(model, "Answer in one sentence.");
    match chat.prompt("Which crate parses TOML files in Rust?").await {
        Ending::Answered(text) => println!("{text}"),
        Ending::Failed(error) => return Err(error.into()),
        Ending::Stopped => eprintln!("The chat was stopped."),
        Ending::Waiting(waiting) => println!("{}", waiting.question),
        Ending::Sleeping(sleeping) => println!("{}", sleeping.summary),
    }
    Ok(())
}
```

Add `.with_tools(tools)` to give this chat the tool from the first program.
`examples/minimax_chat.rs` is the same chat as a program in this repository.

## Stream the answer and stop a run

`on_text` hands your closure each piece of answer text as it arrives.
`stop` returns a token, and cancelling it from another task ends the prompt with `Ending::Stopped`.

```rust
use guffbolt::{Chat, Ending};
use guffbolt_ai::{Models, providers};

#[tokio::main(flavor = "current_thread")]
async fn main() -> guffbolt_ai::Result<()> {
    let model = Models::new()
        .with(providers::minimax())
        .connect_with_key("minimax", "MiniMax-M3.1-Flash", "demo-key")?;
    let mut chat = Chat::new(model, "Answer briefly.").on_text(|piece| print!("{piece}"));

    // Hand this token to a Ctrl-C handler, a timer or a cancel button.
    let stop = chat.stop().clone();
    stop.cancel();
    let ending = chat.prompt("Which crate parses TOML files in Rust?").await;
    assert!(matches!(ending, Ending::Stopped));
    Ok(())
}
```

A cancelled chat stays stopped.
Start a new `Chat` to continue.

## Handle every ending

`prompt` returns an `Ending`, and each kind asks something different of your program.

| Ending | What your program does next |
| --- | --- |
| `Ending::Answered(text)` | Show the answer, or send a follow-up prompt on the same `Chat`. |
| `Ending::Waiting(waiting)` | Show `waiting.question`, then pass the person's reply to the next `prompt`. |
| `Ending::Sleeping(sleeping)` | Keep `sleeping.summary`, and prompt again when your timer fires. |
| `Ending::Stopped` | Start a new `Chat` if the caller wants to retry. |
| `Ending::Failed(error)` | Read the provider failure before you retry. |

## Use the built-in tools

The `tools` feature adds tools for files, commands, patches, the web, memory, schedules and Model Context Protocol (MCP) servers.

```bash
cargo add guffbolt --features tools
```

```text
      Adding guffbolt v<varies> to dependencies
```

A tool that reaches files, commands or the network calls a backend that you supply, so your program chooses where it runs.
`ask_user`, `update_plan`, `current_time` and `sleep` need none.
`LocalEnv` is the backend for the machine your program runs on.

> [!WARNING]
> `LocalEnv` keeps file tools inside its directory.
> It does not limit what a command does once the model runs one.
> Use it on a machine you would let the model use, or supply your own `Env`.

`ToolsConfig` names the tools to build, and each call carries a `Context`.

```rust
use guffbolt::tools::{Context, ToolsConfig};
use guffbolt::{CallRef, Tools};
use serde_json::json;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = ToolsConfig::new(["ask_user"])?;
    let tools = Tools::builder().build(&config)?;

    let call = CallRef {
        step: 1,
        index: 0,
        call_id: "build-choice".into(),
    };
    let context = Context {
        call_ref: &call,
        run_id: "release-scout",
        wake: None,
    };
    let args = json!({"question": "Which build should I check?"});
    let result = tools.dispatch("ask_user", &args, context).await;
    assert_eq!(result.asks.as_deref(), Some("Which build should I check?"));
    Ok(())
}
```

Built-in tools take a `Context`, so they run under your own `Conversation` in place of `Chat`.
[The guide](GUIDE.md#write-a-custom-conversation) shows how to write one.

## Go further

| Goal | Where to start |
| --- | --- |
| Walk through an agent step by step | [Build a release assistant](GUIDE.md) |
| Choose a provider and its key | [Connect a provider](../guffbolt-ai/README.md#connect-a-provider) |
| Write a `Model` for your own provider | [Write your own model](../guffbolt-ai/README.md#write-your-own-model) |
| Control files, commands or web access | [Use built-in tools](GUIDE.md#use-built-in-tools) |
| Save a run and resume it after a restart | [Save and resume a session](GUIDE.md#save-and-resume-a-session) |
| Bring your own storage or budgets | [Write a custom conversation](GUIDE.md#write-a-custom-conversation) |
| Run child agents beside the main one | [Sub-agents](GUIDE.md#sub-agents) |

## Versions and license

Guffbolt is below version 1.0, so a new minor version can change its API.
Pin the minor version you build against.

Guffbolt is released under the MIT license.
Its patch parser is vendored under the Apache License 2.0, and `vendor/apply_patch/NOTICE` names its source.
