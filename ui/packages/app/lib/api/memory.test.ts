import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "./errors";

const fetchMock = vi.fn();
vi.stubGlobal("fetch", fetchMock);
afterEach(() => fetchMock.mockReset());

function headers(map: Record<string, string> = {}): Headers {
  return { get: (k: string) => map[k.toLowerCase()] ?? null } as unknown as Headers;
}

describe("listMemories", () => {
  it("sends GET without a query string when no opts are passed", async () => {
    fetchMock.mockResolvedValue({
      ok: true,
      status: 200,
      headers: headers(),
      json: async () => ({ items: [], total: 0, next_cursor: null }),
    });
    const { listMemories } = await import("./memory");
    const res = await listMemories("ws_1", "f_1", "tok");
    const url = fetchMock.mock.calls[0]![0] as string;
    expect(url).toContain("/v1/workspaces/ws_1/fleets/f_1/memories");
    expect(url).not.toContain("?");
    expect(res.total).toBe(0);
  });

  it("GET …/memories returns entries with content/category/updated_at", async () => {
    const entry = { key: "convention", content: "reviewers use spaces", category: "core", visibility: "fleet", writer_fleet_id: "z_1", updated_at: "1970-01-01T00:00:00.005Z" };
    fetchMock.mockResolvedValue({
      ok: true,
      status: 200,
      headers: headers(),
      json: async () => ({ items: [entry], total: 1, next_cursor: null }),
    });
    const { listMemories } = await import("./memory");
    const res = await listMemories("ws_1", "z_1", "tok");
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringMatching(/\/v1\/workspaces\/ws_1\/fleets\/z_1\/memories$/),
      expect.objectContaining({ method: "GET" }),
    );
    expect(res.items[0]?.content).toBe("reviewers use spaces");
    expect(res.items[0]?.key).toBe("convention");
  });

  it("sends starting_after when continuing a walk", async () => {
    fetchMock.mockResolvedValue({
      ok: true,
      status: 200,
      headers: headers(),
      json: async () => ({ items: [], total: 0, next_cursor: null }),
    });
    const { listMemories } = await import("./memory");
    await listMemories("ws_1", "z_1", "tok", "1700:alpha");
    const url = fetchMock.mock.calls[0]![0] as string;
    expect(url).toContain("starting_after=1700%3Aalpha");
  });

  it("returns the first page before fetching older memories on demand", async () => {
    const alpha = { key: "alpha", content: "a", category: "core", visibility: "fleet", writer_fleet_id: "z_1", updated_at: "1970-01-01T00:00:00.002Z" };
    const beta = { key: "beta", content: "b", category: "core", visibility: "fleet", writer_fleet_id: "z_1", updated_at: "1970-01-01T00:00:00.001Z" };
    fetchMock
      .mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: headers(),
        json: async () => ({ items: [alpha], total: 1, next_cursor: "1700:alpha" }),
      })
      .mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: headers(),
        json: async () => ({ items: [beta], total: 1, next_cursor: null }),
      });
    const { listMemories } = await import("./memory");
    const first = await listMemories("ws_1", "z_1", "tok");
    expect(first.items).toEqual([alpha]);
    expect(fetchMock).toHaveBeenCalledOnce();
    const second = await listMemories("ws_1", "z_1", "tok", first.next_cursor);
    expect(second.items).toEqual([beta]);
    const secondUrl = fetchMock.mock.calls[1]![0] as string;
    expect(secondUrl).toContain("starting_after=1700%3Aalpha");
  });
});

describe("forgetMemory", () => {
  it("DELETE …/memories/{key} resolves on 204 (path-encodes the key)", async () => {
    fetchMock.mockResolvedValue({ ok: true, status: 204, headers: headers(), json: async () => ({}) });
    const { forgetMemory } = await import("./memory");
    await forgetMemory("ws_1", "z_1", "a/b key", "tok");
    const url = fetchMock.mock.calls[0]![0] as string;
    expect(url).toContain("/v1/workspaces/ws_1/fleets/z_1/memories/a%2Fb%20key");
    expect(fetchMock).toHaveBeenCalledWith(url, expect.objectContaining({ method: "DELETE" }));
  });

  it("a missing key throws ApiError 404 (UZ-MEM-004)", async () => {
    fetchMock.mockResolvedValue({
      ok: false,
      status: 404,
      headers: headers(),
      json: async () => ({ error_code: "UZ-MEM-004", detail: "no such memory" }),
    });
    const { forgetMemory } = await import("./memory");
    const err = (await forgetMemory("ws_1", "z_1", "gone", "tok").catch((e) => e)) as ApiError;
    expect(err).toBeInstanceOf(ApiError);
    expect(err.status).toBe(404);
    expect(err.code).toBe("UZ-MEM-004");
  });
});

describe("setMemoryAccess", () => {
  it("PATCH …/memory-access sends only the changed grant and returns both as they stand", async () => {
    fetchMock.mockResolvedValue({
      ok: true,
      status: 200,
      headers: headers(),
      json: async () => ({ read: false, publish: true }),
    });
    const { setMemoryAccess } = await import("./memory");
    const res = await setMemoryAccess("ws_1", "z_1", { publish: true }, "tok");
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/v1/workspaces/ws_1/fleets/z_1/memory-access"),
      expect.objectContaining({ method: "PATCH", body: JSON.stringify({ publish: true }) }),
    );
    expect(res).toEqual({ read: false, publish: true });
  });

  it("a token without fleet:write throws ApiError 403", async () => {
    fetchMock.mockResolvedValue({
      ok: false,
      status: 403,
      headers: headers(),
      json: async () => ({ error_code: "UZ-AUTH-022", detail: "fleet:write required" }),
    });
    const { setMemoryAccess } = await import("./memory");
    const err = (await setMemoryAccess("ws_1", "z_1", { read: true }, "tok").catch((e) => e)) as ApiError;
    expect(err).toBeInstanceOf(ApiError);
    expect(err.status).toBe(403);
    expect(err.code).toBe("UZ-AUTH-022");
  });
});
