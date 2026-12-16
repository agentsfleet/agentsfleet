import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { RecentFleetList } from "./RecentFleetList";
import { deleteFleetAction } from "@/app/(dashboard)/w/[workspaceId]/fleets/actions";
import { FLEET_DETAIL, FLEET_ID, WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { reconcileRecentFleet, refreshRecentFleets } from "@/lib/api/use-recent-page";

const navigation = vi.hoisted(() => ({path: "", query: "", replace: vi.fn(), refresh: vi.fn()}));
vi.mock("next/navigation", () => ({useRouter: () => navigation, usePathname: () => navigation.path, useSearchParams: () => new URLSearchParams(navigation.query)}));
vi.mock("@/lib/auth/client", () => ({useCurrentUser: () => ({userId: "owner", isLoaded: true, isSignedIn: true})}));
vi.mock("@/app/(dashboard)/w/[workspaceId]/fleets/actions", () => ({deleteFleetAction: vi.fn(), setFleetStatusAction: vi.fn()}));
const SECOND_ID = "0199a801-1000-7000-8000-000000000008";
const active = {...FLEET_DETAIL, status: "active"};
const archived = {...active, id: SECOND_ID, name: "Archived fleet", status: "archived"};
type Call = {path: string; init?: RequestInit};
let calls: Call[];
let freshStatus: string;
let readStatus: number;
const fetcher = vi.fn(async (input: string | URL | Request, init?: RequestInit) => {
  const path = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
  calls.push({path, init});
  if (path.endsWith("/fleets?limit=50")) return response({items: [active, archived], total: null, next_cursor: null});
  if (readStatus !== 200) return response({user_message: "Fleet could not be read. Try again."}, readStatus);
  return response({...active, status: freshStatus, etag: '"fresh"'});
});

beforeEach(() => {
  navigation.query = ""; calls = []; freshStatus = "active"; readStatus = 200;
  fetcher.mockClear(); navigation.replace.mockClear(); navigation.refresh.mockClear();
  navigation.path = `/w/${WORKSPACE}/fleets/${FLEET_ID}`;
  vi.mocked(deleteFleetAction).mockReset().mockResolvedValue({ok: true, data: undefined});
  vi.stubGlobal("fetch", fetcher);
});
afterEach(() => {cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals();});

it("lists each fleet with its delete action and reads nothing but the fleet list", async () => {
  const navigate = vi.fn();
  render(<RecentFleetList workspace={WORKSPACE} onNavigate={navigate} />);
  const fleet = await screen.findByRole("link", {name: active.name});
  expect(fleet.getAttribute("href")).toBe(`/w/${WORKSPACE}/fleets/${FLEET_ID}`);
  expect(fleet.getAttribute("title")).toContain("active");
  expect(fleet.getAttribute("data-active")).toBe("true");
  expect(fleet.querySelector("svg")).toBeNull();
  expect(screen.queryByRole("link", {name: `Edit ${active.name}`})).toBeNull();
  const trash = screen.getByRole("button", {name: `Permanently delete fleet: ${active.name}`});
  expect(trash.classList.contains("group-focus-within:opacity-100")).toBe(true);
  expect(trash.querySelector("svg")?.getAttribute("width")).toBe("16");
  fireEvent.click(fleet);
  expect(navigate).toHaveBeenCalledOnce();
  expect(calls.map(call => call.path)).toEqual([`/live/v1/workspaces/${WORKSPACE}/fleets?limit=50`]);
});

it("labels an archived fleet so retained history does not look active", async () => {
  render(<RecentFleetList workspace={WORKSPACE} onNavigate={vi.fn()} />);
  const link = await screen.findByRole("link", {name: `${archived.name} Archived`});
  expect(within(link).getByText("Archived")).toBeTruthy();
  expect(link.getAttribute("title")).toBe(`${archived.name} · archived`);
  expect(link.querySelector(".bg-pulse")).toBeNull();
});

it("refreshes the mounted workspace's fleet names after a change", async () => {
  const view = render(<RecentFleetList workspace={WORKSPACE} onNavigate={vi.fn()} />);
  await screen.findByRole("link", {name: active.name});
  act(() => refreshRecentFleets("another-workspace"));
  expect(fetcher).toHaveBeenCalledTimes(1);
  fetcher.mockImplementationOnce(async () => response({items: [{...active, name: "release-review"}], next_cursor: null, total: null}));
  act(() => refreshRecentFleets(WORKSPACE));
  expect(await screen.findByRole("link", {name: "release-review"})).toBeTruthy();
  expect(screen.queryByRole("link", {name: active.name})).toBeNull();
  view.unmount();
  act(() => refreshRecentFleets(WORKSPACE));
  expect(fetcher).toHaveBeenCalledTimes(2);
});

async function openDelete(name = active.name) {
  render(<RecentFleetList workspace={WORKSPACE} onNavigate={() => {}} />);
  fireEvent.click(await screen.findByRole("button", {name: `Permanently delete fleet: ${name}`}));
  return screen.findByRole("alertdialog");
}

it("deletes directly with the freshly read version, removes the row and leaves the deleted page", async () => {
  const dialog = await openDelete();
  fireEvent.click(within(dialog).getByRole("button", {name: "Permanently delete"}));
  await waitFor(() => expect(screen.queryByRole("link", {name: active.name})).toBeNull());
  expect(calls.some(call => call.init?.method === "PATCH")).toBe(false);
  expect(deleteFleetAction).toHaveBeenCalledExactlyOnceWith(WORKSPACE, FLEET_ID, '"fresh"');
  expect(navigation.replace).toHaveBeenCalledWith(`/w/${WORKSPACE}/fleets/new`);
  expect(navigation.refresh).not.toHaveBeenCalled();
  expect(screen.getByRole("link", {name: `${archived.name} Archived`})).toBeTruthy();
});

it("keeps the row and confirmation open when the version read fails without issuing delete", async () => {
  const dialog = await openDelete();
  readStatus = 503;
  fireEvent.click(within(dialog).getByRole("button", {name: "Permanently delete"}));
  await screen.findByText(/Fleet could not be read/);
  expect(deleteFleetAction).not.toHaveBeenCalled();
  expect(screen.getByRole("link", {name: active.name, hidden: true})).toBeTruthy();
  expect(navigation.replace).not.toHaveBeenCalled();
});

it("retains a deletion refusal for a freshly archived fleet", async () => {
  freshStatus = "archived";
  vi.mocked(deleteFleetAction).mockResolvedValue({ok: false, status: 409, error: "A newer version prevents deletion."});
  const dialog = await openDelete();
  fireEvent.click(within(dialog).getByRole("button", {name: "Permanently delete"}));
  await screen.findByText(/A newer version prevents deletion/);
  expect(calls.some(call => call.init?.method === "PATCH")).toBe(false);
  expect(deleteFleetAction).toHaveBeenCalledWith(WORKSPACE, FLEET_ID, '"fresh"');
  expect(screen.getByRole("link", {name: active.name, hidden: true})).toBeTruthy();
});

it("aborts an in-flight version read when its owner unmounts and never deletes afterward", async () => {
  const pending = Promise.withResolvers<Response>();
  const base = fetcher.getMockImplementation()!;
  let signal: AbortSignal | undefined;
  fetcher.mockImplementationOnce(base);
  const dialog = await openDelete();
  fetcher.mockImplementationOnce(async (_input, init) => {signal = init?.signal ?? undefined; return pending.promise;});
  fireEvent.click(within(dialog).getByRole("button", {name: "Permanently delete"}));
  await waitFor(() => expect(signal).toBeDefined());
  cleanup();
  expect(signal?.aborted).toBe(true);
  await act(async () => pending.resolve(response({...active, etag: '"late"'})));
  expect(deleteFleetAction).not.toHaveBeenCalled();
  expect(navigation.replace).not.toHaveBeenCalled();
});

it("keeps a failed list quiet and retries it when the operator navigates", async () => {
  fetcher.mockImplementationOnce(async () => response({}, 503));
  const view = render(<RecentFleetList workspace={WORKSPACE} onNavigate={() => {}} />);
  await waitFor(() => expect(screen.queryByText("Loading fleets…")).toBeNull());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByRole("button", {name: /refresh|retry/i})).toBeNull();
  expect(screen.queryByText("Your fleets will appear here.")).toBeNull();
  navigation.path = `/w/${WORKSPACE}/fleets/${SECOND_ID}`;
  view.rerender(<RecentFleetList workspace={WORKSPACE} onNavigate={() => {}} />);
  expect(await screen.findByRole("link", {name: active.name})).toBeTruthy();
});

it("switches among twelve loaded fleets without refetching or losing the next page", async () => {
  const clock = vi.spyOn(performance, "now").mockReturnValue(0);
  const others = Array.from({length: 10}, (_, index) => ({
    ...active, id: `0199a801-1000-7000-8000-${String(index + 10).padStart(12, "0")}`, name: `fleet-${index + 3}`,
  }));
  fetcher.mockImplementationOnce(async () => response({items: [active], total: null, next_cursor: "next"}))
    .mockImplementationOnce(async () => response({items: [archived, ...others], total: null, next_cursor: null}));
  const view = render(<RecentFleetList workspace={WORKSPACE} onNavigate={() => {}} />);
  fireEvent.click(await screen.findByRole("button", {name: "Load more fleets"}));
  const second = await screen.findByRole("link", {name: `${archived.name} Archived`});
  expect(screen.getAllByRole("link")).toHaveLength(12);
  navigation.path = `/w/${WORKSPACE}/fleets/${SECOND_ID}`;
  view.rerender(<RecentFleetList workspace={WORKSPACE} onNavigate={() => {}} />);
  expect(second.getAttribute("data-active")).toBe("true");
  expect(screen.getAllByRole("link")).toHaveLength(12);
  expect(fetcher).toHaveBeenCalledTimes(2);
  fetcher.mockImplementationOnce(async () => response({items: [active], total: null, next_cursor: "fresh-next"}))
    .mockImplementationOnce(async () => response({items: [{...archived, name: "archived-review"}, ...others], total: null, next_cursor: null}));
  clock.mockReturnValue(30_001);
  navigation.path = `/w/${WORKSPACE}/fleets/${FLEET_ID}`;
  view.rerender(<RecentFleetList workspace={WORKSPACE} onNavigate={() => {}} />);
  expect(await screen.findByRole("link", {name: "archived-review Archived"})).toBeTruthy();
  expect(screen.getAllByRole("link")).toHaveLength(12);
  const list = `/live/v1/workspaces/${WORKSPACE}/fleets?limit=50`;
  expect(fetcher.mock.calls.map(([input]) => input)).toEqual([
    list, `${list}&starting_after=next`, list, `${list}&starting_after=fresh-next`,
  ]);
});

it("cancels confirmation and deletes an archived fleet without leaving another fleet page", async () => {
  const dialog = await openDelete(archived.name);
  fireEvent.click(within(dialog).getByRole("button", {name: "Cancel"}));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  fireEvent.click(screen.getByRole("button", {name: `Permanently delete fleet: ${archived.name}`}));
  freshStatus = "archived";
  fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Permanently delete"}));
  await waitFor(() => expect(screen.queryByRole("link", {name: `${archived.name} Archived`})).toBeNull());
  expect(navigation.replace).not.toHaveBeenCalled();
});

it("coalesces two confirmation events before React commits the pending button state", async () => {
  const dialog = await openDelete();
  const pending = Promise.withResolvers<Response>();
  fetcher.mockImplementationOnce(async () => pending.promise);
  const button = within(dialog).getByRole("button", {name: "Permanently delete"});
  const before = fetcher.mock.calls.length;
  act(() => {fireEvent.click(button); fireEvent.click(button);});
  expect(fetcher.mock.calls.length - before).toBe(1);
  await act(async () => pending.resolve(response({...active, status: "archived", etag: '"fresh"'})));
  await waitFor(() => expect(deleteFleetAction).toHaveBeenCalledOnce());
});

it("says where fleets will appear when the workspace has none", async () => {
  fetcher.mockImplementationOnce(async () => response({items: [], total: null, next_cursor: null}));
  render(<RecentFleetList workspace={WORKSPACE} onNavigate={vi.fn()} />);
  expect(await screen.findByText("Your fleets will appear here.")).toBeTruthy();
  expect(screen.queryByRole("link")).toBeNull();
});

it("lists a fleet a first message just made once the page moves to its chat", async () => {
  navigation.path = `/w/${WORKSPACE}/fleets/new`;
  fetcher.mockImplementationOnce(async () => response({items: [], total: null, next_cursor: null}));
  const view = render(<RecentFleetList workspace={WORKSPACE} onNavigate={vi.fn()} />);
  await screen.findByText("Your fleets will appear here.");
  navigation.path = `/w/${WORKSPACE}/fleets/${FLEET_ID}`;
  view.rerender(<RecentFleetList workspace={WORKSPACE} onNavigate={vi.fn()} />);
  expect((await screen.findByRole("link", {name: active.name})).getAttribute("data-active")).toBe("true");
});

it("recovers a failed or missing sidebar fleet on window focus or message reconcile without extra happy-path fetches", async () => {
  fetcher.mockImplementationOnce(async () => response({}, 503));
  render(<RecentFleetList workspace={WORKSPACE} onNavigate={vi.fn()} />);
  await waitFor(() => expect(screen.queryByText("Loading fleets…")).toBeNull());
  expect(screen.queryByRole("link")).toBeNull();
  act(() => {window.dispatchEvent(new Event("focus"));});
  expect(await screen.findByRole("link", {name: active.name})).toBeTruthy();
  expect(fetcher).toHaveBeenCalledTimes(2);
  // Already loaded: reconciling a known fleet is a zero-fetch no-op.
  act(() => reconcileRecentFleet(WORKSPACE, FLEET_ID));
  expect(fetcher).toHaveBeenCalledTimes(2);
  // Missing fleet: reconciling an absent fleet triggers one refresh.
  const MISSING_ID = "0199a801-1000-7000-8000-000000000099";
  fetcher.mockImplementationOnce(async () => response({items: [active, {...active, id: MISSING_ID, name: "recovered-fleet"}], total: null, next_cursor: null}));
  act(() => reconcileRecentFleet(WORKSPACE, MISSING_ID));
  expect(await screen.findByRole("link", {name: "recovered-fleet"})).toBeTruthy();
  expect(fetcher).toHaveBeenCalledTimes(3);
});
