# Guffbolt

<img src="assets/guffy.webp" width="124" height="124" align="right" alt="Guffy, the fleet coordinator, wearing a headset." />

Guffbolt is a Rust library for building agent harnesses.
Give it a model, instructions, and tools.
It runs each requested tool and returns the results until the model answers or asks for help.

Guffbolt passes Markdown through as text. Render it in the dashboard or terminal after receiving the answer. The public API test checks the same document before and after restoring the drive state.

Your application controls what each tool may read or change.
For example, a release assistant can inspect a failed build log without permission to deploy.

## Setup

Use Rust 1.100.1 or later.
Add these entries under `[dependencies]` in `Cargo.toml` to follow the five steps below.

```toml
bytes = "1"
guffbolt = { git = "https://github.com/agentsfleet/agentsfleet", features = ["tools"] }
guffbolt-ai = { git = "https://github.com/agentsfleet/agentsfleet", features = ["minimax"] }
serde_json = "1"
tokio = { version = "1", features = ["macros", "rt"] }
```

Run every example in this file and the guide from `rustd/` without an Application Programming Interface (API) key.

```bash
cargo test --locked -p guffbolt --all-features --doc
```

```text
running <varies> tests
test rustd/guffbolt/README.md - ... ok
test rustd/guffbolt/GUIDE.md - ... ok
test result: ok. <varies> passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in <varies>s
```

## 1. Connect a model

Register a provider in `guffbolt_ai::Models` and connect a model by provider and identifier.
`connect` reads the provider's API key from the environment, and `connect_with_key` takes a key directly.
Inspect `model.inputs()` to see which media kinds the connected wire accepts.

```rust
use guffbolt::{Kind, Model as _};
use guffbolt_ai::{Models, providers};

fn main() -> guffbolt_ai::Result<()> {
    let models = Models::new().with(providers::minimax());
    let model = models.connect_with_key("minimax", "MiniMax-M3.1-Flash", "demo-key")?;
    assert!(model.inputs().contains(Kind::Image));
    Ok(())
}
```

## 2. Send text and a file

Build a user message from `Part::text` and `Part::media` parts.
Any media kind outside `Model::inputs()` becomes a single not-sent text line instead of failing the request.

```rust
use bytes::Bytes;
use guffbolt::{Media, MediaType, Message, Part};

let png_header = Bytes::from_static(b"\x89PNG\r\n\x1a\n");
let message = Message::user_parts(vec![
    Part::text("Describe the attached Portable Network Graphics (PNG) capture."),
    Part::media(Media::new(MediaType::Png, png_header).with_name("shot.png")),
]);
assert!(matches!(message, Message::User { ref parts } if parts.len() == 2));
```

## 3. Add a tool

Implement `Describe` for the tool's JavaScript Object Notation (JSON) schema and `Tool` for its work.
Return `ToolOutput::succeeded` for text, and chain `.with_media(...)` to attach a picture.

```rust
use guffbolt::{Describe, ErrorCode, Tool, ToolFuture, ToolOutput, ToolSpec, Tools};
use serde_json::{Value, json};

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
async fn main() {
    let log = BuildLog {
        parameters: json!({"type": "object", "properties": {}, "additionalProperties": false}),
    };
    let tools: Tools<dyn Tool<()>> = Tools::new(vec![Box::new(log)]);
    let output = tools.dispatch("read_build_log", &json!({}), ()).await;
    assert_eq!(output.text, "export timed out after 30 seconds");
}
```

## 4. Run the loop

`Chat` drives the loop over any `Model` and keeps the conversation transcript between prompts.
Pass `--live` with `MINIMAX_API_KEY` set to call MiniMax; the default path verifies wiring offline.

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
    match chat.prompt("Which crate parses Tom's Obvious Minimal Language (TOML) in Rust?").await {
        Ending::Answered(text) => println!("{text}"),
        Ending::Failed(error) => return Err(error.into()),
        Ending::Stopped => eprintln!("Chat stopped."),
        Ending::Waiting(prompt) => println!("{}", prompt.question),
        Ending::Sleeping(task) => println!("{}", task.summary),
    }
    Ok(())
}
```

## 5. Observe it

Chain `.on_text(...)` on `Chat` to stream answer text as chunks arrive.
Clone `chat.stop()` to cancel a prompt from another task.
For full lifecycle hooks, implement `Observe` and `Listen` on a custom `Conversation`.

```rust
use guffbolt::Chat;
use guffbolt_ai::{Models, providers};

fn main() -> guffbolt_ai::Result<()> {
    let model = Models::new()
        .with(providers::minimax())
        .connect_with_key("minimax", "MiniMax-M3.1-Flash", "demo-key")?;
    let chat = Chat::new(model, "Answer briefly.").on_text(|chunk| print!("{chunk}"));
    let stop = chat.stop().clone();
    stop.cancel();
    assert!(chat.stop().is_cancelled());
    Ok(())
}
```

## Build on the example

| Goal | Where to start |
| --- | --- |
| Walk through all five steps in depth | [Build a release assistant](GUIDE.md) |
| Choose a model provider and API key | [Configure `guffbolt-ai`](../guffbolt-ai/README.md#1-connect-a-model) |
| Control files, commands, or web access | [Use built-in tools](GUIDE.md#use-built-in-tools) |
| Save and resume after a restart | [Save and resume a session](GUIDE.md#save-and-resume-a-session) |
| Bring your own storage or budgets | [Write a custom conversation](GUIDE.md#write-a-custom-conversation) |
