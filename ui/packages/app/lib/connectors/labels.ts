// Names for the native apps, for a trigger or an approval that carries only an id.
// A hosted app's name comes from the daemon, so adding one needs no entry here.
export const connectorLabels: ReadonlyMap<string, string> = new Map([
  ["github", "GitHub"],
  ["slack", "Slack"],
  ["jira", "Jira"],
  ["linear", "Linear"],
  ["zoho", "Zoho Desk"],
  ["pushover", "Pushover"],
]);
