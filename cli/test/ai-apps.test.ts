import { expect, test } from "bun:test";
import { runCli } from "../src/cli.ts";
import { asFetchOverride } from "./helpers.ts";
import { bufferStream, withFreshStateDir } from "./helpers-cli-state.ts";

const resource = "https://mcp-dev.example.test/mcp";

async function invoke(args: string[], body: unknown = { resource }, status = 200) {
  return withFreshStateDir(async () => {
    const out = bufferStream();
    const err = bufferStream();
    const requests: string[] = [];
    const code = await runCli(args, {
      env: { AGENTSFLEET_API_URL: "https://example.test" },
      stdout: out.stream, stderr: err.stream,
      fetchImpl: asFetchOverride(async (url, init) => {
        requests.push(url);
        if (status === 0) throw new Error("secret");
        expect(new Headers(init?.headers).has("authorization")).toBe(false);
        return body instanceof Response ? body : Response.json(body, {status});
      }),
    });
    return { code, out: out.read(), err: err.read(), requests };
  });
}

test("prints the published address", async () => {
  const result = await invoke(["ai-apps"]);
  expect(result.requests).toEqual(["https://example.test/.well-known/oauth-protected-resource"]);
  expect(result.out).toContain(resource);
  expect(result.code).toBe(0);
  expect(JSON.parse((await invoke(["ai-apps", "--json"])).out)).toEqual({ resource });
  expect((await invoke(["ai-apps", "claude-code"])).out).toContain("claude mcp add --scope user --transport http agentsfleet " + resource);
  const grok = await invoke(["ai-apps", "grok-build"]);
  expect(grok.out).toContain(".cursor/mcp.json");
  expect(grok.out).toContain('"agentsfleet": {"url": "' + resource + '"}');
  expect((await invoke(["ai-apps", "unknown"])).err).toContain("Choose");
  expect((await invoke(["mcp", "--help"])).out).toContain("agentsfleet ai-apps");
});

test("says when no address is published", async () => {
  for (const [body, status, reason] of [
    [{resource: "https://127.1/mcp"}, 200, "invalid"], [{resource: "https://MCP.Example.TEST:443/mcp"}, 200, "invalid"],
    [{}, 0, "could not read"], [{detail: "secret"}, 404, "no AI app address"], [{}, 403, "could not read"], [null, 200, "invalid"],
    [{ resource: "https://test$(secret)/mcp" }, 200, "invalid"], [{ resource: 42 }, 200, "invalid"],
    [{ resource: "https://example.test/mcp?secret" }, 200, "invalid"], [{resource: "https://x..test/mcp"}, 200, "invalid"],
  ] as const) {
    const result = await invoke(["ai-apps", "--json"], body, status);
    expect(result.code).toBe(status === 0 ? 2 : status === 200 ? 4 : 3);
    expect(JSON.parse(result.err).error.code).toBe(status === 0 ? "NetworkError" : status === 200 ? "INVALID_ARGUMENT" : "ServerError");
    expect(result.err).toContain(status === 200 ? "administrator" : "--api");
    expect(result.err).toContain(reason);
    expect(result.err).not.toContain("secret");
    expect(result.out).toBe("");
  }
});

test("cancels an oversized chunked discovery reply before accepting the address", async () => {
  const first = new TextEncoder().encode(JSON.stringify({resource}).padEnd(1024 * 1024));
  const atLimit = await invoke(["ai-apps"], new Response(first));
  expect(atLimit.code).toBe(0);
  expect(atLimit.out).toContain(resource);

  let cancelled = false;
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      controller.enqueue(first);
      controller.enqueue(new Uint8Array([32]));
      controller.enqueue(new Uint8Array([32]));
      controller.close();
    },
    cancel() { cancelled = true; },
  });
  const result = await invoke(["ai-apps", "--json"], new Response(stream));
  expect(cancelled).toBe(true);
  expect(result.code).toBe(2);
  expect(result.out).toBe("");
  expect(result.err).toContain("could not read");
  expect(result.err).not.toContain(resource);
});
