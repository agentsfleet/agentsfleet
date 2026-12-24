import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, createEvent, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { StrictMode } from "react";
import { TooltipProvider } from "@agentsfleet/design-system";
import { MobileNavigation } from "./MobileNavigation";
import { FleetSelectionProvider } from "./FleetSelection";
import { WorkspaceSearch } from "./WorkspaceSearch";
import { RecentFleetList } from "./RecentFleetList";
import { deleteFleetAction } from "@/app/(dashboard)/w/[workspaceId]/fleets/actions";
import { FLEET_DETAIL, FLEET_ID, WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { refreshRecentFleets } from "@/lib/api/use-recent-page";

vi.mock("@/app/(dashboard)/w/[workspaceId]/integrations/connector-actions", () => ({serviceDestinations: async () => []}));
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

it("pulses the focused sidebar link once per selection when motion is allowed", async () => {
  const preference = Object.assign(new EventTarget(), {matches: true});
  const media = vi.spyOn(window, "matchMedia").mockReturnValue(preference as MediaQueryList);
  const navigate = vi.fn();
  render(<FleetSelectionProvider><RecentFleetList workspace={WORKSPACE} onNavigate={navigate} /></FleetSelectionProvider>);
  const link = await screen.findByRole("link", {name: active.name});
  link.focus();
  const signal = () => link.querySelector(".fleet-light");
  const animationEnd = (name: string) => {
    const icon = signal()!;
    const event = createEvent.animationEnd(icon);
    Object.defineProperty(event, "animationName", {value: name});
    fireEvent(icon, event);
  };
  fireEvent.click(link, {ctrlKey: true});
  expect(navigate).not.toHaveBeenCalled();
  expect(signal()?.getAttribute("data-picked")).toBeNull();

  fireEvent.click(link);
  expect(media).toHaveBeenCalledWith("(prefers-reduced-motion: no-preference) and (forced-colors: none)");
  expect(document.activeElement).toBe(link);
  expect(signal()?.getAttribute("data-picked")).toBe("1");
  animationEnd("another-animation");
  expect(signal()?.getAttribute("data-picked")).toBe("1");

  fireEvent.click(link);
  expect(signal()?.getAttribute("data-picked")).toBe("2");
  animationEnd("fleet-selection-ring");
  expect(signal()?.getAttribute("data-picked")).toBeNull();
  expect(document.activeElement).toBe(link);

  fireEvent.click(link);
  expect(signal()?.getAttribute("data-picked")).toBe("3");
  act(() => {preference.dispatchEvent(new Event("change"));});
  expect(signal()?.getAttribute("data-picked")).toBe("3");
  preference.matches = false;
  act(() => {preference.dispatchEvent(new Event("change"));});
  expect(signal()?.getAttribute("data-picked")).toBeNull();
  fireEvent.click(link);
  expect(signal()?.getAttribute("data-picked")).toBeNull();
  expect(navigate).toHaveBeenCalledTimes(4);
});

it("keeps idle fleets active, separates archived dates and opens a folded list without a refetch", async () => {
  fetcher.mockImplementationOnce(async () => response({items: [{...active, events_processed: "0"}, archived], total: null, next_cursor: null}));
  render(<RecentFleetList workspace={WORKSPACE} onNavigate={vi.fn()} />);
  await screen.findByRole("link", {name: active.name});
  expect(screen.queryByText(archived.name)).toBeNull();
  const details = screen.getByText("Your Fleets").closest("details");
  if (!details) throw new Error("Missing fleet list disclosure");
  details.open = false;
  fireEvent.click(screen.getByRole("button", {name: "Show archived fleets"}));
  expect(details.open).toBe(true);
  const link = screen.getByRole("link", {name: /Archived fleet Archived · Last updated Jan 1, 1970/});
  expect(link.querySelector("time")?.getAttribute("datetime")).toBe("1970-01-01T00:00:00.000Z");
  expect(link.getAttribute("title")).toBe(`${archived.name} · archived`);
  expect(screen.queryByText(active.name)).toBeNull();
  fireEvent.click(screen.getByRole("button", {name: "Show active fleets"}));
  expect(screen.getByRole("link", {name: active.name})).toBeTruthy();
  expect(fetcher).toHaveBeenCalledOnce();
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
  if (name === archived.name) fireEvent.click(await screen.findByRole("button", {name: "Show archived fleets"}));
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
  expect(screen.getByText("No active fleets.")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", {name: "Show archived fleets"}));
  expect(screen.getByRole("link", {name: /Archived fleet/})).toBeTruthy();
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
  expect(await screen.findByRole("link", {name: /Archived fleet/})).toBeTruthy();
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
  await screen.findByRole("link", {name: "fleet-12"});
  expect(screen.getAllByRole("link")).toHaveLength(11);
  navigation.path = `/w/${WORKSPACE}/fleets/${SECOND_ID}`;
  view.rerender(<RecentFleetList workspace={WORKSPACE} onNavigate={() => {}} />);
  expect(screen.getByRole("link", {name: /Archived fleet/}).getAttribute("data-active")).toBe("true");
  expect(screen.getAllByRole("link")).toHaveLength(1);
  expect(fetcher).toHaveBeenCalledTimes(2);
  fetcher.mockImplementationOnce(async () => response({items: [active], total: null, next_cursor: "fresh-next"}))
    .mockImplementationOnce(async () => response({items: [{...archived, name: "archived-review"}, ...others], total: null, next_cursor: null}));
  clock.mockReturnValue(30_001);
  navigation.path = `/w/${WORKSPACE}/fleets/${FLEET_ID}`;
  view.rerender(<RecentFleetList workspace={WORKSPACE} onNavigate={() => {}} />);
  expect(await screen.findByRole("link", {name: active.name})).toBeTruthy();
  expect(screen.getAllByRole("link")).toHaveLength(11);
  fireEvent.click(screen.getByRole("button", {name: "Show archived fleets"}));
  expect(await screen.findByRole("link", {name: /archived-review Archived/})).toBeTruthy();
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
  await screen.findByText("No archived fleets.");
  expect(screen.queryByRole("link", {name: /Archived fleet/})).toBeNull();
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


it("reveals an older archived search result outside the first sidebar page, including a repeat selection", async () => {
  const older = {...archived, name: "war-room"};
  const tree = () => <FleetSelectionProvider>
    <WorkspaceSearch workspace={WORKSPACE} collapsed={false} />
    <RecentFleetList workspace={WORKSPACE} onNavigate={vi.fn()} />
  </FleetSelectionProvider>;
  const firstPage = async () => response({items: [active], total: null, next_cursor: "next"});
  fetcher.mockImplementationOnce(firstPage);
  const view = render(tree());
  await screen.findByRole("link", {name: active.name});
  for (const attempt of [1, 2]) {
    fetcher.mockImplementationOnce(async () => response({items: [active, older], total: null, next_cursor: null}));
    fireEvent.keyDown(window, {key: "k", ctrlKey: true});
    const dialog = within(await screen.findByRole("dialog"));
    fireEvent.change(dialog.getByRole("searchbox"), {target: {value: "archived"}});
    const result = await dialog.findByRole("link", {name: /war-room Archived · Last updated Jan 1, 1970/});
    expect(dialog.queryByRole("link", {name: active.name})).toBeNull();
    expect(result.getAttribute("href")).toBe(`/w/${WORKSPACE}/fleets/${SECOND_ID}`);
    fireEvent.click(result);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    if (attempt === 1) {
      fetcher.mockImplementationOnce(firstPage);
      navigation.path = `/w/${WORKSPACE}/fleets/${SECOND_ID}`;
      view.rerender(tree());
    }
    const current = await screen.findByRole("link", {name: /war-room/});
    expect(current.getAttribute("aria-current")).toBe("page");
    fireEvent.click(screen.getByRole("button", {name: "Show active fleets"}));
    expect(screen.queryByText(older.name)).toBeNull();
  }
  fireEvent.click(screen.getByRole("button", {name: "Show archived fleets"}));
  fireEvent.click(screen.getByRole("button", {name: "Permanently delete fleet: war-room"}));
  freshStatus = "archived";
  fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Permanently delete"}));
  await waitFor(() => expect(navigation.replace).toHaveBeenCalledWith(`/w/${WORKSPACE}/fleets/new`));
  expect(screen.queryByText(older.name)).toBeNull();
});


it("reopens a mobile drawer at the selected archived fleet from page two without duplicating it", async () => {
  const firstPage = async () => response({items: [active], total: null, next_cursor: "next"});
  const secondPage = async () => response({items: [archived], total: null, next_cursor: null});
  fetcher.mockImplementationOnce(firstPage).mockImplementationOnce(secondPage);
  const drawer = () => <TooltipProvider><FleetSelectionProvider>
    <MobileNavigation pathname={navigation.path} workspaceId={WORKSPACE} account="account" />
  </FleetSelectionProvider></TooltipProvider>;
  const view = render(drawer());
  const open = screen.getByRole("button", {name: "Open navigation"});
  fireEvent.click(open);
  await screen.findByRole("link", {name: active.name});
  fireEvent.click(screen.getByRole("button", {name: "Show archived fleets"}));
  fireEvent.click(screen.getByRole("button", {name: "Load more fleets"}));
  fireEvent.click(await screen.findByRole("link", {name: /Archived fleet/}));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  navigation.path = `/w/${WORKSPACE}/fleets/${SECOND_ID}`;
  view.rerender(drawer());
  fireEvent.click(open);
  const current = await screen.findByRole("link", {name: /Archived fleet/});
  expect(current.getAttribute("aria-current")).toBe("page");
  expect(screen.queryByRole("link", {name: active.name})).toBeNull();
  expect(screen.queryByRole("button", {name: "Load more fleets"})).toBeNull();
  expect(screen.getAllByRole("link", {name: /Archived fleet/})).toHaveLength(1);
  expect(fetcher).toHaveBeenCalledTimes(2);
});

it("keeps a warm list through settings and drawer changes, and drops it with its owner", async () => {
  const tree = (key: string, open = true) => <FleetSelectionProvider key={key}>
    {open && <RecentFleetList workspace={WORKSPACE} onNavigate={vi.fn()} />}
  </FleetSelectionProvider>;
  const view = render(tree("one", false));
  expect(fetcher).not.toHaveBeenCalled();
  view.rerender(tree("one"));
  await screen.findByRole("link", {name: active.name});
  for (const path of ["secrets", "settings/models", "settings/members", "fleets/new"]) {
    navigation.path = `/w/${WORKSPACE}/${path}`;
    view.rerender(tree("one"));
  }
  view.rerender(tree("one", false));
  view.rerender(tree("one"));
  await screen.findByRole("link", {name: active.name});
  expect(fetcher).toHaveBeenCalledOnce();
  view.rerender(tree("two"));
  expect(calls[0]?.init?.signal?.aborted).toBe(true);
  await screen.findByRole("link", {name: active.name});
  expect(fetcher).toHaveBeenCalledTimes(2);
});

it("shares one visible fleet list during a repeated mount at the same route", async () => {
  render(<StrictMode><RecentFleetList workspace={WORKSPACE} onNavigate={vi.fn()} /></StrictMode>);
  expect(await screen.findAllByRole("link", {name: active.name})).toHaveLength(1);
  expect(calls.filter(call => call.path.endsWith("/fleets?limit=50")).length).toBeGreaterThan(0);
});
