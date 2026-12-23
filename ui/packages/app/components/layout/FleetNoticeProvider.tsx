"use client";

import type { ReactNode } from "react";
import { createContext, useCallback, useContext, useLayoutEffect, useMemo, useRef, useState } from "react";
import dynamic from "next/dynamic";
import { useCurrentUser } from "@/lib/auth/client";

type Notice = {outcome: "archived" | "deleted" | "absent"; historyHref: string};
export type VisibleNotice = Notice & {id: number; visible: boolean};
type OwnedNotice = VisibleNotice & {owner: {readonly userId: string | null}};
const FleetNotice = dynamic(() => import("./FleetNotice"), {ssr: false});
const NoticeContext = createContext<(notice: Notice) => void>(() => {});

export const useFleetNotice = () => useContext(NoticeContext);

/** The shell owns confirmations so navigation cannot erase them. */
export function FleetNoticeProvider({children}: {children: ReactNode}) {
  const {userId} = useCurrentUser();
  const owner = useMemo(() => ({userId}), [userId]);
  const activeOwner = useRef(owner);
  const [notice, setNotice] = useState<OwnedNotice | null>(null);
  const nextId = useRef(0);
  useLayoutEffect(() => {activeOwner.current = owner; setNotice(null);}, [owner]);
  const write = useCallback((value: OwnedNotice) => {
    if (activeOwner.current !== owner) return;
    setNotice(value);
  }, [owner]);
  const show = useCallback((value: Notice) => {
    nextId.current += 1;
    write({...value, owner, id: nextId.current, visible: true});
  }, [owner, write]);
  const current = notice?.owner === owner ? notice : null;
  return <NoticeContext value={show}>{children}{current ? <FleetNotice notice={current} dismiss={() => write({...current, visible: false})} /> : null}</NoticeContext>;
}
