import { useCallback, useEffect, useState } from "react";
import type { RecentCollection } from "./recent-collection";

/**
 * Loads the rest of the list while `unread` says a search has rows left to
 * read, so it covers fleets no page showed yet. Clearing the text stops the
 * walk after the page in flight, and closing the box ends that one too, because
 * the collection goes with it. Returns the way to go on after a page failed.
 */
export function useEveryPage<T extends {id: string}>(collection: RecentCollection<T> | null, unread: boolean): () => void {
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (!collection || !unread) return;
    const walk = new AbortController();
    void collection.loadRest(walk.signal);
    return () => walk.abort();
  }, [collection, unread, attempt]);
  return useCallback(() => setAttempt(value => value + 1), []);
}
