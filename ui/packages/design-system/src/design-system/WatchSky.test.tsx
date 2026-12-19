import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { OrbitMark } from "./OrbitMark";
import { WatchSky } from "./WatchSky";

it("replays Guffy without remounting the new fleet form", () => {
  render(<><WatchSky variant="fleet" /><textarea defaultValue="Ship the update" /></>);
  const portrait = screen.getByRole("img", { name: /Guffy/ });
  const draft = screen.getByRole("textbox");
  const replay = screen.getByRole("button", { name: "Replay Guffy’s flight" });
  replay.focus();
  fireEvent.click(replay);
  expect(document.activeElement).toBe(replay);
  expect(screen.getByRole("img")).not.toBe(portrait);
  expect(screen.getByRole("textbox")).toBe(draft);
});

it("keeps the account greeting free of replay controls", () => {
  render(<WatchSky variant="account" />);
  expect(screen.getByRole("img")).toBeTruthy();
  expect(screen.queryByRole("button")).toBeNull();
});

it("keeps the summary skyline compact with no replay control", () => {
  render(<WatchSky variant="summary" />);
  expect(screen.getByText("Summary")).toBeTruthy();
  expect(screen.queryByRole("button")).toBeNull();
});

it("keeps each sky’s definitions local and the Orbit decoration out of the accessible name", () => {
  const {container} = render(<><WatchSky variant="fleet" /><WatchSky variant="summary" /><button><OrbitMark size={20} />Play Orbit</button></>);
  const ids = Array.from(container.querySelectorAll("defs [id]"), node => node.id);
  expect(new Set(ids).size).toBe(12);
  expect(screen.getByRole("button", {name: "Play Orbit"}).querySelector("svg")).toHaveAttribute("aria-hidden", "true");
});
