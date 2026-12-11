# guffbolt

<img src="assets/guffy.webp" width="144" alt="Guffy, the ivory desk bird with mint wings." />

`guffbolt` runs a conversation with a model in Rust. It sends messages, runs the tools the model asks for, and gives their results back to the model.

Use `Chat` to send a prompt and stream answer text. Use `drive` when your app needs to store the conversation or control how the loop runs.

- [Install and send a prompt](GUIDE.md#install)
- [Add tools or save a session](GUIDE.md#tools)
- [Connect a provider with `guffbolt-ai`](../guffbolt-ai/README.md)
