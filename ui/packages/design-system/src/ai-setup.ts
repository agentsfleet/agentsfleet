// Match the existing OAuth reply ceiling, even for chunked discovery.
// limit: CL03
const MAX_OAUTH_RESPONSE_BYTES = 1024 * 1024;

export const SETUP_PROMPT = "Connect me to agentsfleet in this app using https://agentsfleet.net/agents. Let me approve access and choose a fleet. Then ask it “What can you help me with?” and show me its reply.";
export const AI_APPS = [
  { id: "claude", name: "Claude", hint: "Open Customize → Connectors → Add custom connector. Name it agentsfleet, paste the URL and continue." },
  { id: "claude_code", name: "Claude Code", hint: "Run this in your terminal. In Claude Code, open /mcp, choose agentsfleet and sign in." },
  { id: "grok_build", name: "Grok Build", hint: "Formerly Cursor. Add this entry inside mcpServers in .cursor/mcp.json. Keep your other entries. Save and sign in." },
  { id: "chatgpt", name: "ChatGPT", hint: "In Plugins, add a custom MCP server. Paste this URL and sign in. Your workspace may restrict custom servers." },
  { id: "vscode", name: "VS Code", hint: "Run MCP: Add Server from the command palette. Choose HTTP, paste the URL and name it agentsfleet." },
  { id: "other", name: "Other app", hint: "Paste the URL where your app asks for a remote MCP server. Use browser sign-in." },
] as const;

export type AiApp = typeof AI_APPS[number]["id"];

// Require the entire original string to be a shell-safe HTTPS endpoint. URL
// parsing alone can silently strip whitespace, credentials or path segments.
export function publishedResource(value: unknown): string | null {
  if (!value || typeof value !== "object" || !("resource" in value)) return null;
  const url = value.resource;
  if (typeof url !== "string" || !/^https:\/\/[a-zA-Z0-9.-]+(:[0-9]+)?\/mcp$/.test(url) || !URL.canParse(url)) return null;
  const parsed = new URL(url);
  return parsed.href === url && parsed.hostname.split(".").every(label => label && !label.startsWith("-") && !label.endsWith("-")) ? url : null;
}

export async function readResource(response: Response): Promise<string | null> {
  if (!response.ok || !response.body) return null;
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let bytes = 0;
  let text = "";
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      bytes += value.byteLength;
      if (bytes > MAX_OAUTH_RESPONSE_BYTES) {
        await reader.cancel();
        return null;
      }
      text += decoder.decode(value, { stream: true });
    }
  } finally {
    reader.releaseLock();
  }
  try {
    return publishedResource(JSON.parse(text + decoder.decode()));
  } catch {
    return null;
  }
}

export function aiAppValue(app: AiApp, resource: string): string {
  if (app === "claude_code") return `claude mcp add --scope user --transport http agentsfleet ${resource}`;
  if (app === "grok_build") return `"agentsfleet": {"url": "${resource}"}`;
  return resource;
}
