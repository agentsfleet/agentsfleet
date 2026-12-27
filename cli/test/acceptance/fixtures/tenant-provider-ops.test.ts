import { expect, spyOn, test } from "bun:test";
import * as cli from "./cli.js";
import * as api from "./native-api.ts";
import { CUSTOM_MODEL, cleanupCustomEndpoint, platformBaseline, showProvider } from "./tenant-provider-ops.ts";

const original = {
  mode: "self_managed",
  workspace_id: "0199a6f0-1c2d-7e3f-8a4b-5c6d7e8f9a0b",
  provider: "anthropic",
  model: "claude-opus-5",
  context_cap_tokens: 200000,
  secret_ref: "original-provider",
  platform_default_available: true,
} as const;
const platform = {
  mode: "platform", provider: "fireworks", model: "kimi-k2.6", context_cap_tokens: 256000,
  platform_default_available: true,
} as const;
const session = "test-session";
const response = (body: unknown, code = 0) => ({ code, stdout: JSON.stringify(body), stderr: "", durationMs: 0 });

const context = { workspaceId: original.workspace_id, token: session, apiUrl: "https://invalid.example" };
const owned = { ...original, model: CUSTOM_MODEL, secret_ref: "probe" };

test("a complete self-managed baseline prevents any attempt to change the tenant", async () => {
  const run = spyOn(cli, "runFleetctl").mockResolvedValue(response(original));
  try {
    await expect(platformBaseline({}, session)).rejects.toThrow("refusing to change");
    expect(run.mock.calls.map(([argv]) => argv)).toEqual([["models", "current", "--json"]]);
  } finally { run.mockRestore(); }
});

test("cleanup leaves another selection alone but attempts its own secret removal", async () => {
  const run = spyOn(cli, "runFleetctl").mockResolvedValue(response({ ...owned, workspace_id: "0195b4ba-8d3a-7f13-8abc-000000000010" }));
  const registry = spyOn(api, "tenantModelsRequest").mockResolvedValue({ models: [], next_cursor: null });
  try {
    await expect(cleanupCustomEndpoint({}, context, platform, "probe")).rejects.toThrow("refusing to reset");
    expect(run.mock.calls.map(([argv]) => argv)).toEqual([
      ["models", "current", "--json"], ["secrets", "delete", "probe", "--json"],
    ]);
  } finally { run.mockRestore(); registry.mockRestore(); }
});

test("cleanup verifies a fresh read after resetting the exact fixture and still removes the secret on failure", async () => {
  const run = spyOn(cli, "runFleetctl").mockResolvedValueOnce(response(owned))
    .mockResolvedValueOnce(response(platform)).mockResolvedValue(response(original));
  const registry = spyOn(api, "tenantModelsRequest").mockResolvedValue({ models: [], next_cursor: null });
  try {
    await expect(cleanupCustomEndpoint({}, context, platform, "probe")).rejects.toThrow("provider restoration");
    expect(run.mock.calls.map(([argv]) => argv)).toEqual([
      ["models", "current", "--json"], ["models", "reset", "--json"],
      ["models", "current", "--json"], ["secrets", "delete", "probe", "--json"],
    ]);
  } finally { run.mockRestore(); registry.mockRestore(); }
});

test("a failed reset is reported even though cleanup continues", async () => {
  const run = spyOn(cli, "runFleetctl").mockResolvedValueOnce(response(owned))
    .mockResolvedValueOnce(response({}, 3)).mockResolvedValue(response({}));
  const registry = spyOn(api, "tenantModelsRequest").mockResolvedValue({ models: [], next_cursor: null });
  try {
    await expect(cleanupCustomEndpoint({}, context, platform, "probe")).rejects.toThrow("models reset exited 3");
    expect(run.mock.calls.at(-1)?.[0]).toEqual(["secrets", "delete", "probe", "--json"]);
  } finally { run.mockRestore(); registry.mockRestore(); }
});

test("a self-managed provider with no workspace must halt setup before any mutation", async () => {
  const run = spyOn(cli, "runFleetctl").mockResolvedValue(response({ ...original, workspace_id: undefined }));
  try {
    await expect(showProvider({}, session)).rejects.toThrow("workspace_id");
    expect(run.mock.calls.map(([argv]) => argv)).toEqual([["models", "current", "--json"]]);
  } finally { run.mockRestore(); }
});

test("a platform snapshot cannot carry a secret or workspace, even a null field", async () => {
  const run = spyOn(cli, "runFleetctl")
    .mockResolvedValueOnce(response({ ...platform, secret_ref: null }))
    .mockResolvedValueOnce(response({ ...platform, workspace_id: original.workspace_id }));
  try {
    await expect(showProvider({}, session)).rejects.toThrow("secret_ref");
    await expect(showProvider({}, session)).rejects.toThrow("workspace_id");
  } finally { run.mockRestore(); }
});
