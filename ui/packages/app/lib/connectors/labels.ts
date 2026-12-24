// Fallback for events and approvals carrying only a service id. A matching
// legacy vault name also warrants a live check before offering deletion.
export const connectorLabels: ReadonlyMap<string, string> = new Map([
  ["github", "GitHub"],
  ["slack", "Slack"],
  ["jira", "Jira"],
  ["linear", "Linear"],
  ["zoho", "Zoho Desk"],
  ["notion-mcp", "Notion"],
  ["sentry-mcp", "Sentry"],
  ["pushover", "Pushover"],
]);
