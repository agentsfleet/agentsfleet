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
  rendered.rerender(view({...inherited, effort: {...effort, override: "max", modelRef: EFFORT_MODEL.ref}}));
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
  expect(screen.getByRole("status").textContent).toBe("Max is no longer available for this model.");
  expect(screen.getByRole("button", {name: RESET})).toHaveProperty("disabled", true);
  rendered.rerender(view(unavailable));
  expect(screen.queryByRole("combobox", {name: PICKER_NAME})).toBeNull();
  fireEvent.click(screen.getByRole("button", {name: RESET}));
  expect(select).toHaveBeenCalledWith(undefined);
});

it("uses the current route's options when a saved level belongs to another model", async () => {
  const {choice, select, effort} = fixture();
  const differentModel = {...effort, override: "high", modelRef: "previous-model"} as const;
  render(view({...choice, effort: differentModel}));
  expect(picker().textContent).toBe("Unavailable");
  expect(screen.getByRole("status").textContent).toBe("High is no longer available for this model.");
  await choose("Low");
  expect(select).toHaveBeenCalledWith("low");
});

it("marks an unsupported default and offers the supported levels", async () => {
  const {choice, select, effort} = fixture();
  const limited: FleetModelChoice = {...choice, models: [{...EFFORT_MODEL, reasoning: {...EFFORT_MODEL.reasoning, levels: ["low"]}}]};
  const rendered = render(view(limited));
  expect(picker().textContent).toBe("Unavailable");
  expect(screen.getByRole("status").textContent).toBe("The model default is unavailable. Choose an effort.");
  await choose("Low");
  expect(select).toHaveBeenCalledWith("low");
  rendered.rerender(view({...limited, changing: true, effort: {...effort, override: "low"}}));
  expect(picker().textContent).toBe("Low");
  expect(picker()).toHaveProperty("disabled", true);
  expect(screen.queryByRole("status")).toBeNull();
  rendered.rerender(view({...limited, effort: {...effort, override: "max"}}));
  expect(screen.getByRole("status").textContent).toBe("Max is no longer available for this model.");
  await choose("Clear saved effort");
  expect(select).toHaveBeenLastCalledWith(undefined);
});
