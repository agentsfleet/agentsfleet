"use client";

import { useEffect, useId, useRef, useState } from "react";
import nextDynamic from "next/dynamic";
import { Button } from "@agentsfleet/design-system";
import { CaretDownIcon } from "@phosphor-icons/react/ssr";
import { TURN_STATUS } from "@/lib/turns/turn-summary";
import { useFleetScope } from "../stream/FleetScope";

const InlineRunDetails = nextDynamic(() => import("../../turns/TurnDetailsDialog").then(module => module.InlineRunDetails), {ssr: false});

/** Only fetch the selected run while the reader has it expanded. */
export function FleetRunDetails({turnId, status}: {turnId: string; status: string}) {
  const scope = useFleetScope();
  const region = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const key = JSON.stringify([scope?.workspaceId, scope?.fleetId, turnId]);
  const available = scope && Object.values(TURN_STATUS).some(value => value === status);
  const open = !!available && selected === key;
  useEffect(() => {
    if (!open) return;
    const button = trigger.current;
    const container = button?.parentElement;
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented) {
        event.stopPropagation();
        setSelected(null);
        button?.focus();
      }
    };
    container?.addEventListener("keydown", escape);
    return () => container?.removeEventListener("keydown", escape);
  }, [open]);
  if (!scope || !available) return null;
  return <div>
    <Button ref={trigger} aria-expanded={open} aria-controls={open ? region : undefined} variant="link" size="sm"
      className="min-h-11 gap-sm px-sm text-conversation text-muted-foreground sm:min-h-9"
      onClick={() => setSelected(open ? null : key)}>
      Run details <CaretDownIcon aria-hidden="true" className={open ? "rotate-180" : undefined} />
    </Button>
    {open ? <section id={region} aria-label="Run details" className="min-w-0 space-y-md border-l border-border pl-lg text-foreground">
      <InlineRunDetails row={{workspace_id: scope.workspaceId, fleet_id: scope.fleetId, turn_id: turnId}} refresh={status} />
    </section> : null}
  </div>;
}
