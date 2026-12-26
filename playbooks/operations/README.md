---
type: reference
audience: operator
verified: 2026-12-27
executable: false
---

# Operations

## Recovery and fleet operation

| Task | Guide |
| --- | --- |
| Back up, restore, upgrade, recover a lost runner host, or repair a signup | [Recovery](./recovery/README.md) |
| Recover a failed migration | [Failed migration](./failed_migration/001_playbook.md) |
| Add or replace a runner | [Hosted runner onboarding](./runner_onboarding/001_playbook.md) · [Self-hosted runner enrollment](../PRIME.md#enroll-a-runner) |
| Configure the runner listener | [Runner TLS](./runner_stream_tls/001_playbook.md) |
| Add, change or retire an app in Apps & tools | [Apps](./apps/001_playbook.md) |
| Change the models and their prices | [Models](./models/001_playbook.md) |
| Connect Grafana and measure chat time | [Observability](./observability/001_playbook.md) |

## Optional capabilities

| Capability | Guide | Verification |
| --- | --- | --- |
| Email invitations | [SMTP relay](./smtp_relay_registration/001_playbook.md) | Receive an invitation in a separate mailbox. |
| AI apps, such as Claude, calling `agentsfleet` | [Open the MCP server](./mcp_server/001_playbook.md) | Sign in from an app and read a fleet's reply. |
| App or MCP server for one organization | [Sign in, use a key or add a server](./mcp_provider_onboarding/001_playbook.md) | Test the connection and its fleet access in a test workspace. |
| Connected apps | [GitHub](./github_app_registration/001_playbook.md), [Slack](./slack_app_registration/001_playbook.md), [Zoho Desk](./zoho_app_registration/001_playbook.md), [Jira](./jira_app_registration/001_playbook.md), [Linear](./linear_app_registration/001_playbook.md), [Pushover](./pushover_app_registration/001_playbook.md), [MCP apps](./apps/001_playbook.md#where-to-register-our-client) | Connect and inspect access from the intended workspace. |

## Hosted maintenance and acceptance

| Task | Guide |
| --- | --- |
| Grant platform permissions | [Hosted administrator bootstrap](./admin_bootstrap/001_playbook.md) |
| Rotate an exposed key | [Hosted credential rotation](./credential_rotation/001_playbook.md) |
| Maintain private datastore ingress | [PlanetScale allowlisting](./ip_allowlisting/001_playbook.md) |
| Publish the install site | [Installer deployment](./installer_deploy/001_playbook.md) |
| Publish pinned build images | [CI Rust images](./ci_rust_images/001_playbook.md) |
| Verify existing hosted releases | [Acceptance](./acceptance/001_playbook.md) |
| Wipe a database for an approved rebuild | [Database teardown](./teardown/database/001_playbook.md) |
