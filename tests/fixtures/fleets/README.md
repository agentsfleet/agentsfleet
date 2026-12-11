# Fixture fleets

These four composite fleets form the prime set used by a newly primed environment and both acceptance suites.
Each file says what its fleet covers and what running it proves.

| Fleet | Covers | What it is |
|---|---|---|
| `research-chat` | chat, web, vision, browser, memory | Answers first messages across API, browser, and CLI; runs public `web_search`/`web_fetch`; reads attached images; navigates with browser tools; and compounds/recalls semantic memory in Postgres 19 `pgvector` + `GIN`. |
| `vault-sandbox` | secrets, remote MCP, sandbox receipts | Uses workspace vault secrets via connection consent and revocation, discovers remote HTTPS `MCP` tools via `tool_search`, and records disposable sandbox `file_write`/`file_read`/`shell` receipts. |
| `autonomy-tasks` | cron, webhook, fleet-to-fleet, durable tasks (GitHub + Slack) | Wakes on cron schedules and signed webhooks, steers `research-chat`, and executes durable tasks wired to GitHub (`agentsfleet/linkwarden`) and Slack. |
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
| `steers` | Other prime fleets it directs (`autonomy-tasks` steers `research-chat`). |
| `repository` | For GitHub journeys (`autonomy-tasks`, `live-connectors`), the test repository the GitHub App is installed on. |
| `image_png` | For `research-chat`, the base64-encoded test picture. |
| `proves` | What running it shows, end to end. |

A test that needs a unique value per run adds it to the message it sends.
The fleet's name and purpose stay as written here.
