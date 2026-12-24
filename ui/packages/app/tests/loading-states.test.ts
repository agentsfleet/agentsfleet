import React from "react";
import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { within } from "@testing-library/react";

describe("shared page loading", () => {
  const routes = [
    { name: "loading.tsx", load: () => import("../app/loading") },
    { name: "oauth/loading.tsx", load: () => import("../app/oauth/loading") },
    { name: "connectors/loading.tsx", load: () => import("../app/connectors/loading") },
    { name: "(dashboard)/loading.tsx", load: () => import("../app/(dashboard)/loading") },
    { name: "(dashboard)/settings/members/loading.tsx", load: () => import("../app/(dashboard)/settings/members/loading") },
    { name: "(dashboard)/w/[workspaceId]/turns/loading.tsx", load: () => import("../app/(dashboard)/w/[workspaceId]/turns/loading") },
    { name: "(dashboard)/w/[workspaceId]/fleets/loading.tsx", load: () => import("../app/(dashboard)/w/[workspaceId]/fleets/loading") },
    { name: "(dashboard)/w/[workspaceId]/fleets/new/loading.tsx", load: () => import("../app/(dashboard)/w/[workspaceId]/fleets/new/loading") },
    { name: "(dashboard)/w/[workspaceId]/loading.tsx", load: () => import("../app/(dashboard)/w/[workspaceId]/loading") },
    { name: "(dashboard)/w/[workspaceId]/secrets/loading.tsx", load: () => import("../app/(dashboard)/w/[workspaceId]/secrets/loading") },
    { name: "(dashboard)/w/[workspaceId]/settings/models/loading.tsx", load: () => import("../app/(dashboard)/w/[workspaceId]/settings/models/loading") },
  ];
  for (const { name, load } of routes) {
    it(`${name} shows the common accessible indicator`, async () => {
      const { default: Loading } = await load();
      const host = document.createElement("div");
      host.innerHTML = renderToStaticMarkup(React.createElement(Loading));
      const status = within(host).getByRole("status", { name: "Loading page" });
      expect(within(status).getByText("Loading…")).toBeTruthy();
      expect(status.querySelectorAll(".guffy-loader svg")).toHaveLength(1);
      expect(within(status).getByText("agentsfleet").closest('[aria-hidden="true"]')).not.toBeNull();
      expect(host.querySelector(".animate-pulse")).toBeNull();
      expect(host.querySelector("h1")).toBeNull();
    });
  }

  it("delegates the fleet route to the persistent shell loader", async () => {
    const { default: Loading } = await import("../app/(dashboard)/w/[workspaceId]/fleets/[id]/loading");
    const { FleetOpening } = await import("../components/domain/conversation/thread/FleetOpening");
    expect(Loading).toBe(FleetOpening);
    const markup = renderToStaticMarkup(React.createElement(Loading));
    expect(markup).toContain("data-fleet-opening");
    expect(markup).not.toContain("guffy-loader");
  });

  it("renders the apps & tools header and one loading region on first navigation", async () => {
    const [{ default: Layout }, { default: Loading }] = await Promise.all([
      import("../app/(dashboard)/w/[workspaceId]/integrations/layout"),
      import("../app/(dashboard)/w/[workspaceId]/integrations/loading"),
    ]);
    const host = document.createElement("div");
    host.innerHTML = renderToStaticMarkup(React.createElement(Layout, null, React.createElement(Loading)));
    const page = within(host);
    expect(page.getByRole("heading", { name: "Apps & tools" })).toBeTruthy();
    expect(page.getAllByRole("status")).toHaveLength(1);
    expect(page.getByRole("status", { name: "Loading apps & tools" }).getAttribute("aria-busy")).toBe("true");
    expect(host.querySelector(".guffy-loader")).toBeNull();
  });
});
