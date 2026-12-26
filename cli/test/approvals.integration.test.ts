import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import { bufferStream, withAuthedStateDir, cliEnv } from "./helpers-cli-state.ts";
import { withMockApi, jsonResponse, type MockRoutes } from "./helpers-mock-api.ts";

const WS_ID = "01900000-0000-7000-8000-00000067e210";
const FLEET_ID = "01900000-0000-7000-8000-0000007670f7";
const OTHER_FLEET_ID = "01900000-0000-7000-8000-0000007670f8";
const GATE_ID = "01900000-0000-7000-8000-000000099a01";
const OTHER_GATE_ID = "01900000-0000-7000-8000-000000099a02";
const APPROVALS = `/v1/workspaces/${WS_ID}/approvals`;

const BLAST =
  "up to 32 write-credential requests, one branch, and one draft Pull Request in the bound repository";

// A kind other than the access card. It is deliberately not the retired write
// kind: the daemon raises no such card any longer, so a fixture spelling it
// would pin the client against a row the API cannot emit.
const gate = (overrides: Record<string, unknown> = {}) => ({
  gate_id: GATE_ID,
  fleet_id: FLEET_ID,
  fleet_name: "pr-reviewer",
  gate_type: "destructive_action",
  tool_name: "chat",
  status: "pending",
  proposed_action: "open a pull request",
  blast_radius: BLAST,
  created_at: "2023-11-14T22:13:20Z",
  ...overrides,
});

const authedScope = <T>(fn: (stateDir: string) => Promise<T>): Promise<T> =>
  withAuthedStateDir({ workspaceId: WS_ID, sessionId: "sess_approvals" }, fn);

/** A mock that narrows the way the daemon does, so a client that stopped
 *  filtering server-side would fail here rather than quietly pass. */
const daemonLike = (all: ReadonlyArray<Record<string, unknown>>): MockRoutes => ({
  [`GET ${APPROVALS}`]: (_req, url) => {
    const fleetId = url.searchParams.get("fleet_id");
    const status = url.searchParams.get("status");
    const items = all.filter(
      (row) =>
        (fleetId === null || row.fleet_id === fleetId) &&
        (status === null || row.status === status),
    );
    return jsonResponse(200, { items, next_cursor: null });
  },
});

const run = (routes: MockRoutes, args: ReadonlyArray<string>) =>
  authedScope(() =>
    withMockApi(routes, async (apiUrl, calls) => {
      const out = bufferStream();
      const err = bufferStream();
      const code = await runCli([...args], {
        stdout: out.stream,
        stderr: err.stream,
        env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
      });
      return { code, out: out.read(), err: err.read(), calls };
    }),
  );

describe("approvals commands", () => {
  test("approvals list renders every gate with its kind and status", async () => {
    const { code, out, calls } = await run(
      {
        [`GET ${APPROVALS}`]: () =>
          jsonResponse(200, {
            items: [
              gate(),
              gate({ gate_id: OTHER_GATE_ID, status: "approved", gate_type: "access_restore" }),
            ],
          }),
      },
      ["fleet", "approvals", "list"],
    );
    expect(code).toBe(0);
    expect(out).toContain(GATE_ID);
    expect(out).toContain(OTHER_GATE_ID);
    expect(out).toContain("destructive_action");
    expect(out).toContain("access_restore");
    expect(out).toContain("pending");
    expect(out).toContain("approved");
    // A pending gate earns the line naming the command that clears it.
    expect(out).toContain("agentsfleet fleet approvals approve");
    expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([`GET ${APPROVALS}`]);
  });

  test("approvals list --fleet shows only that Fleet's gates", async () => {
    // The daemon narrows, not the client: `fleet_id` is its own query
    // parameter. A client-side filter would only ever see what the first
    // page happened to carry.
    const { code, out, calls } = await run(
      daemonLike([
        gate(),
        gate({ gate_id: OTHER_GATE_ID, fleet_id: OTHER_FLEET_ID, fleet_name: "other" }),
      ]),
      ["fleet", "approvals", "list", "--fleet", FLEET_ID],
    );
    expect(code).toBe(0);
    expect(out).toContain(GATE_ID);
    expect(out).not.toContain(OTHER_GATE_ID);
    expect(calls[0]?.search).toContain(`fleet_id=${FLEET_ID}`);
  });

  test("approvals list on an empty inbox says so and prints no table", async () => {
    const { code, out } = await run(
      { [`GET ${APPROVALS}`]: () => jsonResponse(200, { items: [] }) },
      ["fleet", "approvals", "list"],
    );
    expect(code).toBe(0);
    expect(out).toContain("No approval gates in this workspace.");
    expect(out).not.toContain("GATE");
  });

  test("approvals show prints the blast radius in full", async () => {
    const { code, out, calls } = await run(
      { [`GET ${APPROVALS}/${GATE_ID}`]: () => jsonResponse(200, gate()) },
      ["fleet", "approvals", "show", GATE_ID],
    );
    expect(code).toBe(0);
    // Untruncated: a person decides on this sentence, so a column width
    // must never be what removes half of it.
    expect(out).toContain(BLAST);
    expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
      `GET ${APPROVALS}/${GATE_ID}`,
    ]);
  });

  test.each([
    {
      label: "approvals approve POSTs to the approve segment",
      verb: "approve",
      outcome: "approved",
      absent: null,
    },
    {
      label: "approvals deny POSTs to the deny segment",
      verb: "deny",
      outcome: "denied",
      absent: null,
    },
    {
      // The gate was denied by someone else first. Approving it again must not
      // print "approved" — the daemon answers with the decision in force, and
      // that is what the operator is told.
      label: "a second decision reports the outcome that stands",
      verb: "approve",
      outcome: "denied",
      absent: "approved",
    },
  ])("$label", async ({ verb, outcome, absent }) => {
    const route = `POST ${APPROVALS}/${GATE_ID}/${verb}`;
    const { code, out, calls } = await run(
      { [route]: () => jsonResponse(200, { gate_id: GATE_ID, outcome }) },
      ["fleet", "approvals", verb, GATE_ID],
    );
    expect(code).toBe(0);
    expect(out).toContain(outcome);
    if (absent !== null) expect(out).not.toContain(absent);
    expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([route]);
  });

  test("a refused decision renders the daemon's own sentence and exits 3", async () => {
    const { code, err } = await run(
      {
        [`POST ${APPROVALS}/${GATE_ID}/approve`]: () =>
          jsonResponse(409, {
            error_code: "UZ-APPROVAL-002",
            detail: "gate already resolved",
            user_message: "That gate was already decided. Run `agentsfleet fleet approvals show` to see who decided it.",
          }),
      },
      ["fleet", "approvals", "approve", GATE_ID],
    );
    expect(code).toBe(3);
    // The human sentence, not the log-shaped `detail`.
    expect(err).toContain("That gate was already decided.");
  });
});

describe("approvals — machine surface", () => {
  test.each([
    {
      label: "approvals list --json emits the gates under items",
      routes: { [`GET ${APPROVALS}`]: () => jsonResponse(200, { items: [gate()] }) } as MockRoutes,
      args: ["fleet", "approvals", "list", "--json"],
      check: (parsed: Record<string, unknown>) => {
        const items = parsed.items as Array<{ gate_id: string }>;
        expect(items[0]?.gate_id).toBe(GATE_ID);
      },
    },
    {
      label: "approvals list --json --fleet narrows the emitted set",
      routes: daemonLike([
        gate(),
        gate({ gate_id: OTHER_GATE_ID, fleet_id: OTHER_FLEET_ID }),
      ]),
      args: ["fleet", "approvals", "list", "--json", "--fleet", FLEET_ID],
      check: (parsed: Record<string, unknown>) => {
        expect(parsed.items as unknown[]).toHaveLength(1);
      },
    },
    {
      label: "approvals show --json emits the gate verbatim",
      routes: { [`GET ${APPROVALS}/${GATE_ID}`]: () => jsonResponse(200, gate()) } as MockRoutes,
      args: ["fleet", "approvals", "show", "--json", GATE_ID],
      check: (parsed: Record<string, unknown>) => {
        expect(parsed.blast_radius).toBe(BLAST);
      },
    },
    {
      label: "approvals approve --json emits the resolution the daemon returned",
      routes: {
        [`POST ${APPROVALS}/${GATE_ID}/approve`]: () =>
          jsonResponse(200, { gate_id: GATE_ID, outcome: "approved", resolved_by: "user_1" }),
      } as MockRoutes,
      args: ["fleet", "approvals", "approve", "--json", GATE_ID],
      check: (parsed: Record<string, unknown>) => {
        expect(parsed.outcome).toBe("approved");
        expect(parsed.resolved_by).toBe("user_1");
      },
    },
  ])("$label", async ({ routes, args, check }) => {
    const { code, out } = await run(routes, args);
    expect(code).toBe(0);
    check(JSON.parse(out) as Record<string, unknown>);
  });
});

describe("approvals — degraded daemon answers", () => {
  test("a gate missing optional fields renders placeholders, never 'undefined'", async () => {
    const { code, out } = await run(
      {
        [`GET ${APPROVALS}/${GATE_ID}`]: () =>
          jsonResponse(200, { gate_id: GATE_ID, status: "pending" }),
      },
      ["fleet", "approvals", "show", GATE_ID],
    );
    expect(code).toBe(0);
    expect(out).toContain("—");
    expect(out).not.toContain("undefined");
    expect(out).not.toContain("null");
  });

  test("a list row missing a fleet name falls back to its identifier", async () => {
    const { out } = await run(
      {
        [`GET ${APPROVALS}`]: () =>
          jsonResponse(200, { items: [gate({ fleet_name: null })] }),
      },
      ["fleet", "approvals", "list"],
    );
    expect(out).toContain(FLEET_ID);
  });
});

describe("approvals — a gate past the first page", () => {
  test("list follows next_cursor, so page two is not silently dropped", async () => {
    // The failure this prevents: a workspace with more gates than one page
    // reports "nothing waiting" for a Fleet whose gate sits on page two,
    // which reads exactly like a healthy Fleet.
    const SECOND_PAGE_GATE = "01900000-0000-7000-8000-000000099b01";
    const CURSOR = "cursor-page-2";
    const { code, out, calls } = await run(
      {
        [`GET ${APPROVALS}`]: (_req, url) =>
          url.searchParams.get("cursor") === CURSOR
            ? jsonResponse(200, {
                items: [gate({ gate_id: SECOND_PAGE_GATE })],
                next_cursor: null,
              })
            : jsonResponse(200, { items: [gate()], next_cursor: CURSOR }),
      },
      ["fleet", "approvals", "list"],
    );
    expect(code).toBe(0);
    expect(out).toContain(GATE_ID);
    expect(out).toContain(SECOND_PAGE_GATE);
    expect(calls).toHaveLength(2);
    expect(calls[1]?.search).toContain(`cursor=${CURSOR}`);
  });
});

describe("approvals show — who decided it", () => {
  test.each([
    {
      // api-dev answers `resolved_by_name: ""` with a populated `resolved_by`.
      // Rendering only the display name showed `—` for a gate a person had
      // demonstrably decided.
      label: "falls back to the subject when the daemon has no display name",
      overrides: {
        status: "approved",
        resolved_by_name: "",
        resolved_by: "user_3HizL5hdEfQ9Gy4e6Qsuq9nkKCu",
      },
      expected: "user_3HizL5hdEfQ9Gy4e6Qsuq9nkKCu",
      absent: /resolved_by\s+·\s+—/,
    },
    {
      label: "prefers the display name when the daemon has one",
      overrides: { resolved_by_name: "Indy", resolved_by: "user_x" },
      expected: "Indy",
      absent: /user_x/,
    },
    {
      label: "an undecided gate still shows the em dash, not an empty cell",
      overrides: { resolved_by_name: "", resolved_by: "" },
      expected: "—",
      absent: null,
    },
  ])("$label", async ({ overrides, expected, absent }) => {
    const { code, out } = await run(
      { [`GET ${APPROVALS}/${GATE_ID}`]: () => jsonResponse(200, gate(overrides)) },
      ["fleet", "approvals", "show", GATE_ID],
    );
    expect(code).toBe(0);
    expect(out).toContain(expected);
    if (absent !== null) expect(out).not.toMatch(absent);
    // A gate waits for its decision; there is no time limit to print.
    expect(out).not.toMatch(/expire|deadline/i);
  });
});
