# guffbolt-ai

`guffbolt-ai` is the model side of [Guffbolt](../guffbolt/README.md), a Rust library for building agent harnesses.
It defines what one model call is asked, the chunks the call streams back, and the `Model` trait a provider implements.

Use this crate alone to call a model once, or to add a provider.
Use [`guffbolt`](../guffbolt/README.md) to run tools and repeat calls until the model answers.

## How a model call works

```text
 Request ──► Model::stream ──► Chunk::Text ─► Chunk::Call ─► Chunk::Usage ─► Chunk::End
```

| Type | What it holds |
| --- | --- |
| `Request` | The instructions, the messages so far and the tools the model may call |
| `Message` | One user message or tool result, built from `Part` values, or one model answer with its text and tool calls |
| `Chunk` | One piece of the streamed reply: text, a tool call, token usage, or the end |
| `Model` | The trait a provider implements: `stream`, `measure` and `inputs` |

The default build holds these types and nothing else, so a crate that only implements `Model` links no HTTP client.
A provider's feature adds `Models`, which holds the providers your program registered, and `Provider`, which says how one is reached.

## Install

`guffbolt-ai` needs Rust 1.100.1 or later.
The built-in providers also need a Tokio runtime with its time driver on.

```bash
cargo add guffbolt-ai --features minimax
cargo add tokio --features macros,rt
cargo add futures-util serde_json bytes
```

```text
      Adding guffbolt-ai v<varies> to dependencies
      Adding tokio v<varies> to dependencies
      Adding futures-util v<varies> to dependencies
      Adding serde_json v<varies> to dependencies
      Adding bytes v<varies> to dependencies
```

## Call a model

This program sends one request and prints the reply as it arrives.
It checks its wiring by default, and calls MiniMax when you pass `--live`.

```rust
use futures_util::StreamExt as _;
use guffbolt_ai::{Chunk, Message, Model as _, Models, Request, TextKind, providers};

#[tokio::main(flavor = "current_thread")]
async fn main() -> guffbolt_ai::Result<()> {
    let models = Models::new().with(providers::minimax());
    let live = std::env::args().nth(1).as_deref() == Some("--live");
    let model = if live {
        models.connect("minimax", "MiniMax-M3.1-Flash")?
    } else {
        models.connect_with_key("minimax", "MiniMax-M3.1-Flash", "demo-key")?
    };

    let messages = [Message::user("Which crate parses TOML files in Rust?")];
    let request = Request {
        model: "",
        instructions: "Answer in one sentence.",
        messages: &messages,
        tools: &[],
        cache_key: "demo",
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    };
    if !live {
        assert!(model.measure(request)? > 0);
        return Ok(());
    }

    let mut reply = model.stream(request);
    while let Some(chunk) = reply.next().await {
        match chunk? {
            Chunk::Text {
                kind: TextKind::Answer,
                text,
            } => print!("{text}"),
            Chunk::Text { .. } | Chunk::Call(_) => {}
            Chunk::Usage(usage) => eprintln!("{} tokens", usage.total()),
            Chunk::End(end) if end.cut => eprintln!("The reply was cut short."),
            Chunk::End(_) => println!(),
        }
    }
    Ok(())
}
```

A connected model sends its own identifier, so `Request::model` can stay empty.
`cache_key` groups requests in a prompt cache, and only OpenAI's Responses API reads it.

## Connect a provider

Turn on the feature for each provider you use, and set its key variable.

| Feature | Key variable |
| --- | --- |
| `anthropic` | `ANTHROPIC_API_KEY` |
| `blazeinfer` | `BLAZE_API_KEY` |
| `deepseek` | `DEEPSEEK_API_KEY` |
| `fireworks` | `FIREWORKS_API_KEY` |
| `gemini` | `GEMINI_API_KEY` |
| `groq` | `GROQ_API_KEY` |
| `minimax` | `MINIMAX_API_KEY` |
| `mistral` | `MISTRAL_API_KEY` |
| `ollama` | `OLLAMA_API_KEY`, optional |
| `openai` | `OPENAI_API_KEY` |
| `openrouter` | `OPENROUTER_API_KEY` |
| `together` | `TOGETHER_API_KEY` |
| `xai` | `XAI_API_KEY` |

`Models::new().with(...)` registers one provider, and `Models::builtin()` registers every provider whose feature is on.
`connect` reads the key from the environment, and `connect_with_key` takes it from your code.
The value either one returns implements `Model`.

A missing key fails `connect` with an error that names the variable.

### When a call fails

A provider that is busy (408, 425, 429 or a 5xx status), or whose connection fails, is asked up to five times.
The first wait is one to two seconds and each next one is twice as long, unless the provider names its own.
A wait over 60 seconds, a spent quota or any other refusal ends the call.

A reply that breaks before it showed anything or reported any tokens is opened up to six times, with the same waits.
Set `Request::single_attempt` for a request that must be sent once.

A provider that sends nothing for 300 seconds ends the call with an error.
A keep-alive counts as something, so set a time limit of your own if a call must end sooner.
A request whose estimated input fills the model's context window is refused before it is sent.

### Look up a model

```rust
use guffbolt_ai::{Kind, Model as _, Models, providers};

fn main() -> guffbolt_ai::Result<()> {
    let models = Models::new().with(providers::minimax());

    let spec = models.get("minimax", "MiniMax-M3.1-Flash")?;
    assert!(spec.context_tokens > spec.max_output_tokens);

    let model = models.connect_with_key("minimax", "MiniMax-M3.1-Flash", "demo-key")?;
    assert!(model.inputs().contains(Kind::Image));
    Ok(())
}
```

Each provider ships a list of its models, fixed when this crate was released.
`blazeinfer` ships none, so add your deployment with `Provider::with_spec`.
`Models::get` returns a model's row: its context window, its output limit and the input kinds it reads.

### Add a model or an endpoint

`Provider::with_spec` adds a model the list lacks.
`Provider::openai_compatible` reaches any server that speaks the OpenAI chat completions API.

```rust
use guffbolt_ai::{Inputs, Kind, Model as _, Models, Provider, Spec};

fn main() -> guffbolt_ai::Result<()> {
    let provider = Provider::openai_compatible(
        "example",
        "https://example.com/v1",
        "EXAMPLE_API_KEY",
    )
    .with_spec(Spec {
        id: "your-model-id".into(),
        context_tokens: 32_768,
        max_output_tokens: 4_096,
        inputs: Inputs::TEXT_AND_IMAGE.with(Kind::Pdf),
    });
    let models = Models::new().with(provider);
    let model = models.connect_with_key("example", "your-model-id", "example-key")?;
    assert!(model.inputs().contains(Kind::Pdf));
    Ok(())
}
```

### Reasoning effort

Assign `Some(ReasoningEffort::High)` to `Request::reasoning_effort` for a model
that accepts High. Leave it as `None` when the provider should choose. Off is
an explicit setting and can be unavailable on a model that always reasons.

Use the same setting when measuring and streaming a request. Give internal
summaries and evidence requests their own setting. Output limits include any
reasoning tokens the provider counts in the completion.

Named dialects and native APIs use Rig's typed reasoning options. The model and
its endpoint determine which options are valid.

Use `Route::with_gateway_effort()` for a reviewed Chat Completions gateway
that accepts top-level `reasoning_effort`. The request returns an error when
the route rejects the chosen level. Choose a supported setting before retrying.

Use `Route::validate_effort()` to check an explicit level before preparing
work for the model. It runs the route's request encoder locally. For a model
that already runs without reasoning, the encoder may honor Off by omitting
the effort field.

## Send text and a file

A user message is a list of `Part` values.
Each part is text, or media with a `MediaType`, its bytes and an optional file name.

`Model::inputs` lists the kinds a connected model reads.
`guffbolt-ai` replaces a part of any other kind with one line of text that names the kind and the file.
Your message stays as you wrote it.

```rust
use bytes::Bytes;
use guffbolt_ai::{Media, MediaType, Message, Model as _, Models, Part, Request, providers};

fn main() -> guffbolt_ai::Result<()> {
    let model = Models::new()
        .with(providers::minimax())
        .connect_with_key("minimax", "MiniMax-M3.1-Flash", "demo-key")?;

    let capture = Media::new(MediaType::Png, Bytes::from_static(b"\x89PNG\r\n\x1a\n"))
        .with_name("build.png");
    let messages = [Message::user_parts(vec![
        Part::text("What does this build screen show?"),
        Part::media(capture),
    ])];
    let request = Request {
        model: "MiniMax-M3.1-Flash",
        instructions: "Answer in one sentence.",
        messages: &messages,
        tools: &[],
        cache_key: "demo",
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    };
    assert!(model.measure(request)? > 0);
    Ok(())
}
```

`Model::measure` estimates the input tokens of a request before you send it.
The built-in providers count four bytes of the encoded request as one token, and leave media bytes out of the count.
Dense text such as JSON takes fewer bytes a token, so a request near the window can still be refused.
`Error::is_context_full` tells you when that is why, and a shorter request may then be answered.

## Offer a tool

A `ToolSpec` tells the model a tool's name, its purpose and the JSON schema of its arguments.
Pass the specs in `Request::tools`.
When the model streams a `Chunk::Call`, run the tool and send a second request.
That request repeats the conversation, then the model's own reply, then the tool's output.

```rust
use guffbolt_ai::{Call, End, Message, Model as _, Models, Request, ToolSpec, providers};
use serde_json::json;

fn main() -> guffbolt_ai::Result<()> {
    let parameters = json!({
        "type": "object",
        "properties": { "path": { "type": "string" } },
        "required": ["path"],
        "additionalProperties": false
    });
    let tools = [ToolSpec {
        name: "read_log",
        description: "Read one build log file.",
        parameters: &parameters,
    }];

    // What the model streamed back: a call, then the end of its reply.
    let call = Call {
        id: "call-1".into(),
        name: "read_log".into(),
        arguments: json!({"path": "export.log"}),
    };
    let end = End::default();

    let result = Message::tool_result(&call.id, "export timed out after 30 seconds");
    let messages = [
        Message::user("Why did the export fail?"),
        Message::Assistant {
            text: String::new(),
            calls: vec![call],
            replay: end.replay,
        },
        result,
    ];
    let request = Request {
        model: "",
        instructions: "Read the log before you answer.",
        messages: &messages,
        tools: &tools,
        cache_key: "demo",
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    };

    let model = Models::new()
        .with(providers::minimax())
        .connect_with_key("minimax", "MiniMax-M3.1-Flash", "demo-key")?;
    assert!(model.measure(request)? > 0);
    Ok(())
}
```

A result whose call is not in the messages before it is refused.

[`guffbolt`](../guffbolt/README.md#build-an-agent-in-one-file) does this for every call the model makes, and repeats until the model answers.

## Write your own model

A model is any type that implements `Model`.
This program writes one with no provider behind it, sends it a request and reads the stream.
It runs with no network and no key.

```rust
use std::convert::Infallible;

use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};
use guffbolt_ai::{Chunk, End, Inputs, Message, Model, Part, Request, TextKind, Usage};

/// A model that answers with the last thing it was asked, in capitals.
#[derive(Debug)]
struct Shout;

impl Model for Shout {
    type Error = Infallible;

    fn measure(&self, request: Request<'_>) -> Result<u64, Infallible> {
        Ok(u64::try_from(asked(&request).len()).unwrap_or(u64::MAX))
    }

    fn stream<'a>(&'a self, request: Request<'a>) -> BoxStream<'a, Result<Chunk, Infallible>> {
        let text = asked(&request).to_uppercase();
        let usage = Usage {
            input: 2,
            output: 2,
            ..Usage::default()
        };
        stream::iter([
            Ok(Chunk::Text {
                kind: TextKind::Answer,
                text,
            }),
            Ok(Chunk::Usage(usage)),
            Ok(Chunk::End(End::default())),
        ])
        .boxed()
    }

    fn inputs(&self) -> Inputs {
        Inputs::TEXT
    }
}

/// The text of the newest user message.
fn asked(request: &Request<'_>) -> String {
    match request.messages.last() {
        Some(Message::User { parts }) => parts.iter().filter_map(Part::as_text).collect(),
        _ => String::new(),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let messages = [Message::user("ship it")];
    let request = Request {
        model: "shout",
        instructions: "Repeat the request in capitals.",
        messages: &messages,
        tools: &[],
        cache_key: "demo",
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    };

    let model = Shout;
    let mut stream = model.stream(request);
    let mut answer = String::new();
    let mut spent = Usage::default();
    while let Some(Ok(chunk)) = stream.next().await {
        match chunk {
            Chunk::Text {
                kind: TextKind::Answer,
                text,
            } => answer.push_str(&text),
            Chunk::Text { .. } | Chunk::Call(_) => {}
            Chunk::Usage(usage) => spent += usage,
            Chunk::End(end) => assert!(!end.cut),
        }
    }
    assert_eq!(answer, "SHIP IT");
    assert_eq!(spent.total(), 4);
}
```

A model for a real provider sends the same chunks, in the order the provider streams them.

| Chunk | When a model sends it |
| --- | --- |
| `Chunk::Text` | For each piece of the answer, or of the model's reasoning, as it arrives |
| `Chunk::Call` | Once per tool call, when its arguments are complete |
| `Chunk::Usage` | When the provider reports the tokens the call spent |
| `Chunk::End` | Last, with `cut` set unless the reply ended as a whole answer or a whole set of tool calls |

`End::replay` carries whatever the provider needs back on the next call, such as signed reasoning blocks.
`guffbolt` keeps that record with the answer and returns it unopened.

A reply that hit its output limit may hold a tool call with half its arguments.
`guffbolt` runs no tool call from a reply marked `cut`.

## Share a client or bring a transport

Every model of one `Models` shares one HTTP client.
`Models::with_client` replaces it with yours, for a proxy or your own settings.
Turn redirects off on that client, so a key is only ever sent to the host you configured.

```rust
use guffbolt_ai::Models;

fn main() -> Result<(), reqwest::Error> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let _models = Models::new().with_client(client);
    Ok(())
}
```

For a transport other than `reqwest`, implement `wire::transport::Sender`.
The `log-filter` feature adds `log_filter`, which quiets the low-level request and reply traces.

## Features

| Cargo feature | What it adds |
| --- | --- |
| none | The types and the `Model` trait |
| `wire` | `wire::Route`, `wire::Connected` and `wire::transport::Sender`, for a transport of your own |
| `reqwest` | The default transport, `Models` and `Provider` |
| a provider name | That provider's factory in `providers` and its model list |
| `all` | Every provider in the table above |
| `log-filter` | `log_filter(level)` |
| `test-util` | A TLS listener, a client that trusts it and scripted replies, for a fake provider in your own tests |

## Versions and license

`guffbolt-ai` is below version 1.0, so a new minor version can change its API.
Pin the minor version you build against, and use the same one as `guffbolt`.

`guffbolt-ai` is released under the MIT license.
