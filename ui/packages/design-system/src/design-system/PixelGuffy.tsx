export type GuffyMotion = "still" | "queue" | "context" | "active" | "writing";

const pixels: {fill: string; d: string; part?: string}[] = [
  {fill: "#f8a349", d: "M7 20h4v2H6v-1h1zm6 0h4v1h1v1h-5z"},
  {fill: "#d6cbae", d: "M9 4h6v1h3v2h2v3h1v7h-1v2h-2v1h-2v1H8v-1H6v-1H4v-2H3v-7h1V7h2V5h3z"},
  {fill: "#fff5db", d: "M10 4V2h2v1h1V1h3v2h-2v1h2v1h2v2h2v9h-1v2h-2v1H7v-1H5v-2H4V7h2V5h2V4z"},
  {fill: "#76c79d", d: "M4 12h2v4H5v2H3v1H1v-4h1v-2h2zm14 0h2v1h2v2h1v4h-2v-1h-2v-2h-1z", part: "wing"},
  {fill: "#286354", d: "M5 6h2V5h10v1h2v3h2v5h-3V8h-1V7H7v1H6v6H3V9h2z"},
  {fill: "#182c29", d: "M8 7h8v1h2v1h1v4h-1v1h-2v1H8v-1H6v-1H5V9h1V8h2z"},
  {fill: "#b8f0ce", d: "M2 9h2v4H2zm18 0h2v4h-2zM18 14h1v2h-4v-1h3z"},
  {fill: "#fffcef", d: "M8 9h2v3H8zm6 0h2v3h-2z", part: "eyes"},
  {fill: "#ffad50", d: "M11 13h2v1h1v1h-1v1h-2v-1h-1v-1h1z"},
  {fill: "#286354", d: "M11 17h2v2h-2z"},
];

// All miniatures share one decoded image. Advancing the sprite sheet never
// replaces the image, including when the turn settles on its first frame.
const poses = ["still", "blink", "write", "wing"] as const;
const shapes = pixels.map(({fill, d}, index) => `<path id="p${index}" fill="${fill}" d="${d}"/>`).join("");
const frames = poses.map((pose, index) => {
  const art = pixels.map(({part}, shape) => {
    const transform = pose === "blink" && part === "eyes" ? ' transform="translate(0 7.875) scale(1 .25)"'
      : pose === "write" && part === "eyes" ? ' transform="translate(0 4.725) scale(1 .55)"'
      : pose === "wing" && part === "wing" ? ' transform="translate(0 -2)"' : "";
    return `<use href="#p${shape}"${transform}/>`;
  }).join("");
  return `<g transform="translate(${24 * index} 0)">${art}</g>`;
}).join("");
const sheet = "data:image/svg+xml," + encodeURIComponent(
  `<svg xmlns="http://www.w3.org/2000/svg" width="96" height="24" viewBox="0 0 96 24" shape-rendering="crispEdges"><defs>${shapes}</defs>${frames}</svg>`,
);

// React hoists and deduplicates this stylesheet per document, including SSR.
const spriteSheet = <style href="agentsfleet-mini-guffy" precedence="guffy">{`.chat-mini-guffy{--guffy-sheet:url("${sheet}")}`}</style>;

export function PixelGuffy({motion}: {motion?: GuffyMotion}) {
  if (motion) return <>{spriteSheet}<i className="chat-mini-guffy" data-motion={motion} aria-hidden="true" /></>;
  return <span aria-hidden="true" className="guffy-loader">
    <svg viewBox="0 0 24 24" shapeRendering="crispEdges" focusable="false">
      {pixels.map(({part, ...path}) => <path key={path.d} {...path} className={part && `guffy-${part}`} />)}
    </svg><span className="guffy-shadow" />
  </span>;
}
