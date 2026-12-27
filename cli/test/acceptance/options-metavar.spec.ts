/**
 * End-to-end coverage that every `[--option <value>]` round-trips.
 *
 * Three contracts per option-bearing command:
 *
 *   1. `--help` documents the option with the angle-bracket `<metavar>`
 *      convention (e.g. `--limit <n>`, `--cursor <token>`).
 *   2. The validator rejects bad input with a clear stderr stem
 *      (a parse failure exits 4).
 *   3. A valid value flows end-to-end through to where it should
 *      appear on the wire — captured by an in-memory stub HTTP server
 *      that records `(method, url, body)` for every request the CLI
 *      issues. We do not assert server semantics; we assert that the
 *      operator's input reached the request the handler built.
 *
 * Captain's directive: "as long as we explain to the user we are fine.
 * and those options must be tested end to end and work". This spec is
 * the explanation surface (--help) + the verification surface
 * (validator + wire request).
 */

import { describe, it, beforeAll, afterAll, setDefaultTimeout } from "bun:test";
import assert from "node:assert/strict";
import http from "node:http";

import { runFleetctl, composeEnv } from "./fixtures/cli.js";
import { makeStubbedStateDir, type StubbedStateDir } from "./fixtures/state-dir.ts";
import { TENANT_BILLING_PATH } from "../../src/lib/api-paths.ts";
import type { AddressInfo } from "node:net";

// Each case spawns the real CLI as a child process and awaits its exit.
// Under `bun test --coverage` the instrumented parent makes spawn-and-await
// occasionally exceed bun's 5000ms default per-test timeout. The
// `setDefaultTimeout` in test/setup.ts only governs that preload file in
// bun — it does NOT propagate to sibling spec files — so the headroom must
// be re-declared file-locally here.
setDefaultTimeout(15_000);

// Any valid uuidv7 satisfies parseIdOption. Reusing the example string
// the validator embeds in its error message keeps the test fixture in
// lock-step with the user-visible stem.
const FIXTURE_UUIDV7 = "0192a3b4-c5d6-7e8f-9012-345678901234";

interface CapturedRequest {
  readonly method: string | undefined;
  readonly url: string;
  readonly body: string;
}

interface CapturingStub {
  readonly baseUrl: string;
  readonly captured: CapturedRequest[];
  close(): Promise<void>;
}

/**
 * Tiny capturing HTTP stub. Records every `(method, url, body)` it
 * receives and replies from a route table. Anything unmatched returns
 * an empty list envelope so the CLI keeps walking — the spec
 * cares about the captured request, not the rendered response.
 */
function startCapturingStub(routes: Readonly<Record<string, unknown>> = {}): Promise<CapturingStub> {
  const captured: CapturedRequest[] = [];
  const server = http.createServer((req, res) => {
    let body = "";
    req.on("data", (c: Buffer | string) => { body += c.toString("utf8"); });
    req.on("end", () => {
      const reqUrl = req.url ?? "";
      captured.push({ method: req.method, url: reqUrl, body });
      const key = `${req.method} ${reqUrl.split("?")[0] ?? ""}`;
      const entry = routes[key];
      const payload = entry !== undefined ? JSON.stringify(entry) : JSON.stringify({ items: [], next_cursor: null });
      res.writeHead(200, {
        "content-type": "application/json",
        "content-length": Buffer.byteLength(payload),
      });
      res.end(payload);
    });
  });
  return new Promise<CapturingStub>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address() as AddressInfo;
      resolve({
        baseUrl: `http://127.0.0.1:${address.port}`,
        captured,
        close: () => new Promise<void>((r) => server.close(() => r())),
      });
    });
  });
}

let stateDir: StubbedStateDir;
let workspaceUuid: string;

beforeAll(async () => {
  // Seed the state dir with a uuidv7 workspace id so handlers that
  // build paths from `workspaces.current_workspace_id` produce URLs
  // an operator would actually see — keeps the captured-request
  // assertions readable.
  workspaceUuid = FIXTURE_UUIDV7;
  stateDir = await makeStubbedStateDir({ workspaceId: workspaceUuid });
});

afterAll(async () => {
  if (stateDir) await stateDir.cleanup();
});

function helpEnv(): Record<string, string> {
  return composeEnv({ NO_COLOR: "1" });
}

function runEnv(extra?: Record<string, string>): Record<string, string> {
  return composeEnv({
    AGENTSFLEET_STATE_DIR: stateDir.dir,
    NO_COLOR: "1",
    ...(extra ?? {}),
  });
}

describe("--help bodies use angle-bracket metavar convention", () => {
  type HelpCase = readonly [string, ReadonlyArray<string>, ReadonlyArray<string>];
  const cases: ReadonlyArray<HelpCase> = [
    ["agentsfleet fleet list --help",                 ["fleet", "list", "--help"],                 ["--limit <n>", "--starting-after <id>", "--workspace <id>"]],
    ["agentsfleet fleet logs --help",                 ["fleet", "logs", "--help"],                 ["--limit <n>", "--cursor <token>", "--fleet <id>"]],
    ["agentsfleet fleet turns --help",               ["fleet", "turns", "--help"],               ["--limit <n>", "--since <when>", "--actor <glob>", "--cursor <token>"]],
    ["agentsfleet fleet create --help", ["fleet", "create", "--help"], ["--name <name>", "--model <ref>", "--attach <path>"]],
    ["agentsfleet fleet steer --help", ["fleet", "steer", "--help"], ["--attach <path>"]],
    ["agentsfleet usage show --help",         ["usage", "show", "--help"],      ["--limit <n>", "--cursor <token>"]],
    ["agentsfleet models use --help",  ["models", "use", "--help"], ["--secret <name>", "--model <name>"]],
    ["agentsfleet mcp add --help",     ["mcp", "add", "--help"],    ["--url <url>", "--name <label>", "--auth-kind <name>", "--credential <name>", "--header <name>", "--workspace <id>"]],
    ["agentsfleet fleet network use --help", ["fleet", "network", "use", "--help"], ["--packages"]],
  ];

  const results = new Map<string, Awaited<ReturnType<typeof runFleetctl>>>();
  beforeAll(async () => {
    const entries = await Promise.all(
      cases.map(async ([name, argv]) => [name, await runFleetctl(argv, { env: helpEnv() })] as const),
    );
    for (const [k, v] of entries) results.set(k, v);
  });

  for (const [name, , metavars] of cases) {
    it(`${name} advertises ${metavars.join(", ")}`, () => {
      const result = results.get(name);
      if (result === undefined) throw new Error(`missing precomputed result for "${name}"`);
      assert.equal(result.code, 0, `expected exit 0; stderr=${result.stderr}`);
      for (const m of metavars) {
        assert.ok(
          result.stdout.includes(m),
          `expected '${m}' in --help body; stdout=\n${result.stdout}`,
        );
      }
    });
  }
});

describe("validators reject invalid values with clear error stem", () => {
  type ValidatorCase = readonly [string, ReadonlyArray<string>, RegExp];
  // A refused value reaches stderr as `Invalid value for flag --X: "Y".
  // Expected: <stem>` and exits 4, the validation code. The STEM is what is
  // pinned here: it is the rule the operator has to satisfy, and the two a
  // single flag can produce — below the floor, not an integer — have to read
  // as one family. How large a value may be is the server's call, so no
  // ceiling is refused here.
  const cases: ReadonlyArray<ValidatorCase> = [
    // Positive-integer refusals.
    ["list --limit 0",        ["fleet", "list", "--limit", "0"],          /must be ≥ 1/],
    ["list --limit abc",      ["fleet", "list", "--limit", "abc"],        /must be an integer/],
    // Identifier refusals (uuidv7 enforced).
    ["list --workspace not-a-uuid",      ["fleet", "list", "--workspace", "not-a-uuid"],    /uuidv7 format/],
  ];

  const results = new Map<string, Awaited<ReturnType<typeof runFleetctl>>>();
  beforeAll(async () => {
    const entries = await Promise.all(
      cases.map(async ([name, argv]) => [name, await runFleetctl(argv, { env: runEnv() })] as const),
    );
    for (const [k, v] of entries) results.set(k, v);
  });

  for (const [name, , stemRe] of cases) {
    it(`${name} → non-zero exit + ${stemRe}`, () => {
      const result = results.get(name);
      if (result === undefined) throw new Error(`missing precomputed result for "${name}"`);
      assert.notEqual(result.code, 0, `expected non-zero exit; got 0; stderr=${result.stderr}`);
      assert.match(result.stderr, stemRe, `expected stderr to match ${stemRe}; stderr=${result.stderr}`);
    });
  }
});

describe("option values flow end-to-end into the wire request", () => {
  let stub: CapturingStub | null = null;
  beforeAll(async () => { stub = await startCapturingStub({
    [`GET ${TENANT_BILLING_PATH}`]: {
      balance_nanos: "0", is_exhausted: false,
      updated_at: "2026-10-19T00:00:00Z", exhausted_at: null,
    },
    [`GET /v1/workspaces/${FIXTURE_UUIDV7}/fleets/${FIXTURE_UUIDV7}`]: {
      id: FIXTURE_UUIDV7, name: "scout", status: "active",
      model_ref: "anthropic/claude-sonnet-4-6", http_egress: "restricted",
      package_domains: false, etag: "\"etag-1\"",
    },
    [`PATCH /v1/workspaces/${FIXTURE_UUIDV7}/fleets/${FIXTURE_UUIDV7}`]: {
      id: FIXTURE_UUIDV7, name: "scout", status: "active",
      model_ref: "anthropic/claude-sonnet-4-6", http_egress: "restricted",
      package_domains: true, etag: "\"etag-2\"",
    },
    [`POST /v1/tenants/me/mcp-servers`]: {
      id: FIXTURE_UUIDV7, slug: "linear-docs", display_name: "Linear Docs",
      endpoint_url: "https://mcp.linear.app/mcp", auth_kind: "bearer_secret",
      has_token: true, auth_header: null, enabled: true,
      cached_tool_count: 0, last_probed_at: null, last_probe_error: null,
      etag: "\"etag-mcp-1\"", created_at: "2026-10-19T00:00:00Z", updated_at: "2026-10-19T00:00:00Z",
    },
  }); });
  afterAll(async () => { if (stub) await stub.close(); });

  function requireStub(): CapturingStub {
    if (!stub) throw new Error("capturing stub not initialised");
    return stub;
  }
  function clear(): void { requireStub().captured.length = 0; }
  function apiEnv(extra?: Record<string, string>): Record<string, string> {
    return runEnv({ AGENTSFLEET_API_URL: requireStub().baseUrl, ...(extra ?? {}) });
  }

  it("fleet list --limit 25 --starting-after abc123 → GET .../fleets?starting_after=abc123&limit=25", async () => {
    clear();
    const result = await runFleetctl(["fleet", "list", "--limit", "25", "--starting-after", "abc123", "--json"], { env: apiEnv() });
    assert.equal(result.code, 0, `stderr=${result.stderr}`);
    const captured = requireStub().captured;
    const hit = captured.find((c) => c.url.includes("/fleets") && c.method === "GET");
    assert.ok(hit, `no /fleets GET captured: ${JSON.stringify(captured)}`);
    assert.match(hit.url, /[?&]limit=25(&|$)/);
    assert.match(hit.url, /[?&]starting_after=abc123(&|$)/);
  });

  it("fleet logs <id> --limit 50 → GET .../fleets/<id>/turns?limit=50", async () => {
    clear();
    const result = await runFleetctl(["fleet", "logs", FIXTURE_UUIDV7, "--limit", "50", "--json"], { env: apiEnv() });
    assert.equal(result.code, 0, `stderr=${result.stderr}`);
    const captured = requireStub().captured;
    const hit = captured.find((c) => c.url.includes(`/fleets/${FIXTURE_UUIDV7}/turns`));
    assert.ok(hit, `no per-fleet turns GET captured: ${JSON.stringify(captured)}`);
    assert.match(hit.url, /[?&]limit=50(&|$)/);
  });

  it("fleet turns <id> --limit 100 --since 2h --actor 'steer:*' → GET .../turns?actor=&since=&limit=", async () => {
    clear();
    const result = await runFleetctl(
      ["fleet", "turns", FIXTURE_UUIDV7, "--limit", "100", "--since", "2h", "--actor", "steer:*", "--json"],
      { env: apiEnv() },
    );
    assert.equal(result.code, 0, `stderr=${result.stderr}`);
    const captured = requireStub().captured;
    const hit = captured.find((c) => c.url.includes(`/fleets/${FIXTURE_UUIDV7}/turns`));
    assert.ok(hit, `no per-fleet turns GET captured: ${JSON.stringify(captured)}`);
    assert.match(hit.url, /[?&]limit=100(&|$)/);
    assert.match(hit.url, /[?&]since=2h(&|$)/);
    assert.match(hit.url, /[?&]actor=steer(%3A|:)\*/);
  });

  it("billing show --limit 5 --cursor xyz → GET .../billing/charges?limit=5&cursor=xyz", async () => {
    clear();
    const result = await runFleetctl(["usage", "show", "--limit", "5", "--cursor", "xyz", "--json"], { env: apiEnv() });
    assert.equal(result.code, 0, `stderr=${result.stderr}`);
    const captured = requireStub().captured;
    const charges = captured.find((c) => c.url.includes("/billing/charges"));
    assert.ok(charges, `no billing charges GET captured: ${JSON.stringify(captured)}`);
    // The limit counts raw charge records; the cursor is forwarded verbatim.
    assert.match(charges.url, /[?&]limit=5(&|$)/);
    assert.match(charges.url, /[?&]cursor=xyz(&|$)/);
  });

  it("tenant provider create --secret keyname --model gpt-x → PUT body has secret_ref + model", async () => {
    clear();
    const result = await runFleetctl(
      ["models", "use", "--secret", "keyname", "--model", "gpt-x", "--json"],
      { env: apiEnv() },
    );
    assert.equal(result.code, 0, `stderr=${result.stderr}`);
    const captured = requireStub().captured;
    const put = captured.find((c) => c.method === "PUT" && c.url.includes("/tenants/me/provider"));
    assert.ok(put, `no provider PUT captured: ${JSON.stringify(captured)}`);
    const body = JSON.parse(put.body) as { secret_ref?: string; model?: string };
    assert.equal(body.secret_ref, "keyname", `expected secret_ref=keyname in body; body=${put.body}`);
    assert.equal(body.model, "gpt-x", `expected model=gpt-x in body; body=${put.body}`);
  });

  it("mcp add linear-docs --url ... --credential linear-token → POST /v1/tenants/me/mcp-servers carries slug, url, auth_kind, token", async () => {
    clear();
    const result = await runFleetctl(
      ["mcp", "add", "linear-docs", "--url", "https://mcp.linear.app/mcp", "--name", "Linear Docs", "--credential", "linear-token", "--json"],
      { env: apiEnv() },
    );
    assert.equal(result.code, 0, `stderr=${result.stderr}`);
    const post = requireStub().captured.find((c) => c.method === "POST" && c.url.includes("/v1/tenants/me/mcp-servers"));
    assert.ok(post, `no mcp-servers POST captured: ${JSON.stringify(requireStub().captured)}`);
    const body = JSON.parse(post.body) as Record<string, unknown>;
    assert.equal(body.slug, "linear-docs");
    assert.equal(body.display_name, "Linear Docs");
    assert.equal(body.endpoint_url, "https://mcp.linear.app/mcp");
    assert.equal(body.auth_kind, "bearer_secret");
    assert.equal(body.token, "linear-token");
    assert.equal(body.enabled, true);
  });

  it("fleet network use <id> private --packages → PATCH .../fleets/<id> carries restricted + package_domains=true", async () => {
    clear();
    const result = await runFleetctl(
      ["fleet", "network", "use", FIXTURE_UUIDV7, "private", "--packages", "--json"],
      { env: apiEnv() },
    );
    assert.equal(result.code, 0, `stderr=${result.stderr}`);
    const patch = requireStub().captured.find((c) => c.method === "PATCH" && c.url.includes(`/fleets/${FIXTURE_UUIDV7}`));
    assert.ok(patch, `no fleet PATCH captured: ${JSON.stringify(requireStub().captured)}`);
    const body = JSON.parse(patch.body) as Record<string, unknown>;
    assert.equal(body.http_egress, "restricted");
    assert.equal(body.package_domains, true);
  });
});
