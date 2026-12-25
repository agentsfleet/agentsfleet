import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render } from "@testing-library/react";

const { captureProductEventMock, authState } = vi.hoisted(() => ({
  captureProductEventMock: vi.fn(),
  authState: { isLoaded: true },
}));
vi.mock("@/lib/analytics/posthog", () => ({ captureProductEvent: captureProductEventMock }));
vi.mock("@/lib/auth/client", () => ({ useCurrentUser: () => authState }));

import { FleetViewedTracker } from "../app/(dashboard)/w/[workspaceId]/fleets/[id]/components/FleetViewedTracker";
import { EVENTS } from "../lib/analytics/events";

beforeEach(() => {
  authState.isLoaded = true;
});

afterEach(() => {
  cleanup();
  captureProductEventMock.mockReset();
});

describe("FleetViewedTracker", () => {
  it("fires fleet_viewed once with the fleet id + status on mount", () => {
    render(React.createElement(FleetViewedTracker, { fleetId: "zom_1", status: "active" }));
    expect(captureProductEventMock).toHaveBeenCalledTimes(1);
    expect(captureProductEventMock).toHaveBeenCalledWith(EVENTS.fleet_viewed, {
      fleet_id: "zom_1",
      status: "active",
    });
  });

  it("does not re-fire when the same fleet re-renders with a new status", () => {
    const { rerender } = render(
      React.createElement(FleetViewedTracker, { fleetId: "zom_1", status: "active" }),
    );
    rerender(React.createElement(FleetViewedTracker, { fleetId: "zom_1", status: "archived" }));
    expect(captureProductEventMock).toHaveBeenCalledTimes(1);
  });

  it("waits until auth hydration finishes before emitting fleet_viewed once", () => {
    authState.isLoaded = false;
    const { rerender } = render(
      React.createElement(FleetViewedTracker, { fleetId: "zom_2", status: "running" }),
    );
    expect(captureProductEventMock).not.toHaveBeenCalled();

    authState.isLoaded = true;
    rerender(React.createElement(FleetViewedTracker, { fleetId: "zom_2", status: "running" }));
    expect(captureProductEventMock).toHaveBeenCalledTimes(1);
    expect(captureProductEventMock).toHaveBeenCalledWith(EVENTS.fleet_viewed, {
      fleet_id: "zom_2",
      status: "running",
    });
  });
});
