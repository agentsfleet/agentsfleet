import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { AiAppIcon, AiAppMarks } from "./ai-app-icon";
import { expect, it } from "vitest";
import { AI_APPS, aiAppValue, publishedResource, readResource } from "./ai-setup";

it("shows only the published address", async () => {
  const url = "https://mcp-dev.example.test/mcp";
  expect(publishedResource({ resource: url })).toBe(url);
  expect(aiAppValue("claude_code", url)).toBe("claude mcp add --scope user --transport http agentsfleet " + url);
  expect(aiAppValue("grok_build", url)).toBe('"agentsfleet": {"url": "' + url + '"}');
  expect(aiAppValue("claude", url)).toBe(url);
  for (const invalid of [null, {}, { resource: 1 }, ...[
    "https://127.1/mcp", "https://MCP.Example.TEST:443/mcp", "https://bad-/mcp", "https://-bad/mcp",
    "http://x/mcp", "https://a@b/mcp", "https://:443/mcp", url + "\n", url + "?x",
    url + "/..", url + "#", "https://x$(id)/mcp", "https://bad_name/mcp", "https://x..y/mcp",
  ].map(resource => ({ resource }))]) expect(publishedResource(invalid)).toBeNull();
});

it("reads chunked discovery within the OAuth response limit", async () => {
  const resource = "https://mcp.example.test/mcp";
  expect(await readResource(Response.json({resource}))).toBe(resource);
  expect(await readResource(new Response(null))).toBeNull();
  expect(await readResource(new Response("broken"))).toBeNull();
  expect(await readResource(new Response("", {status: 503}))).toBeNull();
  let cancelled = false;
  const response = new Response(new ReadableStream({
    start(controller) {
      controller.enqueue(new Uint8Array(1024 * 1024));
      controller.enqueue(new Uint8Array(1));
    },
    cancel() { cancelled = true; },
  }));
  expect(await readResource(response)).toBeNull();
  expect(cancelled).toBe(true);
});

it("every app has an icon alongside its visible name", () => {
  const marks = renderToStaticMarkup(createElement(AiAppMarks, {}));
  expect(marks.match(/<circle/g)).toHaveLength(3);
  for (const {id} of AI_APPS) {
    const icon = renderToStaticMarkup(createElement(AiAppIcon, {app: id}));
    expect(icon).toContain("<svg");
    expect(icon).toContain('aria-hidden="true"');
  }
});
