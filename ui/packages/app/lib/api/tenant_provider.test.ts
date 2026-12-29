import { afterEach, describe, expect, it, vi } from "vitest";
import { PROVIDER_MODE, type TenantProvider } from "../types";

const PLATFORM = {
  mode: PROVIDER_MODE.platform,
  provider: "fireworks",
  model: "kimi-k2.6",
  context_cap_tokens: 256000,
  platform_default_available: true,
} satisfies TenantProvider;
const SELF_MANAGED = {
  ...PLATFORM,
  mode: PROVIDER_MODE.self_managed,
  workspace_id: "ws_1",
  secret_ref: "fw-key",
} satisfies TenantProvider;

const fetchMock = vi.fn();
vi.stubGlobal("fetch", fetchMock);

afterEach(() => fetchMock.mockReset());

describe("getTenantProvider", () => {
  it("GET /v1/tenants/me/provider with bearer, returns resolved config", async () => {
    fetchMock.mockResolvedValue(Response.json(PLATFORM));
    const { getTenantProvider } = await import("./tenant_provider");
    const res = await getTenantProvider("tok");
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/v1/tenants/me/provider"),
      expect.objectContaining({
        method: "GET",
        headers: expect.objectContaining({ Authorization: "Bearer tok" }),
      }),
    );
    expect(res.mode).toBe(PROVIDER_MODE.platform);
    expect(res.provider).toBe("fireworks");
    expect(res).not.toHaveProperty("secret_ref");
    expect(res.platform_default_available).toBe(true);
  });
});

describe("setTenantProviderSelfManaged", () => {
  it("PUTs mode=self_managed with secret_ref + optional model", async () => {
    fetchMock.mockResolvedValue(Response.json(SELF_MANAGED));
    const { setTenantProviderSelfManaged } = await import("./tenant_provider");
    const provider = await setTenantProviderSelfManaged({ workspace_id: "ws_1", secret_ref: "fw-key", model: "kimi-k2.6" }, "tok");
    expect(provider.workspace_id).toBe("ws_1");
    expect(provider.secret_ref).toBe("fw-key");
    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [, init] = fetchMock.mock.calls[0]!;
    expect(init).toMatchObject({ method: "PUT" });
    const body = JSON.parse((init as { body: string }).body);
    expect(body).toEqual({ mode: PROVIDER_MODE.self_managed, workspace_id: "ws_1", secret_ref: "fw-key", model: "kimi-k2.6" });
  });

  it("omits model when not provided so backend uses vault default", async () => {
    fetchMock.mockResolvedValue(Response.json(SELF_MANAGED));
    const { setTenantProviderSelfManaged } = await import("./tenant_provider");
    await setTenantProviderSelfManaged({ workspace_id: "ws_1", secret_ref: "fw-key" }, "tok");
    const [, init] = fetchMock.mock.calls[0]!;
    const body = JSON.parse((init as { body: string }).body);
    expect(body.model).toBeUndefined();
  });
});

describe("resetTenantProvider", () => {
  it("DELETEs /v1/tenants/me/provider and returns the platform default", async () => {
    fetchMock.mockResolvedValue(Response.json(PLATFORM));
    const { resetTenantProvider } = await import("./tenant_provider");
    const res = await resetTenantProvider("tok");
    const [, init] = fetchMock.mock.calls[0]!;
    expect(init).toMatchObject({ method: "DELETE" });
    expect(res.mode).toBe(PROVIDER_MODE.platform);
  });
});
