import type { z } from "zod";
import { liveRequest, losesAccess } from "./live-request";

type Page<T> = {items: T[]; next_cursor: string | null};
type Snapshot<T> = {items: readonly T[]; more: boolean; loading: boolean; error: string | null};

/** One mounted sidebar owns its requests, pagination and private rows. */
export class RecentCollection<T extends {id: string}> {
  readonly #owner = new AbortController();
  readonly #listeners = new Set<() => void>();
  readonly #removed = new Set<string>();
  #snapshot: Snapshot<T> = {items: [], more: false, loading: true, error: null};
  #cursor: string | null = null;
  #loading: Promise<void> | null = null;
  #readAt = -Infinity;
  #pageCount = 0;
  #refreshPending = false;

  constructor(readonly path: string, readonly schema: z.ZodType<Page<T>>) {}
  readonly getSnapshot = (): Snapshot<T> => this.#snapshot;
  readonly subscribe = (listener: () => void): (() => void) => {this.#listeners.add(listener); return () => this.#listeners.delete(listener);};
  dispose(): void {this.#owner.abort(); this.#listeners.clear(); this.#removed.clear(); this.#snapshot = {items: [], more: false, loading: false, error: null};}
  remove(id: string): void {this.#removed.add(id); this.#update({items: this.#snapshot.items.filter(item => item.id !== id)});}
  refresh(maxAgeMs: number): void {
    if (!this.#snapshot.error && performance.now() - this.#readAt < maxAgeMs) return;
    // A fleet created during a page read must appear in the next first page.
    if (maxAgeMs === 0 && this.#loading) this.#refreshPending = true;
    else void this.load();
  }

  load(append = false): Promise<void> {
    if (this.#loading) return this.#loading;
    if (append && !this.#snapshot.more) return Promise.resolve();
    return this.#start(append ? this.#cursor : null);
  }

  /** Clearing search finishes the current page. Disposing the owner stops even that request. */
  async loadRest(signal: AbortSignal): Promise<void> {
    while (!signal.aborted && !this.#owner.signal.aborted) {
      // A queued refresh takes priority. Resume the search on its new cursor chain.
      if (this.#loading) await this.#loading;
      else if (this.#snapshot.more) await this.#start(this.#cursor, this.#cursor ? signal : undefined);
      else return;
      if (this.#snapshot.error) return;
    }
  }

  #start(cursor: string | null, search?: AbortSignal): Promise<void> {
    const pending = this.#read(cursor, search);
    this.#loading = pending;
    const release = (): void => {
      this.#loading = null;
      const refresh = this.#refreshPending;
      this.#refreshPending = false;
      if (refresh && !this.#owner.signal.aborted) void this.load();
    };
    pending.then(release, release);
    return pending;
  }

  async #read(after: string | null, search?: AbortSignal): Promise<void> {
    this.#update({loading: true, error: null});
    const append = after !== null;
    const rows = new Map((append ? this.#snapshot.items : []).map(item => [item.id, item]));
    const followed = new Set<string | null>();
    let cursor = after;
    let count = 0;
    let error = null;
    let frame: number | null = null;
    // Search may read many pages between paints. Publish partial results while
    // waiting on slow pages, and always flush the last ones, even in a hidden tab.
    const items = () => [...rows.values()].filter(item => !this.#removed.has(item.id));
    try {
      // A refresh replaces the loaded pages together, using the new cursor
      // chain. Never fetch a page the person hasn't already opened.
      const limit = append ? 1 : Math.max(1, this.#pageCount);
      for (;;) {
        followed.add(cursor);
        const query = cursor ? `?${new URLSearchParams({starting_after: cursor})}` : "";
        const page = await liveRequest({path: `${this.path}${query}`}, this.schema, this.#owner.signal);
        this.#owner.signal.throwIfAborted();
        for (const item of page.items) rows.set(item.id, item);
        cursor = followed.has(page.next_cursor) ? null : page.next_cursor;
        count += 1;
        if (!cursor || (search ? search.aborted || this.#refreshPending : count >= limit)) break;
        if (search) frame ??= requestAnimationFrame(() => {
          frame = null;
          this.#update({items: items()});
        });
      }
    } catch (cause) {
      if (this.#owner.signal.aborted) return;
      error = "Fleets could not be loaded.";
      if (losesAccess(cause)) {
        this.#cursor = null;
        this.#pageCount = 0;
        this.#update({items: [], more: false, error, loading: false});
        return;
      }
      if (!append) {
        // Keep the last good rows, but retry the refresh from page one.
        this.#cursor = null;
        this.#update({error, loading: false});
        return;
      }
    } finally {
      if (frame !== null) cancelAnimationFrame(frame);
    }
    this.#cursor = cursor;
    this.#pageCount = append ? this.#pageCount + count : count;
    if (!append) this.#readAt = performance.now();
    this.#update({items: items(), more: cursor !== null, error, loading: false});
  }

  #update(patch: Partial<Snapshot<T>>): void {
    if (this.#owner.signal.aborted) return;
    this.#snapshot = {...this.#snapshot, ...patch};
    for (const listener of this.#listeners) listener();
  }
}
