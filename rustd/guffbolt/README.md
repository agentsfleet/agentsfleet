# guffbolt

<img src="assets/guffy.webp" width="156" height="156" alt="Guffy, the ivory bird with mint wings and a headset." />

Guffbolt is a Rust library for building an agent loop into your own application. You choose the model and the tools it can use.

A teammate asks why a release check failed. The model asks for the build log. Guffbolt calls your log reader and sends the result back.

The model can then ask for more evidence or explain the failure.

Your team decides what the agent can do next. You can give it read access to logs and require approval before it pushes a fix.

## Choose a starting point

- **Try a prompt.** [Install the crates](GUIDE.md#install) and [stream a reply with `Chat`](GUIDE.md#quick-start). Send another prompt to continue the conversation.
- **Connect your tools.** [Add a tool](GUIDE.md#tools) that calls your service. Your code decides which requests to allow.
- **Run a job across sessions.** [Use `drive` with your own conversation](GUIDE.md#your-own-conversation). [Save the transcript and loop state together](GUIDE.md#sessions-save-and-resume) so the job can resume after a pause.

For model setup, see the [guffbolt-ai provider guide](../guffbolt-ai/README.md).
