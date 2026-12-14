# guffbolt-ai

`guffbolt-ai` connects a Rust application to a model provider. A `Request` carries messages and tool descriptions. The model streams back `Chunk`s with text, tool calls, usage, and the end of the reply.

The default build gives you the shared types and the `Model` trait for sending a request and measuring its input.
To run tools and return their results to the model, use [`guffbolt`](../guffbolt/README.md).

## Connect a provider

Enable the Cargo feature for your provider and set its key variable. Use `Models::new().with(...)` to register one provider or `Models::builtin()` to register every enabled provider. `connect` reads the key from the environment. Use `connect_with_key` if your program already has it.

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

`Models::get` gives you a model's catalogue row, including its context window and output limit. The embedded catalogues are parsed once. Fireworks includes open-weight models such as `accounts/fireworks/models/kimi-k3`. BlazeInfer uses your deployment ID and limits, which you add through `Provider::with_spec`.

## Use another chat endpoint

Enable the `reqwest` feature. Give `Provider::openai_compatible` the base URL up to the path before `/chat/completions`. Use the model ID and limits provided by your server.

```rust,no_run
use guffbolt_ai::{Models, Provider, Spec};

fn main() -> guffbolt_ai::Result<()> {
    let provider = Provider::openai_compatible("example", "https://example.com/v1", "EXAMPLE_API_KEY")
        .with_spec(Spec {
            id: "your-model-id".into(),
            context_tokens: 32_768,
            max_output_tokens: 4_096,
            images: false,
        });
    let models = Models::new().with(provider);
    let _model = models.connect("example", "your-model-id")?;
    Ok(())
}
```

## Transport and token counts

`Models::with_client` lets several providers reuse one `reqwest::Client` and its connection pool. Build that client with `reqwest::redirect::Policy::none()` to keep keys on each provider's configured host. The default transport uses that policy.

Before sending a stream, Guffbolt estimates input locally: one token for every two bytes of the encoded request. That holds for every provider and model, with no tokenizer and no count request. It refuses a request that fills the model's context window and uses the estimate to set the remaining reply budget.

Billing uses the provider's reported usage.

## Features

| Cargo feature | What it adds |
| --- | --- |
| `wire` | `Route` and `Connected` for sending requests with your own transport |
| `reqwest` | The default transport, `Models` and the provider builders |
| `all` | Every provider in the table above |
| `log-filter` | `log_filter(level)` to suppress request and reply traces from `rig` |
| `test-util` | A local HTTPS provider for tests |

[Send and stream a prompt with `guffbolt`](../guffbolt/GUIDE.md#quick-start)
