"use client";

import { useId, useState } from "react";
import { Button, Label, Switch, cn } from "@agentsfleet/design-system";
import { GlobeIcon, InfoIcon, PackageIcon } from "@phosphor-icons/react/ssr";
import { OverflowLabel } from "@/components/shared/OverflowLabel";
import { SUMMARY_ICON, SUMMARY_ROW } from "@/components/domain/shared/summary/summary-row";

export type NetworkChange = {http_egress: "public" | "restricted"} | {package_domains: boolean};
type Props = {
  publicInternet: boolean;
  packages: boolean;
  disabled: boolean;
  onChange: (change: NetworkChange) => void;
};
const PACKAGE_LABEL = "Packages";
const PACKAGE_HELP = "Public internet already includes package downloads. With it off, use Packages to allow downloads.";

/** The fleet's two network switches. Public internet starts on for new fleets; the caller owns what a switch is confirmed as. */
export function FleetNetworkPolicy({publicInternet, packages, disabled, onChange}: Props) {
  const id = useId();
  const [showHelp, setShowHelp] = useState(false);
  return <>
    <div className={cn(SUMMARY_ROW, "min-h-9 pointer-coarse:min-h-12")}>
      <GlobeIcon className={SUMMARY_ICON} aria-hidden="true" />
      <Label htmlFor={`${id}-public`} className="min-w-0 flex-1 content-center self-stretch font-medium"><OverflowLabel>Public internet</OverflowLabel></Label>
      <Switch id={`${id}-public`} aria-label="Allow all public internet access" checked={publicInternet} disabled={disabled}
        onCheckedChange={checked => onChange({http_egress: checked ? "public" : "restricted"})} />
    </div>
    <div className={cn(SUMMARY_ROW, "min-h-9 pointer-coarse:min-h-12")}>
      <PackageIcon className={SUMMARY_ICON} aria-hidden="true" />
      <div className="flex min-w-0 flex-1 items-center gap-xs">
        <Label htmlFor={`${id}-packages`} className={cn("min-w-0 flex-1 content-center self-stretch font-medium", publicInternet && "text-text-dim")}><OverflowLabel>{PACKAGE_LABEL}</OverflowLabel></Label>
        <Button type="button" variant="ghost" size="icon-compact" aria-label="About package downloads"
          aria-controls={`${id}-help`} aria-expanded={showHelp}
          onClick={() => setShowHelp(value => !value)}
          onKeyDown={event => {
            if (showHelp && event.key === "Escape") {
              event.stopPropagation();
              setShowHelp(false);
            }
          }}>
          <InfoIcon size={16} aria-hidden="true" />
        </Button>
      </div>
      <Switch id={`${id}-packages`} checked={packages} disabled={disabled || publicInternet}
        onCheckedChange={checked => onChange({package_domains: checked})} />
    </div>
    <p id={`${id}-help`} hidden={!showHelp} className="pb-sm pl-2xl text-label leading-label text-muted-foreground">{PACKAGE_HELP}</p>
  </>;
}
