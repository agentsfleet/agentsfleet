// Named keepalives share the data path with activity. A successful HTTP open
// alone proves neither liveness nor recovery.
export const HEARTBEAT_EVENT = "heartbeat";
// limit: AP02
const STABLE_CONNECTION_MS = 30_000;
// limit: AP02
const RENEWAL_GRACE_MS = 25_000;
// Three missed server keepalives tolerate ordinary scheduling jitter.
// A connection attempt is held to the same silence: EventSource has no connect
// timeout, so a hung open would otherwise never reconnect. Once the server's
// `hello` advertises `keep_alive_ms`, the window tracks three times that value.
// limit: AP03
const MISSED_HEARTBEATS_BEFORE_STALE = 3;
// Browser and Node timers clamp signed 32-bit delays past 2^31 - 1 ms to 1 ms.
// not a limit: the longest wait a timer holds
const MAX_TIMEOUT_MS = 2_147_483_647;
// limit: AP03
export const STREAM_SILENCE_TIMEOUT_MS = 45_000;

export class StreamRecoveryWindow {
  #silenceTimeoutMs = STREAM_SILENCE_TIMEOUT_MS;
  #firstArrival: number | null = null;
  #stable = false;
  #deadline: number | null = null;
  #noticeTimer: ReturnType<typeof setTimeout> | null = null;
  #connectionTimer: ReturnType<typeof setTimeout> | null = null;

  setKeepAliveMs(keepAliveMs: number): void {
    if (!Number.isSafeInteger(keepAliveMs) || keepAliveMs <= 0) return;
    const silenceMs = keepAliveMs * MISSED_HEARTBEATS_BEFORE_STALE;
    if (!Number.isSafeInteger(silenceMs) || silenceMs > MAX_TIMEOUT_MS) return;
    this.#silenceTimeoutMs = silenceMs;
  }

  silenceTimeoutMs(): number {
    return this.#silenceTimeoutMs;
  }

  connecting(onTimeout: () => void): void {
    this.#arm(this.#silenceTimeoutMs, onTimeout);
  }

  opened(onTimeout: () => void): void {
    this.#firstArrival = null;
    this.#stable = false;
    this.#arm(this.#silenceTimeoutMs, onTimeout);
  }

  received(onTimeout: () => void): void {
    this.#clearNotice();
    const now = performance.now();
    this.#firstArrival ??= now;
    this.#stable = now - this.#firstArrival >= STABLE_CONNECTION_MS;
    this.#arm(this.#silenceTimeoutMs, onTimeout);
  }

  isStable(): boolean {
    return this.#stable;
  }

  isStale(): boolean {
    return this.#deadline !== null && performance.now() >= this.#deadline;
  }

  reportLoss(report: () => void): void {
    this.#clearConnection();
    const stable = this.#stable;
    this.#firstArrival = null;
    this.#stable = false;
    // Repeated failures and HTTP opens must not restart the grace deadline.
    if (this.#noticeTimer !== null) return;
    if (!stable) {
      report();
      return;
    }
    this.#noticeTimer = setTimeout(() => {
      this.#noticeTimer = null;
      report();
    }, RENEWAL_GRACE_MS);
  }

  dispose(): void {
    this.#clearConnection();
    this.#clearNotice();
    this.#firstArrival = null;
    this.#stable = false;
  }

  #arm(delay: number, onTimeout: () => void): void {
    this.#clearConnection();
    this.#deadline = performance.now() + delay;
    this.#connectionTimer = setTimeout(() => {
      this.#connectionTimer = null;
      onTimeout();
    }, delay);
  }

  #clearNotice(): void {
    if (this.#noticeTimer !== null) clearTimeout(this.#noticeTimer);
    this.#noticeTimer = null;
  }

  #clearConnection(): void {
    if (this.#connectionTimer !== null) clearTimeout(this.#connectionTimer);
    this.#connectionTimer = null;
    this.#deadline = null;
  }
}
