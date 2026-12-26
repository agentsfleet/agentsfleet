// Exercise the acceptance reader through the built terminal client and real HTTP.
import { expect, test } from "bun:test";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { authedScope, FLEET_ID, WS_ID, withMockApi, jsonResponse } from "./helpers-fleet-install.ts";
import { composeEnv, runFleetctl } from "./acceptance/fixtures/cli.js";
import { getStatus } from "./acceptance/fixtures/lifecycle.ts";

const FLEET = {
  id: FLEET_ID, name: "counter-probe", status: "active", etag: '"resource"',
  model_ref: "owner/runtime", http_egress: "restricted", package_domains: false, schedules: { items: [], total: null, next_cursor: null }, triggers: [], access_restrictions: [], repositories: [],
};
const COUNTERS = {events_processed: "9007199254740993", budget_used_nanos: "9223372036854775807"};

async function read(counters: Record<string, unknown>) {
  return authedScope(async (stateDir) => withMockApi({
    [`GET /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}`]: () => jsonResponse(200, {...FLEET, ...counters}),
  }, async (apiUrl, calls) => {
    const fleet = await getStatus(composeEnv({AGENTSFLEET_API_URL: apiUrl, AGENTSFLEET_STATE_DIR: stateDir}), FLEET_ID);
    expect(calls).toHaveLength(1);
    return fleet;
  }));
}

test("the acceptance reader preserves counters larger than the safe integer limit", async () => {
  expect(await read(COUNTERS)).toMatchObject(COUNTERS);
});

for (const field of Object.keys(COUNTERS)) {
  for (const value of [undefined, 0, "-1", "1.5"]) {
    test(`the acceptance reader refuses ${field}=${String(value)}`, async () => {
      await expect(read({...COUNTERS, [field]: value})).rejects.toThrow();
    });
  }
}

test("fleet create with no message makes no API request", async () => {
  await authedScope(async (stateDir) => withMockApi({}, async (apiUrl, calls) => {
    const result = await runFleetctl(["--json", "fleet", "create"], {
      env: composeEnv({AGENTSFLEET_API_URL: apiUrl, AGENTSFLEET_STATE_DIR: stateDir}),
    });
    expect(result.code).toBe(4);
    expect(JSON.parse(result.stderr).error).toMatchObject({code: "INVALID_ARGUMENT", message: "message or --attach is required"});
    expect(result.stdout.trim()).toBe("");
    expect(calls).toEqual([]);
  }));
});

test("the built binary refuses the removed chat and names fleet create and fleet steer", async () => {
  await authedScope(async (stateDir) => withMockApi({}, async (apiUrl, calls) => {
    const result = await runFleetctl(["chat", "--save"], {
      env: composeEnv({AGENTSFLEET_API_URL: apiUrl, AGENTSFLEET_STATE_DIR: stateDir, NO_COLOR: "1"}),
    });
    expect(result.code).toBe(4);
    expect(result.stderr).toContain("the chat command was removed");
    expect(result.stderr).toContain('agentsfleet fleet create "<message>"');
    expect(result.stderr).toContain("agentsfleet fleet steer <fleet_id|@name>");
    expect(calls).toEqual([]);
  }));
});

test("the built binary attaches repeated --attach files on fleet steer without opening a prompt", async () => {
  const dir = await mkdtemp(join(tmpdir(), "agentsfleet-built-attach-"));
  const first = join(dir, "doc.pdf");
  const second = join(dir, "notes.txt");
  const turnId = "01910000-0000-7000-8000-000000a6e712";
  const seen: { ct: string; raw: string; req: string; files: string[] }[] = [];
  const server = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: async (req) => {
    if (req.method === "GET" && new URL(req.url).pathname.endsWith("/stream")) {
      const sse = `event: turn_complete\ndata: ${JSON.stringify({ turn_id: turnId, status: "processed" })}\n\n`;
      return new Response(sse, { status: 200, headers: { "content-type": "text/event-stream" } });
    }
    if (req.method === "POST") {
      const raw = await req.clone().text();
      const form = await req.formData();
      seen.push({
        ct: req.headers.get("content-type") ?? "",
        raw,
        req: await (form.get("request") as Blob).text(),
        files: (form.getAll("file") as File[]).map((f) => f.name),
      });
      return Response.json({ turn_id: turnId, disposition: "started" }, { status: 202 });
    }
    return Response.json({ turn_id: turnId, status: "processed" });
  } });
  try {
    await Bun.write(first, "%PDF-1.4\n");
    await Bun.write(second, "alpha");
    await authedScope(async (stateDir) => {
      const env = composeEnv({ AGENTSFLEET_API_URL: `http://127.0.0.1:${server.port}`, AGENTSFLEET_STATE_DIR: stateDir });
      const withText = await runFleetctl(["fleet", "steer", FLEET_ID, "Read", "--attach", first, "--attach", second, "--json"], { env });
      expect(withText.code).toBe(0);
      const fileOnly = await runFleetctl(["fleet", "steer", FLEET_ID, "--tty", "--attach", first, "--json"], { env });
      expect(fileOnly.code).toBe(0);
    });
    expect(seen).toHaveLength(2);
    expect(seen[0]?.ct).toMatch(/^multipart\/form-data; boundary=/);
    expect(JSON.parse(seen[0]?.req ?? "{}")).toMatchObject({ message: "Read" });
    expect(seen[0]?.files).toEqual(["doc.pdf", "notes.txt"]);
    expect(seen[0]?.raw).toContain('filename="doc.pdf"\r\nContent-Type: application/octet-stream');
    expect(seen[0]?.raw).toContain('filename="notes.txt"\r\nContent-Type: application/octet-stream');
    expect(JSON.parse(seen[1]?.req ?? "{}")).toMatchObject({ message: "" });
    expect(seen[1]?.files).toEqual(["doc.pdf"]);
    expect(seen[1]?.raw).toContain('filename="doc.pdf"\r\nContent-Type: application/octet-stream');
  } finally {
    await server.stop(true);
    await rm(dir, { recursive: true, force: true });
  }
});
