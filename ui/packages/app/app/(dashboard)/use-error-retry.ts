"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { usePathname } from "next/navigation";
import { EVENTS } from "@/lib/analytics/events";
import { captureProductEvent } from "@/lib/analytics/posthog";
import { jitter } from "@/lib/streaming/fleet-stream-reconnect";

export type RecoveryProps = {error: unknown; retry: () => void};

// The boundary remounts on failure. Keep its position across mounts, scoped to
// the current page and incident. Next's retry() also refetches the server data.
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

type RetryTimers = {
  tick: ReturnType<typeof setInterval> | null;
  fire: ReturnType<typeof setTimeout> | null;
};

const ERROR_NAMES = new Set(["TypeError", "SyntaxError", "ReferenceError", "RangeError", "AbortError", "TimeoutError"]);

/** Longest delay before each of the first automatic attempts. */
export const RETRY_DELAYS_MS: readonly number[] = [3_000, 6_000, 12_000];

/** Longest delay before every attempt after those. There is no last one. */
// limit: AP04
export const STEADY_RETRY_MS = 30_000;

/** How often the countdown label re-renders. One second, so it reads as seconds. */
const TICK_MS = 1_000;

const MS_PER_SECOND = 1_000;

/** How long after a retry starts a failure still belongs to it. A page that breaks later is a new incident. */
// A retry can spend 30 seconds waiting for the entry route before it fails.
export const INCIDENT_WINDOW_MS = 60_000;

// Survive the boundary remount that a failed retry causes.
let attemptsUsed = 0;
let lastFailureAt = 0;
let lastFailurePath: string | null = null;

export function useErrorRetry(retry: () => void, error: unknown, surface: "dashboard" | "entry"): ErrorRetry {
  const pathname = usePathname();
  // Read once per mount: this mount represents one failure, and the value must
  // not change under the countdown that is already scheduled against it.
  const [{ attemptIndex, delay }] = useState(() => selectAttempt(pathname));
  useFailureReport(error, attemptIndex, surface);
  const [remainingMs, setRemainingMs] = useState(delay);
  const retryRef = useRef(retry);
  retryRef.current = retry;
  const timersRef = useRef<RetryTimers>({ tick: null, fire: null });

  const retryNow = useCallback(() => {
    // A click can arrive after the timer fires but before React disables the button.
    if (timersRef.current.fire === null) return;
    // Next keeps this boundary mounted while retry() refreshes the route.
    // Cancel the pending countdown before it can start another refresh.
    clearRetryTimers(timersRef.current);
    setRemainingMs(0);
    attemptsUsed = 0;
    lastFailureAt = 0;
    lastFailurePath = null;
    retryRef.current();
  }, []);

  useEffect(() => {
    const timers = timersRef.current;
    const startedAt = performance.now();
    timers.tick = setInterval(() => {
      setRemainingMs(Math.max(0, delay - (performance.now() - startedAt)));
    }, TICK_MS);
    timers.fire = setTimeout(() => {
      clearRetryTimers(timers);
      setRemainingMs(0);
      // Spend the attempt before retrying so a remount advances the ladder.
      attemptsUsed = attemptIndex + 1;
      lastFailureAt = Date.now();
      retryRef.current();
    }, delay);
    return () => clearRetryTimers(timers);
  }, [attemptIndex, delay]);

  return {
    attempt: attemptIndex + 1,
    secondsRemaining: Math.ceil(remainingMs / MS_PER_SECOND),
    progress: 1 - remainingMs / delay,
    retryNow,
    slow: attemptIndex >= RETRY_DELAYS_MS.length,
  };
}

/** Test seam: this state is intentionally module-level, not React state. */
export function __resetErrorRetryForTests(): void {
  attemptsUsed = 0;
  lastFailureAt = 0;
  lastFailurePath = null;
}

function selectAttempt(pathname: string): { attemptIndex: number; delay: number } {
  const now = Date.now();
  const continuesLastIncident =
    lastFailurePath === pathname &&
    lastFailureAt !== 0 &&
    now - lastFailureAt <= INCIDENT_WINDOW_MS;
  if (!continuesLastIncident) attemptsUsed = 0;
  lastFailureAt = now;
  lastFailurePath = pathname;
  return { attemptIndex: attemptsUsed, delay: jitter(RETRY_DELAYS_MS[attemptsUsed] ?? STEADY_RETRY_MS) };
}

function clearRetryTimers(timers: RetryTimers): void {
  if (timers.tick !== null) {
    clearInterval(timers.tick);
    timers.tick = null;
  }
  if (timers.fire !== null) {
    clearTimeout(timers.fire);
    timers.fire = null;
  }
}

function useFailureReport(error: unknown, attemptIndex: number, surface: "dashboard" | "entry") {
  useEffect(() => {
    // Count the first steady retry once. Never send raw messages or thrown data.
    if (attemptIndex > RETRY_DELAYS_MS.length) return;
    captureProductEvent(EVENTS.dashboard_error_shown, {
      surface,
      error_name: error instanceof Error && ERROR_NAMES.has(error.name) ? error.name : "Error",
      digest: error instanceof Error && "digest" in error && typeof error.digest === "string"
        && /^\d{1,10}$/.test(error.digest) ? error.digest : undefined,
      attempt: attemptIndex,
    });
  }, [error, attemptIndex, surface]);
}
