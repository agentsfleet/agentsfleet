import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { TooltipProvider } from "@agentsfleet/design-system";
import { TurnDetailsDialog } from "@/components/domain/turns/TurnDetailsDialog";
import { FleetRunDetails } from "@/components/domain/conversation/chrome/FleetRunDetails";
import { FleetScopeProvider } from "@/components/domain/conversation/stream/FleetScope";
import { SCHEDULE_TURN } from "./helpers/schedule-activity";

const read = vi.hoisted(() => vi.fn());
vi.mock("@/app/(dashboard)/w/[workspaceId]/fleets/actions", () => ({getFleetTurnAction: read}));

beforeEach(() => vi.resetAllMocks());
afterEach(cleanup);

it("offers no native read without fleet ownership or before a turn record exists", () => {
  const view = render(<FleetRunDetails turnId={SCHEDULE_TURN.turn_id} status="processed" />);
  expect(screen.queryByRole("button", {name: "Run details"})).toBeNull();
  for (const status of ["queued", "optimistic", "future_status", ""]) {
    view.rerender(<FleetScopeProvider workspaceId={SCHEDULE_TURN.workspace_id} fleetId={SCHEDULE_TURN.fleet_id}>
      <FleetRunDetails turnId={SCHEDULE_TURN.turn_id} status={status} />
    </FleetScopeProvider>);
    expect(screen.queryByRole("button", {name: "Run details"})).toBeNull();
  }
  expect(read).not.toHaveBeenCalled();
});

it.each(["waiting", "sleeping", "recorded"])("offers run details for a stored %s turn", status => {
  render(<FleetScopeProvider workspaceId={SCHEDULE_TURN.workspace_id} fleetId={SCHEDULE_TURN.fleet_id}>
    <FleetRunDetails turnId={SCHEDULE_TURN.turn_id} status={status} />
  </FleetScopeProvider>);
  expect(screen.getByRole("button", {name: "Run details"})).toBeTruthy();
  expect(read).not.toHaveBeenCalled();
});

it("loads the exact native run on demand and refreshes the open record after completion", async () => {
  const pending = Promise.withResolvers<{ok: true; data: typeof SCHEDULE_TURN}>();
  read.mockReturnValue(pending.promise);
  const view = render(<TooltipProvider><FleetScopeProvider workspaceId={SCHEDULE_TURN.workspace_id} fleetId={SCHEDULE_TURN.fleet_id}>
    <FleetRunDetails turnId={SCHEDULE_TURN.turn_id} status="received" />
  </FleetScopeProvider></TooltipProvider>);
  expect(read).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", {name: "Run details"}));
  expect(await screen.findByText("Loading run details…")).toBeTruthy();
  expect(screen.queryByText("No result recorded")).toBeNull();
  expect(read).toHaveBeenCalledWith(SCHEDULE_TURN.workspace_id, SCHEDULE_TURN.fleet_id, SCHEDULE_TURN.turn_id);
  await act(async () => {pending.resolve({ok: true, data: {...SCHEDULE_TURN, status: "received"}}); await pending.promise;});
  expect(await screen.findByLabelText("Turn in progress")).toBeTruthy();
  read.mockResolvedValue({ok: true, data: {...SCHEDULE_TURN, response_text: "Support queue reviewed."}});
  view.rerender(<TooltipProvider><FleetScopeProvider workspaceId={SCHEDULE_TURN.workspace_id} fleetId={SCHEDULE_TURN.fleet_id}>
    <FleetRunDetails turnId={SCHEDULE_TURN.turn_id} status="processed" />
  </FleetScopeProvider></TooltipProvider>);
  expect(await screen.findByLabelText("Successful turn")).toBeTruthy();
  await act(async () => vi.dynamicImportSettled());
  expect(await screen.findByText("Support queue reviewed.")).toBeTruthy();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByRole("region", {name: "Run details"})).toBeTruthy();
  expect(screen.getByText("Technical details").parentElement?.hasAttribute("open")).toBe(false);
  const toggle = screen.getByRole("button", {name: "Run details", expanded: true});
  fireEvent.keyDown(toggle, {key: "Tab"});
  expect(toggle.getAttribute("aria-expanded")).toBe("true");
  fireEvent.keyDown(toggle, {key: "Escape"});
  await waitFor(() => expect(screen.queryByRole("region", {name: "Run details"})).toBeNull());
  expect(document.activeElement).toBe(toggle);
  expect(read).toHaveBeenCalledTimes(2);
  view.unmount();
});

it("keeps a refused native read distinct from a completed run without a result", async () => {
  read.mockResolvedValue({ok: false, error: "not found"});
  render(<FleetScopeProvider workspaceId={SCHEDULE_TURN.workspace_id} fleetId={SCHEDULE_TURN.fleet_id}>
    <FleetRunDetails turnId={SCHEDULE_TURN.turn_id} status="fleet_error" />
  </FleetScopeProvider>);
  fireEvent.click(screen.getByRole("button", {name: "Run details"}));
  expect(await screen.findByText("Run details unavailable. Close and try again.")).toBeTruthy();
  expect(screen.queryByText("No result recorded")).toBeNull();
  expect(screen.queryByText("Completed.")).toBeNull();
  expect(read).toHaveBeenCalledOnce();
});

it("distinguishes an address-only lookup failure from a closed dialog", async () => {
  const {workspace_id, fleet_id, turn_id} = SCHEDULE_TURN;
  read.mockResolvedValue({ok: false, error: "missing"});
  const view = render(<TurnDetailsDialog row={{workspace_id, fleet_id, turn_id}} onOpenChange={vi.fn()} />);
  expect(screen.getByText("Loading run details…")).toBeTruthy();
  expect(await screen.findByText("Run details unavailable. Close and try again.")).toBeTruthy();
  view.rerender(<TurnDetailsDialog row={null} onOpenChange={vi.fn()} />);
  expect(screen.queryByRole("dialog")).toBeNull();
});

it.each([["runner_crash", "Runner diagnostic"], ["startup_posture", "Fix"]])(
  "shows %s guidance or diagnostics in place and closes on a second click", async (failure, title) => {
    read.mockResolvedValue({ok: true, data: {...SCHEDULE_TURN, status: "fleet_error",
      failure_label: failure, failure_detail: "Sandbox stopped unexpectedly."}});
    render(<TooltipProvider><FleetScopeProvider workspaceId={SCHEDULE_TURN.workspace_id} fleetId={SCHEDULE_TURN.fleet_id}>
      <FleetRunDetails turnId={SCHEDULE_TURN.turn_id} status="fleet_error" />
    </FleetScopeProvider></TooltipProvider>);
    const toggle = screen.getByRole("button", {name: "Run details"});
    fireEvent.click(toggle);
    expect(await screen.findByText(title)).toBeTruthy();
    fireEvent.click(toggle);
    expect(screen.queryByRole("region", {name: "Run details"})).toBeNull();
  },
);
