import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

// Server-component page test for the standalone /secrets page — Secrets &
// ENVs is its own page again, not a Models section. The data layer
// (reads.ts → listSecretsCached / getTenantProviderCached) and the two client
// children (SecretsList, AddSecretDialog) are mocked at module boundaries, so
// this asserts the page's own composition only: title/description, the
// resolved secrets + delete-protection guard passed through to the list, and
// the unauthenticated branch.

const redirect = vi.fn((path: string) => {
  throw new Error(`redirect:${path}`);
});
const auth = vi.fn();
const listSecretsCached = vi.fn();
const getTenantProviderCached = vi.fn();
const getAppCatalogCached = vi.fn();

vi.mock("next/navigation", () => ({
  redirect,
  useRouter: () => ({ push: vi.fn(), refresh: vi.fn() }),
}));
vi.mock("@clerk/nextjs/server", () => ({ auth }));

vi.mock("@/app/(dashboard)/w/[workspaceId]/secrets/lib/reads", () => ({
  listSecretsCached,
  getTenantProviderCached,
  getAppCatalogCached,
}));

// The page's own contract is just: pass workspaceId/secrets/protectedSecretName
// through to SecretsList, and workspaceId through to AddSecretDialog.
vi.mock("@/app/(dashboard)/w/[workspaceId]/secrets/components/SecretsList", () => ({
  default: ({
    workspaceId,
    secrets,
    protectedSecretName,
    connections,
  }: {
    workspaceId: string;
    secrets: Array<{ name: string }>;
    protectedSecretName?: string | null;
    connections?: Record<string, string>;
  }) =>
    React.createElement("div", {
      "data-testid": "secrets-list",
      "data-workspace": workspaceId,
      "data-secret-count": secrets.length,
      "data-protected-secret": protectedSecretName ?? "",
      "data-connections": JSON.stringify(connections ?? {}),
    }),
}));
vi.mock("@/app/(dashboard)/w/[workspaceId]/secrets/components/AddSecretDialog", () => ({
  default: ({ workspaceId }: { workspaceId: string }) =>
    React.createElement("div", { "data-testid": "add-secret-dialog", "data-workspace": workspaceId }),
}));

vi.mock("@phosphor-icons/react/ssr", async (original) => {
  const actual = await original<Record<string, unknown>>();
  const make = (name: string) => (p: Record<string, unknown>) =>
    React.createElement("svg", { ...p, "data-icon": name });
  return { ...actual, ZapIcon: make("ZapIcon") };
});

import { PROVIDER_MODE } from "@/lib/types";

// The workspace id now comes from the route param; the page reads it from
// `params` and forwards it to its data reads.
const WORKSPACE_ID = "ws_1";
const MAIN = "0199a6f0-1c2d-7e3f-8a4b-5c6d7e8f9a0b";
const STAGING = "0199a6f0-1c2d-7e3f-8a4b-5c6d7e8f9a0c";
function renderPage(Page: (args: { params: Promise<{ workspaceId: string }> }) => Promise<React.ReactElement>) {
  return Page({ params: Promise.resolve({ workspaceId: WORKSPACE_ID }) });
}

function selfManagedProvider(secretRef: string) {
  return {
    mode: PROVIDER_MODE.self_managed,
    provider: "anthropic",
    model: "claude-sonnet-4-6",
    context_cap_tokens: 256000,
    secret_ref: secretRef,
    platform_default_available: true,
  };
}

function platformProvider() {
  return {
    mode: PROVIDER_MODE.platform,
    provider: "fireworks",
    model: "accounts/fireworks/models/kimi-k2.6",
    context_cap_tokens: 128000,
    platform_default_available: true,
  };
}

beforeEach(() => {
  vi.clearAllMocks();
  auth.mockResolvedValue({ getToken: vi.fn().mockResolvedValue("token_123") });
  // Default: platform mode, no protected secret — most tests below override
  // listSecretsCached only and don't care about the provider branch.
  getTenantProviderCached.mockResolvedValue(platformProvider());
  getAppCatalogCached.mockResolvedValue([]);
});
afterEach(() => vi.clearAllMocks());

describe("Secrets page", () => {
  it("composes the list and the add-dialog with the resolved secrets", async () => {
    listSecretsCached.mockResolvedValue({
      secrets: [
        { kind: "custom_secret", name: "stripe", created_at: "2026-04-30T00:00:00Z" },
        { kind: "custom_secret", name: "github", created_at: "2026-04-30T00:01:40Z" },
      ],
    });

    const { default: Page } = await import("../app/(dashboard)/w/[workspaceId]/secrets/page");
    const markup = renderToStaticMarkup(await renderPage(Page));

    expect(markup).toContain("Secrets");
    expect(markup).toContain("Each credential is sent only to its destination host");
    expect(markup).not.toContain("text-info");
    expect(markup).not.toContain("Encrypted and hidden");
    expect(markup).toContain('data-testid="add-secret-dialog"');
    expect(markup).toContain('data-workspace="ws_1"');
    expect(markup).toContain('data-testid="secrets-list"');
    expect(markup).toContain('data-secret-count="2"');
  });

  it("does not report an empty vault when the secret list read fails", async () => {
    listSecretsCached.mockRejectedValue(new Error("503"));

    const { default: Page } = await import("../app/(dashboard)/w/[workspaceId]/secrets/page");
    await expect(renderPage(Page)).rejects.toThrow("503");
  });

  it.each([
    {page: MAIN, provider: MAIN, protectedName: "anthropic-prod"},
    {page: STAGING, provider: MAIN, protectedName: ""},
    {page: STAGING, provider: undefined, protectedName: "anthropic-prod"},
    {page: STAGING, provider: "", protectedName: "anthropic-prod"},
    {page: STAGING, provider: "0199a6f0-1c2d-4e3f-8a4b-5c6d7e8f9a0b", protectedName: "anthropic-prod"},
    {page: STAGING, provider: MAIN.toUpperCase(), protectedName: "anthropic-prod"},
    {page: MAIN.toUpperCase(), provider: MAIN, protectedName: "anthropic-prod"},
    {page: WORKSPACE_ID, provider: MAIN, protectedName: "anthropic-prod"},
  ])("protects a matching name unless the provider belongs to another confirmed workspace ($page, $provider)", async ({page, provider, protectedName}) => {
    listSecretsCached.mockResolvedValue({
      secrets: [{ kind: "provider_key", name: "anthropic-prod", created_at: "1970-01-01T00:00:00.001Z" }],
    });
    getTenantProviderCached.mockResolvedValue({...selfManagedProvider("anthropic-prod"), workspace_id: provider});

    const { default: Page } = await import("../app/(dashboard)/w/[workspaceId]/secrets/page");
    const markup = renderToStaticMarkup(await Page({params: Promise.resolve({workspaceId: page})}));

    expect(listSecretsCached).toHaveBeenCalledWith(page, "token_123");
    expect(markup).toContain(`data-protected-secret="${protectedName}"`);
    expect(getAppCatalogCached).not.toHaveBeenCalled();
  });

  it("explains an empty vault and still offers to add a secret", async () => {
    listSecretsCached.mockResolvedValue({ secrets: [] });

    const { default: Page } = await import("../app/(dashboard)/w/[workspaceId]/secrets/page");
    const markup = renderToStaticMarkup(await renderPage(Page));

    expect(markup).toContain("Keep your credentials in one place");
    expect(markup).toContain('data-testid="add-secret-dialog"');
    expect(markup).not.toContain('data-testid="secrets-list"');
  });

  it("passes no protectedSecretName when the provider is platform-managed", async () => {
    listSecretsCached.mockResolvedValue({ secrets: [{ kind: "custom_secret", name: "stripe" }] });
    getTenantProviderCached.mockResolvedValue(platformProvider());

    const { default: Page } = await import("../app/(dashboard)/w/[workspaceId]/secrets/page");
    const markup = renderToStaticMarkup(await renderPage(Page));

    expect(markup).toContain('data-protected-secret=""');
  });

  it("does not expose delete controls when the active provider protection is unknown", async () => {
    listSecretsCached.mockResolvedValue({
      secrets: [{ kind: "custom_secret", name: "stripe", created_at: "1970-01-01T00:00:00.001Z" }],
    });
    getTenantProviderCached.mockRejectedValue(new Error("503"));

    const { default: Page } = await import("../app/(dashboard)/w/[workspaceId]/secrets/page");
    await expect(renderPage(Page)).rejects.toThrow("503");
  });

  it("names the app behind each live connection, including one the dashboard has no code for", async () => {
    listSecretsCached.mockResolvedValue({ secrets: [{ kind: "connection", name: "harbor-mcp" }] });
    getAppCatalogCached.mockResolvedValue([
      { id: "harbor-mcp", display_name: "Harbor", configured: true, connected: true },
      { id: "jira", display_name: "Jira", configured: true, connected: false },
    ]);

    const { default: Page } = await import("../app/(dashboard)/w/[workspaceId]/secrets/page");
    const markup = renderToStaticMarkup(await renderPage(Page));

    expect(getAppCatalogCached).toHaveBeenCalledWith("token_123", WORKSPACE_ID);
    expect(markup).toContain(`data-connections="${JSON.stringify({ "harbor-mcp": "Harbor" }).replaceAll('"', "&quot;")}"`);
  });

  it("still renders, with no connections, when the connector catalogue read fails", async () => {
    listSecretsCached.mockResolvedValue({ secrets: [{kind: "connection", name: "github"}] });
    getAppCatalogCached.mockRejectedValue(new Error("503"));

    const { default: Page } = await import("../app/(dashboard)/w/[workspaceId]/secrets/page");
    const markup = renderToStaticMarkup(await renderPage(Page));

    expect(markup).toContain('data-testid="secrets-list"');
    expect(markup).toContain('data-connections="{}"');
  });

  it("redirects to /sign-in when unauthenticated", async () => {
    auth.mockResolvedValue({ getToken: vi.fn().mockResolvedValue(null) });
    const { default: Page } = await import("../app/(dashboard)/w/[workspaceId]/secrets/page");
    await expect(renderPage(Page)).rejects.toThrow("redirect:/sign-in");
  });
});
