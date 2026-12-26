/**
 * `work`'s answer, or a rejection the moment `signal` aborts. Some steps never
 * look at the signal, such as reading a sign-in token, and a person who
 * cancelled must not wait for them.
 */
export async function untilAborted<T>(signal: AbortSignal, work: () => Promise<T>): Promise<T> {
  signal.throwIfAborted();
  const aborted = Promise.withResolvers<never>();
  const onAbort = (): void => aborted.reject(signal.reason);
  signal.addEventListener("abort", onAbort, {once: true});
  try {
    return await Promise.race([work(), aborted.promise]);
  } finally {
    signal.removeEventListener("abort", onAbort);
  }
}
