import type { Locator, Page } from "@playwright/test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";

/** Collapses runs of whitespace the same way Playwright `toContainText` normalizes text. */
export function normalizeVisibleText(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

/** Match the app's Markdown dialect before comparing displayed and durable text. */
export async function visibleReply(page: Page, text: string): Promise<string> {
  const html = renderToStaticMarkup(createElement(ReactMarkdown, {remarkPlugins: [remarkGfm]}, text));
  const rendered = await page.evaluate(
    markup => new DOMParser().parseFromString(markup, "text/html").body.textContent ?? "",
    html,
  );
  return normalizeVisibleText(rendered);
}

/** Minimal evaluation surface shared by Playwright `Locator` and Vitest DOM fixtures. */
export interface EvaluableNode {
  evaluate<R>(pageFunction: (node: Node) => R): Promise<R>;
}

/**
 * Extracts rendered assistant reply text excluding UI-only Markdown code-block
 * chrome (`CodeHeader` language/"Code" badge and copy button) so fenced code
 * replies compare cleanly against durable Markdown.
 */
export async function renderedReplyText(reply: EvaluableNode): Promise<string> {
  const raw = await reply.evaluate(node => {
    const clone = node.cloneNode(true);
    if (!(clone instanceof Element)) return node.textContent ?? "";
    for (const chrome of clone.querySelectorAll('[data-code-header="true"]')) {
      chrome.remove();
    }
    return clone.textContent ?? "";
  });
  return normalizeVisibleText(raw);
}

/** Long settled replies fold behind "Show more" (MessageExpansion); a reader expands them before reading. */
export async function expandIfFolded(message: Locator): Promise<void> {
  const more = message.getByRole("button", {name: "Show more"});
  if (await more.count()) await more.first().click();
}
