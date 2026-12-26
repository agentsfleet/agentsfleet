// The sends this document has out, by operation id. A send is on no clock of
// ours: it ends when the daemon answers, when the connection drops, when the
// page goes, or when the person cancels it here. It outlives the composer that
// started it, so any composer mounted since can cancel it.

const NONE: ReadonlySet<string> = new Set();

class SendsOut {
  readonly #controllers = new Map<string, AbortController>();
  readonly #listeners = new Set<() => void>();
  #ids: ReadonlySet<string> = NONE;

  /** The send is out. The signal aborts when the person cancels it. */
  open(operationId: string): AbortSignal {
    const controller = new AbortController();
    this.#controllers.set(operationId, controller);
    this.#changed();
    return controller.signal;
  }

  /** The send ended, however it ended. */
  close(operationId: string): void {
    if (this.#controllers.delete(operationId)) this.#changed();
  }

  cancel(operationId: string): void {
    this.#controllers.get(operationId)?.abort();
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  };

  /** One set until something changes, so a render can compare it by reference. */
  readonly ids = (): ReadonlySet<string> => this.#ids;

  #changed(): void {
    this.#ids = new Set(this.#controllers.keys());
    for (const listener of this.#listeners) listener();
  }
}

export const sendsOut = new SendsOut();

/** What a server render reads: this document sent nothing yet. */
export const noSendsOut = (): ReadonlySet<string> => NONE;
