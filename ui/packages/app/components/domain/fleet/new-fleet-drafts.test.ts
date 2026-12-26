import { afterEach, describe, expect, it, vi } from "vitest";
import { NewFleetDraftStore } from "./new-fleet-drafts";

afterEach(() => {
  window.sessionStorage.clear();
  vi.restoreAllMocks();
});

describe("NewFleetDraftStore", () => {
  it("isolates text, attachments, model, and repositories per workspace and persists across reads", () => {
    const store = new NewFleetDraftStore();
    const wsA = "0199a801-1000-7000-8000-000000000001";
    const wsB = "0199a801-1000-7000-8000-000000000002";
    const file = new File(["hello"], "spec.md", { lastModified: 123 });
    const listenerA = vi.fn();
    const listenerA2 = vi.fn();
    const unsubA = store.subscribe(wsA, listenerA);
    const unsubA2 = store.subscribe(wsA, listenerA2);

    expect(store.read(wsA)).toEqual({ text: "", files: [], model: null, repositories: [] });
    store.setText(wsA, "Ship it");
    store.setText(wsA, "Ship it"); // no-op on identical value
    store.setFiles(wsA, [file]);
    store.setFiles(wsA, [new File(["hello"], "spec.md", { lastModified: 123 })]); // no-op on identical file list
    store.setModel(wsA, "blaze-1");
    store.setModel(wsA, "blaze-1"); // no-op
    store.setRepositories(wsA, [{ provider: "github", repository: "acme/app", base_branch: "main" }]);

    expect(listenerA).toHaveBeenCalledTimes(4);
    expect(listenerA2).toHaveBeenCalledTimes(4);
    unsubA2();
    expect(store.read(wsB)).toEqual({ text: "", files: [], model: null, repositories: [] });

    // Rehydrating from sessionStorage in a new store instance recovers text, model, and repos.
    const reloaded = new NewFleetDraftStore();
    expect(reloaded.read(wsA)).toEqual({
      text: "Ship it",
      files: [],
      model: "blaze-1",
      repositories: [{ provider: "github", repository: "acme/app", base_branch: "main" }],
    });

    // Clearing all fields drops storage entry.
    store.setText(wsA, "");
    store.setFiles(wsA, []);
    store.setModel(wsA, null);
    store.setRepositories(wsA, []);
    expect(window.sessionStorage.getItem(`af:new-fleet-draft:${wsA}`)).toBeNull();

    // Clear and reset notify subscribers cleanly.
    store.setText(wsA, "Keep");
    store.clear(wsA);
    expect(store.read(wsA).text).toBe("");
    store.setText(wsA, "Again");
    store.reset();
    expect(store.read(wsA).text).toBe("");
    unsubA();
  });

  it("ignores corrupted or unavailable sessionStorage gracefully", () => {
    const store = new NewFleetDraftStore();
    const ws = "0199a801-1000-7000-8000-000000000003";
    window.sessionStorage.setItem(`af:new-fleet-draft:${ws}`, "{not json");
    expect(store.read(ws).text).toBe("");

    window.sessionStorage.setItem(`af:new-fleet-draft:${ws}`, JSON.stringify({ wrong: true }));
    expect(store.read(ws).text).toBe("");

    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("quota exceeded");
    });
    vi.spyOn(Storage.prototype, "removeItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    store.setText(ws, "in-memory only");
    expect(store.read(ws).text).toBe("in-memory only");
    store.clear(ws);
    expect(store.read(ws).text).toBe("");

    vi.stubGlobal("window", undefined);
    try {
      const ssr = new NewFleetDraftStore();
      expect(ssr.read(ws).text).toBe("");
      ssr.setText(ws, "ssr-only");
      ssr.clear(ws);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
