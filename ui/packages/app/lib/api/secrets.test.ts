import { afterEach, describe, expect, it, vi } from "vitest";

const fetchMock = vi.fn();
vi.stubGlobal("fetch", fetchMock);

afterEach(() => fetchMock.mockReset());

describe("listSecrets", () => {
  it("GET /v1/workspaces/:ws/secrets with bearer, returns envelope", async () => {
    const items = [
      { name: "fly", created_at: "2026-04-26T00:00:00Z" },
      { name: "slack", created_at: "2026-04-26T00:00:01Z" },
    ];
    fetchMock.mockResolvedValue({
      ok: true,
      status: 200,
      json: async () => ({ secrets: items }),
    });
    const { listSecrets } = await import("./secrets");
    const res = await listSecrets("ws_1", "tok");
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/v1/workspaces/ws_1/secrets"),
      expect.objectContaining({
        method: "GET",
        headers: expect.objectContaining({ Authorization: "Bearer tok" }),
      }),
    );
    expect(res.secrets).toEqual(items);
  });
});

describe("createSecret", () => {
  it("POST with JSON body containing name + data, returns {name}", async () => {
    fetchMock.mockResolvedValue({
      ok: true,
      status: 201,
      json: async () => ({ name: "fly" }),
    });
    const { createSecret } = await import("./secrets");
    const res = await createSecret(
      "ws_1",
      { name: "fly", kind: "custom_secret", data: { host: "api.machines.dev", token: "FLY_T" } },
      "tok",
    );
    expect(res.name).toBe("fly");
    const [, init] = fetchMock.mock.calls[0]!;
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body as string)).toEqual({
      name: "fly",
      kind: "custom_secret",
      data: { host: "api.machines.dev", token: "FLY_T" },
    });
  });
});

describe("replaceSecret", () => {
  it("PUTs /secrets/:name with a {data} whole-body payload and URL-encoded name", async () => {
    fetchMock.mockResolvedValue({ ok: true, status: 200, json: async () => ({ name: "anthropic prod" }) });
    const { replaceSecret } = await import("./secrets");
    const body = { provider: "anthropic", api_key: "sk-ant-replaced" };
    const res = await replaceSecret("ws_1", "anthropic prod", body, "tok");
    expect(res.name).toBe("anthropic prod");
    const [url, init] = fetchMock.mock.calls[0]!;
    expect(url).toContain("/v1/workspaces/ws_1/secrets/anthropic%20prod");
    expect(init.method).toBe("PUT");
    expect(JSON.parse(init.body as string)).toEqual({ data: body });
    expect((init.headers as Record<string, string>).Authorization).toBe("Bearer tok");
  });
});

describe("deleteSecret", () => {
  it("DELETE /v1/workspaces/:ws/secrets/:name with URL-encoded name", async () => {
    fetchMock.mockResolvedValue({ ok: true, status: 204, json: async () => undefined });
    const { deleteSecret } = await import("./secrets");
    await deleteSecret("ws_1", "name with space", "tok");
    const [url, init] = fetchMock.mock.calls[0]!;
    expect(url).toContain("/v1/workspaces/ws_1/secrets/name%20with%20space");
    expect(init.method).toBe("DELETE");
  });
});
