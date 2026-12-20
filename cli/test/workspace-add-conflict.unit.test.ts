// `workspace add` — the cases where a conflict is PRESERVED rather than
// reconciled. Reading them beside the reconciling cases is what makes the
// boundary between the two legible.

import { describe, test, expect } from "bun:test";
import { Effect, Exit } from "effect";
import { ERR_WORKSPACE_NAME_EXISTS } from "../src/services/http-client.ts";
import { ServerError } from "../src/errors/index.ts";
import {
  WS_ID,
  TENANT_ID,
  HTTP_STATUS_CONFLICT,
  runWorkspaceAdd,
  expectFailure,
} from "./helpers-workspace-effect.ts";

describe("workspaceAddEffect — preserves a conflict it cannot reconcile", () => {
  test.each([
    {
      label: "preserves a registered duplicate when the list has no exact match",
      requestId: "req_duplicate_missing",
      listResponse: () =>
        Effect.succeed({
          tenant_id: TENANT_ID,
          items: [
            {
              id: WS_ID,
              name: "different",
              created_at: "1970-01-01T00:00:00.081Z",
            },
          ],
          total: null,
          next_cursor: null,
        }),
    },
    {
      label: "preserves a registered duplicate when the list request fails",
      requestId: "req_duplicate_list_failure",
      listResponse: () =>
        Effect.fail(
          new ServerError({
            detail: "list failed",
            suggestion: "retry",
            code: "INTERNAL_ERROR",
            status: 500,
            requestId: "req_list_failure",
          }),
        ),
    },
  ])("$label", async ({ requestId, listResponse }) => {
    const original = new ServerError({
      detail: "name exists",
      suggestion: "list or rename",
      code: ERR_WORKSPACE_NAME_EXISTS,
      status: HTTP_STATUS_CONFLICT,
      requestId,
    });
    const { exit, rec, workspacesState, requests } = await runWorkspaceAdd("wanted", {
      respond: (_path, method) => (method === "POST" ? Effect.fail(original) : listResponse()),
    });

    expect(expectFailure(exit)).toBe(original);
    expect(requests.map(({ path, method }) => ({ path, method }))).toEqual([
      { path: "/v1/workspaces", method: "POST" },
      { path: "/v1/tenants/me/workspaces?name=wanted&limit=1", method: undefined },
    ]);
    expect(workspacesState.value.items).toEqual([]);
    expect(rec.events).toEqual([]);
  });

  test.each([
    {
      label: "does not reconcile an unregistered conflict",
      name: "wanted",
      error: new ServerError({
        detail: "conflict",
        suggestion: "inspect the request",
        code: "UZ-OTHER-001",
        status: HTTP_STATUS_CONFLICT,
        requestId: "req_other_conflict",
      }),
    },
    {
      label: "does not reconcile an ordinary client error",
      name: "invalid",
      error: new ServerError({
        detail: "invalid",
        suggestion: "fix input",
        code: "UZ-INVALID-REQUEST",
        status: 400,
        requestId: "req_invalid",
      }),
    },
  ])("$label", async ({ name, error }) => {
    const { exit, rec, workspacesState, requests } = await runWorkspaceAdd(name, {
      respond: () => Effect.fail(error),
    });

    expect(expectFailure(exit)).toBe(error);
    expect(requests).toHaveLength(1);
    expect(workspacesState.value.items).toEqual([]);
    expect(rec.events).toEqual([]);
  });

  test("re-adding an already-known workspace keeps the existing item list", async () => {
    // Pre-seed the store with the workspace the API returns. The add-path
    // dedupe runs `state.items.find(...)` over a NON-empty list — that
    // predicate arrow never fires when items start empty — and takes the
    // `existing ? state.items` branch instead of appending a duplicate.
    const { exit, workspacesState } = await runWorkspaceAdd("pre", {
      initialWorkspaces: {
        tenant_id: TENANT_ID,
        current_workspace_id: null,
        items: [{ workspace_id: WS_ID, name: "pre", created_at: "1970-01-01T00:00:00.007Z" }],
      },
      respond: () =>
        Effect.succeed({
          workspace_id: WS_ID,
          name: "pre",
          tenant_id: TENANT_ID,
          request_id: "req_pre",
        }),
    });
    expect(Exit.isSuccess(exit)).toBe(true);
    // No duplicate appended; the original single item is preserved.
    expect(workspacesState.value.items).toHaveLength(1);
    expect(workspacesState.value.items[0]?.created_at).toBe("1970-01-01T00:00:00.007Z");
    expect(workspacesState.value.current_workspace_id).toBe(WS_ID);
  });
});
