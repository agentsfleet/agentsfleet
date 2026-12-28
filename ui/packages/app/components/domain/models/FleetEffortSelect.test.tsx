import { TooltipProvider } from "@agentsfleet/design-system";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { EFFORT_MODEL, MODEL } from "@/tests/helpers/fleet-fixtures";
import type { FleetModelChoice } from "./FleetModelContext";
import { FleetEffortSelect } from "./FleetEffortSelect";

const DEFAULT_REF = "workspace-default";
const PICKER_NAME = "Reasoning effort";
const RESET = "Use model default";

afterEach(cleanup);

function view(choice: FleetModelChoice) {
  return <TooltipProvider><FleetEffortSelect choice={choice} /></TooltipProvider>;
}

function picker() {
  return screen.getByRole("combobox", {name: PICKER_NAME});
}

async function choose(name: string) {
  fireEvent.click(picker());
  fireEvent.click(await screen.findByRole("option", {name}));
}

function fixture() {
  const select = vi.fn();
  const effort = {override: undefined, select};
  const choice: FleetModelChoice = {
    models: [EFFORT_MODEL], selected: EFFORT_MODEL.ref, label: EFFORT_MODEL.label, changing: false,
    error: null, select: vi.fn(), effort,
  };
  return {choice, select, effort};
}

it("can pin the inherited level and then clear the override", async () => {
  const {choice, select, effort} = fixture();
  const inherited = {...choice, selected: DEFAULT_REF, defaultOption: {ref: DEFAULT_REF, label: "Default model", modelRef: MODEL.ref}};
  const rendered = render(view(inherited));
  expect(picker().textContent).toBe("Max · Default");
  fireEvent.click(picker());
  expect((await screen.findByRole("option", {name: "Use model default · Max"})).getAttribute("data-state")).toBe("checked");
  fireEvent.click(screen.getByRole("option", {name: "Max"}));
  expect(select).toHaveBeenLastCalledWith("max");
  rendered.rerender(view({...inherited, effort: {...effort, override: "max"}}));
  await choose("Use model default · Max");
  expect(select).toHaveBeenLastCalledWith(undefined);
});

it("ignores an unavailable value reported by the form control", () => {
  const {choice, select} = fixture();
  const {container} = render(<form>{view(choice)}</form>);
  const input = container.querySelector("select");
  if (!input) throw new Error("Expected a native select for the form");
  fireEvent.change(input, {target: {value: "off"}});
  expect(select).not.toHaveBeenCalled();
});

it("offers reset for a saved level on a model with no profile", () => {
  const {choice, select, effort} = fixture();
  const unavailable: FleetModelChoice = {...choice, models: [], effort: {...effort, override: "max"}};
  const rendered = render(view({...unavailable, error: "Catalogue failed"}));
  expect(screen.queryByRole("status")).toBeNull();
  rendered.rerender(view({...unavailable, changing: true}));
  expect(screen.queryByRole("status")).toBeNull();
  expect(screen.getByRole("button", {name: RESET})).toHaveProperty("disabled", true);
  rendered.rerender(view(unavailable));
  expect(screen.queryByRole("combobox", {name: PICKER_NAME})).toBeNull();
  fireEvent.click(screen.getByRole("button", {name: RESET}));
  expect(select).toHaveBeenCalledWith(undefined);
});

it("shows the applied default for a stale preference and only lists available levels", async () => {
  const {choice, select, effort} = fixture();
  const stale: FleetModelChoice = {...choice, effort: {...effort, override: "medium"}};
  const rendered = render(view(stale));
  expect(picker().textContent).toBe("Max · Default");
  expect(screen.queryByRole("status")).toBeNull();
  fireEvent.click(picker());
  expect((await screen.findByRole("option", {name: "Max"})).getAttribute("data-state")).toBe("checked");
  expect(screen.queryByRole("option", {name: "Medium"})).toBeNull();
  fireEvent.click(screen.getByRole("option", {name: "Low"}));
  expect(select).toHaveBeenCalledWith("low");
  rendered.rerender(view({...choice, changing: true, effort: {...effort, override: "low"}}));
  expect(picker().textContent).toBe("Low");
  expect(picker()).toHaveProperty("disabled", true);
});

it("can clear an unsupported preference without picking another explicit level first", async () => {
  const {choice, select, effort} = fixture();
  render(view({...choice, effort: {...effort, override: "medium"}}));
  await choose("Use model default · Max");
  expect(select).toHaveBeenCalledWith(undefined);
});
