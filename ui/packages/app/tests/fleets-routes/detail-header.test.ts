import { FLEET_ID, MODEL_REF, REPOSITORY_ID, RESTRICTION_ID, SCHEDULE, TRIGGER_ID, pageOf, response } from "../helpers/fleet-fixtures";
import { detailBody, happyBilling, mockFetchBilling } from "./harness";
import { describe, expect, it, vi } from "vitest";
import { Children, createElement, isValidElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { TooltipProvider } from "@agentsfleet/design-system";
import { authMock, fetchMock } from "../helpers/dashboard-mocks";
import { FleetWorkspace } from "@/components/domain/fleet/FleetWorkspace";
import { chatProps } from "./page-parts";

const FLEET_TITLE_MARKUP = ">platform-ops</h1>";

describe("fleets routes — detail header and summary", () => {
  it.each([MODEL_REF, "model:other"])("hands the fleet's model and network to its workspace and labels the composer (%s)", async (model) => {
    mockFetchBilling(happyBilling, {fleet: {model_ref: model, http_egress: "public", package_domains: true}});
    const {default: Page} = await import("../../app/(dashboard)/w/[workspaceId]/fleets/[id]/page");
    const page = await Page({
      params: Promise.resolve({workspaceId: "ws_1", id: FLEET_ID}),
    });
    const workspace = Children.toArray(page.props.children).find(child =>
      isValidElement(child) && child.type === FleetWorkspace);
    expect(workspace).toEqual(expect.objectContaining({props: expect.objectContaining({
      workspace: "ws_1", fleet: expect.objectContaining({id: FLEET_ID, model_ref: model, http_egress: "public", package_domains: true}),
    })}));
    expect(chatProps(page).modelLabel).toBe(model);
  });

  it("narrows the fleet prop serialized to FleetWorkspace to settings, list seeds, and id", async () => {
    mockFetchBilling(happyBilling);
    const {default: Page} = await import("../../app/(dashboard)/w/[workspaceId]/fleets/[id]/page");
    const page = await Page({
      params: Promise.resolve({workspaceId: "ws_1", id: FLEET_ID}),
    });
    const workspace = Children.toArray(page.props.children).find(child =>
      isValidElement(child) && child.type === FleetWorkspace);
    expect(isValidElement<{fleet: Record<string, unknown>; archived?: boolean}>(workspace)).toBe(true);
    if (!isValidElement<{fleet: Record<string, unknown>; archived?: boolean}>(workspace)) return;
    expect(workspace.props.archived).toBe(false);
    expect(Object.keys(workspace.props.fleet).sort()).toEqual([
      "etag",
      "http_egress",
      "id",
      "model_ref",
      "name",
      "package_domains",
      "repositories",
      "schedules",
      "triggers",
    ]);

    mockFetchBilling(happyBilling, {fleet: {status: "archived"}});
    const archivedPage = await Page({
      params: Promise.resolve({workspaceId: "ws_1", id: FLEET_ID}),
    });
    const archivedWorkspace = Children.toArray(archivedPage.props.children).find(child =>
      isValidElement(child) && child.type === FleetWorkspace);
    expect(archivedWorkspace).toEqual(expect.objectContaining({props: expect.objectContaining({archived: true})}));
  });

  it("passes fleet repositories to the live lists without seeding Sources", async () => {
    authMock.mockResolvedValue({getToken: vi.fn().mockResolvedValue("token_abc"), sessionClaims: {sub: "fleet-reader", scopes: "fleet:read access:read"}});
    const repo = {id: REPOSITORY_ID, provider: "github", repository: "org/app", base_branch: "main", created_at: "2026-11-24T10:00:00Z"};
    const {default: Page} = await import("../../app/(dashboard)/w/[workspaceId]/fleets/[id]/page");
    mockFetchBilling(happyBilling, {fleet: {repositories: [repo]}});
    const page = await Page({params: Promise.resolve({workspaceId: "ws_1", id: FLEET_ID})});
    const workspace = Children.toArray(page.props.children).find(child => isValidElement(child) && child.type === FleetWorkspace);
    expect(workspace).toEqual(expect.objectContaining({props: expect.objectContaining({
      fleet: expect.objectContaining({repositories: [expect.objectContaining(repo)]}),
    })}));
    expect(chatProps(page)).not.toHaveProperty("sources");
  });

  it.each([
    ["fleet:read", false, false],
    ["fleet:read access:read", false, true],
    ["fleet:read schedule:read", true, false],
    ["fleet:write schedule:write access:write", true, true],
    ["fleet:read \tschedule:read \taccess:read", false, false],
  ] as const)("sends only the lists %s can read to the chat, header and workspace", async (scopes, schedules, canReadAccess) => {
    authMock.mockResolvedValue({getToken: vi.fn().mockResolvedValue("token_abc"), sessionClaims: {sub: "fleet-reader", scopes}});
    const restriction = {id: RESTRICTION_ID, namespace: "vault", name: "restricted-secret", created_at: "2026-11-24T10:00:00Z"};
    const trigger = {id: TRIGGER_ID, kind: "webhook", source: "readable-webhook", created_at: "2026-11-24T10:00:00Z"};
    mockFetchBilling(happyBilling, {fleet: {schedules: pageOf([SCHEDULE]), access_restrictions: [restriction], triggers: [trigger]}});
    const {default: Page} = await import("../../app/(dashboard)/w/[workspaceId]/fleets/[id]/page");
    const page = await Page({params: Promise.resolve({workspaceId: "ws_1", id: FLEET_ID})});
    const payload = JSON.stringify(page);
    expect(payload.includes(SCHEDULE.message)).toBe(schedules);
    expect(payload.includes(restriction.name)).toBe(canReadAccess);
    expect(payload).toContain(trigger.source);
    expect(chatProps(page).schedules).toEqual(schedules ? [SCHEDULE] : []);
    expect(chatProps(page)).not.toHaveProperty("sources");
  });

  it.each([
    ["shows every schedule when the fleet carries only the first page", 200, true],
    ["leaves the list to the browser when a later page cannot be read", 503, false],
  ] as const)("%s", async (_name, status, whole) => {
    authMock.mockResolvedValue({getToken: vi.fn().mockResolvedValue("token_abc"), sessionClaims: {sub: "fleet-reader", scopes: "fleet:read schedule:read"}});
    const later = {...SCHEDULE, schedule_id: "later", message: "Second page"};
    const respond = mockFetchBilling(happyBilling, {fleet: {schedules: pageOf([SCHEDULE], "next")}});
    fetchMock.mockImplementation(async (url: string) => url.endsWith(`/fleets/${FLEET_ID}/schedules?starting_after=next`)
      ? response(whole ? pageOf([later]) : {detail: "busy"}, status) : respond(url));
    const {default: Page} = await import("../../app/(dashboard)/w/[workspaceId]/fleets/[id]/page");
    const page = await Page({params: Promise.resolve({workspaceId: "ws_1", id: FLEET_ID})});
    expect(chatProps(page).schedules).toEqual(whole ? [SCHEDULE, later] : []);
    const workspace = Children.toArray(page.props.children).find(child => isValidElement(child) && child.type === FleetWorkspace);
    expect(workspace).toEqual(expect.objectContaining({props: expect.objectContaining({
      fleet: expect.objectContaining({schedules: whole ? [SCHEDULE, later] : undefined}),
    })}));
  });

  it("shows one fleet title with the archived state", async () => {
    mockFetchBilling(happyBilling, {fleet: {status: "archived"}});
    const { default: Page } =
      await import("../../app/(dashboard)/w/[workspaceId]/fleets/[id]/page");
    const markup = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        await Page({
          params: Promise.resolve({ workspaceId: "ws_1", id: FLEET_ID }),
        }),
      ),
    );
    expect(markup).toContain(FLEET_TITLE_MARKUP);
    expect(markup).not.toContain(`>agt-${FLEET_ID}</p>`);
    expect(markup).not.toContain(">archived</p>");
    expect(markup).not.toContain("data-live");
  });

  it("keeps the fleet title to the fleet's own name", async () => {
    mockFetchBilling(happyBilling);
    const { default: Page } = await import("../../app/(dashboard)/w/[workspaceId]/fleets/[id]/page");
    const markup = renderToStaticMarkup(createElement(TooltipProvider, null, await Page({
      params: Promise.resolve({ workspaceId: "ws_1", id: FLEET_ID }),
    })));
    expect(markup).toContain(FLEET_TITLE_MARKUP);
    expect(markup).not.toContain(`>agt-${FLEET_ID}</p>`);
  });

  // The transcript is the one surface that wants the bodies, and the list read
  // no longer carries them — so each row is re-read as a detail. A detail that
  // fails must degrade to its list row: the turn keeps its header and outcome
  // and the page still renders. Without that arm the rejection propagates out
  // of Promise.all and the whole fleet page dies on one bad turn.
  it("fleet transcript survives a turn whose detail re-read fails", async () => {
    const listRow = {
      turn_id: "ev_1",
      fleet_id: FLEET_ID,
      workspace_id: "ws_1",
      actor: "fleet",
      event_type: "fleet_run",
      status: "processed",
      tokens: null,
      wall_ms: null,
      failure_label: null,
      failure_detail: null,
      cost_nanos: null,
      created_at: "2026-04-30T00:00:00Z",
      updated_at: "2026-04-30T00:00:00Z",
    };
    const respond = mockFetchBilling(happyBilling);
    fetchMock.mockImplementation(async (url: string) => {
      if (url.includes("/messages")) return response({items: [listRow], total: null, next_cursor: null});
      if (/\/turns\/[^/?]+/.test(url)) return response({detail: "detail read failed"}, 500);
      if (url.includes("/turns")) return response({items: [listRow], next_cursor: null});
      return respond(url);
    });
    const { default: Page } =
      await import("../../app/(dashboard)/w/[workspaceId]/fleets/[id]/page");
    const markup = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        await Page({
          params: Promise.resolve({ workspaceId: "ws_1", id: FLEET_ID }),
        }),
      ),
    );
    expect(markup).toContain(detailBody().name);
  });

  it("fleet summary links an exact pending count to the filtered Approvals inbox", async () => {
    const respond = mockFetchBilling(happyBilling, {fleet: {pending_approvals: 1}});
    fetchMock.mockImplementation(async (url: string) => {
      if (url.includes("/approvals")) throw new Error("the chat never reads the inbox to render its count");
      return respond(url);
    });
    const { default: Page } =
      await import("../../app/(dashboard)/w/[workspaceId]/fleets/[id]/page");
    const props = chatProps(await Page({params: Promise.resolve({workspaceId: "ws_1", id: FLEET_ID})}));
    expect(props.initialSummary.pendingApprovals).toBe(1);
    expect(props.approvalsHref).toBe(`/w/ws_1/fleets/${FLEET_ID}#fleet-approvals`);
  });

  it("redirects an obsolete Settings query to the canonical Chat URL", async () => {
    const { default: Page } =
      await import("../../app/(dashboard)/w/[workspaceId]/fleets/[id]/page");
    await expect(
      Page({
        params: Promise.resolve({ workspaceId: "ws_1", id: FLEET_ID }),
        searchParams: Promise.resolve({ view: "settings" }),
      }),
    ).rejects.toThrow(`redirect:/w/ws_1/fleets/${FLEET_ID}`);
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
