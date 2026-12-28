import { afterEach, describe, expect, it, vi } from "vitest";
import { findRegisteredModelAction, getModelLibraryAction, readModelActivationAction } from "@/app/(dashboard)/w/[workspaceId]/settings/models/actions";

vi.mock("@clerk/nextjs/server", () => ({auth: async () => ({getToken: async () => "unit-test-token"})}));

const MAIN = "0199a6f0-1c2d-7e3f-8a4b-5c6d7e8f9a0b";
const STAGING = "0199a6f0-1c2d-7e3f-8a4b-5c6d7e8f9a0c";
const request = {workspace_id: STAGING, model_id: "model", secret_ref: "shared-name"};
const entry = (workspace: string, id: string) => ({
  id, workspace_id: workspace, model_id: request.model_id, secret_ref: request.secret_ref,
  kind: "provider_key", provider: "openai", has_key: true, active: false, created_at: "2026-11-11T10:00:00Z",
});
const page = (models: ReturnType<typeof entry>[], cursor: string | null) => Response.json({
  models, next_cursor: cursor, total: null, platform_default_available: false,
});
afterEach(() => vi.unstubAllGlobals());

describe("model source reconciliation through server actions and HTTP clients", () => {
  it("starts a fresh model search on the standard library's first page", async () => {
    const library = {version: "1", models: [], next_cursor: null, total: 0};
    const fetch = vi.fn<typeof globalThis.fetch>().mockResolvedValueOnce(Response.json(library));
    vi.stubGlobal("fetch", fetch);
    expect(await getModelLibraryAction()).toEqual({ok: true, data: library});
    expect(fetch).toHaveBeenCalledExactlyOnceWith(expect.stringMatching(/\/v1\/models$/), expect.objectContaining({method: "GET"}));
  });

  it("continues past a same-named Main credential to find the submitted Staging entry", async () => {
    const staging = entry(STAGING, "staging-entry");
    const fetch = vi.fn()
      .mockResolvedValueOnce(page([entry(MAIN, "main-entry")], "next-page"))
      .mockResolvedValueOnce(page([staging], null));
    vi.stubGlobal("fetch", fetch);
    expect(await findRegisteredModelAction(request)).toEqual({ok: true, data: staging});
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(String(fetch.mock.calls[1]?.[0])).toContain("starting_after=next-page");
  });

  it("does not confirm registration from another workspace's matching model and key name", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(page([entry(MAIN, "main-entry")], null)));
    expect(await findRegisteredModelAction(request)).toEqual({ok: true, data: null});
  });

  it("does not confirm a different model or credential in the submitted workspace", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(page([
      {...entry(STAGING, "other-model"), model_id: "another-model"},
      {...entry(STAGING, "other-key"), secret_ref: "another-key"},
    ], null)));
    expect(await findRegisteredModelAction(request)).toEqual({ok: true, data: null});
  });

  it("stops a repeated cursor without claiming registration succeeded", async () => {
    const fetch = vi.fn<typeof globalThis.fetch>().mockImplementation(async () => page([], "repeated"));
    vi.stubGlobal("fetch", fetch);
    expect(await findRegisteredModelAction(request)).toEqual({ok: false, error: "We couldn’t confirm this request. Please try again."});
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(fetch.mock.calls.every(([, init]) => init?.method === "GET")).toBe(true);
  });

  it.each([
    [MAIN, false], [STAGING, true], [undefined, false],
  ])("confirms activation only for the stored workspace (%s)", async (workspace, expected) => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({
      mode: "self_managed", model: request.model_id, secret_ref: request.secret_ref,
      workspace_id: workspace, provider: "openai", context_cap_tokens: 64_000,
      platform_default_available: false,
    })));
    expect(await readModelActivationAction(request)).toEqual({ok: true, data: expected});
  });
});
