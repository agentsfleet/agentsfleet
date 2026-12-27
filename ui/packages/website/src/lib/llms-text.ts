import { SIGNUP_LABEL } from "./marketing-copy";
/** Read copy and destinations from the rendered pages so crawlers see the same claims as visitors. */
export function buildLlmsText(page: Document, baseUrl: string): string {
  const lines: string[] = [];
  const signup = page.querySelector('a[data-source="hero_signup"]');
  const signupHref = signup?.getAttribute("href");
  const blocks = page.querySelectorAll(
    'a[data-source="hero_signup"], main h1, main h2, main h3:not(.job-panel h3), .job-panel, main p, main dt, main dd, main summary, main figcaption, ' +
    ".exchange-trips li, .operations li, #terminal .command code, .edge-label, .work-apps, .fleet-screen img",
  );
  // The visual layout starts each job with its input. Markdown starts each section with its heading.
  const content = Array.from(blocks).flatMap((block) =>
    block.matches(".job-panel") ? Array.from(block.querySelectorAll("h3")) : [block],
  );
  for (const element of content) {
    if (element.closest('[aria-hidden="true"]')) continue;
    if (element === signup && signupHref) {
      lines.push(`[${SIGNUP_LABEL}](${new URL(signupHref, baseUrl).href})`, "");
      continue;
    }
    const prefix = HEADING_PREFIX[element.tagName] ?? "";
    const label = element.matches(".work-apps")
      ? Array.from(element.querySelectorAll("span"), (app) => app.textContent).join(" / ")
      : element.getAttribute("alt") ?? element.textContent;
    const mode = page.querySelector<HTMLInputElement>('input[aria-describedby="' + element.id + '"]')?.labels?.[0];
    const caption = mode ? mode.textContent + " — " : "";
    lines.push(prefix + caption + label.trim().replace(/\s+/g, " "), "");
  }

  const destinations = new Map<string, string>();
  for (const link of page.querySelectorAll<HTMLAnchorElement>("a")) {
    const href = link.getAttribute("href");
    if (!href || href.startsWith("#") || href === signupHref) continue;
    const url = new URL(href, baseUrl).href;
    const label = link.textContent.trim() || link.getAttribute("aria-label");
    if (label) destinations.set(url, label);
  }
  lines.push("## Resources", "");
  for (const [url, label] of destinations) lines.push(`- [${label}](${url})`);
  return lines.join("\n") + "\n";
}

const HEADING_PREFIX: Record<string, string> = {
  H1: "# ", H2: "## ", H3: "### ", DT: "### ", SUMMARY: "### ", LI: "- ",
};
