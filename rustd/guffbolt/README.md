# Guffbolt

<img src="assets/guffy.webp" width="124" height="124" align="right" alt="Guffy, the fleet coordinator, wearing a headset." />

Guffbolt is a Rust library for building agents. Give it a model, instructions and a set of tools. It runs the tools the model requests and sends their results back until the agent answers or needs help.

Your application decides what each tool may read or change. For example, a release assistant can inspect a failed build without permission to deploy.

## Quick start

Use Rust 1.100.1 or later. You can try the tools locally or connect a model to start a chat.

### Test the tools without an API key

The [release scout](GUIDE.md#install) reads a sample build log on your machine. If you have a checkout, run both guide examples from `rustd/`.

```bash
cargo test --locked -p guffbolt --all-features --doc
```

```text
test result: ok. 2 passed; 0 failed; 0 ignored; <varies>
```

### Ask MiniMax one question

Create a binary crate outside an existing Rust workspace.

```bash
cargo new chat-demo
```

```text
Creating binary (application) `chat-demo` package
<varies>
```

Open `chat-demo` in your terminal. Add these entries under `[dependencies]` in `Cargo.toml`.

```toml
guffbolt = { git = "https://github.com/agentsfleet/agentsfleet" }
guffbolt-ai = { git = "https://github.com/agentsfleet/agentsfleet", features = ["minimax"] }
tokio = { version = "1", features = ["macros", "rt"] }
```

Put this program in `src/main.rs`. `guffbolt-ai` connects to MiniMax. `Chat` keeps the conversation between prompts.

```rust
use guffbolt::{Chat, Ending};
use guffbolt_ai::{Models, providers};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let models = Models::new().with(providers::minimax());
    let model = models.connect("minimax", "MiniMax-M3.1-Flash")?;
    let mut chat = Chat::new(model, "Answer in one sentence.");

    match chat.prompt("Which crate parses TOML in Rust?").await {
        Ending::Answered(text) => println!("{text}"),
        Ending::Failed(error) => return Err(error.into()),
        Ending::Stopped => eprintln!("Chat stopped."),
        Ending::Waiting(prompt) => println!("{}", prompt.question),
        Ending::Sleeping(task) => println!("{}", task.summary),
    }
    Ok(())
}
```

Set `MINIMAX_API_KEY` in your environment using a key from MiniMax. Running the program sends the question to MiniMax and may incur charges.

```bash
cargo run --quiet
```

Expect a short answer like this one. The wording varies.

```text
The toml crate parses TOML in Rust.
```

## Build on the example

| Goal | Where to start |
| --- | --- |
| Give the model a read-only tool | [Build a release scout](GUIDE.md#quick-start) |
| Stream text or ask a follow-up | [Use the same chat](GUIDE.md#chat-reference) |
| Choose a model provider | [Check features and API keys](../guffbolt-ai/README.md#connect-a-provider) |
| Control access to files, commands or the network | [Choose tools and backends](GUIDE.md#tools) |
| Resume after a restart | [Save a question and its context](GUIDE.md#sessions-save-and-resume) |
| Bring your own storage or time limits | [Implement a conversation](GUIDE.md#your-own-conversation) |
