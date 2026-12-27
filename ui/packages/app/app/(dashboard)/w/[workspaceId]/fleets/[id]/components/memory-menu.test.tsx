import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, render, renderHook, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { TooltipProvider } from "@agentsfleet/design-system";
import { EVENTS } from "@/lib/analytics/events";
import { FLEET_DETAIL } from "@/tests/helpers/fleet-fixtures";
import { FleetActions } from "./FleetActions";
import { useMemorySharing } from "./MemorySharing";

const capture = vi.hoisted(() => vi.fn());
vi.mock("@/lib/analytics/posthog", () => ({captureProductEvent: capture}));
const {save, list, refresh, read} = vi.hoisted(() => ({save: vi.fn(), list: vi.fn(), refresh: vi.fn(), read: vi.fn()}));
vi.mock("@/lib/api/fleet-client", () => ({readFleetDetail: read}));
vi.mock("../../actions", () => ({setMemoryAccessAction: save, listFleetMemoriesAction: list, forgetMemoryAction: vi.fn()}));
vi.mock("next/navigation", () => ({useRouter: () => ({refresh})}));
beforeEach(() => {capture.mockReset(); read.mockReset(); save.mockReset(); list.mockReset().mockResolvedValue({ok: true, data: {total: null, items: [], next_cursor: null}}); refresh.mockReset();});
afterEach(cleanup);
const OFF = {read: false, publish: false};
const ON = {read: true, publish: true};
const sharing = () => screen.getByRole("switch", {name: "Share memories"});

function menu(canGrant = true, access = OFF) {
  return <TooltipProvider><FleetActions workspaceId="workspace" canGrant={canGrant} fleet={{id: "fleet", name: "release-watch", status: "active", memory_access: access}} /></TooltipProvider>;
}

async function browse(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole("button", {name: "Fleet actions"}));
  await user.click(screen.getByRole("menuitem", {name: "Saved memories"}));
  await screen.findByRole("dialog", {name: "Saved memories"});
}

async function openMemories() {
  const user = userEvent.setup({delay: null});
  render(menu());
  await browse(user);
  return user;
}

it("opens one memory setting without loading or sharing anything from the fleet menu", async () => {
  const user = userEvent.setup({delay: null});
  render(menu());
  await user.click(screen.getByRole("button", {name: "Fleet actions"}));
  expect(screen.queryByRole("menuitemcheckbox")).toBeNull();
  expect(list.mock.calls).toEqual([]);
  await user.click(screen.getByRole("menuitem", {name: "Saved memories"}));
  expect(await screen.findAllByRole("switch")).toHaveLength(1);
  expect(sharing().getAttribute("aria-checked")).toBe("false");
  expect(document.getElementById(sharing().getAttribute("aria-describedby") ?? "")?.textContent)
    .toBe("Share and receive memories with other fleets in this workspace.");
  expect(save).not.toHaveBeenCalled();
});

it("changes both permissions in one save and preserves the result when reopened", async () => {
  save.mockResolvedValueOnce({ok: true, data: ON}).mockResolvedValueOnce({ok: true, data: OFF});
  const user = await openMemories();
  await user.click(sharing());
  expect(sharing().getAttribute("aria-checked")).toBe("true");
  expect(save).toHaveBeenCalledExactlyOnceWith("workspace", "fleet", ON);
  await user.keyboard("{Escape}");
  await browse(user);
  expect(sharing().getAttribute("aria-checked")).toBe("true");
  await user.click(sharing());
  expect(save).toHaveBeenLastCalledWith("workspace", "fleet", OFF);
  expect(sharing().getAttribute("aria-checked")).toBe("false");
  expect(refresh).not.toHaveBeenCalled();
});

it("changes sharing with the keyboard while keeping the dialog open", async () => {
  save.mockResolvedValue({ok: true, data: ON});
  const user = await openMemories();
  sharing().focus();
  await user.keyboard(" ");
  await waitFor(() => expect(sharing().getAttribute("aria-checked")).toBe("true"));
  expect(save).toHaveBeenCalledExactlyOnceWith("workspace", "fleet", ON);
});

// Value: protects=opening existing one-way access never grants more access; fails_when=the dialog silently enables publishing;
// why_new=one switch now controls two independent permissions; seam=server action; no_claim=API authorization.
it.each([
  [{read: true, publish: false}, "This fleet only receives memories from other fleets."],
  [{read: false, publish: true}, "This fleet only sends memories to other fleets."],
] as const)("explains one-way access and can turn it off safely (%o)", async (access, description) => {
  save.mockResolvedValue({ok: true, data: OFF});
  const user = userEvent.setup({delay: null});
  render(menu(true, access)); await browse(user);
  expect(screen.getByText(description)).toBeTruthy();
  expect(save).not.toHaveBeenCalled();
  expect(sharing().getAttribute("aria-checked")).toBe("true");
  await user.click(sharing());
  expect(save).toHaveBeenCalledExactlyOnceWith("workspace", "fleet", OFF);
  expect(sharing().getAttribute("aria-checked")).toBe("false");
});

it.each([403, 409])("keeps the previous permission and shows a refused save (%i)", async status => {
  save.mockResolvedValue({ok: false, status, error: "Memory change refused"});
  const user = await openMemories();
  await user.click(sharing());
  expect((await screen.findByRole("alert")).textContent).toContain("Memory change refused");
  expect(sharing().getAttribute("aria-checked")).toBe("false");
  expect(refresh).not.toHaveBeenCalled();
});

it("uses the scope recovery message instead of a raw action error", async () => {
  save.mockResolvedValue({ok: false, status: 403, errorCode: "UZ-AUTH-022", error: "Internal grant implementation detail"});
  const user = await openMemories();
  await user.click(sharing());
  expect((await screen.findByRole("alert")).textContent).toContain("You need an additional scope");
  expect(screen.getByRole("alert").textContent).not.toContain("Internal grant");
  expect(sharing().getAttribute("aria-checked")).toBe("false");
});

it("permits retry after transport loss and blocks overlapping saves", async () => {
  const pending = Promise.withResolvers<unknown>();
  save.mockReturnValueOnce(pending.promise).mockResolvedValueOnce({ok: true, data: ON});
  const user = await openMemories();
  await user.click(sharing());
  expect(sharing().getAttribute("aria-disabled")).toBe("true");
  await user.click(sharing());
  expect(save.mock.calls).toHaveLength(1);
  read.mockResolvedValueOnce({...FLEET_DETAIL, memory_access: OFF});
  pending.reject(new Error("Connection lost"));
  await screen.findByRole("alert");
  await user.click(sharing());
  await waitFor(() => expect(sharing().getAttribute("aria-checked")).toBe("true"));
});

// Value: protects=one memory grant write during rapid input and background refresh; fails_when=duplicate events write twice or props replace pending state;
// why_new=the overlap test waits for the disabled state first; seam=none; no_claim=backend exactly-once writes.
it("keeps the observed permission until its single pending change is confirmed", async () => {
  const pending = Promise.withResolvers<unknown>();
  save.mockReturnValueOnce(pending.promise);
  const user = userEvent.setup({delay: null});
  const view = render(menu());
  await browse(user);
  const control = sharing();
  act(() => {control.click(); control.click();});
  view.rerender(menu(true, {read: true, publish: true}));
  expect(control.getAttribute("aria-checked")).toBe("false");
  expect(save).toHaveBeenCalledExactlyOnceWith("workspace", "fleet", ON);
  await act(async () => pending.resolve({ok: true, data: ON}));
  expect(control.getAttribute("aria-checked")).toBe("true");
  expect(refresh).not.toHaveBeenCalled();
});

it("issues at most one change before React can disable the memory controls", async () => {
  const pending = Promise.withResolvers<unknown>();
  const access = {read: false, publish: false};
  save.mockReturnValueOnce(pending.promise);
  const {result} = renderHook(() => useMemorySharing("workspace", "fleet", access));
  act(() => {void result.current.change(true); void result.current.change(false);});
  expect(save).toHaveBeenCalledExactlyOnceWith("workspace", "fleet", ON);
  await act(async () => pending.resolve({ok: true, data: ON}));
  expect(result.current.access).toEqual(ON);
});

it("lets a viewer open saved memories without exposing permission changes", async () => {
  list.mockResolvedValue(firstPage);
  const user = userEvent.setup({delay: null});
  render(menu(false)); await user.click(screen.getByRole("button", {name: "Fleet actions"}));
  expect(screen.queryByRole("menuitemcheckbox")).toBeNull();
  await user.click(screen.getByRole("menuitem", {name: "Saved memories"}));
  expect(await screen.findByRole("dialog", {name: "Saved memories"})).toBeTruthy();
  expect(await screen.findByText(first.content)).toBeTruthy();
  expect(screen.getByText("Private")).toBeTruthy();
  expect(screen.queryByRole("button", {name: /Forget/})).toBeNull();
  expect(screen.queryByRole("menu")).toBeNull();
  expect(screen.queryByRole("switch")).toBeNull();
  expect(save.mock.calls).toEqual([]);
});

it("keeps memory loading failure visible and retries without closing the conversation", async () => {
  list.mockResolvedValueOnce({ok: false, error: "Memories unavailable"}).mockResolvedValueOnce({ok: true, data: {total: null, items: [], next_cursor: null}});
  const user = await openMemories();
  expect((await screen.findByRole("alert")).textContent).toContain("Memories unavailable");
  await user.click(screen.getByRole("button", {name: "Try again"}));
  expect(await screen.findByText("No saved memories yet")).toBeTruthy();
});

// Value: protects=retry after a rejected memories request; fails_when=transport loss becomes an empty-memory claim;
// why_new=the existing retry test covered a returned refusal only; seam=none; no_claim=memory persistence.
it("shows transport loss as a loading error and permits retry in the same dialog", async () => {
  list.mockRejectedValueOnce(new TypeError("Connection lost"))
    .mockResolvedValueOnce({ok: true, data: {total: null, items: [], next_cursor: null}});
  const user = await openMemories();
  expect((await screen.findByRole("alert")).textContent).toContain("Saved memories could not be loaded.");
  expect(capture.mock.calls).toEqual([[EVENTS.fleet_memory_request_failed, {level: "warn", operation: "list"}]]);
  expect(screen.queryByText("No saved memories yet")).toBeNull();
  const dialog = screen.getByRole("dialog");
  await user.click(screen.getByRole("button", {name: "Try again"}));
  expect(await screen.findByText("No saved memories yet")).toBeTruthy();
  expect(screen.getByRole("dialog")).toBe(dialog);
  expect(screen.queryByRole("alert")).toBeNull();
});

// Value: protects=closed-dialog response isolation; fails_when=an old success or rejection contaminates a reopened browser;
// why_new=no existing request completed after its browser unmounted; seam=none; no_claim=request cancellation.
it.each(["resolve", "reject"])("ignores a previous memories request after closing and reopening (%s)", async completion => {
  const pending = Promise.withResolvers<unknown>();
  list.mockReturnValueOnce(pending.promise).mockResolvedValueOnce({ok: true, data: {total: null, items: [], next_cursor: null}});
  const user = await openMemories();
  const loading = (await screen.findByText("Loading saved memories")).closest('[role="status"]');
  expect(loading?.getAttribute("aria-busy")).toBe("true");
  expect(loading?.querySelector("svg")).toBeTruthy();
  // The loading text mounts before the menu hands pointer interaction to the dialog.
  await waitFor(() => expect(getComputedStyle(screen.getByRole("dialog")).pointerEvents).toBe("auto"));
  await user.click(screen.getByRole("button", {name: "Close"}));
  const trigger = screen.getByRole("button", {name: "Fleet actions"});
  await waitFor(() => expect(document.activeElement).toBe(trigger));
  await user.click(trigger);
  await user.click(screen.getByRole("menuitem", {name: "Saved memories"}));
  expect(await screen.findByText("No saved memories yet")).toBeTruthy();
  await act(async () => {
    if (completion === "reject") pending.reject(new TypeError("Old connection failed"));
    else pending.resolve({ok: false, error: "Old memories unavailable"});
  });
  expect(screen.getByText("No saved memories yet")).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByText("Loading saved memories")).toBeNull();
});

const first = {category: "core", key: "first", content: "Review the draft.", writer_fleet_id: "fleet", visibility: "fleet", updated_at: "2026-12-25T00:00:00Z"};
const firstPage = {ok: true, data: {total: null, items: [first], next_cursor: "older:1"}};

async function openFirstPage() {
  const user = userEvent.setup({delay: null});
  render(menu());
  await user.click(screen.getByRole("button", {name: "Fleet actions"}));
  await user.click(screen.getByRole("menuitem", {name: "Saved memories"}));
  await screen.findByText(first.content);
  expect(list).toHaveBeenCalledExactlyOnceWith("workspace", "fleet", null);
  return user;
}

// Value: protects=an interrupted next page keeps the loaded rows and the cursor; fails_when=retry restarts or duplicates the page;
// why_new=first-read errors have no earlier page; seam=server action result; no_claim=backend paging.
it("retains the first memories while the next page loads and retries only the failed page", async () => {
  const pending = Promise.withResolvers<unknown>();
  list.mockResolvedValueOnce(firstPage).mockReturnValueOnce(pending.promise)
    .mockResolvedValueOnce({ok: true, data: {total: null, items: [{...first, key: "older", content: "Use the staging branch."}], next_cursor: null}});
  const user = await openFirstPage();
  await user.click(screen.getByRole("button", {name: "Show more memories"}));
  expect(screen.getByText("Loading more memories")).toBeTruthy();
  expect(screen.getByText(first.content)).toBeTruthy();
  await act(async () => pending.reject(new Error("Connection lost")));
  await user.click(screen.getByRole("button", {name: "Try again"}));
  expect(await screen.findByText("Use the staging branch.")).toBeTruthy();
  expect(screen.getAllByText(first.content)).toHaveLength(1);
  expect(list.mock.calls.map(call => call[2])).toEqual([null, "older:1", "older:1"]);
  expect(screen.queryByRole("button", {name: "Show more memories"})).toBeNull();
});

// Value: protects=cursor loop detection after the move to one page per click; fails_when=duplicate rows appear;
// why_new=no prior dialog test received a repeated cursor; seam=server action result; no_claim=API keyset ordering.
it("refuses a repeated memory cursor without appending duplicate rows", async () => {
  list.mockResolvedValue(firstPage);
  const user = await openFirstPage();
  await user.click(screen.getByRole("button", {name: "Show more memories"}));
  expect((await screen.findByRole("alert")).textContent).toContain("Couldn’t load more memories");
  expect(screen.getAllByText(first.content)).toHaveLength(1);
  expect(list).toHaveBeenCalledTimes(2);
});

// Value: protects=earlier pages disappear after access loss; fails_when=an older page remains readable;
// why_new=retry after missed permission differs from a transport error; seam=server action result; no_claim=server authorization.
it.each([401, 403, 404])("clears private memories when the next page returns %s", async status => {
  list.mockResolvedValueOnce(firstPage).mockResolvedValueOnce({ok: false, status, error: "Access denied"})
    .mockResolvedValueOnce({ok: true, data: {total: null, items: [], next_cursor: null}});
  const user = await openFirstPage();
  await user.click(screen.getByRole("button", {name: "Show more memories"}));
  await screen.findByRole("alert");
  expect(screen.queryByText(first.content)).toBeNull();
  await user.click(screen.getByRole("button", {name: "Try again"}));
  await screen.findByText("No saved memories yet");
  expect(list).toHaveBeenLastCalledWith("workspace", "fleet", null);
});

// Value: protects=a committed grant after a lost response; fails_when=the user sees disabled sharing or a duplicate update;
// why_new=the earlier transport test exercises a rejected write; seam=action and fleet read; no_claim=server durability.
it("checks a lost response without repeating a committed change", async () => {
  save.mockRejectedValueOnce(new Error("Disconnected"));
  read.mockResolvedValueOnce({...FLEET_DETAIL, memory_access: ON});
  const user = await openMemories();
  await user.click(sharing());
  await waitFor(() => expect(sharing().getAttribute("aria-checked")).toBe("true"));
  expect(read).toHaveBeenCalledWith("workspace", "fleet", expect.any(AbortSignal));
  expect(capture.mock.calls).toEqual([[EVENTS.fleet_memory_request_failed, {level: "warn", operation: "save"}]]);
  expect(save).toHaveBeenCalledOnce();
  expect(screen.queryByRole("alert")).toBeNull();
});

// Value: protects=an unknown outcome can be checked securely; fails_when=check writes again or shows a guessed result;
// why_new=no prior failed read after a save; seam=action and fleet read; no_claim=the server status.
it("shows an unconfirmed setting until a read succeeds", async () => {
  save.mockResolvedValueOnce({ok: false, status: 503, error: "Unavailable"});
  read.mockRejectedValueOnce(new Error("Offline")).mockResolvedValueOnce({...FLEET_DETAIL, memory_access: ON});
  const user = await openMemories();
  await user.click(sharing());
  const check = await screen.findByRole("button", {name: "Check again"});
  expect(capture.mock.calls).toEqual([[EVENTS.fleet_memory_request_failed, {level: "warn", operation: "confirm"}]]);
  expect(screen.queryByRole("switch")).toBeNull();
  await user.click(check);
  expect(sharing().getAttribute("aria-checked")).toBe("true");
  expect(save).toHaveBeenCalledOnce();
});

// Value: protects=refresh during a refused write; fails_when=an outdated setting wins;
// why_new=the pending-change case confirms success; seam=server action; no_claim=other tabs receive updates.
it("uses a fresh permission when a pending change is refused", async () => {
  const pending = Promise.withResolvers<unknown>();
  save.mockReturnValueOnce(pending.promise);
  const user = userEvent.setup({delay: null});
  const view = render(menu()); await browse(user);
  await user.click(sharing());
  view.rerender(menu(true, ON));
  await act(async () => pending.resolve({ok: false, status: 403, error: "Denied"}));
  expect(sharing().getAttribute("aria-checked")).toBe("true");
});

// Value: protects=viewer revocation clears all previously shared rows; fails_when=a delayed page restores them;
// why_new=read-only viewers have no switch; seam=server action; no_claim=authorization at the endpoint.
it("drops shared rows and pending pages when a viewer loses shared access", async () => {
  const pending = Promise.withResolvers<unknown>();
  const shared = {...first, writer_fleet_id: "other", visibility: "workspace"};
  list.mockResolvedValueOnce({ok: true, data: {total: null, items: [shared], next_cursor: "older"}}).mockReturnValueOnce(pending.promise);
  const user = userEvent.setup({delay: null});
  const view = render(menu(false, ON)); await browse(user);
  await screen.findByText(first.content);
  await user.click(screen.getByRole("button", {name: "Show more memories"}));
  view.rerender(menu(false, OFF));
  await screen.findByText("No saved memories yet");
  await act(async () => pending.resolve(firstPage));
  expect(screen.queryByText(first.content)).toBeNull();
  expect(list.mock.calls.map(call => call[2])).toEqual([null, "older", null]);
});

// Value: protects=normal navigation stays out of failure reporting; fails_when=an aborted read reports an outage;
// why_new=other transport tests keep the fleet mounted; seam=read cancellation; no_claim=delivery to analytics.
it("does not report a cancelled sharing check after leaving the fleet", async () => {
  const pending = Promise.withResolvers<unknown>();
  read.mockReturnValueOnce(pending.promise);
  const hook = renderHook(() => useMemorySharing("workspace", "fleet", OFF));
  const check = hook.result.current.change();
  hook.unmount();
  pending.reject(new Error("Navigation"));
  await check;
  expect(capture).not.toHaveBeenCalled();
});
