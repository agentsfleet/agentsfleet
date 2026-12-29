<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="branding/agentsfleet-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="branding/agentsfleet-light.svg" />
  <img src="branding/agentsfleet-light.svg" width="220" alt="agentsfleet" />
</picture>

# `agentsfleet`

<img src="rustd/guffbolt/assets/guffy.webp" width="176" height="176" alt="Guffy, the ivory bird with mint wings and a headset." />

[![CI](https://img.shields.io/github/actions/workflow/status/agentsfleet/agentsfleet/test.yml?branch=main&label=CI&logo=github&logoColor=white)](https://github.com/agentsfleet/agentsfleet/actions/workflows/test.yml?query=branch%3Amain)
[![Docs](https://img.shields.io/badge/Docs-agentsfleet.net-B8F0CE?labelColor=151716&logo=gitbook&logoColor=B8F0CE)](https://docs.agentsfleet.net)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

</div>

`agentsfleet` is an open-source runtime for agents. A message, schedule or app event can start work.
Each **fleet** is one agent with its own chat, instructions and permissions.

In the [release demo](https://agentsfleet.net/#how-it-works), Guffy asks one agent to fix a failed export and another to test the fix.
You can close the dashboard while the work runs and return to the same chat for the results.

## Start a fleet

1. [Sign up](https://app.agentsfleet.net) or open your dashboard and choose **New fleet** in your workspace.
2. Keep the default model or [use your own provider](https://docs.agentsfleet.net/fleets/model-providers).
3. Send “Maya will finish the welcome email tomorrow. Who owns the next step?” Your first message creates the fleet.
4. Check that the reply names Maya.
5. Ask “When is it due?” in the same chat.

Try the [full example](https://docs.agentsfleet.net/quickstart).
For recurring work, [set up a GitHub trigger](https://docs.agentsfleet.net/tutorials/github-pr-reviewer) so the fleet reviews new pull requests.

## Connect your AI app

Copy this prompt into [Claude, ChatGPT or Grok Build](https://agentsfleet.net/agents).

```text
Connect me to agentsfleet in this app using https://agentsfleet.net/agents. Let me approve access and choose a fleet. Then ask it “What can you help me with?” and show me its reply.
```

[Manual setup](https://docs.agentsfleet.net/ai-apps#set-up-an-app-by-hand) · [Use the terminal](https://agentsfleet.net/agents#terminal) · [Read the docs as Markdown](https://docs.agentsfleet.net/llms.txt) · [Send work through the API](https://docs.agentsfleet.net/api-reference/introduction)

## How a message becomes a reply

`agentsfleetd` saves the message in Postgres and assigns the work to a runner.
The runner uses [`guffbolt`](rustd/guffbolt/README.md) to call the model, run permitted tools and return their results to the model.
Local commands run in a Firecracker microVM.

[`guffbolt-ai`](rustd/guffbolt-ai/README.md) speaks the model provider's API and streams the reply.
[Trace a run](docs/architecture/run_flow.md) or [inspect the runner](docs/architecture/runner_execution.md).

## What's in this repo

- [Rust daemon, runner and harness](rustd/)
- [Dashboard](ui/packages/app/) and [website](ui/packages/website/)
- [Command-line client](cli/) and [API schema](public/openapi.json)
- [Operator playbooks](playbooks/README.md)

## Local development

[Start the dashboard locally](docs/development.md#run-the-dashboard-locally) · [Run the test suites](docs/development.md#test-lanes-what-the-names-mean) · [Coverage reports](https://codecov.io/gh/agentsfleet/agentsfleet)

## Clients and API

[Install the command-line client](https://docs.agentsfleet.net/cli/install) · [Command reference](https://docs.agentsfleet.net/cli/agentsfleet) · [Use a local daemon](docs/development.md#point-the-cli-at-your-worktree)

[Send work through the API](https://docs.agentsfleet.net/api-reference/introduction) · [Read the docs as Markdown](https://docs.agentsfleet.net/llms.txt)

## Contributing

[Project instructions](AGENTS.md) · [Set up the repository hooks](docs/development.md#pushing-and-git-hooks) · [Architecture](docs/architecture/)

[Discord](https://discord.gg/H9hH2nqQjh) · [MIT license](LICENSE)
