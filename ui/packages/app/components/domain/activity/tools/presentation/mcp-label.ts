/** Keep the registered name on the receipt, and describe the action in the chat heading. */
export const MCP_NAME = /^mcp__([a-z0-9-]+)__([\w.-]+)$/;

function words(value = "") {
  const text = value.replace(/[_.-]+/g, " ").trim();
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function mcpLabel(name: string) {
  const match = MCP_NAME.exec(name);
  if (!match) return null;
  const server = words(match[1]);
  const action = words(match[2]);
  return server && action ? `${action} · ${server}` : null;
}
