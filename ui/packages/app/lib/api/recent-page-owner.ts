"use client";

import {useEffect, useRef} from "react";
import type {RecentCollection} from "./recent-collection";

// The shell loads this on every page, so it takes the collection's type alone:
// the collection itself brings the request code and its schemas with it.
export type RetainedPage<T extends {id: string}> = {collection: RecentCollection<T>; dispose: () => void};

/** The authenticated shell owns the drawer's pages even while the drawer is closed. */
export function useRecentPageOwner<T extends {id: string}>() {
  const owner = useRef<RetainedPage<T> | null>(null);
  useEffect(() => () => {
    owner.current?.dispose();
    owner.current = null;
  }, []);
  return owner;
}
