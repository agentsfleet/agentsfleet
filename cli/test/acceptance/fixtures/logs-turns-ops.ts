import assert from "node:assert/strict";
import { Schema } from "effect";
import { isValidId } from "@src/lib/id";
import { instant } from "@src/lib/instant";
import { runFleetctl } from "./cli.js";
import { assertNoSecretLeak } from "./negatives.ts";

export const TURNS_COMMAND = ["fleet", "turns"] as const;
export const LOGS_COMMAND = ["fleet", "logs"] as const;
export const JSON_FLAG = "--json";
export const AGENT_FLAG = "--fleet";
export const LIMIT_FLAG = "--limit";

// One row forces a cursor hand-off between the two seeded turns.
const PAGE_LIMIT = 1;
const MAX_PAGES = 25;
const TurnPage = Schema.Struct({
  items: Schema.Array(Schema.Struct({
    turn_id: Schema.String.check(Schema.makeFilter(isValidId)),
    created_at: instant,
  })),
  next_cursor: Schema.NullOr(Schema.NonEmptyString),
});

export const decodeTurns = Schema.decodeUnknownSync(TurnPage);

export async function walkTurnsCursor(
  env: Readonly<Record<string, string>>, fleetId: string, token?: string,
): Promise<ReadonlySet<string>> {
  const cursors = new Set<string>();
  const ids = new Set<string>();
  let cursor: string | null = null;
  for (let page = 0; page < MAX_PAGES; page++) {
    const args = [...TURNS_COMMAND, fleetId, LIMIT_FLAG, String(PAGE_LIMIT)];
    if (cursor) args.push("--cursor", cursor);
    const result = await runFleetctl([...args, JSON_FLAG], { env });
    assertNoSecretLeak(result, token);
    assert.equal(result.code, 0, `turn page ${page} failed: ${result.stderr}`);
    const response = decodeTurns(JSON.parse(result.stdout));
    // next_cursor in rustd/crates/daemon/afd_turns/src/view/history/mod.rs
    // returns a cursor for every full page, including the last.
    if (cursor !== null && response.items.length === 0 && response.next_cursor === null) return ids;
    assert.equal(response.items.length, PAGE_LIMIT, `expected one turn on page ${page}`);
    for (const row of response.items) {
      assert.ok(!ids.has(row.turn_id), `repeated turn on page ${page}`);
      ids.add(row.turn_id);
    }
    cursor = response.next_cursor;
    if (cursor === null) return ids;
    assert.ok(!cursors.has(cursor), `repeated cursor on page ${page}`);
    cursors.add(cursor);
  }
  throw new Error(`turns did not finish paging within ${MAX_PAGES} pages`);
}
