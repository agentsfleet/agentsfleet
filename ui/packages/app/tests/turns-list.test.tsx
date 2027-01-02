import { describe, expect, it } from "vitest";
import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { row, renderList } from "./helpers/turns-list-harness";

const FIRST = "0199a801-1000-7000-8000-000000000001";
const NEXT = "0199a801-1000-7000-8000-000000000002";
const TASK = "0199a801-1000-7000-8000-000000000003";
const asked = row({turn_id: FIRST, durable_task_id: TASK, status: "waiting", response_text: null});
const answered = row({
  turn_id: NEXT, durable_task_id: TASK, actor: `continuation:${FIRST}`,
  event_type: "continuation", resumes_turn_id: FIRST,
});

describe("Question history", () => {
  it("links answers to their exact waiting turn", async () => {
    // An answer may itself ask another question. Only the first has a reply.
    renderList({items: [asked, {...answered, status: "waiting"}], next_cursor: null});
    const first = screen.getByRole("button", {name: `Inspect turn ${FIRST}`});
    expect(first.closest("tr")?.textContent).toContain("Answered");
    const next = screen.getByRole("button", {name: `Inspect turn ${NEXT}`});
    expect(next.closest("tr")?.textContent).toContain("Reply requested");
    expect(screen.queryByText("waiting")).toBeNull();
    await userEvent.click(first);
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByText("Answered.")).toBeTruthy();
    expect(dialog.textContent).not.toMatch(/waiting/i);
    expect(asked.status).toBe("waiting");
  });

  it("keeps unproven requests neutral across pages, scopes and unrelated continuations", () => {
    const unrelated = [
      {workspace_id: "another"}, {fleet_id: "another"}, {durable_task_id: null},
      {event_type: "chat"}, {resumes_turn_id: NEXT}, {resumes_turn_id: null},
      {actor: "continuation:steer:somebody"}, {actor: `continuation:${NEXT}`},
    ].map((fields, i) => ({...answered, ...fields, turn_id: `other-${i}`}));
    const approval = row({status: "gate_blocked"});
    renderList({items: [...unrelated, asked, approval], next_cursor: "older"});
    expect(screen.getByText("Reply requested")).toBeTruthy();
    expect(screen.queryByText("Answered")).toBeNull();
    expect(screen.getByText("gate_blocked")).toBeTruthy();
  });

  it("preserves the original question when a reply has been recorded", async () => {
    const question = "Which file should I use?";
    renderList({items: [{...asked, response_text: question}, answered], next_cursor: null});
    await userEvent.click(screen.getByRole("button", {name: `Inspect turn ${FIRST}`}));
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByText(question)).toBeTruthy();
    expect(screen.getByRole("dialog", {description: /Answered/})).toBe(dialog);
  });
});
