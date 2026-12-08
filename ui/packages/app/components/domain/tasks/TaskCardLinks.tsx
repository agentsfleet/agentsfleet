"use client";

import type { ReactNode, RefObject } from "react";
import { createContext, use, useCallback, useRef, useLayoutEffect, useMemo, useState } from "react";

type Heading = RefObject<HTMLButtonElement | null>;
type Locations = ReadonlyMap<string, readonly Heading[]>;
type Links = {locations: Locations; register: (task: string, heading: Heading) => () => void};
const Context = createContext<Links | null>(null);

/** The first mounted reply keeps the editor when earlier history loads or a later attempt arrives. */
export function TaskCardLinks({children}: {children: ReactNode}) {
  const [locations, setLocations] = useState<Locations>(new Map());
  const register = useCallback((task: string, heading: Heading) => {
    setLocations(previous => new Map(previous).set(task, [...previous.get(task) ?? [], heading]));
    return () => setLocations(previous => {
      const next = new Map(previous);
      const remaining = next.get(task)?.filter(location => location !== heading);
      if (remaining?.length) next.set(task, remaining);
      else next.delete(task);
      return next;
    });
  }, []);
  const links = useMemo(() => ({locations, register}), [locations, register]);
  return <Context value={links}>{children}</Context>;
}

export function useTaskCardLocation(task: string | undefined) {
  const heading = useRef<HTMLButtonElement>(null);
  const links = use(Context);
  const register = links?.register;
  useLayoutEffect(() => task && register ? register(task, heading) : undefined, [task, register]);
  return task && links?.locations.get(task)?.[0] === heading ? heading : undefined;
}

export function useTaskCardLocations() {
  return use(Context)?.locations;
}

export function revealTaskCard(heading: Heading) {
  const button = heading.current;
  if (!button) return;
  if (button.getAttribute("aria-expanded") === "false") button.click();
  button.focus({preventScroll: true});
  button.scrollIntoView({block: "center"});
}
