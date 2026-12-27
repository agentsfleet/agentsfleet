import { Schema } from "effect";
import { isValidId } from "@src/lib/id";
import { loadWorkspaces } from "@src/lib/state";
import { ACCEPTANCE_RUN_PREFIX } from "./constants.ts";
import { runFleetctl } from "./cli.js";

type Env = Readonly<Record<string, string>>;

const FleetPage = Schema.Struct({
  items: Schema.Array(Schema.Struct({ id: Schema.String.check(Schema.makeFilter(isValidId)), name: Schema.NonEmptyString })),
  next_cursor: Schema.NullOr(Schema.NonEmptyString),
});

export interface TeardownOptions {
  readonly workspaceId?: string;
  readonly runPrefix?: string;
}

export async function cleanWorkspaceFleets(env: Env, opts: TeardownOptions = {}): Promise<number> {
  // Fleet summaries omit workspace_id and delete always uses the local selection.
  const { current_workspace_id: workspace } = await loadWorkspaces(env);
  if (!isValidId(workspace) || (opts.workspaceId !== undefined && workspace !== opts.workspaceId)) {
    throw new Error("teardown requires the selected workspace to match the fixture");
  }
  const prefix = opts.runPrefix ?? ACCEPTANCE_RUN_PREFIX;
  if (!prefix) throw new Error("teardown requires a run prefix");
  const cursors = new Set<string>();
  const mine = new Set<string>();
  let cursor: string | null = null;
  for (;;) {
    const args = ["fleet", "list", "--workspace", workspace];
    if (cursor) args.push("--starting-after", cursor);
    const listed = await runFleetctl([...args, "--json"], { env });
    if (listed.code !== 0) throw new Error(`fleet list (teardown) exited ${listed.code}: ${listed.stderr.trim()}`);
    const page = Schema.decodeUnknownSync(FleetPage)(JSON.parse(listed.stdout));
    for (const row of page.items) if (row.name.startsWith(`${prefix}-`)) mine.add(row.id);
    cursor = page.next_cursor;
    if (cursor === null) break;
    if (cursors.has(cursor)) throw new Error("fleet list repeated a teardown cursor");
    cursors.add(cursor);
  }
  // Complete the read before changing the collection, including archived rows.
  for (const id of mine) await deleteFixtureFleet(env, id);
  return mine.size;
}

/**
 * Deletes the one fleet a spec recorded when it saved it. Delete removes a
 * fleet in any status, and a fleet already gone is not a teardown failure.
 */
export async function deleteFixtureFleet(env: Env, fleetId: string): Promise<void> {
  const removed = await runFleetctl(["fleet", "delete", fleetId, "--json"], { env });
  if (removed.code !== 0 && !/not.*found/i.test(removed.stderr)) {
    throw new Error(`teardown delete ${fleetId} exited ${removed.code}: ${removed.stderr.trim()}`);
  }
}
