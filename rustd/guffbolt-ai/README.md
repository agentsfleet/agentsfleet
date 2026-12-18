# guffbolt-ai

`guffbolt-ai` connects a Rust application to a model provider.
A `Request` carries messages and tool descriptions.
The model streams back `Chunk` values with text, tool calls, usage, and the turn ending.

The default build exports the shared types and the `Model` trait.
To run tools and feed results back in a loop, use [`guffbolt`](../guffbolt/README.md).

## 1. Connect a model

Enable the Cargo feature for each provider and set its Application Programming Interface (API) key variable.
Use `Models::new().with(...)` for one provider or `Models::builtin()` for every enabled provider.
`connect` reads the key from the environment, and `connect_with_key` takes a key directly.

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

`Models::get` returns a model's catalogue row with its context window, output limit, and accepted `inputs`.
For another chat endpoint, pass its base Uniform Resource Locator (URL) to `Provider::openai_compatible`.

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
    assert!(model.inputs().contains(Kind::Image));
    Ok(())
}
```

## 2. Send text and a file

A `Message::User` carries a list of `Part` values.
Each part is either `Part::Text` or `Part::Media` with a closed `MediaType`, bytes, and an optional file name.
`Model::inputs` returns the kinds both the model settings and the provider wire support.

When a part's kind is missing from `Model::inputs`, request building replaces that part with one text line.
That line names the kind and file while leaving the caller's message unchanged.

```rust
use bytes::Bytes;
use guffbolt_ai::{
    Inputs, Kind, Media, MediaType, Message, Model as _, Models, Part, Provider, Request, Spec,
};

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
    let model = Models::new()
        .with(provider)
        .connect_with_key("example", "your-model-id", "example-key")?;

    let report = Media::new(MediaType::Pdf, Bytes::from_static(b"%PDF-1.4"))
        .with_name("q3.pdf");
    let messages = [Message::user_parts(vec![
        Part::text("Summarize the attached Portable Document Format (PDF) report."),
        Part::media(report),
    ])];
    let request = Request {
        model: "your-model-id",
        instructions: "Answer in one sentence.",
        messages: &messages,
        tools: &[],
        cache_key: "demo",
        max_output_tokens: None,
        single_attempt: false,
    };
    assert!(model.measure(request)? > 0);
    Ok(())
}
```

## 3. Add a tool

Describe each tool with a `ToolSpec` holding its name, purpose, and JavaScript Object Notation (JSON) input schema.
Pass the tool list in `Request::tools` and feed results back as `Message::ToolResult`.
On Chat Completions, request building moves a tool's picture into a following user message.

```rust
use guffbolt_ai::{Message, ToolSpec};
use serde_json::json;

let parameters = json!({
    "type": "object",
    "properties": { "path": { "type": "string" } },
    "required": ["path"],
    "additionalProperties": false
});
let spec = ToolSpec {
    name: "read_log",
    description: "Read one build log file.",
    parameters: &parameters,
};
let reply = Message::tool_result("call-1", "export timed out after 30 seconds");
assert_eq!(spec.name, "read_log");
assert!(matches!(reply, Message::ToolResult { .. }));
```

## 4. Run the loop

`guffbolt-ai` handles a single model step through `Model::stream`.
Before streaming, `Model::measure` estimates input locally at one token per two bytes of the encoded request.
Use [`guffbolt`](../guffbolt/README.md) to run tool calls and repeat turns until the agent answers.

## 5. Observe it

Each streamed `Chunk` reports answer or reasoning text (`Chunk::Text`), a tool call (`Chunk::Call`), token counts (`Chunk::Usage`), or completion (`Chunk::End`).
Use `Models::with_client` to share one `reqwest::Client` pool across providers.
Disable redirects on that client so API keys stay on each configured host.

Implement `wire::transport::Sender` when you need a custom Hypertext Transfer Protocol (HTTP) transport.
Enable `log-filter` and call `log_filter` to silence low-level wire traces.

```rust
use guffbolt_ai::{Models, Usage};

fn main() -> Result<(), reqwest::Error> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let _models = Models::new().with_client(client);
    let usage = Usage {
        input: 120,
        cached_input: 40,
        output: 30,
        ..Usage::default()
    };
    assert_eq!(usage.prompt(), 160);
    Ok(())
}
```

## Features

| Cargo feature | What it adds |
| --- | --- |
| `wire` | `Route`, `Connected`, and `wire::transport::Sender` for a custom transport |
| `reqwest` | The default transport, `Models`, and the provider builders |
| `all` | Every provider in the table above |
| `log-filter` | `log_filter(level)` to suppress low-level request and reply traces |
| `test-util` | A local Hypertext Transfer Protocol Secure (HTTPS) provider for tests |

[Build a full harness with `guffbolt`](../guffbolt/GUIDE.md)
