import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import { EVENTS } from "@/lib/analytics/events";

const { captureProductEventMock, pathnameRef } = vi.hoisted(() => ({
  captureProductEventMock: vi.fn(),
  pathnameRef: { current: "/w/ws_1/fleets" },
}));
vi.mock("@/lib/analytics/posthog", () => ({
  captureProductEvent: captureProductEventMock,
}));
vi.mock("next/navigation", () => ({
  usePathname: () => pathnameRef.current,
}));

const ROUTE_A = "/w/ws_1/fleets";
const ROUTE_B = "/settings/security";

import DashboardError from "../app/(dashboard)/error";
import {
  INCIDENT_WINDOW_MS,
  RETRY_DELAYS_MS,
  STEADY_RETRY_MS,
  __resetErrorRetryForTests,
} from "../app/(dashboard)/use-error-retry";

// The ladder position lives in module state on purpose — a failed retry
// REMOUNTS the boundary, so React state would reset to zero every time and the
// backoff would never grow. That makes it leak between tests unless cleared.
beforeEach(() => {
  vi.clearAllMocks();
  vi.useFakeTimers();
  // The longest wait at every step, so the tests below can name exact times.
  vi.spyOn(Math, "random").mockReturnValue(1);
  pathnameRef.current = ROUTE_A;
  __resetErrorRetryForTests();
});
afterEach(() => {
  vi.mocked(Math.random).mockRestore();
  vi.useRealTimers();
  cleanup();
});

const FIRST_DELAY_MS = RETRY_DELAYS_MS[0] ?? 0;
const SECOND_DELAY_MS = RETRY_DELAYS_MS[1] ?? 0;
/** One countdown tick — the cadence the boundary re-renders its label on. */
const ONE_TICK_MS = 1_000;

function renderBoundary(reset: () => void, error: Error = new Error("boom")) {
  return render(React.createElement(DashboardError, { error, retry: reset }));
}

describe("dashboard error boundary — automatic recovery", () => {
  it("retries on its own, with no click, once the first delay elapses", () => {
    const reset = vi.fn();
    renderBoundary(reset);

    expect(screen.getByRole("heading", {name: "Trying again"})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Retry now"})).toBeTruthy();
    expect(reset).not.toHaveBeenCalled();
    act(() => {
      vi.advanceTimersByTime(FIRST_DELAY_MS);
    });
    expect(reset).toHaveBeenCalledOnce();
    expect(screen.getByRole("status").textContent).toBe("Checking now…");
    expect(screen.getByRole("button", { name: "Retry now" }).hasAttribute("disabled")).toBe(true);
  });

  it("backs off instead of hammering a route that stays broken", () => {
    // First failure: waits the first delay, spends attempt 1.
    const reset = vi.fn();
    const first = renderBoundary(reset);
    act(() => {
      vi.advanceTimersByTime(FIRST_DELAY_MS);
      // The timer fired, but React hasn't painted the disabled button yet.
      screen.getByTestId("dashboard-error-retry").click();
    });
    expect(reset).toHaveBeenCalledOnce();
    first.unmount();

    // The retry failed, so the boundary remounts on a NEW error. It must resume
    // at the second rung — not restart the ladder, which would retry every
    // FIRST_DELAY_MS forever against a route that is genuinely down.
    const second = renderBoundary(reset, new Error("boom again"));
    act(() => {
      vi.advanceTimersByTime(FIRST_DELAY_MS);
    });
    expect(reset).toHaveBeenCalledOnce();
    act(() => {
      vi.advanceTimersByTime(SECOND_DELAY_MS - FIRST_DELAY_MS);
    });
    expect(reset).toHaveBeenCalledTimes(2);
    second.unmount();
  });

  it("goes on every thirty seconds past the first attempts, with nobody pressing anything", () => {
    const reset = vi.fn();
    for (const delay of RETRY_DELAYS_MS) {
      const mounted = renderBoundary(reset, new Error("still broken"));
      act(() => {
        vi.advanceTimersByTime(delay);
      });
      mounted.unmount();
    }
    expect(reset).toHaveBeenCalledTimes(RETRY_DELAYS_MS.length);

    // Twenty more failures, ten minutes: each waits the same half minute, and
    // none restarts the ladder or stops it.
    for (let failure = 1; failure <= 20; failure += 1) {
      const mounted = renderBoundary(reset, new Error("still broken"));
      expect(screen.getByRole("link", {name: "Discord"}).getAttribute("href")).toBe("https://discord.gg/H9hH2nqQjh");
      expect(screen.getByRole("heading", {name: "Still couldn’t open this page"})).toBeTruthy();
      expect(screen.getByRole("status").textContent).toBe(`Retrying in 30s · attempt ${RETRY_DELAYS_MS.length + failure}`);
      act(() => {
        vi.advanceTimersByTime(STEADY_RETRY_MS - 1);
      });
      expect(reset).toHaveBeenCalledTimes(RETRY_DELAYS_MS.length + failure - 1);
      act(() => {
        vi.advanceTimersByTime(1);
      });
      expect(reset).toHaveBeenCalledTimes(RETRY_DELAYS_MS.length + failure);
      mounted.unmount();
    }
    renderBoundary(reset, new Error("still broken"));
    expect(screen.getByRole("button", {name: "Retry now"})).toBeTruthy();
    expect(screen.queryByText(/contact support/i)).toBeNull();
  });

  it("spreads the retries of pages that failed together, at every step", () => {
    vi.mocked(Math.random).mockReturnValue(0);
    const reset = vi.fn();
    [...RETRY_DELAYS_MS, STEADY_RETRY_MS].forEach((longest, step) => {
      const mounted = renderBoundary(reset, new Error("still broken"));
      expect(screen.getByRole("status").textContent).toContain(`Retrying in ${Math.ceil(longest / 2 / 1_000)}s`);
      act(() => {
        vi.advanceTimersByTime(longest / 2);
      });
      expect(reset).toHaveBeenCalledTimes(step + 1);
      mounted.unmount();
    });
  });

  it("cancels the pending countdown when the user clicks Retry now while mounted", () => {
    const reset = vi.fn();
    renderBoundary(reset);
    act(() => {
      screen.getByTestId("dashboard-error-retry").click();
    });
    expect(reset).toHaveBeenCalledOnce();

    expect(screen.getByRole("status").textContent).toBe("Checking now…");
    const retry = screen.getByRole("button", { name: "Retry now" });
    expect(retry.hasAttribute("disabled")).toBe(true);
    // Next's retry refreshes the route and resets this boundary together.
    // Neither another click nor the countdown may start another refresh.
    act(() => {
      retry.click();
      vi.advanceTimersByTime(FIRST_DELAY_MS * 2);
    });
    expect(reset).toHaveBeenCalledOnce();
  });

  it("restarts the ladder when the user takes over", () => {
    const reset = vi.fn();
    const first = renderBoundary(reset);
    act(() => {
      vi.advanceTimersByTime(FIRST_DELAY_MS);
    });
    first.unmount();

    // A manual retry must not leave the NEXT automatic wait at the longer rung:
    // the user helping should not be punished with a slower recovery.
    const second = renderBoundary(reset, new Error("boom again"));
    act(() => {
      screen.getByTestId("dashboard-error-retry").click();
    });
    expect(reset).toHaveBeenCalledTimes(2);
    second.unmount();

    const third = renderBoundary(reset, new Error("boom thrice"));
    act(() => {
      vi.advanceTimersByTime(FIRST_DELAY_MS);
    });
    expect(reset).toHaveBeenCalledTimes(3);
    third.unmount();
  });

  it("starts fresh when a failure arrives long after the last one", () => {
    // The recovery case, which the attempt counter cannot see on its own: a
    // boundary that unmounts because the retry WORKED looks identical to one
    // about to remount on a new failure. Without the incident window the count
    // would stay elevated for the rest of the session, so an unrelated failure
    // later would start at the slow pace.
    const reset = vi.fn();
    const first = renderBoundary(reset);
    act(() => {
      vi.advanceTimersByTime(FIRST_DELAY_MS);
    });
    expect(reset).toHaveBeenCalledOnce();
    first.unmount();

    // …the page recovered, and much later something unrelated breaks.
    act(() => {
      vi.advanceTimersByTime(INCIDENT_WINDOW_MS + ONE_TICK_MS);
    });
    const later = renderBoundary(reset, new Error("unrelated, much later"));
    expect(screen.getByText(/attempt 1$/i)).toBeTruthy();
    act(() => {
      vi.advanceTimersByTime(FIRST_DELAY_MS);
    });
    expect(reset).toHaveBeenCalledTimes(2);
    later.unmount();
  });

  it("does not spend an unrelated route's budget on the previous incident", () => {
    // Greptile P1 on PR #578, and it was right: the elapsed-time window alone
    // could not see this. A retry SUCCEEDS, then seconds later a different
    // route breaks — well inside the incident window, so the counter carried
    // over and the new failure started mid-ladder, reporting attempts that were
    // never made for it. Route identity is the signal time cannot supply.
    const reset = vi.fn();
    const first = renderBoundary(reset);
    act(() => {
      vi.advanceTimersByTime(FIRST_DELAY_MS);
    });
    expect(reset).toHaveBeenCalledOnce();
    first.unmount();

    // …that retry worked. A DIFFERENT route now fails, promptly.
    pathnameRef.current = ROUTE_B;
    const unrelated = renderBoundary(reset, new Error("different route"));
    expect(screen.getByText(/attempt 1$/i)).toBeTruthy();
    act(() => {
      vi.advanceTimersByTime(FIRST_DELAY_MS);
    });
    expect(reset).toHaveBeenCalledTimes(2);
    unrelated.unmount();
  });

  it("keeps backing off when the SAME route fails again promptly", () => {
    // The other side of the route check: same pathname inside the window is one
    // incident, and must still back off rather than restarting the ladder.
    const reset = vi.fn();
    const first = renderBoundary(reset);
    act(() => {
      vi.advanceTimersByTime(FIRST_DELAY_MS);
    });
    first.unmount();

    const second = renderBoundary(reset, new Error("same route again"));
    expect(screen.getByText(/attempt 2$/i)).toBeTruthy();
    second.unmount();
  });

  it("counts the wait down in the live region", () => {
    renderBoundary(vi.fn());
    const seconds = () => screen.getByText(/retrying in/i).textContent ?? "";
    const before = seconds();
    act(() => {
      vi.advanceTimersByTime(ONE_TICK_MS);
    });
    expect(seconds()).not.toEqual(before);
  });
});

describe("dashboard error boundary — reporting", () => {
  it("reports dashboard failures without including the message", () => {
    const error = Object.assign(new TypeError("cannot read properties of null"), {
      digest: "3092374019",
    });
    renderBoundary(vi.fn(), error);

    expect(captureProductEventMock).toHaveBeenCalledOnce();
    expect(captureProductEventMock).toHaveBeenCalledWith(EVENTS.dashboard_error_shown, {
      surface: "dashboard",
      error_name: "TypeError",
      digest: "3092374019",
      attempt: 0,
    });
  });

  it("never sends the error message", () => {
    // A message is free text: it routinely carries a URL, an id, or a fragment
    // of whatever payload blew up. The class and Next's digest are enough to
    // find it in the server log without shipping any of that to analytics.
    //
    // Assembled at runtime on purpose. The test needs a credential-SHAPED
    // string to be worth anything, and writing one as a literal trips the
    // secret scanner — which is the correct behaviour from the scanner, so the
    // fixture bends rather than the gate.
    const fakeCredential = ["sk", "live", "n0tar3al"].join("-");
    const secretish = `failed to fetch /v1/secrets?token=${fakeCredential}`;
    renderBoundary(vi.fn(), Object.assign(new Error(secretish), {name: secretish, digest: secretish}));

    const sent = JSON.stringify(captureProductEventMock.mock.calls);
    expect(sent).not.toContain(secretish);
    expect(sent).not.toContain(fakeCredential);
  });

  it("captures once per failure, not once per countdown tick", () => {
    renderBoundary(vi.fn());
    act(() => {
      vi.advanceTimersByTime(ONE_TICK_MS);
    });
    act(() => {
      vi.advanceTimersByTime(ONE_TICK_MS);
    });
    expect(captureProductEventMock).toHaveBeenCalledOnce();
  });

  it("reports the first failure at the slow pace, and none of the repeats after it", () => {
    const reset = vi.fn();
    for (const delay of RETRY_DELAYS_MS) {
      const mounted = renderBoundary(reset, new Error("still broken"));
      act(() => {
        vi.advanceTimersByTime(delay);
      });
      mounted.unmount();
    }
    captureProductEventMock.mockClear();

    for (let failure = 0; failure < 3; failure += 1) {
      const mounted = renderBoundary(reset, new Error("still broken"));
      act(() => {
        vi.advanceTimersByTime(STEADY_RETRY_MS);
      });
      mounted.unmount();
    }
    expect(captureProductEventMock).toHaveBeenCalledExactlyOnceWith(
      EVENTS.dashboard_error_shown,
      expect.objectContaining({ attempt: RETRY_DELAYS_MS.length }),
    );
  });
});
