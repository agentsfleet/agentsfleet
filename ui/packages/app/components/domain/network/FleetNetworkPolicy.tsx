"use client";

import { useId } from "react";
import { Button, Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger, Label, Switch, TooltipButton, cn } from "@agentsfleet/design-system";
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
const PACKAGE_HELP = "Let the fleet download packages while its internet access is restricted.";

/** The fleet's two network switches. Public internet starts on for new fleets; the caller owns what a switch is confirmed as. */
export function FleetNetworkPolicy({publicInternet, packages, disabled, onChange}: Props) {
  const id = useId();
  return <>
    <div className={cn(SUMMARY_ROW, "min-h-9 pointer-coarse:min-h-12")}>
      <GlobeIcon className={SUMMARY_ICON} aria-hidden="true" />
      <Label htmlFor={`${id}-public`} className="min-w-0 flex-1 content-center self-stretch font-normal"><OverflowLabel>Public internet</OverflowLabel></Label>
      <Switch id={`${id}-public`} aria-label="Allow all public internet access" checked={publicInternet} disabled={disabled}
        onCheckedChange={checked => onChange({http_egress: checked ? "public" : "restricted"})} />
    </div>
    <div className={cn(SUMMARY_ROW, "min-h-9 pointer-coarse:min-h-12")}>
      <PackageIcon className={SUMMARY_ICON} aria-hidden="true" />
      <div className="flex min-w-0 flex-1 items-center gap-xs">
        <Label htmlFor={`${id}-packages`} className={cn("min-w-0 flex-1 content-center self-stretch font-normal", publicInternet && "text-text-dim")}><OverflowLabel>{PACKAGE_LABEL}</OverflowLabel></Label>
        <PackageManagerDomainsHelp />
      </div>
      <Switch id={`${id}-packages`} checked={packages} disabled={disabled || publicInternet}
        onCheckedChange={checked => onChange({package_domains: checked})} />
    </div>
  </>;
}

function PackageManagerDomainsHelp() {
  return <Dialog>
    <DialogTrigger asChild>
      <TooltipButton tooltip={PACKAGE_HELP} variant="ghost" size="icon-compact" aria-label="About package downloads">
        <InfoIcon size={16} aria-hidden="true" />
      </TooltipButton>
    </DialogTrigger>
    <DialogContent>
      <DialogHeader><DialogTitle>Package downloads</DialogTitle><DialogDescription>{PACKAGE_HELP}</DialogDescription></DialogHeader>
      <p className="text-label leading-label text-muted-foreground">Public internet access includes package downloads. Turn it off to use your Packages setting again.</p>
      <DialogFooter><DialogClose asChild><Button>Done</Button></DialogClose></DialogFooter>
    </DialogContent>
  </Dialog>;
}
