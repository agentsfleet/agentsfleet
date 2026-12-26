"use client";

import { useLayoutEffect, useState } from "react";
import Link from "next/link";
import {createPortal} from "react-dom";
import { ArchiveIcon, TrashIcon, CheckCircleIcon, XIcon } from "@phosphor-icons/react/ssr";
import { Button, Toast, cn } from "@agentsfleet/design-system";
import type { VisibleNotice } from "./FleetNoticeProvider";
import { useNoticeTimer } from "./use-notice-timer";

export default function FleetNotice({notice, dismiss}: {notice: VisibleNotice; dismiss: () => void}) {
  const [canvas, setCanvas] = useState<Element | null>(null);
  useLayoutEffect(() => {setCanvas(document.querySelector(".app-dashboard-canvas"));}, []);
  const held = useNoticeTimer({id: notice.id, visible: notice.visible, dismiss});
  const message = notice.outcome === "archived" ? "Fleet archived" : notice.outcome === "deleted" ? "Fleet permanently deleted" : "Fleet is no longer available";
  const Icon = notice.outcome === "archived" ? ArchiveIcon : notice.outcome === "deleted" ? TrashIcon : CheckCircleIcon;
  const content = <Toast visible={notice.visible} severity="success" aria-live="polite" inert={!notice.visible} data-testid="fleet-notice"
    {...held}
    className={cn(canvas ? "absolute" : "fixed", "left-1/2 top-xs z-50 flex w-max max-w-[calc(100vw-2rem)] -translate-x-1/2 items-center gap-lg rounded-md border border-border bg-card px-xl py-md text-label leading-label text-foreground shadow-lg", !notice.visible && "pointer-events-none")}>
    <Icon size={16} className="shrink-0 text-success" aria-hidden="true" />
    <span>{message}</span>
    {notice.outcome === "archived" ? <Link href={notice.historyHref} className="whitespace-nowrap underline underline-offset-4">View history</Link> : null}
    <Button variant="ghost" size="icon-compact" aria-label="Dismiss notification" onClick={dismiss}><XIcon size={16} aria-hidden="true" /></Button>
  </Toast>;
  return canvas ? createPortal(content, canvas) : content;
}
