import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import { TURN_LIST_INVALID } from "../src/commands/fleet/read.ts";
import { bufferStream, withAuthedStateDir, cliEnv } from "./helpers-cli-state.ts";
import { withMockApi, jsonResponse, type MockRoutes } from "./helpers-mock-api.ts";

const WS_ID = "01900000-0000-7000-8000-0000005e4e71";
const FLEET_ID = "01900000-0000-7000-8000-0000005e4e72";
const TURNS_ROUTE = `GET /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/turns`;
const authedScope = <T>(fn: (stateDir: string) => Promise<T>): Promise<T> =>
  withAuthedStateDir({ workspaceId: WS_ID, sessionId: "sess_events" }, fn);

const run = (routes: MockRoutes, args: string[]) =>
  authedScope(() =>
    withMockApi(routes, async (apiUrl, calls) => {
      const out = bufferStream();
      const err = bufferStream();
      const code = await runCli(args, {
        stdout: out.stream,
        stderr: err.stream,
        env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
      });
      return { code, out: out.read(), err: err.read(), calls };
    }),
  );

describe("turns — happy path (human output)", () => {
  test("`turns <fleet_id>` prints section header + one row per turn with all status variants and sends no extra query params", async () => {
    const { code, out, calls } = await run(
      {
        [TURNS_ROUTE]: () =>
          jsonResponse(200, {
            items: [
              { created_at: "2023-11-14T22:13:20Z", actor: "user", status: "processed", response_text: "Hello." },
              { created_at: "2023-11-14T22:14:20Z", actor: "fleet", status: "fleet_error", response_text: "Boom." },
              { created_at: "2023-11-14T22:15:20Z", actor: "gate", status: "gate_blocked", response_text: null },
              { created_at: "2023-11-14T22:16:20Z", actor: "sys", status: "pending_custom", response_text: "" },
            ],
            next_cursor: null,
          }),
      },
      ["fleet", "turns", FLEET_ID],
    );
    expect(code).toBe(0);
    expect(out).toMatch(/turns/i);
    expect(out).toContain("user");
    expect(out).toContain("fleet");
    expect(out).toContain("gate");
    expect(out).toContain("processed");
    expect(out).toContain("fleet_error");
    expect(out).toContain("gate_blocked");
    // unknown status passes through as dimmed text (not dropped)
    expect(out).toContain("pending_custom");
    expect(out).toContain("Hello.");
    expect(out).toContain("Boom.");
    // ISO-8601 timestamp rendered from epoch ms
    expect(out).toMatch(/\d{4}-\d{2}-\d{2}T/);
    // omitting optional flags sends no limit and no extra params
    const search = calls[0]?.search ?? "";
    expect(search).not.toContain("limit=");
    expect(search).not.toContain("actor=");
    expect(search).not.toContain("since=");
    expect(search).not.toContain("cursor=");
  });

  test("`turns <fleet_id>` with next_cursor prints pagination hint", async () => {
    const { code, out } = await run(
      {
        [TURNS_ROUTE]: () =>
          jsonResponse(200, {
            items: [{ created_at: "2023-11-14T22:13:20Z", actor: "user", status: "processed", response_text: "ok" }],
            next_cursor: "cur_abc123",
          }),
      },
      ["fleet", "turns", FLEET_ID],
    );
    expect(code).toBe(0);
    expect(out).toContain("--cursor=cur_abc123");
    expect(out).toContain(FLEET_ID);
  });

  test("`turns <fleet_id>` with empty items prints no-turns message", async () => {
    const { code, out, calls } = await run(
      { [TURNS_ROUTE]: () => jsonResponse(200, { items: [], next_cursor: null }) },
      ["fleet", "turns", FLEET_ID],
    );
    expect(code).toBe(0);
    expect(out).toMatch(/no turns yet/i);
    expect(calls[0]?.path).toBe(`/v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/turns`);
  });

  test("missing items field (undefined envelope) is treated as empty", async () => {
    const { code, out } = await run(
      { [TURNS_ROUTE]: () => jsonResponse(200, {}) },
      ["fleet", "turns", FLEET_ID],
    );
    expect(code).toBe(0);
    expect(out).toMatch(/no turns yet/i);
  });

  test("null created_at and null actor both render as em-dash", async () => {
    const { code, out } = await run(
      {
        [TURNS_ROUTE]: () =>
          jsonResponse(200, {
            items: [{ created_at: null, actor: null, status: null, response_text: "msg" }],
            next_cursor: null,
          }),
      },
      ["fleet", "turns", FLEET_ID],
    );
    expect(code).toBe(0);
    // null created_at + null actor + null status all render "—"
    expect(out).toContain("—");
  });

  test("long response_text is truncated to 80-char preview with ellipsis", async () => {
    const longText = "A".repeat(200);
    const { code, out } = await run(
      {
        [TURNS_ROUTE]: () =>
          jsonResponse(200, {
            items: [{ created_at: "2023-11-14T22:13:20Z", actor: "user", status: "processed", response_text: longText }],
            next_cursor: null,
          }),
      },
      ["fleet", "turns", FLEET_ID],
    );
    expect(code).toBe(0);
    expect(out).not.toContain(longText);
    expect(out).toContain("…");
  });
});

describe("turns — query parameter forwarding", () => {
  test("--actor and --limit are forwarded with a window or a cursor, never both", async () => {
    // The API refuses the pair; a page from a cursor is cut to the window here.
    for (const [where, sent] of [[["--since", "2h"], "since=2h"], [["--cursor", "tok_xyz"], "cursor=tok_xyz"],
      [["--since", "2h", "--cursor", "tok_xyz"], "cursor=tok_xyz"]] as const) {
      const { calls } = await run(
        { [TURNS_ROUTE]: () => jsonResponse(200, { items: [], next_cursor: null }) },
        ["fleet", "turns", FLEET_ID, "--actor", "user", ...where, "--limit", "10"],
      );
      expect(calls[0]?.search).toBe(`?limit=10&actor=user&${sent}`);
    }
  });
});

describe("turns — JSON output", () => {
  test("`turns <fleet_id> --json` emits raw API envelope to stdout", async () => {
    const envelope = {
      items: [{ created_at: "2023-11-14T22:13:20Z", actor: "user", status: "processed", response_text: "hi" }],
      next_cursor: "c2",
    };
    const { code, out } = await run(
      { [TURNS_ROUTE]: () => jsonResponse(200, envelope) },
      ["fleet", "turns", FLEET_ID, "--json"],
    );
    expect(code).toBe(0);
    const parsed = JSON.parse(out) as typeof envelope;
    expect(parsed.items).toHaveLength(1);
    expect(parsed.next_cursor).toBe("c2");
  });

  test("global `--json` flag also triggers JSON output mode", async () => {
    const { code, out } = await run(
      { [TURNS_ROUTE]: () => jsonResponse(200, { items: [{ actor: "fleet", status: "processed" }], next_cursor: null }) },
      ["--json", "fleet", "turns", FLEET_ID],
    );
    expect(code).toBe(0);
    const parsed = JSON.parse(out) as { items: unknown[]; next_cursor: string | null };
    expect(parsed.items).toBeDefined();
  });
});

describe("turns — API error paths", () => {
  test.each([
    { status: 401, code: "UZ-AUTH-003", detail: "Token expired", requestId: "req_ev_401" },
    { status: 500, code: "UZ-INTERNAL-001", detail: "Database unavailable", requestId: "req_ev_500" },
  ])("API $status ($code) surfaces error code on stderr and exits non-zero", async ({ status, code: errorCode, detail, requestId }) => {
    const { code, err } = await run(
      { [TURNS_ROUTE]: () => jsonResponse(status, { error_code: errorCode, detail, request_id: requestId }) },
      ["fleet", "turns", FLEET_ID],
    );
    expect(code).not.toBe(0);
    expect(err).toContain(errorCode);
  });

  test.each([
    { items: "none", next_cursor: null },
    { items: [{ created_at: 1700000000000, actor: "user" }], next_cursor: null },
    { items: [], next_cursor: 7 },
  ])("a page of another shape is refused by its own code, not shown: %j", async (page) => {
    const { code, out, err } = await run({ [TURNS_ROUTE]: () => jsonResponse(200, page) }, ["fleet", "turns", FLEET_ID, "--json"]);
    expect(code).toBe(3);
    expect(out).toBe("");
    expect(err).toContain(TURN_LIST_INVALID);
  });
});
