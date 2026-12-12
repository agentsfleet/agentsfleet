import { FLEET_ID, response } from "../helpers/fleet-fixtures";
import { happyBilling, mockFetchBilling } from "./harness";
import React from "react";
import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { fetchMock, authMock as auth, listTenantWorkspacesCached } from "../helpers/dashboard-mocks";
import Page from "../../app/(entry)/w/[workspaceId]/fleets/page";

describe("fleets routes — list and loading", () => {
  it("loading.tsx provides a common accessible page loader", async () => {
    const { default: Loading } = await import("../../app/(dashboard)/w/[workspaceId]/fleets/loading");
    render(React.createElement(Loading));
    const el = screen.getByRole("status", { name: "Loading page" });
    expect(el.querySelector(".guffy-loader")).not.toBeNull();
    expect(el.querySelector('[aria-hidden="true"]')?.textContent).toBe("agentsfleet");
    expect(el.querySelector(".sr-only")?.textContent).toBe("Loading…");
    expect(el.getAttribute("aria-busy")).toBe("true");
  });

  it("fleets list page redirects to /sign-in when no token", async () => {
    auth.mockResolvedValueOnce({ getToken: vi.fn().mockResolvedValue(null) });
    await expect(
      Page({ params: Promise.resolve({ workspaceId: "ws_1" }) }),
    ).rejects.toThrow("redirect:/sign-in");
    expect(fetchMock).not.toHaveBeenCalled();
    expect(listTenantWorkspacesCached).not.toHaveBeenCalled();
  });

  it("opens the first conversation returned for this workspace", async () => {
    mockFetchBilling(happyBilling);
    await expect(Page({params: Promise.resolve({workspaceId: "ws_1"})})).rejects.toThrow(`redirect:/w/ws_1/fleets/${FLEET_ID}`);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(listTenantWorkspacesCached).not.toHaveBeenCalled();
  });

  it("opens New fleet when the workspace has no fleets", async () => {
    fetchMock.mockResolvedValue(response({items: [], next_cursor: null, total: null}));
    await expect(Page({params: Promise.resolve({workspaceId: "ws_1"})})).rejects.toThrow("redirect:/w/ws_1/fleets/new");
    expect(listTenantWorkspacesCached).not.toHaveBeenCalled();
  });

  it("renders not-found for a refused workspace missing from the signed-in person's list", async () => {
    fetchMock.mockResolvedValueOnce(response({detail: "Workspace access denied"}, 403));
    listTenantWorkspacesCached.mockResolvedValueOnce({items: [{id: "ws_other"}]});
    await expect(Page({params: Promise.resolve({workspaceId: "ws_1"})})).rejects.toThrow("notFound");
  });

  it("preserves a fleet read error for a workspace the person owns", async () => {
    fetchMock.mockResolvedValueOnce(response({detail: "Fleet read scope required"}, 403));
    listTenantWorkspacesCached.mockResolvedValueOnce({items: [{id: "ws_1"}]});
    await expect(Page({params: Promise.resolve({workspaceId: "ws_1"})})).rejects.toThrow("Fleet read scope required");
  });

  it("preserves the original read error if workspace membership cannot be confirmed", async () => {
    fetchMock.mockResolvedValueOnce(response({detail: "Fleet read scope required"}, 403));
    listTenantWorkspacesCached.mockRejectedValueOnce(new Error("Workspace list unavailable"));
    await expect(Page({params: Promise.resolve({workspaceId: "ws_1"})})).rejects.toThrow("Fleet read scope required");
  });
});


