// `billing show` — charge rows folded into events. Receive and stage rows
// share an turn_id and must render as one row; this is the only part of the
// command with arithmetic in it.

import { describe, test, expect } from "bun:test";
import { Effect } from "effect";
import { billingShowEffectFromArgs } from "../src/commands/billing/billing.ts";
import { OUTPUT_FORMAT } from "../src/services/output.ts";
import { ServerError } from "../src/errors/index.ts";
import {
  BILLING_PATH,
  ONE_CENT_NANOS,
  TEST_CHARGE_NANOS,
  makeRecorder,
  outputLayer,
  credentialsLayer,
  httpClientLayer,
  configLayer,
  runWith,
  RECEIVE_ROW,
  STAGE_ROW,
} from "./helpers-billing-effect.ts";

describe("billingShowEffectFromArgs — grouped events and pagination", () => {
  test("groups receive+stage rows by turn_id and emits the table", async () => {
    const rec = makeRecorder();
    const program = billingShowEffectFromArgs({
      limit: undefined,
      cursor: undefined,
    }).pipe(
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer((path) => {
          if (path === BILLING_PATH) {
            return Effect.succeed({
              balance_nanos: String(500 * ONE_CENT_NANOS),
              is_exhausted: false,
            }) as Effect.Effect<unknown, ServerError>;
          }
          return Effect.succeed({
            items: [STAGE_ROW, RECEIVE_ROW],
          }) as Effect.Effect<unknown, ServerError>;
        }, rec),
      ),
      Effect.provide(outputLayer(rec)),
    );
    await runWith(program);
    const out = rec.stdout.join("\n");
    expect(out).toContain("Last 1 activity");
    expect(out).toContain("Balance  $5.00");
    expect(out).not.toContain("Stripe purchase");
    expect(out).toMatch(/TABLE:1/);
  });

  // Two fleets may legitimately hold one event id: the ledger's arbiter is
  // (turn_id, charge_type, fleet_id), so the id alone stopped being an
  // identity. Grouping on it alone bills one fleet for another's work.
  test("two fleets sharing one event id render as two rows", async () => {
    const rec = makeRecorder();
    const FIRST = "01990000-0000-7000-8000-0000000000a1";
    const SECOND = "01990000-0000-7000-8000-0000000000a2";
    const SHARED_TURN = "1760000000000-1";
    const program = billingShowEffectFromArgs({
      limit: undefined,
      cursor: undefined,
    }).pipe(
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer((path) => {
          if (path === BILLING_PATH) {
            return Effect.succeed({
              balance_nanos: String(471 * ONE_CENT_NANOS),
              is_exhausted: false,
            }) as Effect.Effect<unknown, ServerError>;
          }
          return Effect.succeed({
            items: [
              { ...RECEIVE_ROW, fleet_id: FIRST, turn_id: SHARED_TURN },
              { ...RECEIVE_ROW, fleet_id: SECOND, turn_id: SHARED_TURN },
              { ...STAGE_ROW, fleet_id: FIRST, turn_id: SHARED_TURN },
            ],
          }) as Effect.Effect<unknown, ServerError>;
        }, rec),
      ),
      Effect.provide(outputLayer(rec)),
    );

    await runWith(program);
    const rows = rec.tables[0] ?? [];
    expect(rows).toHaveLength(2);
    expect(rows.every((row) => row["turn_id"] === SHARED_TURN)).toBe(true);
    // The first fleet's receive and stage charges combine into its own row and
    // stop there. Grouping by the event alone would have produced ONE row
    // totalling all three, which is one fleet billed for another's work.
    const totals = rows.map((row) => row["total"]).sort();
    expect(totals).toEqual(["$0.01", "$0.03"]);
  });

  test("--json emits balance + grouped events + next_cursor", async () => {
    const rec = makeRecorder();
    const program = billingShowEffectFromArgs({
      limit: undefined,
      cursor: undefined,
    }).pipe(
      Effect.provide(configLayer({ jsonMode: true })),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer((path) => {
          if (path === BILLING_PATH) {
            return Effect.succeed({
              balance_nanos: String(250 * ONE_CENT_NANOS),
              is_exhausted: false,
            }) as Effect.Effect<unknown, ServerError>;
          }
          return Effect.succeed({
            items: [RECEIVE_ROW, STAGE_ROW],
            next_cursor: "tok_for_page_2",
          }) as Effect.Effect<unknown, ServerError>;
        }, rec),
      ),
      Effect.provide(outputLayer(rec, OUTPUT_FORMAT.json)),
    );
    await runWith(program);
    const body = JSON.parse(rec.stdout[0] ?? "{}") as {
      balance_nanos: string;
      is_exhausted: boolean;
      events: Array<{
        turn_id: string;
        receive_nanos: string;
        stage_nanos: string;
        total_nanos: string;
        token_count_input: number;
        token_count_output: number;
      }>;
      next_cursor: string | null;
    };
    expect(body.balance_nanos).toBe(String(250 * ONE_CENT_NANOS));
    expect(body.is_exhausted).toBe(false);
    expect(body.events).toHaveLength(1);
    const ev = body.events[0];
    if (!ev) throw new Error("expected grouped event");
    expect(ev.turn_id).toBe("evt_1");
    expect(ev.receive_nanos).toBe(String(ONE_CENT_NANOS));
    expect(ev.stage_nanos).toBe(String(2 * ONE_CENT_NANOS));
    expect(ev.total_nanos).toBe(String(3 * ONE_CENT_NANOS));
    expect(ev.token_count_input).toBe(820);
    expect(ev.token_count_output).toBe(1040);
    expect(body.next_cursor).toBe("tok_for_page_2");
  });

  test("groups all records returned on the bounded server page", async () => {
    const rec = makeRecorder();
    const items: Array<Record<string, unknown>> = [];
    for (const eid of ["evt_a", "evt_b", "evt_c"]) {
      items.push({ ...RECEIVE_ROW, turn_id: eid, recorded_at: new Date(items.length).toISOString() });
      items.push({ ...STAGE_ROW, turn_id: eid, recorded_at: new Date(items.length).toISOString() });
    }
    const program = billingShowEffectFromArgs({
      limit: "2",
      cursor: undefined,
    }).pipe(
      Effect.provide(configLayer({ jsonMode: true })),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer((path) => {
          if (path === BILLING_PATH) {
            return Effect.succeed({
              balance_nanos: String(TEST_CHARGE_NANOS * ONE_CENT_NANOS),
              is_exhausted: false,
            }) as Effect.Effect<unknown, ServerError>;
          }
          return Effect.succeed({ items: items.slice(0, 2) }) as Effect.Effect<unknown, ServerError>;
        }, rec),
      ),
      Effect.provide(outputLayer(rec, OUTPUT_FORMAT.json)),
    );
    await runWith(program);
    const body = JSON.parse(rec.stdout[0] ?? "{}") as {
      events: Array<unknown>;
    };
    expect(body.events).toHaveLength(1);
  });

  test("surfaces next_cursor in text mode footer", async () => {
    const rec = makeRecorder();
    const program = billingShowEffectFromArgs({
      limit: undefined,
      cursor: undefined,
    }).pipe(
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer((path) => {
          if (path === BILLING_PATH) {
            return Effect.succeed({
              balance_nanos: String(100 * ONE_CENT_NANOS),
              is_exhausted: false,
            }) as Effect.Effect<unknown, ServerError>;
          }
          return Effect.succeed({
            items: [RECEIVE_ROW, STAGE_ROW],
            next_cursor: "next_token_xyz",
          }) as Effect.Effect<unknown, ServerError>;
        }, rec),
      ),
      Effect.provide(outputLayer(rec)),
    );
    await runWith(program);
    expect(rec.stdout.join("\n")).toMatch(
      /More costs available\. Next: agentsfleet usage show .*--cursor=next_token_xyz/,
    );
  });
});
