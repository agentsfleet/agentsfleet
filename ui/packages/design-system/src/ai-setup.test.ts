import { expect, it } from "vitest";
import { aiAppValue, publishedResource } from "./ai-setup";

it("shows only the published address", async () => {
  const url = "https://mcp-dev.example.test/mcp";
  expect(publishedResource({ resource: url })).toBe(url);
  expect(aiAppValue("claude_code", url)).toBe("claude mcp add --scope user --transport http agentsfleet " + url);
  expect(aiAppValue("cursor", url)).toBe('"agentsfleet": {"url": "' + url + '"}');
  expect(aiAppValue("claude", url)).toBe(url);
  for (const invalid of [null, {}, { resource: 1 }, ...[
    "https://127.1/mcp", "https://MCP.Example.TEST:443/mcp", "https://bad-/mcp", "https://-bad/mcp",
    "http://x/mcp", "https://a@b/mcp", "https://:443/mcp", url + "\n", url + "?x",
    url + "/..", url + "#", "https://x$(id)/mcp", "https://bad_name/mcp", "https://x..y/mcp",
  ].map(resource => ({ resource }))]) expect(publishedResource(invalid)).toBeNull();
});
