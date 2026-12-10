import { afterEach, beforeEach, expect, it } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import { renderToString } from "react-dom/server";
import { FleetHeaderStatus } from "./FleetHeaderStatus";
import { FleetStreamProvider } from "../stream/FleetStreamProvider";
import { useFleetTurnStream } from "../stream/useFleetTurnStream";
import { FleetStreams } from "@/lib/streaming/fleet-stream-registry";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { FakeEventSource } from "@/tests/helpers/fake-event-source";
import { row } from "@/tests/helpers/fleet-stream-fixtures";
import {SCHEDULE} from "@/tests/helpers/fleet-fixtures";

const PROPS = {workspaceId: "workspace", fleetId: "fleet", initial: 2};
const INITIAL = [row({turn_id: "recorded", status: "processed", response_text: "Retained answer"})];
let streams: FleetStreams;
beforeEach(() => {FakeEventSource.install(); streams = new FleetStreams();});
afterEach(() => {cleanup(); streams.close(); FakeEventSource.uninstall();});

function Timeline() {
  const stream = useFleetTurnStream(PROPS.workspaceId, PROPS.fleetId, INITIAL);
  return <p>{stream.turns.map(turn => turn.reply).join(" ")}</p>;
}

it("keeps the server's verified attention outside a live stream provider", () => {
  const view = render(<FleetHeaderStatus {...PROPS} />);
  expect(screen.getByText("Needs a response")).toBeTruthy();
  view.rerender(<FleetHeaderStatus {...PROPS} initial={0} />);
  expect(screen.queryByText("Needs a response")).toBeNull();
  expect(FakeEventSource.instances).toHaveLength(0);
});

it("prioritizes approvals and recorded failures over a registered future wake-up", () => {
  const props = {...PROPS, initial: 0, schedules: [{...SCHEDULE, status: "active", run_state: "scheduled"}]};
  const view = render(<FleetHeaderStatus {...props} />);
  expect(screen.getByText("Scheduled")).toBeTruthy();
  view.rerender(<FleetHeaderStatus {...props} latestRun={row({status: "fleet_error"})} />);
  expect(screen.getByText("Needs attention")).toBeTruthy();
  view.rerender(<FleetHeaderStatus {...props} initial={1} latestRun={row({status: "fleet_error"})} />);
  expect(screen.getByText("Needs a response")).toBeTruthy();
  expect(screen.queryByText("Scheduled")).toBeNull();
  view.rerender(<FleetHeaderStatus {...props} schedules={[{...SCHEDULE, status: "paused", run_state: "paused"}]} />);
  expect(screen.queryByText("Scheduled")).toBeNull();
});

it("shares one native stream with a later timeline subscriber without losing initial rows", () => {
  const view = render(<FleetStreamProvider streams={streams}><FleetHeaderStatus {...PROPS} /><Timeline /></FleetStreamProvider>);
  expect(FakeEventSource.instances).toHaveLength(1);
  expect(screen.getByText("Retained answer")).toBeTruthy();
  expect(screen.getByText("Needs a response")).toBeTruthy();
  act(() => streams.reconcileServerFacts(PROPS.fleetId, {status: "active", pendingApprovals: 0}));
  expect(screen.queryByText("Needs a response")).toBeNull();
  act(() => streams.reconcileServerFacts(PROPS.fleetId, {status: "active", pendingApprovals: 1}));
  expect(screen.getByText("Needs a response")).toBeTruthy();
  view.unmount();
  expect(FakeEventSource.instances[0]?.closed).toBe(true);
});

it("uses the server's count for a server render without opening a stream", () => {
  expect(renderToString(<FleetStreamProvider streams={streams}><FleetHeaderStatus {...PROPS} /></FleetStreamProvider>)).toContain("Needs a response");
  expect(FakeEventSource.instances).toHaveLength(0);
});

it("clears retained approval attention immediately when the existing stream revokes access", () => {
  render(<FleetStreamProvider streams={streams}><FleetHeaderStatus {...PROPS} /></FleetStreamProvider>);
  act(() => streams.reconcileServerFacts(PROPS.fleetId, {status: "active", pendingApprovals: 2}));
  expect(screen.getByText("Needs a response")).toBeTruthy();
  act(() => FakeEventSource.instances[0]?.emitNamed(FRAME_KIND.ACCESS_REVOKED, JSON.stringify({kind: FRAME_KIND.ACCESS_REVOKED})));
  expect(screen.queryByText("Needs a response")).toBeNull();
  expect(FakeEventSource.instances).toHaveLength(1);
  expect(FakeEventSource.instances[0]?.closed).toBe(true);
});
