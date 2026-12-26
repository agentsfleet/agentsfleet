"use client";

import type { ReactNode } from "react";
import { useId, useState } from "react";
import { CaretDownIcon, CaretUpIcon } from "@phosphor-icons/react/ssr";
import { Button } from "@agentsfleet/design-system";

// not a limit: the rest opens on a click
const UNFOLDED_MESSAGE_MAX_CHARACTERS = 1000;
const MESSAGE_PREVIEW_CHARACTERS = 600;
const fullText = (text: string) => text;
const preview = (text: string) => text.slice(0, MESSAGE_PREVIEW_CHARACTERS).trimEnd() + "…";

/** Historical essays fold; a reply already being read stays open when streaming ends. */
export function MessageExpansion({length, running = false, children}: {length: number; running?: boolean; children: (display: (text: string) => string) => ReactNode}) {
  const id = useId();
  const [expanded, setExpanded] = useState(running);
  if (running && !expanded) setExpanded(true);
  const canFold = !running && length > UNFOLDED_MESSAGE_MAX_CHARACTERS;
  const collapsed = canFold && !expanded;
  const Icon = expanded ? CaretUpIcon : CaretDownIcon;
  return <>
    <div id={id}>{children(collapsed ? preview : fullText)}</div>
    {canFold ? <Button variant="ghost" size="sm" className="mt-sm w-fit gap-xs px-0 text-muted-foreground" aria-expanded={expanded} aria-controls={id} onClick={() => setExpanded(value => !value)}>
      {expanded ? "Show less" : "Show more"}<Icon className="size-3.5" aria-hidden="true" />
    </Button> : null}
  </>;
}
