// Line-coverage backfill for workspace-guards.ts. `requireWorkspaceId` is
// normally reached through workspace-scoped command handlers, so its
// no-workspace-selected failure arm (the ConfigError block) never fires as a
// callable unit. These tests invoke the exported Effect directly with an
// in-memory Workspaces layer, exercising both the failure arm and the
// success return for branch contrast.

import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Option } from "effect";
import { requireWorkspaceId, resolveWorkspaceId } from "../src/commands/workspace/guards.ts";
import {
  Workspaces,
  type WorkspacesValue,
} from "../src/services/workspaces.ts";
import { ConfigError } from "../src/errors/index.ts";

const WS_ID = "0195b4ba-8d3a-7f13-8abc-000000000010";
const NO_WORKSPACE_DETAIL = "no workspace selected";

const provideWorkspaces = (value: WorkspacesValue) =>
  Effect.provideService(
    requireWorkspaceId,
    Workspaces,
    Workspaces.of({
      load: Effect.succeed(value),
      save: () => Effect.void,
    }),
  );

const runFailure = async (
  exit: Exit.Exit<string, unknown>,
): Promise<ConfigError> => {
  if (Exit.isSuccess(exit)) throw new Error("expected failure");
  const failure = Option.getOrNull(Cause.findErrorOption(exit.cause));
  if (!(failure instanceof ConfigError)) {
    throw new Error("expected ConfigError in cause");
  }
  return failure;
};

describe("requireWorkspaceId", () => {
  // The suggestion is shared by every workspace-scoped command, so it may only
  // name routes every one of them has (no `--workspace` flag).
  test.each([null, ""])("fails with ConfigError when current_workspace_id is %j", async (currentWorkspaceId) => {
    const program = provideWorkspaces({
      current_workspace_id: currentWorkspaceId,
      items: [{ workspace_id: WS_ID, name: "main", created_at: "1970-01-01T00:00:00.001Z" }],
    });
    const exit = await Effect.runPromiseExit(program);
    const failure = await runFailure(exit);
    expect(failure).toBeInstanceOf(ConfigError);
    expect(failure.detail).toBe(NO_WORKSPACE_DETAIL);
    expect(failure.message).toContain(NO_WORKSPACE_DETAIL);
    expect(failure.message).toContain("Suggestion:");
    expect(failure.suggestion).toContain("workspace create <name>");
    expect(failure.suggestion).toContain("agentsfleet workspace use <id>");
    expect(failure.suggestion).not.toMatch(/--\w/);
  });

  test("returns the current workspace id when one is selected", async () => {
    const program = provideWorkspaces({
      current_workspace_id: WS_ID,
      items: [{ workspace_id: WS_ID, name: "main", created_at: "1970-01-01T00:00:00.001Z" }],
    });
    const result = await Effect.runPromise(program);
    expect(result).toBe(WS_ID);
  });

  // Every command with an override now declares `--workspace`. The resolver
  // takes the flag as an argument rather than assuming it, because commands
  // without an override must not suggest one — pinned by the bare-guard test above.
  test("the resolver names the caller's own override flag", async () => {
    const flag = "--workspace";
    const program = resolveWorkspaceId(undefined, flag).pipe(
      Effect.provideService(Workspaces, {
        load: Effect.succeed({ current_workspace_id: null, items: [] }),
        save: () => Effect.void,
      }),
    );
    const exit = await Effect.runPromiseExit(program);
    const failure = await runFailure(exit as never);
    expect(failure.suggestion, `${flag} must be named`).toContain(`pass ${flag} <id>`);
  });
});
