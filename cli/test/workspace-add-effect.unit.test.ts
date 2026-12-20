// `workspace add` — validation, dispatch, persistence and the JSON envelope.
// The conflict half lives in workspace-add-reconcile and workspace-add-conflict.

import { describe, test, expect } from "bun:test";
import { Effect, Exit, Option } from "effect";
import { ConfigError, ServerError, ValidationError } from "../src/errors/index.ts";
import {
  WS_ID,
  TENANT_ID,
  runWorkspaceAdd,
  expectFailure,
} from "./helpers-workspace-effect.ts";

describe("workspaceAddEffect", () => {
  test("trims the name, disables POST retry, persists, and emits analytics", async () => {
    const { exit, rec, workspacesState, requests } = await runWorkspaceAdd("  acme-prod  ", {
      respond: () =>
        Effect.succeed({
          workspace_id: WS_ID,
          name: "acme-prod",
          tenant_id: TENANT_ID,
          request_id: "req_acme",
        }),
    });
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(workspacesState.value.current_workspace_id).toBe(WS_ID);
    expect(workspacesState.value.items).toHaveLength(1);
    expect(workspacesState.value.items[0]?.workspace_id).toBe(WS_ID);
    expect(requests[0]?.input).toMatchObject({
      method: "POST",
      body: { name: "acme-prod" },
    });
    expect(rec.events[0]?.event).toBe("workspace_add_completed");
    expect(rec.events[0]?.properties).toEqual({ workspace_id: WS_ID });
    expect(rec.events[1]?.event).toBe("workspace_created");
    expect(rec.stdout.some((line) => line.includes("# Workspace added"))).toBe(true);
  });

  test.each([
    { label: "a missing name", name: undefined, detail: "requires <name>" as string | null },
    { label: "a whitespace-only name", name: "   ", detail: null },
    { label: "a Unicode-whitespace-only name", name: "\u00a0\u3000", detail: null },
  ])("rejects $label before any HTTP request", async ({ name, detail }) => {
    const { exit, requests } = await runWorkspaceAdd(name, {
      respond: () => Effect.succeed({ workspace_id: WS_ID, name: "unused", tenant_id: TENANT_ID }),
    });
    const failure = expectFailure(exit);
    expect(failure).toBeInstanceOf(ValidationError);
    if (detail !== null) expect(failure.detail).toContain(detail);
    expect(requests).toHaveLength(0);
  });

  test("preserves Unicode whitespace while trimming ASCII edges", async () => {
    const normalized = "\u00a0acme\u3000";
    const { exit, requests } = await runWorkspaceAdd(` \t${normalized}\r\n`, {
      respond: () =>
        Effect.succeed({
          workspace_id: WS_ID,
          name: normalized,
          tenant_id: TENANT_ID,
          request_id: "req_unicode_space",
        }),
    });
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(requests[0]?.input).toMatchObject({ body: { name: normalized } });
  });

  test("emits JSON envelope in jsonMode", async () => {
    const { rec } = await runWorkspaceAdd("jolly-harbor", {
      jsonMode: true,
      respond: () =>
        Effect.succeed({
          workspace_id: WS_ID,
          name: "jolly-harbor",
          tenant_id: TENANT_ID,
          request_id: "req_jolly",
        }),
    });
    expect(rec.stdout.some((line) => line.includes(`"workspace_id":"${WS_ID}"`))).toBe(true);
  });

  test("rejects a malformed successful create response before saving", async () => {
    const { exit, rec, workspacesState } = await runWorkspaceAdd("malformed", {
      respond: () => Effect.succeed({ workspace_id: WS_ID, name: "malformed", tenant_id: TENANT_ID }),
    });
    const failure = expectFailure(exit);
    expect(failure._tag).toBe("UnexpectedError");
    expect(workspacesState.value.items).toEqual([]);
    expect(rec.events).toEqual([]);
  });

  test("does not persist on API failure", async () => {
    const { exit, workspacesState } = await runWorkspaceAdd("x", {
      respond: () =>
        Effect.fail(
          new ServerError({
            detail: "boom",
            suggestion: "retry",
            code: "INTERNAL_ERROR",
            status: 0,
            requestId: "req_test",
          }),
        ),
    });
    expect(Exit.isFailure(exit)).toBe(true);
    expect(workspacesState.value.items).toEqual([]);
  });

  test("fails ConfigError when no token configured", async () => {
    const { exit } = await runWorkspaceAdd("x", {
      token: Option.none(),
      respond: () => Effect.succeed({ workspace_id: WS_ID }),
    });
    expect(expectFailure(exit)).toBeInstanceOf(ConfigError);
  });
});
