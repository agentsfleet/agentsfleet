import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import Home from "../pages/Home";
import Fleets from "../pages/Fleets";
import { buildLlmsText } from "./llms-text";

const root = "https://www.agentsfleet.net/";
function parsePage(markup: string) {
  return new DOMParser().parseFromString(markup, "text/html");
}

describe("machine-readable website content", () => {
  it("uses the same audience, memory policy, destinations and account controls as the homepage", () => {
    const waitlistUrl = "https://preview.example.org/waitlist";
    const page = parsePage(renderToStaticMarkup(createElement(Home, { waitlistUrl })));
    const text = buildLlmsText(page, root);
    for (const node of page.querySelectorAll("h1, h2, h3, main p, dt, dd, summary")) {
      if (!node.closest('[aria-hidden="true"]')) expect(text).toContain(node.textContent.trim());
    }
    expect(text.split("## Release 0.115")[0]).toContain(`[Try agentsfleet](${waitlistUrl})`);
    expect(text.split(waitlistUrl)).toHaveLength(2);
    expect(text).toContain("[Agent connection guide](https://www.agentsfleet.net/agents)");
    expect(text).toContain("## Release 0.115\n\nExample");
    expect(text).toContain("## Frequently asked questions\n\n### What is a fleet?");
    expect(text).toContain("Restrict — Approved hosts only.");
    expect(text).toContain("Allow all — Allows public HTTPS");
    expect(text).not.toContain("5 min later");
    const jobs = Array.from(page.querySelectorAll(".job-panel"));
    expect(jobs).toHaveLength(5);
    for (const job of jobs) {
      const title = job.querySelector("h3")!.textContent;
      const section = text.split(`### ${title}\n\n`)[1].split(/^#{1,3} /m)[0];
      const apps = Array.from(job.querySelectorAll(".work-apps span"), app => app.textContent).join(" / ");
      expect(section).toContain("Starts with\n\n" + apps);
      expect(section).toContain(job.querySelector(".job-core p")?.textContent);
      expect(section).toContain("What you get\n\n" + job.querySelector(".job-result p")?.textContent);
      expect(section).toContain(job.querySelector("figcaption")?.textContent);
      expect(section).toContain(job.querySelector(".fleet-screen img")?.getAttribute("alt"));
      for (const candidate of jobs) {
        const input = candidate.querySelector(".job-start p")!.textContent;
        expect(section.includes(input)).toBe(candidate === job);
      }
    }
    expect(text).not.toMatch(/terminal|example conversations|MCP/i);
  });

  it("uses accessible names for icon links and skips nameless links", () => {
    const page = parsePage('<a aria-label="Project repository" href="/source"></a><a href="/unnamed"></a><a>Section</a>');
    const text = buildLlmsText(page, root);
    expect(text).toContain("[Project repository](https://www.agentsfleet.net/source)");
    expect(text).not.toContain("/unnamed");
    expect(text).not.toContain("Try agentsfleet");
  });

  it("includes all documented operations and makes API links absolute", () => {
    const page = parsePage("<main>" + renderToStaticMarkup(createElement(Fleets)) + "</main>");
    const text = buildLlmsText(page, root);
    const operations = page.querySelectorAll("li code");
    expect(operations).toHaveLength(5);
    for (const node of operations) expect(text).toContain(node.textContent);
    expect(text).toContain("[Try agentsfleet](https://accounts.agentsfleet.net/waitlist)");
    expect(text).toContain("Bearer <api_key>");
    expect(text).toContain("operation_id");
    expect(text).toContain("[OpenAPI specification](https://www.agentsfleet.net/openapi.json)");
  });
});
