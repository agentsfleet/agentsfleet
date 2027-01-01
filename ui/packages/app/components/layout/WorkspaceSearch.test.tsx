import type { ComponentProps } from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { FLEET_DETAIL, WORKSPACE, pageOf, response } from "@/tests/helpers/fleet-fixtures";
import { PickFleet } from "./FleetSelection";
import { NavSection } from "./SidebarNavigationSections";
import { WORKSPACE_NAV } from "./sidebar-navigation-data";
import { renderToString } from "react-dom/server";
import { WorkspaceSearch } from "./WorkspaceSearch";

const destinations = vi.hoisted(() => vi.fn());
const renderLink = vi.hoisted(() => vi.fn());
vi.mock("next/link", async importOriginal => {
  const {default: Link} = await importOriginal<typeof import("next/link")>();
  return {default: (props: ComponentProps<typeof Link>) => {
    renderLink(props.href);
    return <Link {...props} />;
  }};
});
vi.mock("@/app/(dashboard)/settings/apps/app-actions", () => ({serviceDestinations: destinations}));
destinations.mockResolvedValue([]);

afterEach(() => {cleanup(); vi.restoreAllMocks();});

it("uses a stable server keycap before showing the platform shortcut", () => {
  const search = <WorkspaceSearch workspace={WORKSPACE} collapsed={false} />;
  expect(renderToString(search)).toContain("Ctrl K");
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  render(search);
  expect(screen.getByText("⌘K").tagName).toBe("KBD");
});

it("finds workspace fleets by keyboard, follows more results and remembers the old apps label", async () => {
  const fetcher = vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(response({items: [FLEET_DETAIL], total: null, next_cursor: "next"}))
    .mockResolvedValueOnce(response({items: [{...FLEET_DETAIL, id: "more", name: "release-watch"}], total: null, next_cursor: null}));
  render(<WorkspaceSearch workspace={WORKSPACE} collapsed={false} />);
  fireEvent.keyDown(window, {key: "k"});
  fireEvent.keyDown(window, {key: "x", ctrlKey: true});
  expect(fetcher).not.toHaveBeenCalled();
  fireEvent.keyDown(window, {key: "K", metaKey: true});
  const field = await screen.findByRole("searchbox");
  fireEvent.keyDown(window, {key: "k", ctrlKey: true});
  const more = await screen.findByRole("button", {name: "Load more"});
  fireEvent.keyDown(field, {key: "ArrowDown"});
  const selected = document.activeElement;
  if (!selected) throw new Error("Missing focused search result");
  fireEvent.keyDown(selected, {key: "ArrowDown"});
  expect(document.activeElement).toBe(more);
  fireEvent.click(more);
  const link = await screen.findByRole("link", {name: "release-watch"});
  expect(document.activeElement).toBe(field);
  expect(link.getAttribute("href")).toBe(`/w/${WORKSPACE}/fleets/more`);
  fireEvent.change(field, {target: {value: "@release"}});
  fireEvent.keyDown(field, {key: "ArrowDown"});
  expect(document.activeElement).toBe(link);
  fireEvent.keyDown(link, {key: "ArrowUp"});
  expect(document.activeElement).toBe(field);
  fireEvent.change(field, {target: {value: "missing"}});
  fireEvent.keyDown(field, {key:"Enter"});
  expect(screen.getByRole("status").textContent).toContain("No matches");
  fireEvent.change(field, {target: {value: "connected apps"}});
  expect(screen.getByRole("link", {name:"Apps & tools"}).getAttribute("href")).toBe("/settings/apps");
  fireEvent.keyDown(field, {key: "Enter", isComposing: true});
  expect(screen.getByRole("dialog")).toBeTruthy();
  fireEvent.keyDown(field, {key: "Enter"});
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

it("skips unchanged fleet links as pages arrive and picks the updated fleet when an id repeats", async () => {
  const old = {...FLEET_DETAIL, id: "second", name: "repair-old"};
  const updated = {...old, name: "repair-new"};
  const pick = vi.fn();
  vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(response(pageOf([FLEET_DETAIL, old], "next")))
    .mockResolvedValueOnce(response(pageOf([updated])));
  render(<PickFleet value={pick}><WorkspaceSearch workspace={WORKSPACE} collapsed /></PickFleet>);
  fireEvent.keyDown(window, {key: "k", ctrlKey: true});
  const unchanged = await screen.findByRole("link", {name: FLEET_DETAIL.name});
  renderLink.mockClear();
  fireEvent.change(screen.getByRole("searchbox"), {target: {value: "rep"}});
  const link = await screen.findByRole("link", {name: updated.name});
  fireEvent.change(screen.getByRole("searchbox"), {target: {value: "repair"}});
  expect(screen.getByRole("link", {name: FLEET_DETAIL.name})).toBe(unchanged);
  expect(renderLink).toHaveBeenCalledWith(link.getAttribute("href"));
  expect(renderLink).not.toHaveBeenCalledWith(unchanged.getAttribute("href"));
  fireEvent.click(link);
  expect(pick).toHaveBeenCalledWith(expect.objectContaining({id: updated.id, name: updated.name}));
});

it("keeps the first page and retries the failed cursor when loading more without a query", async () => {
  const fetcher = vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(response(pageOf([FLEET_DETAIL], "next")))
    .mockResolvedValueOnce(response({}, 503))
    .mockResolvedValueOnce(response(pageOf([{...FLEET_DETAIL, id: "second", name: "release-watch"}])));
  render(<WorkspaceSearch workspace={WORKSPACE} collapsed />);
  fireEvent.keyDown(window, {key: "k", ctrlKey: true});
  const field = await screen.findByRole("searchbox");
  const first = await screen.findByRole("link", {name: FLEET_DETAIL.name});
  fireEvent.click(screen.getByRole("button", {name: "Load more"}));
  expect((await screen.findByRole("alert")).textContent).toBe("Couldn’t load more fleets.");
  expect(screen.getByRole("link", {name: FLEET_DETAIL.name})).toBe(first);
  const retry = screen.getByRole("button", {name: "Try again"});
  retry.focus();
  fireEvent.click(retry);
  await screen.findByRole("link", {name: "release-watch"});
  expect(fetcher).toHaveBeenCalledTimes(3);
  const [, failedPage, retryPage] = fetcher.mock.calls;
  expect(failedPage?.[0]).toContain("starting_after=next");
  expect(retryPage?.[0]).toBe(failedPage?.[0]);
  expect(document.activeElement).toBe(field);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByRole("button", {name: /Load more|Try again/})).toBeNull();
});

it("searches the fleets no page has shown yet, says so, and goes on after a failed page", async () => {
  const last = Promise.withResolvers<Response>();
  const fetcher = vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(response({items: [FLEET_DETAIL], total: null, next_cursor: "a"}))
    .mockResolvedValueOnce(response({}, 503))
    .mockResolvedValueOnce(response({items: [], total: null, next_cursor: "b"}))
    .mockReturnValueOnce(last.promise);
  render(<WorkspaceSearch workspace={WORKSPACE} collapsed />);
  fireEvent.keyDown(window, {key: "k", ctrlKey: true});
  const field = await screen.findByRole("searchbox");
  await screen.findByRole("button", {name: "Load more"});
  expect(fetcher).toHaveBeenCalledTimes(1);
  // A page matches at once; the unsearched fleets are still named as such.
  fireEvent.change(field, {target: {value: "secrets"}});
  expect((await screen.findByRole("alert")).textContent).toBe("Some fleets could not be searched.");
  fireEvent.click(screen.getByRole("button", {name: "Try again"}));
  expect((await screen.findByRole("status")).textContent).toBe("Searching more fleets…");
  expect(screen.queryByRole("button", {name: /Load more|Try again/})).toBeNull();
  last.resolve(response({items: [{...FLEET_DETAIL, id: "old", name: "rotate-secrets"}], total: null, next_cursor: null}));
  expect(await screen.findByRole("link", {name: "rotate-secrets"})).toBeTruthy();
  expect(screen.queryByRole("status")).toBeNull();
});

it("ends the search with the dialog", async () => {
  const pending = Promise.withResolvers<Response>();
  const fetcher = vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(response({items: [FLEET_DETAIL], total: null, next_cursor: "a"}))
    .mockReturnValueOnce(pending.promise);
  render(<WorkspaceSearch workspace={WORKSPACE} collapsed />);
  fireEvent.keyDown(window, {key: "k", ctrlKey: true});
  fireEvent.change(await screen.findByRole("searchbox"), {target: {value: "missing"}});
  await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2));
  fireEvent.keyDown(screen.getByRole("dialog"), {key: "Escape"});
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(fetcher.mock.calls[1]?.[1]?.signal?.aborted).toBe(true);
  pending.resolve(response({items: [], total: null, next_cursor: "b"}));
  await Promise.resolve();
  expect(fetcher).toHaveBeenCalledTimes(2);
});

it("keeps page shortcuts usable when a fleet read fails", async () => {
  vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("unavailable"));
  render(<WorkspaceSearch workspace={WORKSPACE} collapsed />);
  fireEvent.click(screen.getByRole("button", {name: "Search fleets and pages"}));
  expect((await screen.findByRole("alert")).textContent).toContain("Couldn’t load fleets");
  fireEvent.click(screen.getByRole("link", {name:"Secrets"}));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

it("opens the matching app or server in this workspace, with access status", async () => {
  destinations.mockResolvedValueOnce([
    {name: "Slack", id: "app-slack", detail: "App"},
    {name: "Datadog", id: "server-a", detail: "Disabled server"},
    {name: "Build", id: "server-b", detail: "MCP server"},
  ]);
  vi.spyOn(globalThis, "fetch").mockResolvedValue(response({items: [], total: null, next_cursor: null}));
  render(<WorkspaceSearch workspace={WORKSPACE} collapsed />);
  fireEvent.keyDown(window, {key:"k", ctrlKey:true});
  const field = await screen.findByRole("searchbox");
  for (const [query, name, id] of [["slack","Slack App","app-slack"], ["build","Build MCP server","server-b"], ["dog","Datadog Disabled server","server-a"]] as const) {
    fireEvent.change(field, {target: {value: query}});
    const link = await screen.findByRole("link", {name});
    expect(document.activeElement).toBe(field);
  expect(link.getAttribute("href")).toBe(`/settings/apps?workspace_id=${WORKSPACE}#${id}`);
    expect(screen.queryByText(/No matches/)).toBeNull();
  }
  fireEvent.keyDown(field, {key: "Enter"});
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  destinations.mockRejectedValueOnce(new Error("offline"));
  fireEvent.keyDown(window, {key:"k", ctrlKey:true});
  expect(await screen.findByRole("link", {name:"Apps & tools"})).toBeTruthy();
});

it("ignores destinations from a workspace that is no longer open", async () => {
  const pending = Promise.withResolvers<[]>();
  destinations.mockReturnValueOnce(pending.promise);
  vi.spyOn(globalThis, "fetch").mockResolvedValue(response({items: [], total: null, next_cursor: null}));
  const view = render(<WorkspaceSearch workspace={WORKSPACE} collapsed />);
  fireEvent.keyDown(window, {key:"k", ctrlKey:true});
  await screen.findByRole("searchbox");
  view.unmount();
  pending.resolve([]);
  await pending.promise;
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("distinguishes the active Apps & tools navigation icon from the search shortcut", () => {
  render(<NavSection items={WORKSPACE_NAV} activeHref="/settings/apps" workspaceId={WORKSPACE}
    collapsed={false} onNavigate={vi.fn()} />);
  const link = screen.getByRole("link", {name: "Apps & tools"});
  expect(link.querySelector("svg")?.getAttribute("stroke-width")).toBe("2.1");
  expect(link.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
});

it("retries the first page without closing search or losing the query, then searches older pages", async () => {
  const fetcher = vi.spyOn(globalThis, "fetch").mockRejectedValueOnce(new Error("offline"))
    .mockResolvedValueOnce(response(pageOf([FLEET_DETAIL], "older")))
    .mockResolvedValueOnce(response(pageOf([{...FLEET_DETAIL, id: "older", name: "release-watch"}])));
  render(<WorkspaceSearch workspace={WORKSPACE} collapsed />);
  fireEvent.keyDown(window, {key: "k", ctrlKey: true});
  const field = await screen.findByRole("searchbox");
  fireEvent.change(field, {target: {value: "release"}});
  await screen.findByRole("alert");
  fireEvent.click(screen.getByRole("button", {name: "Try again"}));
  expect(await screen.findByRole("link", {name: "release-watch"})).toBeTruthy();
  expect(document.activeElement).toBe(field);
  expect(field).toHaveProperty("value", "release");
  expect(fetcher.mock.calls.map(([url]) => url)).toEqual([
    `/live/v1/workspaces/${WORKSPACE}/fleets`, `/live/v1/workspaces/${WORKSPACE}/fleets`,
    `/live/v1/workspaces/${WORKSPACE}/fleets?starting_after=older`,
  ]);
  expect(screen.queryByRole("alert")).toBeNull();
});
