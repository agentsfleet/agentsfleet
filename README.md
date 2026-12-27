<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="branding/agentsfleet-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="branding/agentsfleet-light.svg" />
  <img src="branding/agentsfleet-light.svg" width="220" alt="agentsfleet" />
</picture>

# Give your fleet a recurring job

<img src="rustd/guffbolt/assets/guffy.webp" width="176" height="176" alt="Guffy, the ivory bird with mint wings and a headset." />

Meet Guffy, your fleet coordinator. In the [release demo](https://agentsfleet.net/#how-it-works), Guffy asks one agent to fix a failed export and another to test it.

[![CI](https://img.shields.io/github/actions/workflow/status/agentsfleet/agentsfleet/test.yml?branch=main&label=CI&logo=github&logoColor=white)](https://github.com/agentsfleet/agentsfleet/actions/workflows/test.yml?query=branch%3Amain)
[![Docs](https://img.shields.io/badge/Docs-agentsfleet.net-B8F0CE?labelColor=151716&logo=gitbook&logoColor=B8F0CE)](https://docs.agentsfleet.net)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

</div>

**agentsfleet** is an open-source runtime for personal agents. Give a fleet an ongoing job in chat.

A message, schedule, or connected app can start work. Follow the results in the same conversation, where the fleet keeps its history and instructions.
You control its tools and can use the platform model or connect your own model provider.

## Quick start

[Sign up](https://app.agentsfleet.net) · [Create your first fleet](https://docs.agentsfleet.net/quickstart) · [Connect your AI app](https://agentsfleet.net/agents)

Already have a fleet? Copy this prompt into Claude, ChatGPT or Grok Build.

```text
Connect me to agentsfleet in this app using https://agentsfleet.net/agents. Let me approve access and choose a fleet. Then ask it “What can you help me with?” and show me its reply.
```

[Manual setup](https://docs.agentsfleet.net/ai-apps#set-up-an-app-by-hand) · [Use the terminal](https://agentsfleet.net/agents#terminal) · [Read the docs as Markdown](https://docs.agentsfleet.net/llms.txt) · [Send work through the API](https://docs.agentsfleet.net/api-reference/introduction)

## Built with

The runner uses [`guffbolt`](rustd/guffbolt/README.md), our open-source Rust agent harness, for each fleet turn. It calls the model and sends back any tool results. Local tools run in a Firecracker microVM.

[`guffbolt-ai`](rustd/guffbolt-ai/README.md) connects the harness to your model provider and streams the reply.

[Runner architecture](docs/architecture/runner_execution.md)

## What's in this repo

- [Rust daemon, runner and harness](rustd/)
- [Dashboard](ui/packages/app/) and [website](ui/packages/website/)
- [Command-line client](cli/) and [API schema](public/openapi.json)
- [Operator playbooks](playbooks/README.md)

## Local development

[Start the dashboard locally](docs/development.md#run-the-dashboard-locally) · [Run the test suites](docs/development.md#test-lanes-what-the-names-mean) · [Coverage reports](https://codecov.io/gh/agentsfleet/agentsfleet)

## CLI

[Install the command-line client](https://docs.agentsfleet.net/cli/install) · [Command reference](https://docs.agentsfleet.net/cli/agentsfleet) · [Use a local daemon](docs/development.md#point-the-cli-at-your-worktree)

## Contributing

[Project instructions](AGENTS.md) · [Set up the repository hooks](docs/development.md#pushing-and-git-hooks) · [Architecture](docs/architecture/)

[Discord](https://discord.gg/H9hH2nqQjh) · [MIT license](LICENSE)
