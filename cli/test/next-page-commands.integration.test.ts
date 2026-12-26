// Every next-page command the CLI prints is run as it was printed: split by a
// real shell, handed back to the CLI, and answered by a mock that holds each
// route to the rules its daemon handler has.

import { describe, expect, test } from "bun:test";
import { runCli } from "../src/cli.ts";
import { bufferStream, cliEnv, withAuthedStateDir } from "./helpers-cli-state.ts";
import { jsonResponse, withMockApi, type MockRouteHandler } from "./helpers-mock-api.ts";
import { MODEL, RUNNER } from "./helpers-platform.ts";

const WS = "01900000-0000-7000-8000-0000000000a1";
const FLEET = "01900000-0000-7000-8000-0000000000f1";
const RUNNER_ID = RUNNER.id;
const CURSOR = "eyJ2IjoxfQ";
const HOUR_MS = 3_600_000;
const ago = (hours: number): string => new Date(Date.now() - hours * HOUR_MS).toISOString();

type Row = Record<string, unknown>;
const refusal = (detail: string) => jsonResponse(400, { error_code: "UZ-REQ-001", detail });

/** Two pages under one rule set: the second is reached only by `param`. */
const paged = (
  param: "cursor" | "starting_after", key: "items" | "models", first: Row[], second: Row[],
  refuse: (query: URLSearchParams) => string | undefined = () => undefined,
): MockRouteHandler => (_req, url) => {
  const query = url.searchParams;
  const broken = refuse(query);
  if (broken !== undefined) return refusal(broken);
  const cursor = query.get(param);
  if (cursor !== null && cursor !== CURSOR) return refusal("Invalid cursor format");
  return jsonResponse(200, { [key]: cursor === null ? first : second, total: null, next_cursor: cursor === null ? CURSOR : null });
};

/** The words a shell makes of a printed command. */
const words = (command: string): string[] =>
  Bun.spawnSync(["sh", "-c", `printf '%s\\n' ${command}`]).stdout.toString().trimEnd().split("\n");

/** Runs `args`, then the next-page command it printed. */
const follow = (path: string, route: MockRouteHandler, args: string[], others: Record<string, MockRouteHandler> = {}) =>
  withAuthedStateDir({ workspaceId: WS }, () =>
    withMockApi({ ...others, [`GET ${path}`]: route }, async (apiUrl, calls) => {
      const run = async (argv: string[]) => {
        const out = bufferStream();
        const err = bufferStream();
        out.stream.isTTY = true;
        const code = await runCli(argv, { stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl, NO_COLOR: "1" }) });
        return { code, text: out.read() + err.read() };
      };
      const first = await run(args);
      const command = /(agentsfleet (?:.*) --(?:cursor|starting-after)=\S+)/.exec(first.text)?.[1] ?? "";
      const [program, ...argv] = words(command);
      const second = await run(argv);
      const searches = calls.filter((call) => call.path === path).map((call) => new URLSearchParams(call.search));
      return { first, command, program, second, query: searches.at(-1) ?? new URLSearchParams() };
    }));

const fleetRow = (name: string) => ({ id: FLEET, name, status: "active", events_processed: "0", budget_used_nanos: "0", created_at: ago(1) });
const memory = (key: string) => ({ key, content: "terse", category: "core", updated_at: ago(1) });
const runnerRun = (id: string) => ({ id, fleet_id: FLEET, fleet_name: "scout", workspace_id: WS, destination: "available", turn_id: id,
  event_type: null, actor: null, outcome: "succeeded", kind: "fresh", failure_label: null, failure_detail: null, fencing_token: 1,
  provider: "p", model: "m", posture: "platform", metered_input_tokens: 0, metered_cached_tokens: 0, metered_output_tokens: 0,
  wall_ms: null, run_expires_at: ago(0), created_at: ago(1) });
const event = { id: RUNNER_ID, runner_id: RUNNER_ID, event_type: "runner_online", occurred_at: ago(1), metadata: {} };
const FLEETS = `/v1/workspaces/${WS}/fleets`;

describe("a printed next-page command runs as it is", () => {
  test.each([
    ["fleet list", FLEETS, "starting_after", "items", [fleetRow("one")], [fleetRow("two")],
      ["fleet", "list", "--workspace", WS, "--limit", "1"], { limit: "1" }],
    ["fleet logs", `${FLEETS}/${FLEET}/turns`, "cursor", "items", [{ status: "processed" }], [{ status: "waiting" }],
      ["fleet", "logs", "--fleet", FLEET, "--limit", "1"], { limit: "1" }],
    ["fleet memory list", `${FLEETS}/${FLEET}/memories`, "starting_after", "items", [memory("one")], [memory("two")],
      ["fleet", "memory", "list", "--fleet", FLEET, "--category", "core", "--limit", "1"], { limit: "1", category: "core" }],
    ["fleet memory search", `${FLEETS}/${FLEET}/memories`, "starting_after", "items", [memory("one")], [memory("two")],
      ["fleet", "memory", "search", "what's $HOME", "--fleet", FLEET, "--workspace", WS], { query: "what's $HOME" }],
    ["platform runners list", "/v1/admin/runners", "starting_after", "items", [RUNNER], [{ ...RUNNER, host_id: "two" }],
      ["platform", "runners", "list", "--limit", "1"], { limit: "1" }],
    ["runners list", "/v1/tenants/me/runners", "starting_after", "items", [RUNNER], [{ ...RUNNER, host_id: "two" }],
      ["runners", "list", "--limit", "1"], { limit: "1" }],
    ["platform models list", "/v1/admin/models", "starting_after", "models", [MODEL], [MODEL],
      ["platform", "models", "list", "--limit", "1"], { limit: "1" }],
    ["platform runners runs", `/v1/admin/runners/${RUNNER_ID}/runs`, "starting_after", "items", [runnerRun(RUNNER_ID)], [runnerRun(FLEET)],
      ["platform", "runners", "runs", RUNNER_ID, "--workspace", WS, "--fleet", "scout two", "--limit", "1"], { limit: "1", workspace_id: WS, fleet: "scout two" }],
  ] as const)("%s", async (name, path, param, key, first, second, args, filters) => {
    const read = await follow(path, paged(param, key, [...first], [...second]), [...args]);
    expect(read.first.code, read.first.text).toBe(0);
    expect(read.program).toBe("agentsfleet");
    expect(read.command).toStartWith(`agentsfleet ${name}`);
    expect(read.second.code, read.second.text).toBe(0);
    expect(Object.fromEntries(read.query)).toEqual({ ...filters, [param]: CURSOR });
    expect(read.second.text).not.toContain(CURSOR);
  });

  test("platform runners history keeps its window where the first page had it", async () => {
    // rustd/crates/daemon/afd_api_operator/src/handler/operator/query/mod.rs: `since` and `until` are
    // RFC 3339 instants, and both may stand beside `starting_after`.
    const instants = (query: URLSearchParams) => ["since", "until"].some((name) => /^\d+[smhd]$/.test(query.get(name) ?? ""))
      ? "since and until must be RFC 3339 instants" : undefined;
    const read = await follow(`/v1/admin/runners/${RUNNER_ID}/history`, paged("starting_after", "items", [event], [event], instants),
      ["platform", "runners", "history", RUNNER_ID, "--since", "2h", "--event-type", "runner_online"]);
    expect(read.second.code, read.second.text).toBe(0);
    expect(read.query.get("event_type")).toBe("runner_online");
    expect(read.query.get("starting_after")).toBe(CURSOR);
    expect(read.command).toContain(`--since=${read.query.get("since")}`);
  });

  test("usage show", async () => {
    const charge = { fleet_id: FLEET, turn_id: RUNNER_ID, charge_type: "receive", posture: "platform", model: "m",
      credit_deducted_nanos: "1", token_count_input: null, token_count_output: null, recorded_at: ago(1) };
    const read = await follow("/v1/tenants/me/billing/charges", paged("cursor", "items", [charge], [charge]),
      ["usage", "show", "--limit", "1"], { "GET /v1/tenants/me/billing": () => jsonResponse(200, { balance_nanos: "1", is_exhausted: false }) });
    expect(read.first.text).toContain(`More costs available. Next: agentsfleet usage show --limit=1 --cursor=${CURSOR}`);
    expect(read.second.code, read.second.text).toBe(0);
    expect(Object.fromEntries(read.query)).toEqual({ limit: "1", cursor: CURSOR });
  });
});

describe("fleet turns keeps its window across pages", () => {
  const path = `${FLEETS}/${FLEET}/turns`;
  const turn = (hours: number) => ({ created_at: ago(hours), status: "processed", actor: "webhook:github", response_text: `${hours} hours ago` });
  // rustd/crates/daemon/afd_api_tenant/src/handler/turn/query.rs, `Params::read`.
  const exclusive = (query: URLSearchParams) => query.has("since") && query.has("cursor") ? "since_and_cursor_mutually_exclusive" : undefined;
  const args = ["fleet", "turns", FLEET, "--actor", "webhook:*", "--limit", "2"];

  test.each([["2d"], [ago(48)]])("--since %s", async (since) => {
    const read = await follow(path, paged("cursor", "items", [turn(1), turn(2)], [turn(47), turn(49)], exclusive), [...args, "--since", since]);
    expect(read.first.code, read.first.text).toBe(0);
    expect(read.second.code, read.second.text).toBe(0);
    expect(Object.fromEntries(read.query)).toEqual({ actor: "webhook:*", limit: "2", cursor: CURSOR });
    expect(read.second.text).toContain("47 hours ago");
    expect(read.second.text).not.toContain("49 hours ago");
    expect(read.second.text).not.toContain("More:");
  });

  test("a window that ended with the page before says so, and JSON ends the walk there", async () => {
    const ended = await follow(path, paged("cursor", "items", [turn(1)], [turn(49)], exclusive), [...args, "--since", "2d"]);
    expect(ended.second.text).toContain("No more turns.");
    await withAuthedStateDir({ workspaceId: WS }, () =>
      withMockApi({ [`GET ${path}`]: () => jsonResponse(200, { items: [turn(47), turn(49)], next_cursor: CURSOR, total: null }) }, async (apiUrl) => {
        const out = bufferStream();
        const code = await runCli([...args, "--since", "2d", "--cursor", CURSOR, "--json"], {
          stdout: out.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
        });
        expect(code).toBe(0);
        const page = JSON.parse(out.read()) as { items: Array<{ response_text: string }>; next_cursor: null; total: null };
        expect(page.items.map((row) => row.response_text)).toEqual(["47 hours ago"]);
        expect(page.next_cursor).toBeNull();
      }));
  });

  test("a page wholly inside the window goes on to the next", async () => {
    const more: MockRouteHandler = (_req, url) => exclusive(url.searchParams)
      ? refusal("since_and_cursor_mutually_exclusive") : jsonResponse(200, { items: [turn(1)], next_cursor: CURSOR });
    const read = await follow(path, more, [...args, "--since", "2d"]);
    expect(read.second.text).toMatch(/More: agentsfleet fleet turns .* --since=\S+Z --limit=2 --cursor=/);
  });
});
