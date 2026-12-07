---
type: how-to
audience: contributor
verified: 2026-12-06
executable: false
---

# External Notion Memory

`orly` runs deterministic repository gates and code standards.
Notion holds live operating rules, playbooks, project briefs, decisions, and session handoffs across repositories and harnesses.
Rules for boot reads, line caps, decision packets, and offline fallback live in `.orly/standards/memory.md`.

## Repository Configuration

Enable the `workflow.memory` pack:

```bash
orly update --with workflow.memory
```

Add the repository's Notion project slug in `.orly/orly.json`:

```json
{
  "memory": {
    "project": "agentsfleet"
  }
}
```

Run `orly doctor` to confirm that `memory.project` is declared.
When `workflow.memory` is active, `triggers.decided` automatically guards newly added handoff files, auto-memory files, and `docs/v*/done/` entries.
Deletions of old archives always pass.

## Notion Workspace Layout

One Notion workspace serves every project.
Create five items matching the names in `.orly/standards/memory.md`:

| Item | Kind | Scope | Purpose |
|---|---|---|---|
| `Core Rules` | Page | Global | Universal reply, Stop-Trigger Decision Packet, and formatting rules (`MEM-CAP`). |
| `Playbooks` | Database | Global | Domain playbooks tagged by `Domain` and `Status` (`Candidate`, `Active`, `Retired`). |
| `Projects` | Database | Per project | One row per `memory.project` slug holding the project brief (`MEM-CAP`). |
| `Decisions` | Database | Per project | Architecture Decision Records (`ADRs`) filtered by `Project` with `Status` (`Active`, `Superseded`). |
| `Sessions` | Database | Per project | Append-only handoff rows per `MEM-HANDOFF`. |

## Connecting Agent Harnesses

Local and cloud harnesses connect to Notion's Streamable HTTP Model Context Protocol (`MCP`) endpoint at `https://mcp.notion.com/mcp` using OAuth 2.1.

### Claude Code (Local)

```bash
claude mcp add --transport http notion https://mcp.notion.com/mcp
```

Expected output:

```text
Added HTTP MCP server notion with URL: https://mcp.notion.com/mcp
```

### Antigravity (Local)

Add this entry to `~/.gemini/antigravity/mcp_config.json`:

```json
{
  "mcpServers": {
    "notion": {
      "serverUrl": "https://mcp.notion.com/mcp"
    }
  }
}
```

### Codex Command-Line Interface (Local)

Add this block to `~/.codex/config.toml`:

```toml
[mcp_servers.notion]
url = "https://mcp.notion.com/mcp"
```

### Cloud Harnesses and Code Review

- **Claude app (cloud):** Open Settings, then Connectors, and enable the Notion connector.
- **Antigravity (cloud):** Open Customizations and connect `https://mcp.notion.com/mcp`.
- **Codex app (cloud):** Add `https://mcp.notion.com/mcp` in cloud workspace MCP settings.
- **OpenCode and Amp:** Configure `https://mcp.notion.com/mcp` as a remote HTTP MCP server in each tool's config.
- **Greptile:** Connect the Notion integration in Greptile settings so Pull Request (`PR`) reviews read project decisions alongside repository code.

## Sandbox Fallback

When a restricted sandbox cannot reach `https://mcp.notion.com/mcp`, follow `MEM-FALLBACK` in `.orly/standards/memory.md`.
