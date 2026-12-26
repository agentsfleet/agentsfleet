import {afterEach, expect, it} from "vitest";
import {cleanup, fireEvent, render, screen, within} from "@testing-library/react";
import {SummaryItems, type SummaryPreviewKind} from "./SummaryPreview";

afterEach(cleanup);

function Names({count, kind = "repositories"}: {count: number; kind?: SummaryPreviewKind}) {
  const names = Array.from({length: count}, (_, i) => `agentsfleet/workspace-migration-${i + 1}`);
  return <SummaryItems kind={kind} items={names}>{shown =>
    <ul aria-label={kind}>{shown.map(name => <li key={name}>{name}</li>)}</ul>}
  </SummaryItems>;
}

// The preview should avoid mounting hidden rows, including when the fourth record arrives after first paint.
it.each([0, 1, 2, 3, 4, 10, 50, 250])("mounts only the visible rows for %i records", count => {
  const {container} = render(<Names count={count} />);
  const mounted = () => container.querySelectorAll("li").length;
  expect(mounted()).toBe(Math.min(3, count));
  if (count <= 3) {
    expect(screen.queryByRole("button")).toBeNull();
    return;
  }
  const more = screen.getByRole("button", {name: `View all ${count} repositories`});
  expect(more.getAttribute("aria-expanded")).toBe("false");
  expect(document.getElementById(more.getAttribute("aria-controls")!)?.contains(screen.getByRole("list"))).toBe(true);
  fireEvent.click(more);
  expect(mounted()).toBe(count);
  expect(screen.getByText(`agentsfleet/workspace-migration-${count}`)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", {name: "Show fewer repositories"}));
  expect(mounted()).toBe(3);
});

it("keeps independent list expansion through new data and removes stale controls when rows disappear", () => {
  const lists = (count: number) => <><Names count={count} /><Names kind="policy repositories" count={10} /></>;
  const view = render(lists(3));
  const rows = (name: string) => within(screen.getByRole("list", {name})).queryAllByRole("listitem");
  view.rerender(lists(4));
  fireEvent.click(screen.getByRole("button", {name: "View all 4 repositories"}));
  view.rerender(lists(10));
  expect(rows("repositories")).toHaveLength(10);
  expect(rows("policy repositories")).toHaveLength(3);
  view.rerender(lists(0));
  expect(rows("repositories")).toHaveLength(0);
  expect(screen.getAllByRole("button")).toHaveLength(1);
  expect(screen.getByRole("button", {name: "View all 10 policy repositories"})).toBeTruthy();
});
