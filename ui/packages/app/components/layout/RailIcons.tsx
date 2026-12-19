import type { IconProps } from "@phosphor-icons/react";
import { forwardRef, type ReactNode } from "react";

export const NewFleetIcon = railIcon("NewFleetIcon", <>
  <path d="m3 17 8.5-13a.6.6 0 0 1 1 0L21 17l-9-3-9 3Z" />
  <path className="rail-signal" d="M12 10v10" />
</>);

export const SearchIcon = railIcon("SearchIcon", <>
  <circle cx="10" cy="10" r="7" />
  <path d="m15.3 15.3 5.4 5.4" />
  <path className="rail-signal" d="M7 10a3 3 0 0 1 3-3" />
</>);

export const VaultKeyIcon = railIcon("VaultKeyIcon", <>
  <path d="M3 21v-4l7-7a5.8 5.8 0 1 1 4 4l-2.5 2.5H9V19H7v2Z" />
  <circle className="rail-signal" cx="16.3" cy="7.7" r="1" fill="currentColor" stroke="none" />
</>);

export const FleetLayersIcon = railIcon("FleetLayersIcon", <>
  <path d="m2 7 10-5 10 5-10 5Z" />
  <path d="m2 12 10 5 10-5M2 17l10 5 10-5" />
</>);

export const CollapseIcon = railIcon("CollapseIcon", <>
  <rect x="2" y="4" width="20" height="16" rx="3" />
  <path className="rail-signal" d="M9 4v16" />
  <path d="m16.5 9-3 3 3 3" />
</>);

function railIcon(name: string, paths: ReactNode) {
  const Icon = forwardRef<SVGSVGElement, IconProps>(function RailIcon({size = 20, weight, ...props}, ref) {
    return <svg ref={ref} width={size} height={size} viewBox="0 0 24 24" fill="none"
      stroke="currentColor" strokeWidth={weight === "bold" ? 2.1 : 1.8} strokeLinecap="round" strokeLinejoin="round" {...props}>
      {paths}
    </svg>;
  });
  Icon.displayName = name;
  return Icon;
}
