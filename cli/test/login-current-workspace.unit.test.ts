import { describe, expect, test } from "bun:test";
import { chooseCurrentWorkspace } from "../src/commands/auth/login-helpers.ts";
import { decodeWorkspacePage } from "../src/commands/workspace/response-decoders.ts";

const OWN_TENANT = "0192a3b4-c5d6-7e8f-9012-0000000000a1";
const JOINED_TENANT = "0192a3b4-c5d6-7e8f-9012-0000000000b2";
const JOINED_WS = "0192a3b4-c5d6-7e8f-9012-00000000000b";
const OWN_WS = "0192a3b4-c5d6-7e8f-9012-00000000000a";

const item = (workspace_id: string, created_at: string) => ({
  workspace_id,
  name: null,
  created_at,
});

// Oldest first across accounts: the joined account's workspace is older.
const ITEMS = [item(JOINED_WS, "2026-11-01T00:00:00Z"), item(OWN_WS, "2026-12-01T00:00:00Z")];
const OWN = new Set([OWN_WS]);
const FRESH = { tenant_id: null, current_workspace_id: null };

describe("the workspace login makes current", () => {
  test("login_makes_the_persons_own_workspace_current_when_a_joined_one_sorts_first", () => {
    expect(chooseCurrentWorkspace(ITEMS, OWN, FRESH, OWN_TENANT)).toBe(OWN_WS);
  });

  test("login_keeps_a_previous_current_workspace_in_a_joined_account", () => {
    const previous = { tenant_id: OWN_TENANT, current_workspace_id: JOINED_WS };
    expect(chooseCurrentWorkspace(ITEMS, OWN, previous, OWN_TENANT)).toBe(JOINED_WS);
  });

  test("a previous choice from another tenant is not kept", () => {
    const previous = { tenant_id: JOINED_TENANT, current_workspace_id: JOINED_WS };
    expect(chooseCurrentWorkspace(ITEMS, OWN, previous, OWN_TENANT)).toBe(OWN_WS);
  });

  test("with no own workspace the first listed is current, and none means null", () => {
    expect(chooseCurrentWorkspace(ITEMS, new Set(), FRESH, OWN_TENANT)).toBe(JOINED_WS);
    expect(chooseCurrentWorkspace([], new Set(), FRESH, OWN_TENANT)).toBeNull();
  });
});

describe("the workspace page decoder", () => {
  const page = (items: unknown[]) => ({
    tenant_id: OWN_TENANT,
    items,
    total: null,
    next_cursor: null,
  });

  test("keeps the account each workspace belongs to", () => {
    const decoded = decodeWorkspacePage(
      page([
        { id: JOINED_WS, name: "theirs", created_at: "2026-11-01T00:00:00Z", account: { tenant_id: JOINED_TENANT } },
        { id: OWN_WS, name: "mine", created_at: "2026-12-01T00:00:00Z", account: { tenant_id: OWN_TENANT } },
      ]),
    );
    expect(decoded?.items.map((x) => x.account_tenant_id)).toEqual([JOINED_TENANT, OWN_TENANT]);
  });

  test("reads a missing or malformed account as unknown, not as a fault", () => {
    const decoded = decodeWorkspacePage(
      page([
        { id: OWN_WS, name: null, created_at: "2026-12-01T00:00:00Z" },
        { id: JOINED_WS, name: null, created_at: "2026-11-01T00:00:00Z", account: { tenant_id: "" } },
      ]),
    );
    expect(decoded?.items.map((x) => x.account_tenant_id)).toEqual([null, null]);
  });
});
