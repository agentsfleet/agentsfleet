export const PAGE_STATUS = { success: "success", denied: "denied", failed: "failed" } as const;
export type CallbackPageStatus = (typeof PAGE_STATUS)[keyof typeof PAGE_STATUS];

const PAGE_COPY = {
  [PAGE_STATUS.success]: ["Authorization granted", "Return to your terminal to continue."],
  [PAGE_STATUS.denied]: ["Authorization denied", "Your terminal has not been signed in. You can close this page."],
  [PAGE_STATUS.failed]: ["Sign-in did not complete", "Return to your terminal for details, then start a new sign-in."],
} as const;

/**
 * The brand mark's path, copied from `ui/packages/design-system/src/assets/logo-dark.svg`.
 * Inline because the page loads nothing (`default-src 'none'`). Copy it again when the logo changes.
 */
export const BRAND_MARK_PATH =
  "M12 2v6m0 8v6M2 12h6m8 0h6M4.93 4.93l4.24 4.24m5.66 5.66 4.24 4.24M4.93 19.07l4.24-4.24m5.66-5.66 4.24-4.24";

const BRAND_MARK = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><path d="${BRAND_MARK_PATH}"/><circle cx="12" cy="12" r="1.5" fill="currentColor" stroke="none"/></svg>`;

const STATUS_ICON = {
  [PAGE_STATUS.success]: '<path d="M5 12.5l4.5 4.5L19 7.5"/>',
  [PAGE_STATUS.denied]: '<path d="M7 7l10 10M17 7 7 17"/>',
  [PAGE_STATUS.failed]: '<path d="M12 7v6m0 4h.01"/>',
} as const;

// Self-contained pixel portrait. The loopback document cannot load images or scripts.
const GUFFY = `<div class="flight" aria-hidden="true"><svg viewBox="0 0 24 24" shape-rendering="crispEdges" focusable="false">
      <path fill="#f8a349" d="M7 20h4v2H6v-1h1zm6 0h4v1h1v1h-5z"/>
      <path fill="#d6cbae" d="M9 4h6v1h3v2h2v3h1v7h-1v2h-2v1h-2v1H8v-1H6v-1H4v-2H3v-7h1V7h2V5h3z"/>
      <path fill="#fff5db" d="M10 4V2h2v1h1V1h3v2h-2v1h2v1h2v2h2v9h-1v2h-2v1H7v-1H5v-2H4V7h2V5h2V4z"/>
      <path fill="#76c79d" class="wing" d="M4 12h2v4H5v2H3v1H1v-4h1v-2h2zm14 0h2v1h2v2h1v4h-2v-1h-2v-2h-1z"/>
      <path fill="#286354" d="M5 6h2V5h10v1h2v3h2v5h-3V8h-1V7H7v1H6v6H3V9h2z"/>
      <path fill="#182c29" d="M8 7h8v1h2v1h1v4h-1v1h-2v1H8v-1H6v-1H5V9h1V8h2z"/>
      <path fill="#8aeacf" d="M2 9h2v4H2zm18 0h2v4h-2zM18 14h1v2h-4v-1h3z"/>
      <path class="eyes" fill="#fffcef" d="M8 9h2v3H8zm6 0h2v3h-2z"/>
      <path fill="#ffad50" d="M11 13h2v1h1v1h-1v1h-2v-1h-1v-1h1z"/>
      <path fill="#286354" d="M11 17h2v2h-2z"/>
    </svg></div>`;

// The design system's brand colours: accent and text for light, then for dark.
const STYLE = [
  ":root{color-scheme:light dark;--bg:#e3eef3;--card:#fff;--border:#b7cbd7;--text:#14251f;--muted:#5b6b64;--accent:#06695e;--danger:#a4332b}",
  "@media (prefers-color-scheme:dark){:root{--bg:#08121f;--card:#0e1c2d;--border:#334b64;--text:#f2f0e9;--muted:#a3a39b;--accent:#8aeacf;--danger:#f2a49c}}",
  "*{box-sizing:border-box}",
  'body{margin:0;min-height:100vh;display:grid;place-items:center;background:var(--bg);color:var(--text);font-family:"Instrument Sans",system-ui,sans-serif}',
  "main{width:min(25rem,calc(100vw - 2rem));padding:1.875rem 1.75rem 1.625rem;border:1px solid var(--border);border-radius:12px;background:var(--card);text-align:center}",
  ".flight{display:grid;place-items:center;margin:1.5rem auto 0;width:100%;height:5rem;background:radial-gradient(ellipse,color-mix(in srgb,var(--accent) 15%,transparent),transparent 70%)}",
  ".flight svg{width:4.5rem;height:4.5rem}.flight+.status{margin:.25rem auto .75rem;width:2rem;height:2rem}",
  "@media (prefers-reduced-motion: no-preference){.flight svg{animation:land 1.1s ease-out both}.wing{animation:flap .24s steps(3) 4}.eyes{transform-origin:center;animation:blink 1.7s steps(1)}}",
  "@keyframes land{from{opacity:0;transform:translate(50%,-14%) rotate(12deg)}60%{transform:translate(-9%,5%) rotate(-6deg)}85%{transform:translateY(-5%)}}",
  "@keyframes flap{50%{transform:translateY(-2px)}}@keyframes blink{92%{transform:scaleY(.2)}100%{transform:none}}",
  ".brand{display:inline-flex;align-items:center;gap:.5rem;font-size:1.125rem;font-weight:500;letter-spacing:-.01em}",
  ".brand svg{width:28px;height:28px;color:var(--accent)}",
  ".status{margin:1.6875rem auto 1.125rem;width:48px;height:48px;border:1.5px solid currentColor;border-radius:50%;display:grid;place-items:center}",
  ".status svg{width:24px;height:24px}",
  ".success{color:var(--accent);background:color-mix(in srgb,var(--accent) 10%,var(--card))}.denied,.failed{color:var(--danger)}",
  "h1{margin:0 0 .75rem;font-size:1.75rem;font-weight:500;letter-spacing:-.015em}",
  "p{margin:0;font-size:.875rem;line-height:1.7;color:var(--muted)}",
  ".footer{border-top:1px solid var(--border);margin-top:1.5625rem;padding-top:1.125rem;font-size:.75rem}",
].join("");

export function callbackPage(status: CallbackPageStatus): Response {
  const [title, message] = PAGE_COPY[status];
  const granted = status === PAGE_STATUS.success;
  const footer = granted ? '<p class="footer">You can close this tab.</p>' : "";
  const icon = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${STATUS_ICON[status]}</svg>`;
  const html = `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>${title} · agentsfleet</title><style>${STYLE}</style></head><body><main><div class="brand">${BRAND_MARK}<span>agentsfleet</span></div>${granted ? GUFFY : ""}<div class="status ${status}">${icon}</div><h1>${title}</h1><p>${message}</p>${footer}</main></body></html>`;
  return new Response(html, {
    headers: {
      "Content-Type": "text/html; charset=utf-8",
      "Cache-Control": "no-store",
      "Referrer-Policy": "no-referrer",
      "X-Content-Type-Options": "nosniff",
      "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
      Connection: "close",
    },
  });
}
