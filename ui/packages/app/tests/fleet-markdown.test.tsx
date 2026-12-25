import React from "react";
import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { FleetMarkdown } from "@/components/domain/shared/chat/FleetMarkdown";

afterEach(cleanup);

describe("FleetMarkdown", () => {
  it("keeps unverified guest links and images inert", () => {
    const {container} = render(<FleetMarkdown>{"[Report](/workspace/report.pdf) ![Chart](/workspace/chart.png) ![](/workspace/unlabelled.png)"}</FleetMarkdown>);
    expect(container.textContent).toContain("Report");
    expect(container.textContent).toContain("Chart");
    expect(container.textContent).toContain("Image");
    expect(container.querySelector("a, img")).toBeNull();
  });

  // The bug the operator reported: a model wrote a bullet list and the chat
  // printed the asterisks, then folded every newline into one paragraph.
  it("renders a bullet list as a list, not as literal asterisks", () => {
    const { container } = render(
      <FleetMarkdown>{"To get going I need:\n\n- **A repo** name\n- The diff"}</FleetMarkdown>,
    );
    expect(container.querySelectorAll("li")).toHaveLength(2);
    expect(screen.getByText("A repo").tagName).toBe("STRONG");
    expect(container.textContent).not.toContain("**");
  });

  it("renders numbered lists, headings and inline code", () => {
    const { container } = render(
      <FleetMarkdown>{"### Steps\n\n1. run `make lint-all`\n2. push"}</FleetMarkdown>,
    );
    expect(container.querySelector("ol")).toBeTruthy();
    expect(screen.getByText("make lint-all").tagName).toBe("CODE");
    expect(screen.getByText("Steps")).toBeTruthy();
  });

  it("keeps the shared fixture semantic and scopes footnotes across replies", () => {
    const text = readFileSync("../../../rustd/guffbolt/tests/fixtures/markdown-torture-test.md", "utf8");
    const {container} = render(<><FleetMarkdown>{text}</FleetMarkdown><FleetMarkdown>{text}</FleetMarkdown></>);
    const replies = container.querySelectorAll(".fleet-markdown");
    for (const reply of replies) {
      const headings = reply.querySelectorAll("h1,h2,h3,h4,h5,h6");
      expect(Array.from(headings).slice(0, 8).map(el => el.tagName)).toEqual(["H1","H2","H3","H4","H5","H6","H1","H2"]);
      expect(reply.querySelector("blockquote blockquote")).toBeTruthy();
      expect(reply.querySelector("p br")).toBeTruthy();
      expect(reply.querySelector("p")?.textContent).toContain("A soft line follows");
      expect(reply.querySelector("ol")?.start).toBe(7);
      expect(reply.querySelector("ol ul ol")).toBeTruthy();
      const checks = Array.from(reply.querySelectorAll<HTMLInputElement>("input[type=checkbox]"));
      expect(checks.map(box => box.checked)).toEqual([true, false, true, false]);
      expect(checks.every(box => box.disabled)).toBe(true);
      expect(reply.querySelectorAll("tbody tr")[1]?.children[1]?.textContent).toBe("");
      expect(reply.querySelector("a[title]")?.getAttribute("title")).toBe("Read the docs");
      expect(reply.querySelector('a[href="https://example.org/guide"]')?.textContent).toBe("reference");
      expect(reply.querySelector('a[href="mailto:test@example.org"]')).toBeTruthy();
      expect(reply.querySelector('a[href="http://www.example.org"]')).toBeTruthy();
      expect(reply.querySelector('a[href="https://example.org"]')?.getAttribute("rel")).toContain("noreferrer");
      expect(reply.textContent).toContain("中文 العربية עברית தமிழ் é 👍🏽");
      expect(reply.textContent).toContain("*literally*, & and ©.");
      expect(reply.querySelector("p code:nth-of-type(2)")?.textContent).toBe("a \x60 b");
      expect(reply.querySelectorAll("pre code")[1]?.textContent).toContain("| a b |");
      expect(reply.querySelector("strong em")).toBeTruthy();
      expect(reply.querySelector("del")?.textContent).toBe("removed");
      expect(reply.querySelector("td:nth-child(2)")?.textContent).toBe("a|b");
      expect(reply.querySelector("script,img,a button,a[href='']")).toBeNull();
      expect(reply.querySelectorAll("sup a")).toHaveLength(2);
      for (const link of reply.querySelectorAll<HTMLAnchorElement>("sup a, .footnotes a")) {
        expect(link.target).toBe("");
        expect(reply.contains(document.getElementById(link.hash.slice(1)))).toBe(true);
      }
    }
  });

  it("keeps unsupported GitHub extensions readable without activating raw HTML or diagrams", () => {
    const text = readFileSync("../../../rustd/guffbolt/tests/fixtures/markdown-torture-test.md", "utf8");
    const {container} = render(<FleetMarkdown>{text}</FleetMarkdown>);
    for (const name of ["NOTE", "TIP", "IMPORTANT", "WARNING", "CAUTION"]) {
      expect(screen.getByText(new RegExp("\\[!" + name + "\\]")).closest("blockquote")).toBeTruthy();
    }
    for (const literal of [":rocket:", "@octocat #123 GH-123", "$E = mc^2$", "x^2 + y^2", "<details>", "<sub>2</sub>"]) {
      expect(container.textContent).toContain(literal);
    }
    expect(container.querySelector("details,script,iframe,object,embed,math")).toBeNull();
    expect([...container.querySelectorAll("svg")].every(svg => svg.closest("[data-code-header]"))).toBe(true);
    expect(screen.getByText(/graph LR/).closest("pre")).toBeTruthy();
    expect(screen.getByText(/coordinates/).closest("pre")).toBeTruthy();
    for (const name of ["Blocked", "Unsafe", "Guest"]) expect(screen.getByText(name).closest("a")).toBeNull();
  });

  it("requires a new choice when the remote image source changes during a reply", () => {
    const view = render(<FleetMarkdown>{"![plot](https://example.org/old)"}</FleetMarkdown>);
    fireEvent.click(screen.getByRole("button", {name: /Load image/}));
    const old = screen.getByRole("img");
    expect(old.getAttribute("referrerpolicy")).toBe("no-referrer");
    view.rerender(<FleetMarkdown>{"![plot](https://example.org/new)"}</FleetMarkdown>);
    expect(screen.queryByRole("img")).toBeNull();
    fireEvent.error(old);
    expect(screen.getByRole("button", {name: /Load image/})).toBeTruthy();
  });

  it("renders a blockquote and a horizontal rule", () => {
    const { container } = render(
      <FleetMarkdown>{"> quoted from the run\n\n---\n\nafter"}</FleetMarkdown>,
    );
    const quote = container.querySelector("blockquote");
    expect(quote?.textContent).toContain("quoted from the run");
    expect(container.querySelector("hr")).toBeTruthy();
  });

  it("renders emphasis as em, not as literal underscores", () => {
    render(<FleetMarkdown>{"this is _emphasised_ text"}</FleetMarkdown>);
    expect(screen.getByText("emphasised").tagName).toBe("EM");
  });

  it("renders a fenced block without also chipping the code inside it", () => {
    const { container } = render(
      <FleetMarkdown>{"```sh\nmake test-unit\n```"}</FleetMarkdown>,
    );
    const code = container.querySelector("pre code");
    expect(code).toBeTruthy();
    // Inside a fence the chip styling would double the background.
    expect(code?.className ?? "").toBe("");
  });

  it("shows a copy control and the default label on an empty fence", () => {
    const {container} = render(<FleetMarkdown>{"```\n```"}</FleetMarkdown>);
    expect(container.querySelector("[data-code-header]")?.textContent).toContain("Code");
    expect(screen.getByRole("button", {name: "Copy code"})).toBeTruthy();
    expect(container.querySelector("pre code")?.textContent?.trim()).toBe("");
  });

  // GFM, via remark-gfm: a model that writes a table gets a table.
  it("renders a GFM table inside its own scroll container", () => {
    const { container } = render(
      <FleetMarkdown>{"| a | b |\n| - | - |\n| 1 | 2 |"}</FleetMarkdown>,
    );
    expect(container.querySelector("table")).toBeTruthy();
    expect(container.querySelectorAll("th")).toHaveLength(2);
    const scroll = container.querySelector("table")?.parentElement;
    expect(scroll?.classList.contains("overflow-x-auto")).toBe(true);
    expect(scroll?.tabIndex).toBe(0);
    expect(scroll?.getAttribute("aria-label")).toBe("Table");
  });

  it("respects GFM column alignment, list starts, tasks and reference images", () => {
    const {container} = render(<FleetMarkdown>{"|Left|Right|\n|:--|--:|\n|a|2|\n\n9. Nine\n\n- [x] Done\n\n![note][local] ![plot](https://example.org/plot.png)\n\n[local]: /workspace/note.png"}</FleetMarkdown>);
    expect(container.querySelector<HTMLTableCellElement>("th:last-child")?.style.textAlign).toBe("right");
    expect(container.querySelector<HTMLTableCellElement>("td:first-child")?.style.textAlign).toBe("left");
    expect(container.querySelector("ol")?.start).toBe(9);
    expect(container.querySelector("input")?.checked).toBe(true);
    expect(container.querySelector("img")).toBeNull();
    fireEvent.click(screen.getByRole("button", {name: /Load image/}));
    expect(container.querySelector("img")?.loading).toBe("lazy");
    expect(container.querySelectorAll("img")).toHaveLength(1);
    expect(screen.getByText("note")).toBeTruthy();
    fireEvent.error(screen.getByRole("img"));
    expect(screen.getByText("plot")).toBeTruthy();
  });

  // The author is a model, so every link leaves the dashboard and cannot reach
  // back through window.opener.
  it("opens links away from the dashboard", () => {
    render(<FleetMarkdown>{"[docs](https://example.com)"}</FleetMarkdown>);
    const link = screen.getByRole("link", { name: "docs" });
    expect(link.getAttribute("target")).toBe("_blank");
    expect(link.getAttribute("rel")).toContain("noopener");
  });

  // GFM task lists keep `contains-task-list` / `task-list-item` so nested checklists
  // do not get a redundant bullet beside the checkbox.
  it("renders nested GFM task lists without list bullets and with styled checkboxes", () => {
    const { container } = render(
      <FleetMarkdown>{"1. Checklist\n   - [x] Done item\n   - [ ] Pending item"}</FleetMarkdown>,
    );
    const taskList = container.querySelector("ul.contains-task-list");
    expect(taskList).toBeTruthy();
    expect(taskList?.className).toContain("list-none");
    expect(taskList?.className).not.toContain("list-disc");
    expect(container.querySelectorAll("li.task-list-item")).toHaveLength(2);
    const boxes = container.querySelectorAll("input.fleet-markdown-checkbox");
    expect(boxes).toHaveLength(2);
    expect((boxes[0] as HTMLInputElement).checked).toBe(true);
    expect((boxes[1] as HTMLInputElement).checked).toBe(false);
    expect(boxes[0]?.getAttribute("node")).toBeNull();
    expect(boxes[1]?.getAttribute("node")).toBeNull();
  });

  // react-markdown never parses raw HTML, which is the posture worth having
  // when the author is a model.
  it("does not execute HTML a model writes", () => {
    const { container } = render(
      <FleetMarkdown>{'<img src=x onerror="alert(1)">hello'}</FleetMarkdown>,
    );
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).toContain("hello");
  });
});
