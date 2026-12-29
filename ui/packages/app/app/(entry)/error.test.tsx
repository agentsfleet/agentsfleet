import {act, cleanup, render, screen} from "@testing-library/react";
import {afterEach, beforeEach, expect, it, vi} from "vitest";
import {__resetErrorRetryForTests} from "../(dashboard)/use-error-retry";
import EntryError from "./error";

const capture = vi.hoisted(() => vi.fn());
vi.mock("@/lib/analytics/posthog", () => ({captureProductEvent: capture}));
vi.mock("next/navigation", () => ({usePathname: () => "/"}));

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(Math, "random").mockReturnValue(1);
  __resetErrorRetryForTests();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  capture.mockClear();
});

it("opens Orbit separately while the entry page retries the server read automatically", () => {
  const retry = vi.fn();
  render(<EntryError error={{message: "private failure"}} retry={retry} />);
  expect(screen.getByRole("heading").textContent).toBe("We’re reconnecting");
  expect(screen.getByText("agentsfleet").querySelector("[data-brand-mark]")).toBeTruthy();
  expect(screen.queryByRole("button")).toBeNull();
  expect(screen.getByRole("timer").textContent).toBe("Checking again in 3 seconds");
  const game = screen.getByRole("link", {name: /Play Orbit/});
  expect(game.getAttribute("href")).toBe("/orbit.html");
  expect(game.getAttribute("target")).toBe("_blank");
  act(() => { vi.advanceTimersByTime(2000); });
  expect(screen.getByRole("timer").textContent).toBe("Checking again in 1 second");
  expect(retry).not.toHaveBeenCalled();
  act(() => { vi.advanceTimersByTime(1000); });
  expect(retry).toHaveBeenCalledOnce();
  expect(capture).toHaveBeenCalledOnce();
  expect(capture.mock.calls[0]?.[1]).toMatchObject({surface: "entry", error_name: "Error"});
  expect(JSON.stringify(capture.mock.calls)).not.toContain("private failure");
});

it("shows continued recovery after the initial retries fail and keeps checking", () => {
  const retry = vi.fn();
  for (const seconds of [3, 6, 12]) {
    const view = render(<EntryError error={new Error("unavailable")} retry={retry} />);
    expect(screen.getByRole("heading").textContent).toBe("We’re reconnecting");
    expect(screen.getByRole("timer").textContent).toBe(`Checking again in ${seconds} seconds`);
    act(() => { vi.advanceTimersByTime(seconds * 1000); });
    view.unmount();
  }
  for (let check = 0; check < 2; check++) {
    const view = render(<EntryError error={new Error("still unavailable")} retry={retry} />);
    expect(screen.getByRole("heading").textContent).toBe("We’re still reconnecting");
    expect(screen.getByText(/We’ll keep trying while this page is open/)).toBeTruthy();
    expect(screen.getByRole("link", {name: "Discord"}).getAttribute("href")).toBe("https://discord.gg/H9hH2nqQjh");
    expect(screen.getByRole("timer").textContent).toBe("Checking again in 30 seconds");
    expect(screen.queryByRole("button")).toBeNull();
    act(() => { vi.advanceTimersByTime(30000); });
    view.unmount();
  }
  expect(retry).toHaveBeenCalledTimes(5);
  expect(capture.mock.calls.map(([, props]) => props.attempt)).toEqual([0, 1, 2, 3]);
});
