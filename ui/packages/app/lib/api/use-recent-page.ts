"use client";

import {useEffect, useRef, useState, type RefObject} from "react";
import type {z} from "zod";
import {RecentCollection} from "./recent-collection";
import {fleetsPath} from "./fleet-paths";

const collectionChanges = new EventTarget();

export function refreshRecentFleets(workspace: string): void {
  collectionChanges.dispatchEvent(new Event(`/live${fleetsPath(workspace)}`));
}

type RetainedPage<T extends {id: string}> = {collection: RecentCollection<T>; dispose: () => void};

/** The authenticated shell owns the drawer's pages even while the drawer is closed. */
export function useRecentPageOwner<T extends {id: string}>() {
  const owner = useRef<RetainedPage<T> | null>(null);
  useEffect(() => () => {
    owner.current?.dispose();
    owner.current = null;
  }, []);
  return owner;
}

export function useRecentPage<T extends {id: string}>(path: string | null, schema: z.ZodType<{items: T[]; next_cursor: string | null}>,
  ownerRef?: RefObject<RetainedPage<T> | null> | null) {
  const [collection, setCollection] = useState<RecentCollection<T> | null>(null);
  useEffect(() => {
    if (!path) return;
    const retained = ownerRef?.current?.collection;
    if (retained && retained.path === path && retained.schema === schema) {
      setCollection(retained);
      return;
    }
    ownerRef?.current?.dispose();
    const current = new RecentCollection(path, schema);
    const refresh = () => current.refresh(0);
    collectionChanges.addEventListener(path, refresh);
    setCollection(current);
    void current.load();
    const dispose = () => {
      collectionChanges.removeEventListener(path, refresh);
      current.dispose();
    };
    if (ownerRef) ownerRef.current = {collection: current, dispose};
    else return dispose;
  }, [path, schema, ownerRef]);
  return collection?.path === path ? collection : null;
}
