import type { ComponentProps, CSSProperties, ReactNode } from "react";

import { cn } from "../utils";

export type SpinnerSize = "sm" | "md" | "lg";

export interface SpinnerProps extends Omit<ComponentProps<"span">, "children"> {
  /** Inline mark diameter. `sm` for in-button, `lg` for standalone inline waits. */
  size?: SpinnerSize;
  /** Page and full-screen waits pair Guffy with the wordmark. */
  variant?: "inline" | "page" | "full-screen";
  /**
   * Visible loading label. The page variant places it below the mark.
   */
  label?: ReactNode;
  /** Screen-reader text when there is no visible `label`. */
  srLabel?: string;
}

const MARK_SIZE: Record<SpinnerSize, string> = {
  sm: "size-3",
  md: "size-4",
  lg: "size-6",
};
// Stroke midpoints in SVG units, relative to the brand mark's fixed center.
const STROKE_PAIRS = [
  {startY: -6, rayX: 0, rayY: -7, angle: 90},
  {startY: -2, rayX: -4.95, rayY: -4.95, angle: 45},
  {startY: 2, rayX: -7, rayY: 0, angle: 0},
  {startY: 6, rayX: -4.95, rayY: 4.95, angle: -45},
];

/*
 * The system's indeterminate loading affordance. Use Spinner for short
 * working waits and install state chips; use Skeleton when the page shape is
 * still resolving. Motion lives in CSS; the mark needs no client runtime.
 */
export function Spinner({
  size = "md",
  variant = "inline",
  label,
  srLabel = "Loading",
  className,
  ...rest
}: SpinnerProps) {
  const inline = variant === "inline";
  return (
    <span
      role="status"
      aria-busy="true"
      className={cn(
        "inline-flex items-center",
        inline ? "gap-2" : "flex-col gap-lg",
        "text-muted-foreground",
        label &&
          "font-sans text-label leading-label",
        className,
      )}
      {...rest}
    >
      {inline ? <LoadingMark className={MARK_SIZE[size]} /> :
        <span aria-hidden="true" className="inline-flex flex-col items-center gap-xl">
          <GuffyLoader />
          <span className="text-wordmark leading-none font-title text-foreground">agentsfleet</span>
        </span>}
      {label ? <span>{label}</span> : <span className="sr-only">{srLabel}</span>}
    </span>
  );
}

function GuffyLoader() {
  return <span className="guffy-loader" aria-hidden="true">
    <svg viewBox="0 0 24 24" shapeRendering="crispEdges" focusable="false">
      <path fill="#f8a349" d="M7 20h4v2H6v-1h1zm6 0h4v1h1v1h-5z"/>
      <path fill="#d6cbae" d="M9 4h6v1h3v2h2v3h1v7h-1v2h-2v1h-2v1H8v-1H6v-1H4v-2H3v-7h1V7h2V5h3z"/>
      <path fill="#fff5db" d="M10 4V2h2v1h1V1h3v2h-2v1h2v1h2v2h2v9h-1v2h-2v1H7v-1H5v-2H4V7h2V5h2V4z"/>
      <path fill="#76c79d" className="guffy-wing" d="M4 12h2v4H5v2H3v1H1v-4h1v-2h2zm14 0h2v1h2v2h1v4h-2v-1h-2v-2h-1z"/>
      <path fill="#286354" d="M5 6h2V5h10v1h2v3h2v5h-3V8h-1V7H7v1H6v6H3V9h2z"/>
      <path fill="#182c29" d="M8 7h8v1h2v1h1v4h-1v1h-2v1H8v-1H6v-1H5V9h1V8h2z"/>
      <path fill="#b8f0ce" d="M2 9h2v4H2zm18 0h2v4h-2zM18 14h1v2h-4v-1h3z"/>
      <path className="guffy-eyes" fill="#fffcef" d="M8 9h2v3H8zm6 0h2v3h-2z"/>
      <path fill="#ffad50" d="M11 13h2v1h1v1h-1v1h-2v-1h-1v-1h1z"/>
      <path fill="#286354" d="M11 17h2v2h-2z"/>
    </svg><span className="guffy-shadow"></span>
  </span>;
}

function LoadingMark({ className }: { className: string }) {
  return <svg viewBox="0 0 30 30" width={60} height={60} fill="none" aria-hidden="true" focusable="false"
    className={cn("shrink-0 text-pulse forced-colors:text-[CanvasText]", className)}>
    <g transform="translate(15 15)" stroke="currentColor" strokeWidth={1.4} strokeLinecap="round">
      {STROKE_PAIRS.map(({startY, rayX, rayY, angle}, index) => [1, -1].map(side => {
        const style: CSSProperties & Record<`--${string}`, string> = {
          "--start-x": `${-4 * side}px`, "--start-y": `${startY * side}px`,
          "--ray-x": `${rayX * side}px`, "--ray-y": `${rayY * side}px`,
          "--ray-angle": `${angle}deg`, "--delay": `${index * 45}ms`,
        };
        return <path key={`${startY}:${side}`} className="page-loading-stroke" d="M-3 0h6" style={style} />;
      }))}
      <circle r={1.5} fill="currentColor" stroke="none" />
    </g>
  </svg>;
}
