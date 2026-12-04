# guffbolt

<p align="center"><img src="assets/guffy.webp" width="156" alt="Guffy, the folded paper bird, leads a small flock." /></p>
<p align="center">Guffy, the folded paper bird.</p>

`guffbolt` is the open-source Rust agent harness used by [agentsfleet](../../README.md).
It calls the model, runs the tools it requests, and sends their results back to the model.
It keeps the conversation and reports each step to the caller.

Use `Chat` for a conversation with a model and tools. Use `drive` to embed the loop in your own app.

## Get started

- [Add the dependency](GUIDE.md#install)
- [Send a first message](GUIDE.md#quick-start)
- [Read the harness guide](GUIDE.md)
- [Connect a model with `guffbolt-ai`](../guffbolt-ai/README.md)

[MIT license](../../LICENSE)
