# Fixture fleets

The [loader](prime-fleet.ts) reads four JSON files. Each file names its fleet, starting message and expected behavior.
The [command-line suite](../../../cli/test/acceptance/journeys/) and [browser tests](../../../ui/packages/app/tests/prime-fleets-fixture.test.ts) use the same definitions.

| Fixture | What to check |
|---|---|
| [`scout`](scout.json) | Chat, search, files, images, browser screenshots and memory. `define_subagent` and `invoke_subagent` delegate work inside this fleet. |
| [`smith`](smith.json) | Host-bound secrets, HTTP requests, restricted access, user questions, remote tool discovery and sandbox changes. A restricted secret opens an `access_restore` card. |
| [`dispatcher`](dispatcher.json) | Timers, signed `owl-post` webhooks, `fleet_steer` to `scout` and durable tasks. The release example reads GitHub and reports to Slack. |
| [`envoy`](envoy.json) | GitHub and Slack replies, issue events from Linear, Jira and Zoho Desk, and Pushover notifications. Check for duplicate replies. |

`dispatcher` and `envoy` both use `agentsfleet/linkwarden`.
[`envoy` subscribes to GitHub events](../../../docs/architecture/run_flow.md) on an existing connection. Its setup expects no pending access card.

## Fields

| Field | Holds |
|---|---|
| `name` | The fleet's name. |
| `journey` | Scenario identifier, such as `research-chat`. |
| `about` | What the fleet is, in one or two sentences. |
| `first_message` | What a person types to create it. |
| `follow_ups` | What they type next. |
| `remembers` | Standing rules it is told to pin. |
| `asks_for` | Named resources for setup. A listed resource can already be available. |
| `wakes_on` | The schedules, webhooks, mentions, and app events it subscribes to. |
| `steers` | Other prime fleets it directs (`dispatcher` steers `scout`). |
| `repository` | For GitHub journeys (`dispatcher`, `envoy`), the test repository the GitHub App is installed on. |
| `file_cases` | For `scout`, the golden file cases (`{file, question, answer}` under `files/` or `{generated: true, question, answer}` for the runtime 9 MiB photo). |
| `proves` | Expected outcomes. A fixture alone does not show that a live check passed. |

A test that needs a unique value per run adds it to the message it sends.
The fleet's name and purpose stay as written here.

## Conversation and human verification cases

The **Live readiness drill** shows the starting messages, follow-ups and expected results.

[Track cases](hitl/tracks.json) · [Live readiness drill](../../../docs/human_app.html#hitl-i1) · [HITL prompt](../../../docs/reviews/fleet-hitl-prompt.md)

The conversation inventory supplies the case names, routes, and visible expectations. The tool fixture carries operator requests, recorded inputs and outputs, privacy cases, and restore receipts. The TypeScript adapter constructs saved turns for browser tests.

[Conversation cases](hitl/conversations.json) · [Tool fixtures](../fleet-tool-cases.json) · [Saved-turn adapter](../fleet-tool-cases.ts)

The scenario fixture assigns each inline example to a fleet. **Run a release tool audit** reuses the receipts across recovery, research, delegation, scheduling, and preferences. The browser suite opens every case and checks its evidence.

After editing a fixture, run the prototype synchronization test from the repository root. Pass `--update` to refresh the embedded data.

```sh
bun run --cwd ui/packages/app test tests/fleet-tool-coverage.test.ts -t 'keeps the standalone prototype synchronized' --update
```

[Scenario grouping](hitl/scenarios.json) · [Tool audit stages](hitl/tool-audit.json) · [Browser acceptance cases](../../../ui/packages/app/tests/e2e/fleet-scenario-acceptance.spec.ts)
