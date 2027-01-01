"use client";

import type { ReactNode } from "react";
import { createContext, useId, useState } from "react";
import { CaretDownIcon, CaretUpIcon } from "@phosphor-icons/react/ssr";
import { Button } from "@agentsfleet/design-system";

const UNFOLDED_MESSAGE_MAX_CHARACTERS = 1000;
const MESSAGE_PREVIEW_CHARACTERS = 600;
export const MessagePreviewEnd = createContext<number | null>(null);

/** Historical essays fold; a reply already being read stays open when streaming ends. */
export function MessageExpansion({text, running = false, children}: {text: string; running?: boolean; children: (shown: string) => ReactNode}) {
  const id = useId();
  const [expanded, setExpanded] = useState(running);
  if (running && !expanded) setExpanded(true);
  const canFold = !running && text.length > UNFOLDED_MESSAGE_MAX_CHARACTERS;
  const collapsed = canFold && !expanded;
  const shown = collapsed ? text.slice(0, MESSAGE_PREVIEW_CHARACTERS).trimEnd() + "…" : text;
  const Icon = expanded ? CaretUpIcon : CaretDownIcon;
  return <>
    <div id={id}><MessagePreviewEnd value={collapsed ? shown.length : null}>{children(shown)}</MessagePreviewEnd></div>
    {canFold ? <Button variant="ghost" size="sm" className="mt-sm w-fit gap-xs px-0 text-muted-foreground" aria-expanded={expanded} aria-controls={id} onClick={() => setExpanded(value => !value)}>
      {expanded ? "Show less" : "Show more"}<Icon className="size-3.5" aria-hidden="true" />
    </Button> : null}
  </>;
}
