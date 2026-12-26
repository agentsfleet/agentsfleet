import { describe, expect, test } from "bun:test";
import { Effect, Layer, Option, Redacted } from "effect";

import { runCli } from "../src/cli.ts";
import {
  mcpAddEffect,
  mcpListEffect,
  mcpProbeEffect,
  mcpRemoveEffect,
  type McpServerRow,
} from "../src/commands/mcp/mcp.ts";
import { ValidationError } from "../src/errors/index.ts";
import { AGE_KEY, ago, entityColumns } from "../src/output/index.ts";
import { CliConfig, type CliConfigShape } from "../src/services/config.ts";
import { Credentials } from "../src/services/credentials.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import { Readable } from "node:stream";
import { OUTPUT_FORMAT, Output, type OutputShape } from "../src/services/output.ts";
import { stdinFromStreamLayer } from "../src/services/stdin.ts";
import { Workspaces } from "../src/services/workspaces.ts";
import { outputDouble } from "./helpers-output-double.ts";

const WS_ID = "01900000-0000-7000-8000-000000000001";
const SERVER_ID = "01900000-0000-7000-8000-000000000099";
const TOKEN = "pat_mcp_test";

const SAMPLE_ROW: McpServerRow = {
  id: SERVER_ID,
  slug: "sentry",
  display_name: "Sentry",
  endpoint_url: "https://mcp.sentry.dev/mcp",
  auth_kind: "bearer_secret",
  has_token: true,
  auth_header: null,
  enabled: true,
  cached_tool_count: 2,
  last_probed_at: "2026-12-10T12:00:00Z",
  last_probe_error: null,
  etag: "\"1\"",
  created_at: "2026-12-10T11:55:00Z",
  updated_at: "2026-12-10T12:00:00Z",
};

interface Capture {
  infos: string[];
  successes: Array<{ message: string; data: unknown }>;
  tables: Array<{ rows: ReadonlyArray<Record<string, unknown>> }>;
}

const makeLayer = (
  calls: HttpRequestInput[],
  responder: (req: HttpRequestInput) => unknown,
  cap: Capture,
  jsonMode = false,
  stdinText = "stdin-mcp-token\n",
) =>
  Layer.mergeAll(
    stdinFromStreamLayer(Readable.from([stdinText])),
    Layer.succeed(CliConfig, {
      apiUrl: "https://api.test.local",
      dashboardUrl: "https://dash.test.local",
      accessToken: Option.some(Redacted.make(TOKEN)),
      jsonMode,
      deviceAuth: false,
      telemetryPosthogKey: "phc_test",
      telemetryPosthogHost: "https://us.i.posthog.com",
    } satisfies CliConfigShape),
    Layer.succeed(Credentials, {
      getAccessToken: Effect.succeed(Option.none()),
      snapshot: Effect.succeed({
        accessToken: Option.none(),
        refreshToken: Option.none(),
        expiresAt: null,
        issuer: null,
        clientId: null,
        savedAt: null,
        apiUrl: null,
      }),
      saveAccessToken: () => Effect.void,
      clearAccessToken: Effect.void,
    }),
    Layer.succeed(Workspaces, {
      load: Effect.succeed({ current_workspace_id: WS_ID, items: [] }),
      save: () => Effect.void,
    }),
    Layer.succeed(HttpClient, {
      request: <T,>(input: HttpRequestInput) => {
        calls.push(input);
        return Effect.succeed(responder(input) as T);
      },
    }),
    Layer.succeed(
      Output,
      Output.of({
        ...outputDouble(),
        format: jsonMode ? OUTPUT_FORMAT.json : OUTPUT_FORMAT.text,
        info: (msg) => Effect.sync(() => { cap.infos.push(msg); }),
        success: (message, data) => Effect.sync(() => { cap.successes.push({ message, data }); }),
        printEntityTable: (spec, rows) =>
          Effect.sync(() => {
            entityColumns(spec);
            cap.tables.push({
              rows: rows.map((r) => ({ ...r, [AGE_KEY]: ago(r[spec.ageKey ?? AGE_KEY]) })),
            });
          }),
      } satisfies OutputShape),
    ),
  );

describe("agentsfleet mcp CLI handlers", () => {
  test("refuses invalid slug, URL, auth-kind, missing secret/header, and unknown server", async () => {
    const calls: HttpRequestInput[] = [];
    const cap: Capture = { infos: [], successes: [], tables: [] };
    const layer = makeLayer(calls, () => ({ items: [] }), cap);

    for (const bad of [
      { slug: "sentry", url: "http://mcp.sentry.dev/mcp" },
      { slug: "Bad_Slug", url: "https://mcp.sentry.dev/mcp" },
      { slug: "sentry", url: "https://mcp.sentry.dev/mcp", authKind: "oauth" },
      { slug: "sentry", url: "https://mcp.sentry.dev/mcp", authKind: "bearer_secret" },
      {
        slug: "sentry",
        url: "https://mcp.sentry.dev/mcp",
        authKind: "header_secret",
        token: "tok",
      },
      {
        slug: "sentry",
        url: "https://mcp.sentry.dev/mcp",
        authKind: "none",
        token: "tok",
      },
    ]) {
      const err = await Effect.runPromise(
        Effect.flip(mcpAddEffect(bad).pipe(Effect.provide(layer))),
      );
      expect(err).toBeInstanceOf(ValidationError);
    }
    expect(calls).toEqual([]);

    const emptyTarget = await Effect.runPromise(
      Effect.flip(mcpRemoveEffect("   ").pipe(Effect.provide(layer))),
    );
    expect(emptyTarget).toBeInstanceOf(ValidationError);

    const missing = await Effect.runPromise(
      Effect.flip(mcpRemoveEffect("ghost").pipe(Effect.provide(layer))),
    );
    expect(missing).toBeInstanceOf(ValidationError);
  });

  test("sends a slug of any length, for the server to judge", async () => {
    const calls: HttpRequestInput[] = [];
    const slug = "s".repeat(33);
    const layer = makeLayer(calls, () => ({ ...SAMPLE_ROW, slug }), { infos: [], successes: [], tables: [] });
    await Effect.runPromise(mcpAddEffect({ slug, url: "https://mcp.sentry.dev/mcp" }).pipe(Effect.provide(layer)));
    expect(calls).toHaveLength(1);
    expect(calls[0]?.body).toMatchObject({ slug });
  });

  test("renders text table, empty list, UUID lookup, and text probe output", async () => {
    const calls: HttpRequestInput[] = [];
    const cap: Capture = { infos: [], successes: [], tables: [] };
    const emptyLayer = makeLayer(calls, () => ({ items: [] }), cap, false);
    await Effect.runPromise(mcpListEffect().pipe(Effect.provide(emptyLayer)));
    expect(cap.infos).toEqual(["no MCP servers configured"]);

    const populatedLayer = makeLayer(
      calls,
      (req) => {
        if (req.method === "POST" && req.path.endsWith("/probe")) {
          return { ok: true, tool_count: 1, tools: [{ name: "ping", description: "Ping" }], latency_ms: 19, error: null };
        }
        if (req.path.endsWith(`/${SERVER_ID}`)) return SAMPLE_ROW;
        return { items: [SAMPLE_ROW, { ...SAMPLE_ROW, id: "01900000-0000-7000-8000-000000000098", slug: "off", enabled: false }] };
      },
      cap,
      false,
    );
    await Effect.runPromise(mcpListEffect().pipe(Effect.provide(populatedLayer)));
    expect(cap.tables.length).toBe(1);
    expect(cap.tables[0]?.rows.length).toBe(2);

    await Effect.runPromise(mcpProbeEffect(SERVER_ID).pipe(Effect.provide(populatedLayer)));
    expect(cap.successes[0]?.message).toContain("1 tool(s) in 19ms");

    await Effect.runPromise(
      mcpAddEffect({
        slug: "from-stdin",
        url: "https://mcp.sentry.dev/mcp",
        token: "@-",
        header: "X-API-Key",
      }).pipe(Effect.provide(populatedLayer)),
    );
    const stdinPost = calls.find((c) => c.method === "POST" && c.path === "/v1/tenants/me/mcp-servers");
    expect(stdinPost?.body).toMatchObject({
      slug: "from-stdin",
      auth_kind: "header_secret",
      token: "stdin-mcp-token",
      auth_header: "X-API-Key",
    });
  });

  test("e2e_cli_mcp_lifecycle: add, probe, list, disable (If-Match), enable, and remove via runCli", async () => {
    const requests: Array<{ method: string; url: string; ifMatch: string | null }> = [];
    const fetchImpl = (async (input: string | Request | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = (init?.method ?? "GET").toUpperCase();
      const headers = new Headers(init?.headers);
      requests.push({ method, url, ifMatch: headers.get("if-match") });

      if (url.endsWith("/v1/users/me")) {
        return new Response(JSON.stringify({ id: "u1", scopes: [] }), { status: 200 });
      }
      if (url.endsWith("/v1/workspaces")) {
        return new Response(JSON.stringify({ items: [{ id: WS_ID, name: "Default" }] }), { status: 200 });
      }
      if (method === "POST" && url.includes("/v1/tenants/me/mcp-servers") && !url.includes("/probe")) {
        return new Response(JSON.stringify(SAMPLE_ROW), { status: 201 });
      }
      if (method === "POST" && url.includes("/probe")) {
        return new Response(
          JSON.stringify({
            ok: true,
            tool_count: 2,
            tools: [{ name: "search_issues", description: "Search issues" }],
            latency_ms: 42,
            error: null,
          }),
          { status: 200 },
        );
      }
      if (method === "PATCH") {
        return new Response(JSON.stringify({ ...SAMPLE_ROW, enabled: false, etag: "\"2\"" }), {
          status: 200,
        });
      }
      if (method === "DELETE") {
        return new Response(null, { status: 204 });
      }
      return new Response(JSON.stringify({ items: [SAMPLE_ROW] }), { status: 200 });
    }) as typeof fetch;

    const run = async (args: string[]) => {
      let out = "";
      let err = "";
      const code = await runCli(["--json", "--api", "https://api.test.local", ...args], {
        env: { AGENTSFLEET_API_KEY: TOKEN },
        fetchImpl,
        stdout: { write: (chunk: string) => { out += chunk; return true; } },
        stderr: { write: (chunk: string) => { err += chunk; return true; } },
      });
      return { code, out, err };
    };

    const addRes = await run([
      "mcp",
      "add",
      "sentry",
      "--url",
      "https://mcp.sentry.dev/mcp",
      "--name",
      "Sentry",
      "--credential",
      "sentry-tok",
      "--workspace",
      WS_ID,
    ]);
    expect({ code: addRes.code, err: addRes.err, out: addRes.out }).toMatchObject({
      code: 0,
      err: "",
    });
    expect((await run(["mcp", "probe", "sentry", "--workspace", WS_ID])).code).toBe(0);
    expect((await run(["mcp", "list", "--workspace", WS_ID])).code).toBe(0);
    expect((await run(["mcp", "disable", "sentry", "--workspace", WS_ID])).code).toBe(0);
    expect((await run(["mcp", "enable", "sentry", "--workspace", WS_ID])).code).toBe(0);
    expect((await run(["mcp", "remove", "sentry", "--workspace", WS_ID])).code).toBe(0);

    const patches = requests.filter((r) => r.method === "PATCH");
    expect(patches.length).toBe(2);
    expect(patches[0]?.ifMatch).toBe("\"1\"");
    expect(requests.some((r) => r.method === "DELETE" && r.url.includes(`/${SERVER_ID}`))).toBe(
      true,
    );
  });
});
