import { describe, expect, it } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { CodeHeader } from "@/components/assistant-ui/CodeHeader";
import {
  type EvaluableNode,
  normalizePinnedQuoteVariance,
  normalizeVisibleText,
  renderedReplyText,
} from "./e2e/acceptance/fixtures/soak-visible";

function stubLocator(node: Node): EvaluableNode {
  return {
    evaluate: <R>(fn: (el: Node) => R) => Promise.resolve(fn(node)),
  };
}

describe("soak-visible helpers", () => {
  it("marks CodeHeader chrome so soak assertions can strip it before comparing Markdown text", () => {
    const markup = renderToStaticMarkup(createElement(CodeHeader, {
      language: "",
      code: "curl -o /dev/null https://example.com",
    }));
    expect(markup).toContain('data-code-header="true"');
    expect(markup).toContain("Code");
  });

  it("normalizes whitespace consistently for durable reply comparison", () => {
    expect(normalizeVisibleText("  curl   -o /dev/null\n  https://example.com  "))
      .toBe("curl -o /dev/null https://example.com");
  });

  it("strips CodeHeader chrome without mutating live DOM when reading renderedReplyText", async () => {
    const host = document.createElement("div");
    host.innerHTML =
      renderToStaticMarkup(createElement(CodeHeader, {
        language: "",
        code: "curl -o /dev/null https://example.com",
      })) + "<pre><code>curl -o /dev/null https://example.com</code></pre>";

    const text = await renderedReplyText(stubLocator(host));
    expect(text).toBe("curl -o /dev/null https://example.com");
    expect(host.querySelectorAll('[data-code-header="true"]')).toHaveLength(1);
  });

  it("falls back to raw textContent when renderedReplyText receives a non-Element node", async () => {
    const node = document.createTextNode("  plain   reply \n ");
    const text = await renderedReplyText(stubLocator(node));
    expect(text).toBe("plain reply");
  });

  it("returns empty string for whitespace-only elements and strips multiple CodeHeaders with non-ASCII text", async () => {
    const emptyHost = document.createElement("div");
    emptyHost.textContent = "   \n\t  ";
    expect(await renderedReplyText(stubLocator(emptyHost))).toBe("");

    const multiHost = document.createElement("div");
    const firstHeader = renderToStaticMarkup(createElement(CodeHeader, {
      language: "bash",
      code: "echo café",
    }));
    const secondHeader = renderToStaticMarkup(createElement(CodeHeader, {
      language: "",
      code: "printf naïve",
    }));
    multiHost.innerHTML =
      `${firstHeader}<pre><code>echo café\n</code></pre>${secondHeader}<pre><code>printf naïve</code></pre>`;

    const text = await renderedReplyText(stubLocator(multiHost));
    expect(text).toBe("echo café printf naïve");
    expect(multiHost.querySelectorAll('[data-code-header="true"]')).toHaveLength(2);
  });

  it("normalizes curly double quotes without relaxing non-ASCII characters in pinned rules", () => {
    const rule = "Keep names such as Zoë, Søren, François and Łukasz spelled exactly, and write units as “ms”, “µs” and “°C”.";
    const asciiQuotes = 'Keep names such as Zoë, Søren, François and Łukasz spelled exactly, and write units as "ms", "µs" and "°C".';
    const corruptedDiacritic = 'Keep names such as Zoe, Soren, Francois and Lukasz spelled exactly, and write units as "ms", "µs" and "°C".';
    expect(normalizePinnedQuoteVariance(asciiQuotes)).toBe(normalizePinnedQuoteVariance(rule));
    expect(normalizePinnedQuoteVariance(corruptedDiacritic)).not.toBe(normalizePinnedQuoteVariance(rule));
  });
});
