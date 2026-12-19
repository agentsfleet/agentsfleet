import type { IconProps } from "@phosphor-icons/react";
import { forwardRef } from "react";

export const AppsIcon = forwardRef<SVGSVGElement, IconProps>(function AppsIcon({size, weight, ...props}, ref) {
  return <svg ref={ref} viewBox="0 0 24 24" width={size} height={size} fill="none" stroke="currentColor"
    strokeWidth={weight === "bold" ? 2.1 : 1.8} strokeLinejoin="round" {...props}>
    <rect x="3" y="3" width="7" height="7" rx="2" />
    <rect x="3" y="14" width="7" height="7" rx="2" />
    <rect x="14" y="14" width="7" height="7" rx="2" />
    <path className="rail-signal" d="M17.5 2.5Q18 6 21.5 6.5 18 7 17.5 10.5 17 7 13.5 6.5 17 6 17.5 2.5Z" fill="currentColor" />
  </svg>;
});
