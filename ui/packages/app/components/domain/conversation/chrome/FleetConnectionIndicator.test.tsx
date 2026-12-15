import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render } from "@testing-library/react";
import { FleetConnectionIndicator } from "./FleetConnectionIndicator";
import { CONNECTION_STATUS } from "../stream/useFleetTurnStream";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("FleetConnectionIndicator", () => {
  it("skips both badges on a fast connection, including after its cancelled timer", () => {
    vi.useFakeTimers();
    const {container, rerender} = render(<FleetConnectionIndicator status={CONNECTION_STATUS.CONNECTING} />);
    act(() => { vi.advanceTimersByTime(299); });
    expect(container.childElementCount).toBe(0);
    rerender(<FleetConnectionIndicator status={CONNECTION_STATUS.LIVE} />);
    act(() => { vi.advanceTimersByTime(301); });
    expect(container.childElementCount).toBe(0);
  });

  it("shows a single steady cue through a slow connection, then clears it", () => {
    vi.useFakeTimers();
    const {container, rerender} = render(<FleetConnectionIndicator status={CONNECTION_STATUS.CONNECTING} />);
    act(() => { vi.advanceTimersByTime(300); });
    const badge = container.querySelector("output");
    expect(badge?.textContent).toBe("Connecting…");
    expect(badge?.innerHTML).toContain("motion-safe:animate-pulse");
    rerender(<FleetConnectionIndicator status={CONNECTION_STATUS.LIVE} />);
    expect(badge?.textContent).toBe("Live");
    act(() => { vi.advanceTimersByTime(700); });
    expect(container.childElementCount).toBe(0);
  });

  it("leaves recovery to the composer and confirms reconnection once", () => {
    vi.useFakeTimers();
    const {container, rerender} = render(<FleetConnectionIndicator status={CONNECTION_STATUS.RECONNECTING} />);
    expect(container.childElementCount).toBe(0);
    rerender(<FleetConnectionIndicator status={CONNECTION_STATUS.LIVE} />);
    expect(container.textContent).toBe("Live");
    rerender(<FleetConnectionIndicator status={CONNECTION_STATUS.REVOKED} />);
    expect(container.childElementCount).toBe(0);
  });

  it("opens silently on an already-live stream", () => {
    const {container} = render(<FleetConnectionIndicator status={CONNECTION_STATUS.LIVE} />);
    expect(container.childElementCount).toBe(0);
  });
});
