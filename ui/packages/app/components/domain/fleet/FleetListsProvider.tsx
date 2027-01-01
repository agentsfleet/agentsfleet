"use client";

import type { ReactNode } from "react";
import type { DraftRepository } from "./new-fleet-drafts";
import type { FleetAccessEntry, FleetRepository, FleetTrigger, NativeFleetDetail } from "@/lib/api/fleet-detail";
import type { PinnedMemory } from "@/lib/api/fleet-client";
import type { Schedule, SchedulePage } from "@/lib/api/schedule-types";
import { createContext, useCallback, useContext, useEffect, useEffectEvent, useMemo, useRef, useState } from "react";
import {
  addRepository,
  allowAccess,
  forgetPinnedMemory,
  readAccess,
  readPinnedMemory,
  readRepositories,
  readSchedules,
  readTriggers,
  removeRepository,
  removeTrigger,
  restrictAccess,
  updateRepository,
} from "@/lib/api/fleet-client";
import { ACCESS_STATUS } from "@/lib/api/fleet-detail";
import { isSameRepository, repositorySelectionProblem } from "@/lib/git-branch";
import { definiteRefusal, losesAccess, requestErrorMessage } from "@/lib/api/live-request";
import { deleteSchedule } from "@/lib/api/schedule-controls";

/** One list beside the chat: read, or not readable right now. */
export type ListResource<T> = {kind: "loading"} | {kind: "ready"; items: readonly T[]} | {kind: "failed"; message: string};
export type FleetListSeed = Partial<Pick<NativeFleetDetail, "triggers" | "repositories">> & {
  schedules?: readonly Schedule[] | SchedulePage;
  access?: readonly FleetAccessEntry[];
};
export type Removal =
  | {kind: "schedule"; schedule: Schedule}
  | {kind: "trigger"; trigger: FleetTrigger}
  | {kind: "memory"; memory: PinnedMemory};
export type AccessToggle =
  | {kind: "restrict"; entry: FleetAccessEntry}
  | {kind: "allow"; entry: FleetAccessEntry};
type FleetListCommands = {
  workspace: string;
  fleet: string;
  reload: () => void;
  reloadAccess: () => void;
  confirmSchedule: (before: Schedule, after: Schedule | null) => void;
};
export type FleetLists = FleetListCommands & {
  schedules: ListResource<Schedule>;
  triggers: ListResource<FleetTrigger>;
  access: ListResource<FleetAccessEntry>;
  repositories: ListResource<FleetRepository>;
  pinned: ListResource<PinnedMemory>;
  /** Resolves with the refusal's sentence, or null once the row is gone. */
  remove: (removal: Removal) => Promise<string | null>;
  /** Restricts or restores one workspace resource on this fleet. */
  toggleAccess: (action: AccessToggle) => Promise<string | null>;
  /** Reconciles this fleet's configured checkout repositories (adds new, removes unchecked). */
  syncRepositories: (next: readonly DraftRepository[]) => Promise<string | null>;
};

const LOADING = {kind: "loading"} as const;
// The stream owner issues refreshes but never renders the returned lists.
const Commands = createContext<FleetListCommands | null>(null);
export const useFleetListCommands = () => useContext(Commands);
const Context = createContext<FleetLists | null>(null);

export const useFleetLists = () => useContext(Context);

/** Opens with the lists on the fleet detail. Effective access and pinned memory live on their own routes; a reload reads all five. */
export function FleetListsProvider({workspace, fleet, initial, children}: {workspace: string; fleet: string; initial?: FleetListSeed; children: ReactNode}) {
  const [revision, setRevision] = useState(0);
  const [schedules, confirmSchedule] = useScheduleList({workspace, fleet}, initial?.schedules, revision);
  const [triggers, loadTriggers, setTriggers] = useFleetList(initial?.triggers);
  const [access, loadAccess, setAccess] = useFleetList(initial?.access);
  const [repositories, loadRepositories, setRepositories] = useFleetList(initial?.repositories);
  const [pinned, loadPinned, setPinned] = useFleetList<PinnedMemory>();
  const readTriggerList = revision > 0 || initial?.triggers === undefined;
  const readAccessList = revision > 0 || initial?.access === undefined;
  const readRepositoryList = revision > 0 || initial?.repositories === undefined;
  const owner = useRef(new AbortController());
  useEffect(() => {
    const controller = new AbortController();
    owner.current = controller;
    return () => controller.abort();
  }, [workspace, fleet]);
  useEffect(() => {
    const controller = new AbortController();
    const {signal} = controller;
    if (readTriggerList) void loadTriggers(readTriggers(workspace, fleet, signal), signal);
    if (readAccessList) void loadAccess(readAccess(workspace, fleet, signal), signal);
    if (readRepositoryList) void loadRepositories(readRepositories(workspace, fleet, signal), signal);
    void loadPinned(readPinnedMemory(workspace, fleet, signal), signal);
    return () => controller.abort();
  }, [workspace, fleet, revision, readTriggerList, readAccessList, readRepositoryList, loadTriggers, loadAccess, loadRepositories, loadPinned]);
  const reload = useCallback(() => setRevision(value => value + 1), []);
  const reloadAccess = useCallback(() => {
    const {signal} = owner.current;
    if (!signal.aborted) void loadAccess(readAccess(workspace, fleet, signal), signal);
  }, [workspace, fleet, loadAccess]);
  const commands = useMemo(() => ({workspace, fleet, reload, reloadAccess, confirmSchedule}), [workspace, fleet, reload, reloadAccess, confirmSchedule]);
  const remove = useCallback(async (removal: Removal): Promise<string | null> => {
    try {
      const {signal} = owner.current;
      const left = await removeRemotely(workspace, fleet, removal, signal);
      signal.throwIfAborted();
      switch (removal.kind) {
        case "schedule": confirmSchedule(removal.schedule, left); break;
        case "trigger": setTriggers(current => replace(current, row => row.id === removal.trigger.id, () => null)); break;
        case "memory": setPinned(current => replace(current, row => row.key === removal.memory.key, () => null)); break;
      }
      return null;
    } catch (cause) {
      return requestErrorMessage(cause);
    }
  }, [workspace, fleet, confirmSchedule, setTriggers, setPinned]);
  const toggleAccess = useCallback(async (action: AccessToggle) => {
    const current = access.kind === "ready" && access.items.find(row => sameEntry(row, action.entry));
    if (!current || current.status !== action.entry.status || current.restriction_id !== action.entry.restriction_id || current.pending_gate_id)
      return "Access changed. Review the current access or request.";
    const signal = owner.current.signal;
    // The delete route also approves any pending gate. Recheck before applying,
    // since another turn can open a gate or change shared access meanwhile.
    if (action.kind === "allow" && current.restriction_id) {
      try {
        const fresh = await readAccess(workspace, fleet, signal);
        signal.throwIfAborted();
        const affected = (row: FleetAccessEntry) => row.restriction_id === current.restriction_id;
        const expected = access.items.filter(affected);
        const actual = fresh.filter(affected);
        if (expected.length !== actual.length || actual.some(row => row.pending_gate_id ||
          !expected.some(item => sameEntry(item, row) && item.label === row.label))) {
          setAccess(() => ({kind: "ready", items: fresh}));
          return "Access changed. Review the updated list.";
        }
      } catch (cause) {
        return requestErrorMessage(cause);
      }
    }
    const error = await applyAccessToggle(workspace, fleet, action, signal, setAccess);
    // An MCP server can have both a direct and an inherited restriction.
    if (!error && access.items.some(row => row.namespace === "mcp")) reloadAccess();
    return error;
  }, [workspace, fleet, access, setAccess, reloadAccess]);
  const savingRepositories = useRef(false);
  const syncRepositories = useCallback(async (next: readonly DraftRepository[]): Promise<string | null> => {
    if (repositories.kind !== "ready") return "Reload repositories before saving.";
    if (savingRepositories.current) return "A repository update is already in progress.";
    const current = repositories.items.filter(row => row.provider === "github");
    const toRemove = current.filter(row => !next.some(item => isSameRepository(item.repository, row.repository)));
    const toAdd = next.filter(item => !current.some(row => isSameRepository(row.repository, item.repository)));
    // There is no atomic swap on this API. Never free a slot or folder by
    // deleting a working checkout before its replacement has been accepted.
    const problem = repositorySelectionProblem([...repositories.items, ...toAdd].map(row => row.repository));
    if (problem) return problem + " No changes saved. Remove a checkout separately before adding its replacement.";
    const {signal} = owner.current;
    const saved: string[] = [];
    savingRepositories.current = true;
    try {
      const fresh = await readRepositories(workspace, fleet, signal);
      signal.throwIfAborted();
      if (fresh.length !== repositories.items.length || fresh.some(row => !repositories.items.some(
        old => old.id === row.id && old.provider === row.provider && old.repository === row.repository && old.base_branch === row.base_branch,
      ))) {
        setRepositories(() => ({kind: "ready", items: fresh}));
        return "Repositories changed. Review the latest checkouts before saving.";
      }
      for (const item of toAdd) {
        const created = await addRepository(workspace, fleet, {
          provider: item.provider, repository: item.repository,
          ...(item.base_branch ? {base_branch: item.base_branch} : {}),
        }, signal);
        signal.throwIfAborted();
        saved.push("Added " + created.repository);
        setRepositories(state => state.kind === "ready" && !state.items.some(row => row.id === created.id)
          ? {kind: "ready", items: [...state.items, created]} : state);
      }
      for (const item of next) {
        const existing = current.find(row => isSameRepository(row.repository, item.repository));
        if (!existing || existing.base_branch === item.base_branch) continue;
        const updated = await updateRepository(workspace, fleet, existing.id, {base_branch: item.base_branch}, signal);
        signal.throwIfAborted();
        saved.push("Updated " + updated.repository);
        setRepositories(state => replace(state, row => row.id === existing.id, () => updated));
      }
      for (const row of toRemove) {
        await removeRepository(workspace, fleet, row.id, signal);
        signal.throwIfAborted();
        saved.push("Removed " + row.repository);
        setRepositories(state => replace(state, existing => existing.id === row.id, () => null));
      }
      return null;
    } catch (cause) {
      if (!signal.aborted && (saved.length || !definiteRefusal(cause))) {
        await loadRepositories(readRepositories(workspace, fleet, signal), signal);
      }
      return [...saved, requestErrorMessage(cause)].join(". ");
    } finally {
      savingRepositories.current = false;
    }
  }, [workspace, fleet, repositories, setRepositories, loadRepositories]);
  const value = useMemo(
    () => ({schedules, triggers, access, repositories, pinned, ...commands, remove, toggleAccess, syncRepositories}),
    [schedules, triggers, access, repositories, pinned, commands, remove, toggleAccess, syncRepositories],
  );
  return <Commands value={commands}><Context value={value}>{children}</Context></Commands>;
}

async function applyAccessToggle(
  workspace: string,
  fleet: string,
  action: AccessToggle,
  signal: AbortSignal,
  setAccess: (change: Change<FleetAccessEntry>) => void,
): Promise<string | null> {
  try {
    if (action.kind === "restrict") {
      const created = await restrictAccess(workspace, fleet, {namespace: action.entry.namespace, name: action.entry.name}, signal);
      signal.throwIfAborted();
      setAccess(current => replace(current, row => sameEntry(row, action.entry), row => ({
        ...row,
        status: ACCESS_STATUS.restricted,
        restriction_id: created.id,
        restricted_at: created.created_at,
      })));
      return null;
    }
    const restrictionId = action.entry.restriction_id;
    if (!restrictionId) return "This resource is not restricted.";
    await allowAccess(workspace, fleet, restrictionId, signal);
    signal.throwIfAborted();
    setAccess(current => replace(
      current,
      row => row.namespace !== "mcp" && row.restriction_id === restrictionId,
      row => ({
        ...row,
        status: ACCESS_STATUS.allowed,
        restriction_id: null,
        pending_gate_id: null,
        restricted_at: null,
      }),
    ));
    return null;
  } catch (cause) {
    return requestErrorMessage(cause);
  }
}

type Change<T> = (resource: ListResource<T>) => ListResource<T>;

function sameEntry(a: FleetAccessEntry, b: FleetAccessEntry): boolean {
  return a.namespace === b.namespace && a.name === b.name;
}

// A 200 from a schedule's delete is a removal the scheduler has yet to confirm, answered with the row; only a 204 means it is gone.
async function removeRemotely(workspace: string, fleet: string, removal: Removal, signal: AbortSignal): Promise<Schedule | null> {
  switch (removal.kind) {
    case "schedule": return deleteSchedule(workspace, removal.schedule, signal);
    case "trigger": await removeTrigger(workspace, fleet, removal.trigger.id, signal); return null;
    case "memory": await forgetPinnedMemory(workspace, fleet, removal.memory.key, signal); return null;
  }
}

function sameSchedules(a: readonly Schedule[], b: readonly Schedule[]) {
  return a.length === b.length && a.every((row, index) => {
    const other = b[index];
    return row.schedule_id === other?.schedule_id && row.fleet_id === other.fleet_id && row.status === other.status &&
      row.cron === other.cron && row.timezone === other.timezone && row.message === other.message &&
      row.description === other.description && row.run_state === other.run_state && row.next_run_at === other.next_run_at;
  });
}

function useScheduleList({workspace, fleet}: Pick<FleetListCommands, "workspace" | "fleet">, seed: FleetListSeed["schedules"], revision: number) {
  const [schedules, load, update] = useFleetList(seed && "items" in seed ? undefined : seed);
  const reloaded = useRef<{revision: number; seed?: FleetListSeed["schedules"]}>({revision});
  const removed = useRef(new Set<string>());
  const verify = useRef(false);
  const fullReadPending = useRef(false);
  const latest = useEffectEvent(() => schedules.kind === "ready" ? schedules.items : undefined);
  const confirm = useCallback((before: Schedule, after: Schedule | null) => {
    if (after) verify.current = true;
    else removed.current.add(before.schedule_id);
    update(current => replace(current, row => row.schedule_id === before.schedule_id, () => after));
  }, [update]);
  useEffect(() => {
    if (revision !== reloaded.current.revision) reloaded.current = {revision, seed};
    const page = fullReadPending.current || seed === reloaded.current.seed ? undefined : seed;
    if (page && page === latest()) return;
    const controller = new AbortController();
    const {signal} = controller;
    const kept = (rows: readonly Schedule[]) => removed.current.size ? rows.filter(row => !removed.current.has(row.schedule_id)) : rows;
    async function read() {
      // A refresh has no version. Deleted IDs cannot return, but a conflicting edit needs a read started after confirmation.
      const current = latest();
      if (page && (!verify.current || (current && !("items" in page) && sameSchedules(current, page)))) {
        verify.current = false;
        return kept("items" in page ? await readSchedules(workspace, fleet, signal, page) : page);
      }
      fullReadPending.current = true;
      const rows = kept(await readSchedules(workspace, fleet, signal));
      signal.throwIfAborted();
      if (current && !sameSchedules(current, rows)) verify.current = true;
      return rows;
    }
    void load(read().catch(cause => {
      if (!signal.aborted && losesAccess(cause)) verify.current = true;
      throw cause;
    }), signal).finally(() => {if (!signal.aborted) fullReadPending.current = false;});
    return () => controller.abort();
  }, [workspace, fleet, seed, revision, load]);
  return [schedules, confirm] as const;
}

/** A GET can finish after a confirmed change. Apply those changes to its answer as well as the visible rows. */
function useFleetList<T>(initial?: readonly T[]) {
  const [resource, publish] = useState<ListResource<T>>(() => initial ? {kind: "ready", items: initial} : LOADING);
  const pending = useRef<Change<T>[] | null>(null);
  const load = useCallback(async (read: Promise<readonly T[]>, signal: AbortSignal) => {
    const changes: Change<T>[] = [];
    pending.current = changes;
    try {
      const items = await read;
      if (!signal.aborted && pending.current === changes) publish(changes.reduce<ListResource<T>>((value, change) => change(value), {kind: "ready", items}));
    } catch (cause) {
      if (!signal.aborted && pending.current === changes) publish({kind: "failed", message: requestErrorMessage(cause)});
    } finally {
      if (pending.current === changes) pending.current = null;
    }
  }, []);
  const update = useCallback((change: Change<T>) => {
    pending.current?.push(change);
    publish(change);
  }, []);
  return [resource, load, update] as const;
}

function replace<T>(current: ListResource<T>, matches: (row: T) => boolean, update: (row: T) => T | null): ListResource<T> {
  if (current.kind !== "ready") return current;
  return {kind: "ready", items: current.items.flatMap(row => {
    if (!matches(row)) return [row];
    const next = update(row);
    return next === null ? [] : [next];
  })};
}
