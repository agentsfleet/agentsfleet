import { BASE, calls, detail, lists, serve } from "@/tests/helpers/fleet-lists-fixture";
import { useEffect } from "react";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { expect, it } from "vitest";
import { TooltipProvider } from "@agentsfleet/design-system";
import { FLEET_ID, SCHEDULE, WORKSPACE, pageOf, response } from "@/tests/helpers/fleet-fixtures";
import { FleetHeaderStatus } from "../conversation/chrome/FleetHeaderStatus";
import { FleetListsProvider, useFleetLists, type FleetListSeed } from "./FleetListsProvider";
import { FleetListSections } from "./FleetListSections";

const first = pageOf([{...SCHEDULE, status: "paused", description: "Paused timer"}], "a b");
const nextPage = `${BASE}/schedules?starting_after=a+b`;
const schedulePath = `${BASE}/schedules/${SCHEDULE.schedule_id}`;
const stale = {...SCHEDULE, next_run_at: "2026-11-06T03:30:00Z"};
const added = {...SCHEDULE, schedule_id: "0199a801-1000-7000-8000-0000000000e1", description: "New wake-up"};

function openFleet() {
  return render(<TooltipProvider><FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={{...detail, schedules: first}}>
    <FleetHeaderStatus workspaceId={WORKSPACE} fleetId={FLEET_ID} initial={0} schedules={first.items} />
    <FleetListSections />
  </FleetListsProvider></TooltipProvider>);
}

function Reload() {
  const lists = useFleetLists();
  return <button onClick={lists?.reload}>Reload schedules</button>;
}

function fleetWith(schedules: NonNullable<FleetListSeed["schedules"]>, summary = true) {
  return <TooltipProvider><FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={{...detail, schedules}}>
    <FleetHeaderStatus workspaceId={WORKSPACE} fleetId={FLEET_ID} initial={0} schedules={"items" in schedules ? schedules.items : schedules} />
    <FleetListSections workspace={summary ? WORKSPACE : undefined} />
    <Reload />
  </FleetListsProvider></TooltipProvider>;
}

it.each([
  {summary: false, button: `Delete schedule: ${SCHEDULE.description}`, confirm: "Delete schedule"},
  {summary: true, button: "Delete wake-up", confirm: "Delete wake-up"},
])("keeps a confirmed removal out of a late router refresh after $confirm", async ({summary, button, confirm}) => {
  lists();
  serve("DELETE", schedulePath, () => response(null, 204));
  const view = render(fleetWith([SCHEDULE], summary));
  expect(screen.getByText("Scheduled")).toBeTruthy();
  fireEvent.click(await screen.findByRole("button", {name: button}));
  fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: confirm}));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  await act(async () => view.rerender(fleetWith([stale], summary)));
  expect(screen.queryByText(SCHEDULE.description)).toBeNull();
  expect(screen.queryByText("Scheduled")).toBeNull();
  view.rerender(fleetWith([added], summary));
  expect(await screen.findByText(added.description)).toBeTruthy();
  expect(screen.getByText("Scheduled")).toBeTruthy();
  expect(calls.filter(call => call.path.includes("/schedules")).map(call => call.method)).toEqual(["DELETE"]);
});

it("keeps a confirmed deletion out of a late continuation while showing unrelated schedules", async () => {
  lists();
  serve("DELETE", schedulePath, () => response(null, 204));
  serve("GET", nextPage, () => response(pageOf([stale])));
  const view = render(fleetWith([SCHEDULE]));
  fireEvent.click(await screen.findByRole("button", {name: "Delete wake-up"}));
  fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Delete wake-up"}));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  view.rerender(fleetWith(pageOf([{...added, status: "paused"}], "a b")));
  expect(await screen.findByText(added.description)).toBeTruthy();
  expect(screen.queryByText(SCHEDULE.description)).toBeNull();
  expect(screen.queryByText("Scheduled")).toBeNull();
});

it("keeps a confirmed pause across an older seed but accepts a later resume", async () => {
  lists();
  const paused = {...SCHEDULE, status: "paused", run_state: "paused", next_run_at: null};
  serve("GET", schedulePath, () => response({...SCHEDULE, source: "api", etag: '"one"'}));
  serve("PATCH", schedulePath, () => response(paused));
  serve("GET", `${BASE}/schedules`, () => response(pageOf([paused])));
  const view = render(fleetWith([SCHEDULE]));
  fireEvent.click(await screen.findByRole("button", {name: "Pause wake-up"}));
  await screen.findByRole("button", {name: "Resume wake-up"});
  await act(async () => view.rerender(fleetWith([stale])));
  expect(screen.getByRole("button", {name: "Resume wake-up"})).toBeTruthy();
  expect(screen.queryByText("Scheduled")).toBeNull();
  await act(async () => view.rerender(fleetWith([paused])));
  view.rerender(fleetWith([SCHEDULE]));
  expect(await screen.findByText("Scheduled")).toBeTruthy();
  expect(screen.getByRole("button", {name: "Pause wake-up"})).toBeTruthy();
  expect(calls.filter(call => call.path === `${BASE}/schedules`)).toHaveLength(1);
});

it("leaves a pending deletion visible until the scheduler removes it", async () => {
  lists();
  const deleting = {...SCHEDULE, status: "deleting", next_run_at: null};
  serve("DELETE", schedulePath, () => response(deleting));
  serve("GET", `${BASE}/schedules`, () => response(pageOf([deleting])));
  const view = render(fleetWith([SCHEDULE]));
  fireEvent.click(await screen.findByRole("button", {name: "Delete wake-up"}));
  fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Delete wake-up"}));
  await screen.findByText("Removal requested");
  await act(async () => view.rerender(fleetWith([stale])));
  expect(screen.getByText("Removal requested")).toBeTruthy();
  expect(screen.queryByText("Scheduled")).toBeNull();
  serve("GET", `${BASE}/schedules`, () => response(pageOf([])));
  view.rerender(fleetWith([]));
  await waitFor(() => expect(screen.queryByText("Removal requested")).toBeNull());
});

it("keeps a schedule first seen by a live reload until an older empty seed can be checked", async () => {
  lists({schedules: [added]});
  const view = render(fleetWith([]));
  fireEvent.click(screen.getByRole("button", {name: "Reload schedules"}));
  await screen.findByText(added.description);
  await act(async () => view.rerender(fleetWith([])));
  expect(screen.getByText(added.description)).toBeTruthy();
  expect(screen.getByText("Scheduled")).toBeTruthy();
  expect(calls.filter(call => call.path === `${BASE}/schedules`)).toHaveLength(2);
});

it("restarts an in-flight reload instead of accepting an older router seed", async () => {
  lists();
  const pending = Promise.withResolvers<Response>();
  let signal: AbortSignal | null | undefined;
  serve("GET", `${BASE}/schedules`, init => {signal = init.signal; return pending.promise;});
  const view = render(fleetWith([]));
  fireEvent.click(screen.getByRole("button", {name: "Reload schedules"}));
  serve("GET", `${BASE}/schedules`, () => response(pageOf([added])));
  view.rerender(fleetWith([]));
  expect(await screen.findByText(added.description)).toBeTruthy();
  expect(signal?.aborted).toBe(true);
  await act(async () => pending.resolve(response(pageOf([SCHEDULE]))));
  expect(screen.getByText(added.description)).toBeTruthy();
  expect(screen.queryByText(SCHEDULE.description)).toBeNull();
  expect(screen.getByText("Scheduled")).toBeTruthy();
  expect(calls.filter(call => call.path === `${BASE}/schedules`)).toHaveLength(2);
});

it("walks a conflicting paginated refresh only once after a live change", async () => {
  lists({schedules: [added]});
  const view = render(fleetWith([]));
  fireEvent.click(screen.getByRole("button", {name: "Reload schedules"}));
  await screen.findByText(added.description);
  serve("GET", `${BASE}/schedules`, () => response(pageOf([added], "a b")));
  serve("GET", nextPage, () => response(pageOf([SCHEDULE])));
  view.rerender(fleetWith(first));
  expect(await screen.findByText(SCHEDULE.description)).toBeTruthy();
  expect(screen.getByText(added.description)).toBeTruthy();
  expect(calls.filter(call => call.path.includes("/schedules")).map(call => call.path))
    .toEqual([`${BASE}/schedules`, `${BASE}/schedules`, nextPage]);
});

it.each([
  ["cron", "0 12 * * *"],
  ["timezone", "Europe/London"],
  ["message", "Review open incidents."],
  ["description", "Daily incident review"],
] as const)("keeps a live change to %s when the router returns the old schedule", async (field, value) => {
  lists({schedules: [{...SCHEDULE, [field]: value}]});
  function ScheduleField() {
    const schedules = useFleetLists()?.schedules;
    return <span>{schedules?.kind === "ready" && schedules.items[0]?.[field]}</span>;
  }
  const original = () => <FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={{...detail, schedules: [SCHEDULE]}}>
    <ScheduleField /><Reload />
  </FleetListsProvider>;
  const view = render(original());
  fireEvent.click(screen.getByRole("button", {name: "Reload schedules"}));
  await screen.findByText(value);
  await act(async () => view.rerender(original()));
  expect(screen.getByText(value)).toBeTruthy();
});

it("keeps the updated next run when only the schedule timing changed", async () => {
  const current = {...SCHEDULE, next_run_at: "2099-11-06T03:30:00Z"};
  lists({schedules: [current]});
  const view = render(fleetWith([SCHEDULE]));
  fireEvent.click(screen.getByRole("button", {name: "Reload schedules"}));
  const date = new Date(current.next_run_at).toISOString();
  await waitFor(() => expect(screen.getByTitle(SCHEDULE.description).querySelector("time")?.dateTime).toBe(date));
  await act(async () => view.rerender(fleetWith([stale])));
  expect(screen.getByTitle(SCHEDULE.description).querySelector("time")?.dateTime).toBe(date);
});

it("does not restore the Scheduled header after a one-time wake-up fires", async () => {
  const once = {...SCHEDULE, cron: "@once", description: "One-time (Asia/Kolkata)"};
  lists({schedules: [{...once, run_state: "next_run_unavailable", next_run_at: null}]});
  const view = render(fleetWith([once]));
  expect(screen.getByText("Scheduled")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", {name: "Reload schedules"}));
  await screen.findByText("Next wake-up unavailable.");
  await act(async () => view.rerender(fleetWith([once])));
  expect(screen.getByText("Next wake-up unavailable.")).toBeTruthy();
  expect(screen.queryByText("Scheduled")).toBeNull();
});

it("does not let a late seed restore schedules after a refusal", async () => {
  lists({schedules: [added]});
  const view = render(fleetWith([added]));
  expect(await screen.findByText(added.description)).toBeTruthy();
  serve("GET", `${BASE}/schedules`, () => response({}, 403));
  fireEvent.click(screen.getByRole("button", {name: "Reload schedules"}));
  await screen.findByText("Wake-ups unavailable");
  await act(async () => view.rerender(fleetWith([added])));
  expect(screen.getByText("Wake-ups unavailable")).toBeTruthy();
  expect(screen.queryByText(added.description)).toBeNull();
  expect(screen.queryByText("Scheduled")).toBeNull();
  serve("GET", `${BASE}/schedules`, () => response(pageOf([SCHEDULE])));
  fireEvent.click(screen.getByRole("button", {name: "Reload schedules"}));
  expect(await screen.findByText(SCHEDULE.description)).toBeTruthy();
});

it("keeps the original schedule resource when the embedded list is already complete", async () => {
  lists();
  const seen = new Set<unknown>();
  function Observe() {
    const lists = useFleetLists();
    useEffect(() => {seen.add(lists?.schedules);}, [lists?.schedules]);
    return <p>{lists?.pinned.kind}</p>;
  }
  render(<FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={detail}><Observe /></FleetListsProvider>);
  expect(await screen.findByText("ready")).toBeTruthy();
  expect(seen.size).toBe(1);
  expect(calls.filter(call => call.path.includes("/schedules"))).toHaveLength(0);
});

it("uses the embedded page once and shows a later wake-up in the header and list", async () => {
  lists();
  const pending = Promise.withResolvers<Response>();
  serve("GET", nextPage, () => pending.promise);
  serve("GET", `${BASE}/schedules?starting_after=b`, () => response(pageOf([{...SCHEDULE, schedule_id: "later"}])));
  openFleet();
  expect(screen.queryByText("Scheduled")).toBeNull();
  await act(async () => pending.resolve(response(pageOf([], "b"))));
  expect(await screen.findByText("Scheduled")).toBeTruthy();
  expect(screen.getByText("Paused timer")).toBeTruthy();
  expect(screen.getByText(SCHEDULE.description)).toBeTruthy();
  expect(calls.filter(call => call.path.includes("/schedules")).map(call => call.path))
    .toEqual([nextPage, `${BASE}/schedules?starting_after=b`]);
});

it("recovers a dropped continuation from a fresh list without retaining stale schedules", async () => {
  lists();
  serve("GET", nextPage, () => {throw new TypeError("Connection lost");});
  openFleet();
  const error = await screen.findByText("Wake-ups unavailable");
  fireEvent.click(error);
  fireEvent.click(screen.getByRole("button", {name: "Try again"}));
  expect(await screen.findByText(SCHEDULE.description)).toBeTruthy();
  expect(screen.queryByText("Paused timer")).toBeNull();
  expect(calls.filter(call => call.path.includes("/schedules")).map(call => call.path)).toEqual([nextPage, `${BASE}/schedules`]);
});

it("discards an old continuation when a router refresh replaces the same fleet’s schedules", async () => {
  lists();
  const pending = Promise.withResolvers<Response>();
  let signal: AbortSignal | null | undefined;
  serve("GET", nextPage, init => {signal = init.signal; return pending.promise;});
  const view = openFleet();
  await waitFor(() => expect(signal?.aborted).toBe(false));
  view.rerender(<TooltipProvider><FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={detail}>
    <FleetHeaderStatus workspaceId={WORKSPACE} fleetId={FLEET_ID} initial={0} schedules={detail.schedules} />
    <FleetListSections />
  </FleetListsProvider></TooltipProvider>);
  expect(signal?.aborted).toBe(true);
  await act(async () => pending.resolve(response(pageOf([]))));
  expect(await screen.findByText("Scheduled")).toBeTruthy();
  expect(screen.getByText(SCHEDULE.description)).toBeTruthy();
  expect(screen.queryByText("Paused timer")).toBeNull();
  expect(calls.filter(call => call.path.includes("/schedules"))).toHaveLength(1);
});

it("accepts new server schedules even after an earlier retry", async () => {
  lists();
  serve("GET", nextPage, () => response({}, 503));
  const view = openFleet();
  fireEvent.click(await screen.findByText("Wake-ups unavailable"));
  fireEvent.click(screen.getByRole("button", {name: "Try again"}));
  expect(await screen.findByText(SCHEDULE.description)).toBeTruthy();
  serve("GET", `${BASE}/schedules`, () => response({}, 503));
  view.rerender(<TooltipProvider><FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={{...detail, schedules: first.items}}>
    <FleetHeaderStatus workspaceId={WORKSPACE} fleetId={FLEET_ID} initial={0} schedules={first.items} />
    <FleetListSections />
  </FleetListsProvider></TooltipProvider>);
  expect(await screen.findByText("Paused timer")).toBeTruthy();
  expect(screen.queryByText("Scheduled")).toBeNull();
  expect(screen.queryByText(SCHEDULE.description)).toBeNull();
  expect(calls.filter(call => call.path.includes("/schedules")).map(call => call.path)).toEqual([nextPage, `${BASE}/schedules`]);
});
