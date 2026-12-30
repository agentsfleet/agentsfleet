"use client";

import { LoadMoreFleets } from "@/components/shared/LoadMoreFleets";

import { type ReactNode, useContext, useEffect, useId, useRef, useState, useSyncExternalStore } from "react";
import { usePathname, useRouter } from "next/navigation";
import Link from "next/link";
import { NavItem, IconAction, Button, Spinner } from "@agentsfleet/design-system";
import { CaretDownIcon, TrashIcon } from "@phosphor-icons/react/ssr";
import { fleetsPath } from "@/lib/api/fleet-paths";
import { useRecentPage } from "@/lib/api/use-recent-page";
import { FleetListSchema, type NativeFleetSummary } from "@/lib/api/fleet-detail";
import { AGENTSFLEET_STATUS } from "@/lib/api/fleets-types";
import type { RecentCollection } from "@/lib/api/recent-collection";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { ArchivedDate, FleetSelection, NavigationPages, PickFleet } from "./FleetSelection";
import { FleetLifecycleDialog } from "./FleetLifecycleDialog";

// Reuse a recent list during rapid switches and reconcile server-side changes on later navigation.
const FLEET_LIST_FRESH_MS = 30_000;
const SELECTION_MOTION = "(prefers-reduced-motion: no-preference) and (forced-colors: none)";

export function RecentFleetList({workspace, onNavigate}: {workspace: string; onNavigate: () => void}) {
  const collection = useRecentPage(`/live${fleetsPath(workspace)}`, FleetListSchema, useContext(NavigationPages));
  return collection ? <FleetItems collection={collection} workspace={workspace} onNavigate={onNavigate} /> : null;
}

function FleetItems({collection, workspace, onNavigate}: {collection: RecentCollection<NativeFleetSummary>; workspace: string; onNavigate: () => void}) {
  const page = useSyncExternalStore(collection.subscribe, collection.getSnapshot, collection.getSnapshot);
  const pathname = usePathname();
  const router = useRouter();
  const [selected, setSelected] = useState<NativeFleetSummary | null>(null);
  const [picked, setPicked] = useState<{id: string; revision: number} | null>(null);
  useEffect(() => {
    const preference = window.matchMedia(SELECTION_MOTION);
    const clear = () => {
      if (!preference.matches) setPicked(null);
    };
    preference.addEventListener("change", clear);
    return () => preference.removeEventListener("change", clear);
  }, []);
  const previousPath = useRef<string | null>(null);
  useEffect(() => {
    const first = previousPath.current === null;
    if (previousPath.current === pathname) return;
    previousPath.current = pathname;
    const {items, loading} = collection.getSnapshot();
    if (first && loading) return;
    const fleetPath = `/w/${workspace}/fleets/`;
    const inFleet = pathname.startsWith(fleetPath) && pathname !== fleetPath + "new";
    // An unknown fleet may just have been created. Check freshness on drawer
    // reopen and fleet navigation only. Settings changes do not affect the list.
    if (first || inFleet) {
      const unknown = inFleet && !items.some(fleet => pathname === fleetPath + fleet.id);
      collection.refresh(unknown ? 0 : FLEET_LIST_FRESH_MS);
    }
  }, [collection, pathname, workspace]);
  const selection = useContext(FleetSelection);
  const removed = (id: string): void => {
    if (selection?.fleet.id === id) selection.clear();
    collection.remove(id); setSelected(null);
    if (pathname.includes(`/fleets/${id}`)) router.replace(`/w/${workspace}/fleets/new`);
    else router.refresh();
  };
  const isCurrent = (fleet: NativeFleetSummary) => pathname === `/w/${workspace}/fleets/${fleet.id}`;
  const pick = selection && isCurrent(selection.fleet) ? selection : null;
  const current = page.items.find(isCurrent);
  const extra = pick && !current && page.more ? [pick.fleet] : [];
  const archived = (current ?? extra[0])?.status === AGENTSFLEET_STATUS.ARCHIVED;
  return <>
    <FleetSection key={`${pathname}:${archived}`} archived={archived} reveal={pick?.revision}>
      {showArchived => {
        const rows = [...extra, ...page.items].filter(fleet => (fleet.status === AGENTSFLEET_STATUS.ARCHIVED) === showArchived);
        return <>
          {rows.map(fleet => <FleetRow key={fleet.id} fleet={fleet} workspace={workspace} pathname={pathname} onNavigate={onNavigate}
            pulse={pick?.fleet.id === fleet.id && picked?.id === fleet.id && picked.revision === pick.revision ? picked.revision : undefined}
            onPick={() => {
              if (window.matchMedia(SELECTION_MOTION).matches)
                setPicked({id: fleet.id, revision: (selection?.revision ?? 0) + 1});
            }}
            onPulseEnd={() => setPicked(null)} deleting={selected !== null} onDelete={() => setSelected(fleet)} />)}
          {page.loading && !page.more && !rows.length ? <Spinner size="sm" label="Loading fleets…" className="px-lg py-md text-eyebrow leading-eyebrow" /> : null}
          {!page.loading && !page.error && !page.more && !rows.length ? <p className="px-lg py-md text-eyebrow leading-eyebrow text-muted-foreground">
            {showArchived ? "No archived fleets." : page.items.length ? "No active fleets." : "Your fleets will appear here."}
          </p> : null}
          {page.more ? <LoadMoreFleets loading={page.loading} retry={page.error ? "Try again" : undefined}
            onClick={() => {void collection.load(true);}} /> : null}
        </>;
      }}
    </FleetSection>
    {selected ? <FleetLifecycleDialog action="delete" fleet={selected} workspace={workspace} onRemoved={removed} onClose={() => setSelected(null)} /> : null}
  </>;
}

function FleetSection({archived, reveal, children}: {archived: boolean; reveal?: number; children: (archived: boolean) => ReactNode}) {
  const [history, setHistory] = useState(archived);
  const details = useRef<HTMLDetailsElement>(null);
  const revealed = useRef<number | undefined>(undefined);
  const listId = useId();
  useEffect(() => {
    if (!reveal || reveal === revealed.current || !details.current) return;
    details.current.open = true;
    if (history !== archived) {
      setHistory(archived);
      return;
    }
    revealed.current = reveal;
    details.current.querySelector('[aria-current="page"]')?.scrollIntoView({block: "nearest"});
  }, [archived, history, reveal]);
  return <div className="relative">
    <Button variant="ghost" size="sm" aria-label={history ? "Show active fleets" : "Show archived fleets"}
      aria-controls={listId} className="absolute top-0 right-0 focus-visible:ring-inset min-h-9 px-md text-eyebrow font-semibold text-muted-foreground pointer-coarse:min-h-11"
      onClick={() => {
        details.current?.setAttribute("open", "");
        setHistory(!history);
      }}>{history ? "Active" : "Archived"}</Button>
    <details open ref={details} id={listId} className="group/fleets">
      <NavItem asChild appearance="list" className="w-[calc(100%-4.5rem)] focus-visible:ring-inset cursor-pointer list-none px-lg md:mb-[5px] md:rounded-[12px] md:px-md text-eyebrow font-bold leading-eyebrow text-text-dim [&::-webkit-details-marker]:hidden"><summary>
        <span className="flex-1">{history ? "Archived" : "Your Fleets"}</span>
        <CaretDownIcon size={14} className="shrink-0 -rotate-90 transition-transform group-open/fleets:rotate-0 motion-reduce:transition-none" aria-hidden="true" />
      </summary></NavItem>
      {children(history)}
    </details>
  </div>;
}

function FleetRow({fleet, workspace, pathname, onNavigate, deleting, onDelete, pulse, onPick, onPulseEnd}: {
  fleet: NativeFleetSummary; workspace: string; pathname: string; onNavigate: () => void; deleting: boolean; onDelete: () => void; pulse?: number; onPick: () => void; onPulseEnd: () => void;
}) {
  const pick = useContext(PickFleet);
  const href = `/w/${workspace}/fleets/${fleet.id}`;
  return <div className="group flex min-w-0 items-center rounded-sm has-[[aria-current=page]]:bg-[var(--glow)]">
    <NavItem asChild appearance="list" active={pathname === href} className="min-w-0 flex-1 px-lg md:min-h-10 md:gap-2.5 md:py-1 md:font-[650] md:data-[active=true]:font-[650] before:hidden" onClick={event => {
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      if (pathname === href && !window.location.hash) event.preventDefault();
      onPick(); pick?.(fleet); onNavigate();
    }}>
      <Link href={href} prefetch={false} onKeyDown={panOverflowLabel} title={`${fleet.name} · ${fleet.status}`}>
        <span key={pulse ?? "idle"} aria-hidden="true" className="fleet-light" data-state={fleet.status} data-picked={pulse || undefined}
          onAnimationEnd={event => {if (event.animationName === "fleet-selection-ring") onPulseEnd();}} />
        <span className="flex min-w-0 flex-1 flex-col">
          <OverflowLabel className="text-foreground group-has-[[aria-current=page]]:text-pulse">{fleet.name}</OverflowLabel>
          {fleet.status === AGENTSFLEET_STATUS.ARCHIVED ? <ArchivedDate fleet={fleet} /> : null}
        </span>
      </Link>
    </NavItem>
    <IconAction revealOnRowFocus variant="ghost" label={`Permanently delete fleet: ${fleet.name}`} disabled={deleting}
      className="shrink-0"
      onClick={onDelete}><TrashIcon size={16} aria-hidden="true" /></IconAction>
  </div>;
}
