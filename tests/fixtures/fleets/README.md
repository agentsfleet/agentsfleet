# Fixture fleets

These four composite fleets form the prime set used by a newly primed environment and both acceptance suites.
Each file says what its fleet covers and what running it proves.

| Fleet | Covers | What it is |
|---|---|---|
| `research-chat` | chat, web, files, browser, memory | Answers first messages across API, browser, and CLI; runs public `web_search`/`web_fetch`; reads attached pictures, PDFs, text, and Office files; navigates with browser tools; and compounds/recalls semantic memory in Postgres 19 `pgvector` + `GIN`. |
| `vault-sandbox` | secrets, remote MCP, sandbox receipts | Uses workspace vault secrets via connection consent and revocation, discovers remote HTTPS `MCP` tools via `tool_search`, and records disposable sandbox `file_write`/`file_read`/`run_command` receipts. |
| `release-scout` | cron, webhook, fleet-to-fleet, durable tasks (GitHub + Slack) | Checks a pull request in `agentsfleet/linkwarden` and reports its status in Slack. A schedule or signed webhook can wake it. It can ask `research-chat` for help. |
| `live-connectors` | deployed GitHub, Slack, Linear, Jira, Zoho Desk | Runs against a deployed environment to verify live two-way GitHub pull-request/comment turns, Slack channel/DM mentions, and symmetric Linear/Jira/Zoho Desk triage replies with signature verification and self-loop guards. |

## Fields

| Field | Holds |
|---|---|
| `name` | The fleet's name. |
| `journey` | What the fleet covers, matching the table above. |
| `about` | What the fleet is, in one or two sentences. |
| `first_message` | What a person types to create it. |
| `follow_ups` | What they type next. |
| `remembers` | Standing rules it is told to pin. |
| `asks_for` | The vault secrets or workspace integrations it requests. |
| `wakes_on` | The schedules, webhooks, mentions, and app events it subscribes to. |
| `steers` | Other prime fleets it directs (`release-scout` steers `research-chat`). |
| `repository` | For GitHub journeys (`release-scout`, `live-connectors`), the test repository the GitHub App is installed on. |
| `file_cases` | For `research-chat`, the golden file cases (`{file, question, answer}` under `files/` or `{generated: true, question, answer}` for the runtime 9 MiB photo). |
| `proves` | What running it shows, end to end. |

A test that needs a unique value per run adds it to the message it sends.
The fleet's name and purpose stay as written here.

## Conversation and human verification cases

The four JSON files at this directory's root set up the deployed UI and CLI checks. Their starting messages, follow-ups, and proofs appear in **Live readiness drill**.

[Track cases](hitl/tracks.json) · [Live readiness drill](../../../docs/human_app.html#hitl-i1) · [HITL prompt](../../../docs/reviews/fleet-hitl-prompt.md)

The conversation inventory supplies the case names, routes, and visible expectations. The tool fixture carries operator requests, recorded inputs and outputs, privacy cases, and restore receipts. The TypeScript adapter constructs saved turns for browser tests.

[Conversation cases](hitl/conversations.json) · [Tool fixtures](../fleet-tool-cases.json) · [Saved-turn adapter](../fleet-tool-cases.ts)

The scenario fixture assigns each inline example to a fleet. **Run a release tool audit** reuses the receipts across recovery, research, delegation, scheduling, and preferences. The browser suite opens every case and checks its evidence.

After editing a fixture, run the prototype synchronization test from the repository root. Pass `--update` to refresh the embedded data.

```sh
bun run --cwd ui/packages/app test tests/fleet-tool-coverage.test.ts -t 'keeps the standalone prototype synchronized' --update
```

[Scenario grouping](hitl/scenarios.json) · [Tool audit stages](hitl/tool-audit.json) · [Browser acceptance cases](../../../ui/packages/app/tests/e2e/fleet-scenario-acceptance.spec.ts)
