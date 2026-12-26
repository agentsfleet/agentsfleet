"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { usePathname } from "next/navigation";
import { jitter } from "@/lib/streaming/fleet-stream-reconnect";

// Automatic recovery for the dashboard error boundary.
//
// The boundary's own copy calls the failure transient, and a transient failure
// that waits for a human to click Retry is one the product could have cleared
// itself. This owns the waiting: it counts down, calls `reset()`, and — when a
// retry fails, remounting the boundary — resumes at the NEXT delay rather than
// restarting the ladder, so a persistently broken route backs off instead of
// hammering the server every few seconds. Past the ladder it goes on at least
// every half minute, for as long as the page is open: an outage that outlasts
// the first attempts is usually minutes long, and nobody should have to press a
// button to come back from it. Every wait is jittered, so the pages one outage
// broke do not all retry at the same moment.
//
// Attempt state survives the remount because the boundary is re-created on each
// failure: a plain `useState` would reset to zero every time and the backoff
// would never actually grow. The counter therefore lives at module scope —
// there is one dashboard boundary mounted at a time.
//
// Which raises the question the counter cannot answer on its own: a boundary
// that unmounts because the retry WORKED looks exactly like one that unmounts
// because it is about to remount on a new failure. Left alone, the counter
// would stay elevated after every successful recovery, and later failures would
// start at the slow pace.
//
// Two signals decide it, and BOTH are needed:
//
//   - **route** — a failure on a different pathname is a different incident,
//     full stop. This is the exact signal elapsed time cannot supply: a
//     successful retry followed seconds later by an unrelated route breaking is
//     common, and time alone reads it as a continuation of the ladder.
//   - **elapsed time** — the same route failing again long after the last is a
//     new incident too, not a continuation of one that already resolved.
//
// The remaining ambiguity — same route, failing again within the window — is
// deliberately read as one incident. A route that flaps twice in half a minute
// is one problem, and backing off is the right response to it.

/** Longest delay before each of the first automatic attempts. */
export const RETRY_DELAYS_MS: readonly number[] = [3_000, 6_000, 12_000];

/** Longest delay before every attempt after those. There is no last one. */
// limit: AP04
export const STEADY_RETRY_MS = 30_000;

/** How often the countdown label re-renders. One second, so it reads as seconds. */
const TICK_MS = 1_000;

const MS_PER_SECOND = 1_000;

/** How long after a retry starts a failure still belongs to it. A page that breaks later is a new incident. */
export const INCIDENT_WINDOW_MS = 30_000;

// Survive the boundary remount that a failed retry causes.
let attemptsUsed = 0;
let lastFailureAt = 0;
let lastFailurePath: string | null = null;

/** Test seam: this state is intentionally module-level, not React state. */
export function __resetErrorRetryForTests(): void {
  attemptsUsed = 0;
  lastFailureAt = 0;
  lastFailurePath = null;
}

export type ErrorRetry = {
  /** 1-based attempt about to be made. */
  attempt: number;
  /** Whole seconds until the next automatic attempt. */
  secondsRemaining: number;
  /** Fraction of the current wait already elapsed, for the progress ring. */
  progress: number;
  /** Retry now, cancelling any pending countdown. */
  retryNow: () => void;
  /** True once the first attempts did not help and the pace has slowed. */
  slow: boolean;
};

export function useErrorRetry(reset: () => void): ErrorRetry {
  const pathname = usePathname();

  // Read once per mount: this mount represents one failure, and the value must
  // not change under the countdown that is already scheduled against it. The
  // same-incident test runs in the same initializer so it is decided before any
  // timer is scheduled against the position it returns.
  const [{ attemptIndex, delay }] = useState(() => {
    const now = Date.now();
    const continuesLastIncident =
      lastFailurePath === pathname &&
      lastFailureAt !== 0 &&
      now - lastFailureAt <= INCIDENT_WINDOW_MS;
    if (!continuesLastIncident) attemptsUsed = 0;
    lastFailureAt = now;
    lastFailurePath = pathname;
    return { attemptIndex: attemptsUsed, delay: jitter(RETRY_DELAYS_MS[attemptsUsed] ?? STEADY_RETRY_MS) };
  });

  const [remainingMs, setRemainingMs] = useState(delay);
  const resetRef = useRef(reset);
  resetRef.current = reset;

  const retryNow = useCallback(() => {
    // A manual retry restarts the ladder: the user has taken over, and making
    // their next automatic wait 12s because the machine already tried twice
    // would punish them for helping.
    attemptsUsed = 0;
    lastFailureAt = 0;
    lastFailurePath = null;
    resetRef.current();
  }, []);

  useEffect(() => {
    const startedAt = performance.now();
    const tick = setInterval(() => {
      setRemainingMs(Math.max(0, delay - (performance.now() - startedAt)));
    }, TICK_MS);
    const fire = setTimeout(() => {
      // Spend the attempt BEFORE resetting: if the reset throws straight back
      // into this boundary, the remount must see the incremented count or the
      // ladder never advances.
      attemptsUsed = attemptIndex + 1;
      lastFailureAt = Date.now();
      resetRef.current();
    }, delay);

    return () => {
      clearInterval(tick);
      clearTimeout(fire);
    };
  }, [attemptIndex, delay]);

  return {
    attempt: attemptIndex + 1,
    secondsRemaining: Math.ceil(remainingMs / MS_PER_SECOND),
    progress: 1 - remainingMs / delay,
    retryNow,
    slow: attemptIndex >= RETRY_DELAYS_MS.length,
  };
}
