import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { FLEET_DETAIL, FLEET_ID, WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { RecentFleetList } from "./RecentFleetList";

const navigation = vi.hoisted(() => ({path: "", query: "", replace: vi.fn(), refresh: vi.fn()}));
vi.mock("next/navigation", () => ({useRouter: () => navigation, usePathname: () => navigation.path, useSearchParams: () => new URLSearchParams(navigation.query)}));
vi.mock("@/lib/auth/client", () => ({useCurrentUser: () => ({userId: "owner", isLoaded: true, isSignedIn: true})}));
vi.mock("@/app/(dashboard)/w/[workspaceId]/fleets/actions", () => ({deleteFleetAction: vi.fn(), setFleetStatusAction: vi.fn()}));
const SECOND_ID = "0199a801-1000-7000-8000-000000000008";
const active = {...FLEET_DETAIL, status: "active"};
const archived = {...active, id: SECOND_ID, name: "Archived fleet", status: "archived"};
const fetcher = vi.fn<(input: string | URL | Request) => Promise<Response>>();

beforeEach(() => {
  navigation.path = `/w/${WORKSPACE}/fleets/${FLEET_ID}`;
  fetcher.mockReset();
  vi.stubGlobal("fetch", fetcher);
});
afterEach(() => {cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals();});

it("switches among twelve loaded fleets without refetching or losing the next page", async () => {
  const nextPage = Promise.withResolvers<Response>();
  const clock = vi.spyOn(performance, "now").mockReturnValue(0);
  const others = Array.from({length: 10}, (_, index) => ({
    ...active, id: `0199a801-1000-7000-8000-${String(index + 10).padStart(12, "0")}`, name: `fleet-${index + 3}`,
  }));
  fetcher.mockImplementationOnce(async () => response({items: [active], total: null, next_cursor: "next"}))
    .mockImplementationOnce(async () => nextPage.promise);
  const view = render(<RecentFleetList workspace={WORKSPACE} onNavigate={() => {}} />);
  const more = await screen.findByRole("button", {name: "Load more"});
  fireEvent.click(more);
  expect(more.getAttribute("aria-busy")).toBe("true");
  expect(more.hasAttribute("disabled")).toBe(true);
  expect(within(more).getByRole("status").textContent).toBe("Loading more fleets");
  expect(screen.getByRole("link", {name: active.name})).toBeTruthy();
  fireEvent.click(more);
  expect(fetcher).toHaveBeenCalledTimes(2);
  await act(async () => nextPage.resolve(response({items: [archived, ...others], total: null, next_cursor: null})));
  expect(screen.queryByRole("button", {name: "Load more"})).toBeNull();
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
  const list = `/live/v1/workspaces/${WORKSPACE}/fleets`;
  expect(fetcher.mock.calls.map(([input]) => input)).toEqual([
    list, `${list}?starting_after=next`, list, `${list}?starting_after=fresh-next`,
  ]);
});

it("keeps the old rows and retries the same cursor after a page failure", async () => {
  fetcher.mockResolvedValueOnce(response({items: [active], next_cursor: "more", total: null}))
    .mockResolvedValueOnce(response({}, 503))
    .mockResolvedValueOnce(response({items: [{...active, id: SECOND_ID, name: "Second"}], next_cursor: null, total: null}));
  render(<RecentFleetList workspace={WORKSPACE} onNavigate={() => {}} />);
  fireEvent.click(await screen.findByRole("button", {name: "Load more"}));
  const retry = await screen.findByRole("button", {name: "Try again"});
  expect(screen.getByRole("link", {name: active.name})).toBeTruthy();
  fireEvent.click(retry);
  await screen.findByRole("link", {name: "Second"});
  expect(fetcher.mock.calls[1]?.[0]).toEqual(fetcher.mock.calls[2]?.[0]);
  expect(screen.getAllByRole("link")).toHaveLength(2);
});
