"use client";

import type { ReactNode, Ref, RefObject } from "react";
import { createContext, use, useCallback, useRef, useLayoutEffect, useMemo, useState } from "react";
import { StackIcon } from "@phosphor-icons/react/ssr";

type Heading = RefObject<HTMLButtonElement | null>;
export type TaskUpdate = {node: HTMLSpanElement; messageId: string; answer: string};
type Target = {heading: Heading} | TaskUpdate;
type Locations = ReadonlyMap<string, readonly Target[]>;
type Links = {locations: Locations; register: (task: string, target: Target) => () => void};
const Context = createContext<Links | null>(null);

/** An open editor stays on its original card. Updates follow transcript order even when earlier history arrives later. */
export function TaskCardLinks({children}: {children: ReactNode}) {
  const [locations, setLocations] = useState<Locations>(new Map());
  const register = useCallback((task: string, target: Target) => {
    setLocations(previous => {
      const entries = [...previous.get(task) ?? []];
      const before = "node" in target ? entries.findIndex(entry => "node" in entry &&
        Boolean(target.node.compareDocumentPosition(entry.node) & Node.DOCUMENT_POSITION_FOLLOWING)) : -1;
      entries.splice(before < 0 ? entries.length : before, 0, target);
      return new Map(previous).set(task, entries);
    });
    return () => setLocations(previous => {
      const next = new Map(previous);
      const remaining = next.get(task)?.filter(location => location !== target);
      if (remaining?.length) next.set(task, remaining);
      else next.delete(task);
      return next;
    });
  }, []);
  const links = useMemo(() => ({locations, register}), [locations, register]);
  return <Context value={links}>{children}</Context>;
}

export function TaskAnnotation({taskId, title, messageId, answer}: {taskId: string; title: string; messageId: string; answer: string}) {
  const register = use(Context)?.register;
  const link = useCallback((node: HTMLSpanElement | null) => node ? register?.(taskId, {node, messageId, answer}) : undefined,
    [register, taskId, messageId, answer]);
  return <TaskLabel ref={link} title={title} taskId={taskId} />;
}

export function TaskLabel({title, taskId, ref}: {title: string; taskId?: string; ref?: Ref<HTMLSpanElement>}) {
  return <span ref={ref} tabIndex={ref ? -1 : undefined} title={title} data-task-update={taskId}
    className="inline-flex min-w-0 max-w-1/2 items-center gap-xs rounded-sm text-eyebrow leading-eyebrow text-muted-foreground focus-visible:outline-2 focus-visible:outline-ring">
    <StackIcon aria-hidden="true" size={16} className="shrink-0" /><span className="truncate">{title}</span>
  </span>;
}

export function useTaskCardLocation(task: string | undefined, messageId?: string) {
  const heading = useRef<HTMLButtonElement>(null);
  const links = use(Context);
  const register = links?.register;
  useLayoutEffect(() => task && register ? register(task, {heading}) : undefined, [task, register]);
  const entries = task ? links?.locations.get(task) : undefined;
  return {
    heading,
    location: entries?.find(entry => "heading" in entry)?.heading === heading ? heading : undefined,
    latest: !!messageId && entries?.findLast(entry => "node" in entry)?.messageId === messageId,
  };
}

export function useTaskCardLocations() {
  return use(Context)?.locations;
}

export function revealTaskCard(heading: Heading) {
  const button = heading.current;
  if (!button) return;
  if (button.getAttribute("aria-expanded") === "false") button.click();
  revealUpdate(button);
}

export function revealUpdate(node: HTMLElement) {
  node.focus({preventScroll: true});
  node.scrollIntoView({block: "center"});
}
