import type { DurableTaskRead } from "@/lib/api/tasks";
import { retryDelayMs, waitForRetry } from "@/lib/streaming/fleet-stream-reconnect";

/** Reads until the daemon answers or its owner leaves. A user retry or native revision starts over at the fast pace. */
export async function recoverDurableTaskRead<T>(read: (signal: AbortSignal) => Promise<DurableTaskRead<T>>, signal: AbortSignal, observe: (result: DurableTaskRead<T>) => void): Promise<void> {
  for (let attempt = 0; !cancelled(signal); attempt += 1) {
    const result = await read(signal);
    if (cancelled(signal)) return;
    observe(result);
    if (!retryableDurableTaskRead(result)) return;
    await waitForDurableTaskRetry(signal, attempt);
  }
}

export function retryableDurableTaskRead<T>(result: DurableTaskRead<T>): boolean {
  return result.kind === "failed" && result.reason !== "access" && result.reason !== "missing";
}

/** The chat stream's pace: capped exponential equal jitter at first, then unhurried, with no last attempt. */
export function waitForDurableTaskRetry(signal: AbortSignal, attempt: number): Promise<void> {
  return waitForRetry(signal, retryDelayMs(attempt));
}

function cancelled(signal: AbortSignal): boolean {
  return signal.aborted;
}
