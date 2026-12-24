import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { routerRefresh } from "./helpers/dashboard-mocks";

const {
  authMock,
  fetchMock,
  requireApiOriginMock,
  cookieGet,
  cookieDelete,
  disconnectConnectorActionMock,
  captureProductEventMock,
} = vi.hoisted(() => ({
  authMock: vi.fn(),
  fetchMock: vi.fn(),
  requireApiOriginMock: vi.fn(),
  cookieGet: vi.fn(),
  cookieDelete: vi.fn(),
  disconnectConnectorActionMock: vi.fn(),
  captureProductEventMock: vi.fn(),
}));

vi.mock("@clerk/nextjs/server", () => ({ auth: authMock }));
vi.mock("next/headers", () => ({ cookies: async () => ({ get: cookieGet, delete: cookieDelete }) }));
vi.mock("@/lib/api/client", () => ({ requireApiOrigin: requireApiOriginMock }));
vi.mock("@/lib/analytics/posthog", () => ({ captureProductEvent: captureProductEventMock }));
vi.mock("next/navigation", async () => (await import("./helpers/dashboard-mocks")).nextNavigationMock());
vi.mock("@/app/(dashboard)/w/[workspaceId]/integrations/connector-actions", () => ({
  disconnectConnectorAction: disconnectConnectorActionMock,
}));

import IntegrationsConnectors from "@/app/(dashboard)/w/[workspaceId]/integrations/components/IntegrationsConnectors";
import { CONNECTOR_ARCHETYPE, type ConnectorCatalogEntry } from "@/lib/api/connectors";

const WS = "ws_pushover";
const APP_ORIGIN = "https://app-dev.agentsfleet.net";
const API_ORIGIN = "https://api-dev.agentsfleet.net";
const SESSION_TOKEN = "pushover-session-token";
const RETURN_PATH = `/w/${WS}/integrations`;

const PUSHOVER: ConnectorCatalogEntry = {
  id: "pushover",
  archetype: CONNECTOR_ARCHETYPE.subscription,
  display_name: "Pushover",
  description: "Send alerts to your phone",
  keywords: ["alerts"],
  retired: false,
  configured: true,
  connected: false,
  label: null,
};

beforeEach(() => {
  vi.stubGlobal("fetch", fetchMock);
  authMock.mockResolvedValue({ getToken: vi.fn().mockResolvedValue(SESSION_TOKEN) });
  requireApiOriginMock.mockReturnValue(API_ORIGIN);
  cookieGet.mockReturnValue({ value: RETURN_PATH });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.resetAllMocks();
  routerRefresh.mockReset();
});

describe("Pushover card and subscription callback relay", () => {
  it("connects Pushover from its card", () => {
    const originalLocation = window.location;
    const assigned: string[] = [];
    Object.defineProperty(window, "location", {
      configurable: true,
      value: {
        get href() {
          return assigned[assigned.length - 1] ?? `${APP_ORIGIN}${RETURN_PATH}`;
        },
        assign(url: string) {
          assigned.push(url);
        },
      },
    });
    try {
      render(
        React.createElement(IntegrationsConnectors, {
          workspaceId: WS,
          catalog: [PUSHOVER],
        }),
      );
      const card = screen.getByTestId("integration-pushover");
      expect(card.textContent).toContain("Pushover");
      expect(card.textContent).toContain("To get alerts on your phone, install Pushover for iOS or Android and sign in with the same Pushover account.");
      expect(card.textContent).toContain("Not connected");

      fireEvent.click(screen.getByRole("button", { name: "Connect Pushover" }));
      expect(assigned).toEqual([`/api/connectors/pushover/start?workspace_id=${WS}`]);
    } finally {
      Object.defineProperty(window, "location", { configurable: true, value: originalLocation });
    }
  });

  it("relays the subscription return to the daemon", async () => {
    const { GET } = await import("../app/api/connectors/[provider]/callback/route");
    fetchMock.mockResolvedValueOnce(
      new Response(null, { status: 302, headers: { location: `${APP_ORIGIN}${RETURN_PATH}` } }),
    );
    const userKey = "uPushoverFixtureKey001122334455";
    const okResponse = await GET(
      new Request(
        `${APP_ORIGIN}/api/connectors/pushover/callback?state=signed-state&pushover_user_key=${userKey}`,
      ),
      { params: Promise.resolve({ provider: "pushover" }) },
    );

    expect(okResponse.status).toBe(302);
    expect(okResponse.headers.get("location")).toBe(`${APP_ORIGIN}${RETURN_PATH}#app-pushover`);
    expect(fetchMock).toHaveBeenCalledOnce();
    const [url, options] = fetchMock.mock.calls[0]!;
    const upstream = new URL(String(url));
    expect(upstream.pathname).toBe("/v1/connectors/pushover/callback");
    expect(upstream.searchParams.get("state")).toBe("signed-state");
    expect(upstream.searchParams.has("pushover_user_key")).toBe(false);
    expect(String(url)).not.toContain(userKey);
    expect(options.method).toBe("POST");
    expect(options.headers).toMatchObject({
      Authorization: `Bearer ${SESSION_TOKEN}`,
      "Content-Type": "application/json",
    });
    expect(JSON.parse(String(options.body))).toEqual({ pushover_user_key: userKey });

    // Unsubscribe return forwards pushover_unsubscribed in JSON body and returns cleanly on 302.
    fetchMock.mockResolvedValueOnce(
      new Response(null, { status: 302, headers: { location: `${APP_ORIGIN}${RETURN_PATH}` } }),
    );
    const unsubResponse = await GET(
      new Request(
        `${APP_ORIGIN}/api/connectors/pushover/callback?state=signed-state&pushover_unsubscribed=1`,
      ),
      { params: Promise.resolve({ provider: "pushover" }) },
    );
    expect(unsubResponse.status).toBe(302);
    const [, unsubOptions] = fetchMock.mock.calls[1]!;
    expect(JSON.parse(String(unsubOptions.body))).toEqual({ pushover_unsubscribed: true });

    // Declined return shows the failure recovery page without calling the daemon.
    const deniedResponse = await GET(
      new Request(`${APP_ORIGIN}/api/connectors/pushover/callback?state=signed-state&error=denied`),
      { params: Promise.resolve({ provider: "pushover" }) },
    );
    expect(deniedResponse.status).toBe(302);
    const deniedLocation = new URL(deniedResponse.headers.get("location")!);
    expect(deniedLocation.pathname).toBe("/connectors/complete");
    expect(deniedLocation.searchParams.get("reason")).toBe("denied");
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });
});
