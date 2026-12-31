"use client";

import type { RecentCollection } from "@/lib/api/recent-collection";
import { LoadMoreFleets } from "@/components/shared/LoadMoreFleets";
import { memo, useContext, useEffect, useState, useSyncExternalStore } from "react";
import Link from "next/link";
import { Button, Dialog, DialogContent, DialogTitle, DialogTrigger, Input } from "@agentsfleet/design-system";
import { ChatCircleTextIcon } from "@phosphor-icons/react/ssr";
import { AGENTSFLEET_STATUS } from "@/lib/api/fleets-types";
import { fleetsPath } from "@/lib/api/fleet-paths";
import { useRecentPage } from "@/lib/api/use-recent-page";
import { useEveryPage } from "@/lib/api/use-every-page";
import { FleetListSchema, type NativeFleetSummary } from "@/lib/api/fleet-detail";
import { workspacePath } from "@/lib/workspace-routes";
import { appsSettingsHref } from "@/lib/apps/completion";
import { serviceDestinations } from "@/app/(dashboard)/settings/apps/app-actions";
import { SWITCHER_DIALOG_CLASS, SWITCHER_DIALOG_TITLE_CLASS, SWITCHER_ROW_CLASS } from "@/components/shared/switcher-styles";
import { SearchIcon } from "./RailIcons";
import { AppsIcon } from "./AppsIcon";
import { ACCOUNT_NAV } from "./account-menu-data";
import { PRIMARY_NAV, WORKSPACE_NAV, resolveHref } from "./sidebar-navigation-data";
import { ArchivedDate, PickFleet } from "./FleetSelection";

const subscribePlatform = () => () => {};
const shortcutKey = () => /Mac|iPhone|iPad|iPod/.test(navigator.platform) ? "⌘K" : "Ctrl K";
const PAGES = [...PRIMARY_NAV, ...WORKSPACE_NAV, ...ACCOUNT_NAV];
const ROW = SWITCHER_ROW_CLASS;

export function WorkspaceSearch({workspace, collapsed}: {workspace: string; collapsed: boolean}) {
  const key = useSyncExternalStore(subscribePlatform, shortcutKey, () => "Ctrl K");
  const [open, setOpen] = useState(false);
  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if ((!event.metaKey && !event.ctrlKey) || event.key.toLowerCase() !== "k" || document.querySelector('[role="dialog"]')) return;
      event.preventDefault();
      setOpen(true);
    }
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, []);
  return <Dialog open={open} onOpenChange={setOpen}>
    <DialogTrigger asChild>
      <Button variant="ghost" aria-label="Search fleets and pages" title="Search fleets and pages" aria-keyshortcuts="Control+k Meta+k"
        className="rail-action mx-sm min-h-11 px-0 md:mx-md md:px-md [&_svg]:size-5">
        <SearchIcon aria-hidden="true" />
        {!collapsed && <><span className="hidden md:block">Search</span><kbd aria-hidden="true" className="ml-auto hidden rounded-sm bg-muted px-sm font-sans text-eyebrow leading-eyebrow text-muted-foreground md:block">{key}</kbd></>}
      </Button>
    </DialogTrigger>
    <DialogContent onKeyDown={event => {
        if (event.nativeEvent.isComposing) return;
        const rows = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("input, a, [data-load-fleets]:not([disabled])"));
        if (event.key === "Enter" && event.target === rows[0]) rows.find(row => row.tagName === "A")?.click();
        if (event.key === "ArrowUp" || event.key === "ArrowDown") {
          event.preventDefault();
          const index = rows.findIndex(row => row === event.target);
          rows[(index + (event.key === "ArrowUp" ? -1 : 1) + rows.length) % rows.length]?.focus();
        }
      }} aria-describedby={undefined} className={SWITCHER_DIALOG_CLASS}>
      <DialogTitle className={SWITCHER_DIALOG_TITLE_CLASS}>Go to</DialogTitle>
      <Results workspace={workspace} close={() => setOpen(false)} />
    </DialogContent>
  </Dialog>;
}

function Results({workspace, close}: {workspace: string; close: () => void}) {
  const [term, setTerm] = useState("");
  const query = term.trim().toLowerCase();
  const fleets = useRecentPage(`/live${fleetsPath(workspace)}`, FleetListSchema);
  const [services, setServices] = useState<Awaited<ReturnType<typeof serviceDestinations>>>([]);
  useEffect(() => {
    let current = true;
    void serviceDestinations(workspace).then(items => {
      if (current) setServices(items);
    }).catch(() => setServices([]));
    return () => {current = false;};
  }, [workspace]);
  const destinations = services.filter(service => query && service.name.toLowerCase().includes(query));
  const pages = PAGES.filter(page => (page.label + (page.path === "/settings/apps" ? " connected apps mcp" : "")).toLowerCase().includes(query));
  return <>
    <Input type="search" placeholder="Find a fleet, page or app" aria-label="Search fleets and pages" value={term} onChange={event => setTerm(event.target.value)} />
    <div className="mt-lg max-h-[50dvh] overflow-auto p-xs">
      {fleets && <Matches collection={fleets} workspace={workspace} query={query} close={close} hasPages={pages.length + destinations.length > 0} />}
      {destinations.map(service => <Link key={service.id} className={ROW} prefetch={false}
        href={appsSettingsHref(workspace, service.id)} onClick={close}>
        <AppsIcon size={18} aria-hidden="true" /><span className="truncate">{service.name}</span>
        <span className="ml-auto shrink-0 text-eyebrow text-text-dim">{service.detail}</span>
      </Link>)}
      {pages.map(page => <Link key={page.path} className={ROW} href={resolveHref(page, workspace)} onClick={close}>
        <page.icon aria-hidden="true" size={18} />{page.label}
      </Link>)}
    </div>
  </>;
}

// Appending a page keeps the earlier fleet objects, so only new or replaced rows need to render.
const FleetMatch = memo(function FleetMatch({item, workspace, close}: {
  item: NativeFleetSummary; workspace: string; close: () => void;
}) {
  const pick = useContext(PickFleet);
  return <Link className={ROW} href={workspacePath(workspace, "fleets/" + item.id)} prefetch={false} onClick={() => {pick?.(item); close();}}>
    <ChatCircleTextIcon className="shrink-0 text-pulse" size={18} aria-hidden="true" />
    <span className="flex min-w-0 flex-1 flex-col sm:flex-row sm:items-center sm:gap-md">
      <span className="truncate sm:flex-1">{item.name}</span>
      {item.status === AGENTSFLEET_STATUS.ARCHIVED && <ArchivedDate fleet={item} search />}
    </span>
  </Link>;
});

function Matches({collection, workspace, query, close, hasPages}: {
  collection: RecentCollection<NativeFleetSummary>; workspace: string; query: string; close: () => void; hasPages: boolean;
}) {
  const page = useSyncExternalStore(collection.subscribe, collection.getSnapshot, collection.getSnapshot);
  const searching = query !== "";
  const goOn = useEveryPage(collection, searching && page.more);
  const matches = page.items.filter(item => ("@" + item.name).toLowerCase().includes(query) || (item.status === AGENTSFLEET_STATUS.ARCHIVED && query === "archived"));
  return <>
    {matches.map(item => <FleetMatch key={item.id} item={item} workspace={workspace} close={close} />)}
    {page.error ? <p role="alert">{!page.more ? "Couldn’t load fleets. Reopen search to retry." :
      searching ? "Some fleets could not be searched." : "Couldn’t load more fleets."}</p> :
      searching && page.more ? <output>Searching more fleets…</output> :
      page.loading && !page.more ? <output>Loading fleets…</output> :
      !hasPages && !matches.length ? <output>No matches.</output> : null}
    {page.more && (!searching || page.error) ? <LoadMoreFleets loading={page.loading} retry={page.error ? "Try again" : undefined} onClick={event => {
      event.currentTarget.closest('[role="dialog"]')?.querySelector("input")?.focus();
      if (searching) goOn();
      else void collection.load(true);
    }} /> : null}
  </>;
}
