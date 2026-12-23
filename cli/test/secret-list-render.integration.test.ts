// `agentsfleet secrets list` renders like every other list in the surface.
//
// It printed two space-separated fields and a raw epoch integer, so the one
// list a person reads while handling credentials was the one that looked
// nothing like `api-key list` or `grant list`. The JSON shape is unchanged —
// only the human rendering moved.

import { describe, test, expect } from "bun:test";
import { stripVTControlCharacters } from "node:util";

import { runCli } from "../src/cli.ts";
import { bufferStream, withAuthedStateDir, cliEnv } from "./helpers-cli-state.ts";
import { withMockApi, jsonResponse, type MockRoutes } from "./helpers-mock-api.ts";

const WS_ID = "01900000-0000-7000-8000-00000067e210";
const SECRETS = `/v1/workspaces/${WS_ID}/secrets`;
const CREATED_AT = "2023-11-14T22:13:20Z";

const routes: MockRoutes = {
  [`GET ${SECRETS}`]: () =>
    jsonResponse(200, {
      secrets: [
        { name: "github", created_at: CREATED_AT, kind: "custom_secret" },
        { name: "fireworks", created_at: CREATED_AT, kind: "provider_key" },
        { name: "no-kind", created_at: null },
      ],
    }),
};

const authedScope = <T>(fn: (stateDir: string) => Promise<T>): Promise<T> =>
  withAuthedStateDir({ workspaceId: WS_ID, sessionId: "sess_secret_list" }, fn);

const run = (
  mockRoutes: MockRoutes,
  args: string[],
  opts: { ttyColumns?: number; env?: NodeJS.ProcessEnv } = {},
) =>
  authedScope(() =>
    withMockApi(mockRoutes, async (apiUrl) => {
      const out = bufferStream();
      const err = bufferStream();
      if (opts.ttyColumns !== undefined) {
        Object.assign(out.stream, { isTTY: true, columns: opts.ttyColumns });
      }
      const code = await runCli(args, {
        stdout: out.stream,
        stderr: err.stream,
        env: cliEnv({ AGENTSFLEET_API_URL: apiUrl, ...opts.env }),
      });
      return { code, out: out.read(), err: err.read() };
    }),
  );

describe("secret list rendering", () => {
  test("prints header, kinds, relative ages (never bare epoch), and em dash for missing fields", async () => {
    const { code, out } = await run(routes, ["secrets", "list"]);
    expect(code).toBe(0);
    expect(out).toContain("NAME");
    expect(out).toContain("KIND");
    expect(out).toContain("AGO");
    expect(out).toContain("custom_secret");
    expect(out).toContain("provider_key");
    // The column reports how long ago, not when: the wire instant is
    // never what a reader is handed in the table.
    expect(out).toMatch(/\d+[smhdy]\b/);
    expect(out).not.toContain(CREATED_AT);
    expect(out).toContain("—");
    expect(out).not.toContain("undefined");
  });

  test.each(["text", "json"])("only listed metadata reaches %s output", async (format) => {
    // The vault list reads name, kind and created_at only. If a future row
    // shape carries bytes, this fails before a person's credential is echoed.
    const leaky: MockRoutes = {
      [`GET ${SECRETS}`]: () =>
        jsonResponse(200, {
          secrets: [
            {
              name: "github",
              created_at: CREATED_AT,
              kind: "custom_endpoint",
              provider: "openai-compatible",
              base_url: "https://models.example.test/v1",
              restricted_fleets: [{ id: WS_ID, name: "reviewer", value: "ghp_NESTED_VALUE" }],
              value: "ghp_THIS_MUST_NEVER_PRINT",
              data: { token: "ghp_ALSO_NEVER" },
            },
          ],
        }),
    };
    const { out, err } = await run(leaky, [
      "secrets",
      "list",
      ...(format === "json" ? ["--json"] : []),
    ]);
    const text = out + err;
    expect(text).not.toContain("ghp_THIS_MUST_NEVER_PRINT");
    expect(text).not.toContain("ghp_ALSO_NEVER");
    expect(text).not.toContain("ghp_NESTED_VALUE");
    if (format === "json") {
      expect(JSON.parse(out)).toEqual({
        secrets: [{
          name: "github",
          created_at: CREATED_AT,
          kind: "custom_endpoint",
          provider: "openai-compatible",
          base_url: "https://models.example.test/v1",
          restricted_fleets: [{ id: WS_ID, name: "reviewer" }],
        }],
      });
    }
  });

  test.each([112, 46])("a %i-column terminal shows all 15 names and the displayed count", async (columns) => {
    const secrets = Array.from({ length: 15 }, (_, index) => ({
      name: `fixture-secret-${index + 1}`,
      kind: "custom_secret",
      created_at: CREATED_AT,
    }));
    const { code, out } = await run(
      { [`GET ${SECRETS}`]: () => jsonResponse(200, { secrets }) },
      ["secrets", "list"],
      { ttyColumns: columns, env: { TERM: "xterm-256color" } },
    );
    expect(code).toBe(0);
    expect(out).toContain("\x1b[3m15 shown\x1b[0m");
    expect(out.match(/\x1b\[1mfixture-secret-\d+\x1b\[0m/gu)).toHaveLength(secrets.length);
    expect(stripVTControlCharacters(out).split("\n").every((line) => Bun.stringWidth(line) <= columns)).toBe(true);
    expect(out.includes("─")).toBe(columns === 112);
  });

  test("secret list --json keeps the key set unchanged", async () => {
    const { out } = await run(routes, ["secrets", "list", "--json"]);
    const parsed = JSON.parse(out) as { secrets: Array<Record<string, unknown>> };
    // The machine surface is the one thing this change must not move.
    expect(Object.keys(parsed)).toEqual(["secrets"]);
    expect(Object.keys(parsed.secrets[0] ?? {}).sort()).toEqual([
      "created_at",
      "kind",
      "name",
    ]);
  });
});

describe("status — a parked Fleet says so", () => {
  const FLEETS = `/v1/workspaces/${WS_ID}/fleets`;
  const APPROVALS = `/v1/workspaces/${WS_ID}/approvals`;
  const FLEET_ID = "01900000-0000-7000-8000-0000007670f7";

  const statusRoutes = (gates: unknown[]): MockRoutes => ({
    [`GET ${FLEETS}`]: () =>
      jsonResponse(200, {
        items: [
          {
            id: FLEET_ID,
            name: "pr-reviewer",
            status: "active",
            events_processed: "3",
            budget_used_nanos: "0",
          },
        ],
      }),
    [`GET ${APPROVALS}`]: () => jsonResponse(200, { items: gates }),
  });

  test("renders the waiting count and names the command that clears it", async () => {
    const gates = [
      { gate_id: "01900000-0000-7000-8000-000000099a01", fleet_id: FLEET_ID, status: "pending" },
    ];
    const { code, out } = await run(statusRoutes(gates), ["fleet", "status"]);
    expect(code).toBe(0);
    // `active` alone is what made a parked Fleet look healthy.
    expect(out).toContain("active");
    expect(out).toContain("Waiting");
    expect(out).toContain("agentsfleet fleet approvals list");
  });

  test("a Fleet with nothing waiting prints no approval hint", async () => {
    const { out } = await run(statusRoutes([]), ["fleet", "status"]);
    expect(out).not.toContain("agentsfleet fleet approvals list");
  });
});

describe("status — an unreadable approval inbox", () => {
  const FLEETS_PATH = `/v1/workspaces/${WS_ID}/fleets`;
  const APPROVALS_PATH = `/v1/workspaces/${WS_ID}/approvals`;

  test.each([
    {
      // Collapsing a failed read into 0 reports a parked Fleet as healthy —
      // the exact answer this column exists to stop. A 403 stands in for the
      // whole class; a timeout or a 500 reaches the same branch.
      label: "403 scope refusal renders the waiting count as unknown, never zero",
      status: 403,
      body: {
        error_code: "UZ-AUTH-004",
        detail: "insufficient scope",
        user_message: "This credential cannot read the approval inbox.",
      },
      extraAbsent: "Review with: agentsfleet fleet approvals list",
    },
    {
      // A timeout, a 500, and a scope refusal all reach the same branch, so the
      // line must name what happened and not why.
      label: "503 daemon outage reads the same, with no claim about credentials",
      status: 503,
      body: { error_code: "UZ-UNAVAILABLE-001", detail: "upstream unavailable" },
      extraAbsent: "credential",
    },
  ])("$label", async ({ status, body, extraAbsent }) => {
    const { code, out } = await run(
      {
        [`GET ${FLEETS_PATH}`]: () =>
          jsonResponse(200, {
            items: [{
              id: "01900000-0000-7000-8000-0000007670f7",
              name: "pr-reviewer",
              status: "active",
              events_processed: "3",
              budget_used_nanos: "0",
            }],
          }),
        [`GET ${APPROVALS_PATH}`]: () => jsonResponse(status, body),
      },
      ["fleet", "status"],
    );
    // `status` still succeeds — the Fleet rows are readable and useful.
    expect(code).toBe(0);
    expect(out).toContain("pr-reviewer");
    expect(out).toMatch(/Waiting\s+·\s+—/);
    expect(out).not.toMatch(/Waiting\s+·\s+0/);
    expect(out).toContain("agentsfleet fleet approvals list");
    expect(out).not.toContain("approval:read");
    expect(out).not.toContain(extraAbsent);
  });
});
