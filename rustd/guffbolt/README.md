# guffbolt

<img src="assets/guffy.webp" width="156" height="156" alt="Guffy, the ivory bird with mint wings and a headset." />

Meet Guffy, your fleet coordinator. A release check just failed, and you ask Guffy, “Can we ship?”

With Guffbolt, you can build a Rust agent that checks the evidence before it answers.
Give it one tool that reads the build log. The model can ask for the log, see which test failed and explain what to try next.

Guffbolt runs that loop. Your application chooses the model, checks permissions and decides which tools can change anything.

## Try it in a new crate

[Build a release scout](GUIDE.md#install) that can read one sample log.
The first run needs no account or API key. You should see a 50,000-row export hit a 30-second limit.

Then [ask a model to explain the failure](GUIDE.md#ask-a-model).
The same tool works in both runs. Replace the sample text with a call to your build service when you want real results.

## Choose the loop your app needs

| You want to… | Start with |
| --- | --- |
| Ask a follow-up about the same build | [Keep one `Chat` for the conversation](GUIDE.md#chat-reference) |
| Let an agent read logs but keep deployment under your control | [Choose tools and check each request](GUIDE.md#tools) |
| Wait for approval and resume after a restart | [Save the conversation and its progress together](GUIDE.md#sessions-save-and-resume) |
| Bring your own storage, tools and time limits | [Implement `Conversation` and call `drive`](GUIDE.md#your-own-conversation) |
| Use a different model | [Connect a provider with `guffbolt-ai`](../guffbolt-ai/README.md) |
