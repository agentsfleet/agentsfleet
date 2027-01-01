import { BASE, calls, detail, lists, serve } from "@/tests/helpers/fleet-lists-fixture";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it } from "vitest";
import { TooltipProvider } from "@agentsfleet/design-system";
import { FLEET_ID, SCHEDULE, WORKSPACE, pageOf, response } from "@/tests/helpers/fleet-fixtures";
import { FleetHeaderStatus } from "../conversation/chrome/FleetHeaderStatus";
import { FleetListsProvider } from "./FleetListsProvider";
import { FleetListSections } from "./FleetListSections";

const first = pageOf([{...SCHEDULE, status: "paused", description: "Paused timer"}], "a b");
const nextPage = `${BASE}/schedules?starting_after=a+b`;

function openFleet() {
  return render(<TooltipProvider><FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={{...detail, schedules: first}}>
    <FleetHeaderStatus workspaceId={WORKSPACE} fleetId={FLEET_ID} initial={0} schedules={first.items} />
    <FleetListSections />
  </FleetListsProvider></TooltipProvider>);
}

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
