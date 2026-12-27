import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { SuggestionList } from "./Select";

describe("SuggestionList", () => {
  const options = [
    {key: "one", value: "alice", label: "@alice"},
    {key: "two", value: "bob", label: "@bob"},
  ];

  it("exposes the active option and keeps editor focus when a pointer chooses", () => {
    const choose = vi.fn();
    render(<><input aria-label="Message" /><SuggestionList id="suggestions" label="Workspace fleets"
      options={options} active={1} onChoose={choose} /></>);
    const input = screen.getByRole("textbox");
    input.focus();
    const list = screen.getByRole("listbox", {name: "Workspace fleets"});
    expect(list).toHaveValue("bob");
    expect(list).toHaveAttribute("tabindex", "-1");
    expect(screen.getByRole("option", {name: "@bob"})).toHaveAttribute("id", "suggestions-1");
    const option = screen.getByRole("option", {name: "@alice"});
    const down = new MouseEvent("mousedown", {bubbles: true, cancelable: true});
    fireEvent(option, down);
    expect(down.defaultPrevented).toBe(true);
    fireEvent.click(option);
    expect(choose).toHaveBeenCalledExactlyOnceWith("alice");
    expect(document.activeElement).toBe(input);
  });

  it("supports native change events without treating a click on the list as a choice", () => {
    const choose = vi.fn();
    render(<SuggestionList id="suggestions" label="Workspace fleets" options={options} active={0} onChoose={choose} />);
    const list = screen.getByRole("listbox");
    fireEvent.click(list);
    expect(choose).not.toHaveBeenCalled();
    fireEvent.change(list, {target: {value: "bob"}});
    expect(choose).toHaveBeenCalledExactlyOnceWith("bob");
  });

  it("hides an empty list and keeps a single suggestion at the touch target height", () => {
    const view = render(<SuggestionList id="suggestions" label="Workspace fleets" options={[]} active={-1} onChoose={vi.fn()} />);
    expect(screen.queryByRole("listbox")).toBeNull();
    view.rerender(<SuggestionList id="suggestions" label="Workspace fleets" options={options.slice(0, 1)} active={0} onChoose={vi.fn()} />);
    const list = screen.getByRole("listbox");
    expect(list).toHaveValue("alice");
    expect(list).toHaveClass("h-11");
    expect(list).toHaveAttribute("size", "2");
  });

  it("bounds a long list to six visible rows", () => {
    const rows = Array.from({length: 8}, (_, index) => ({key: String(index), value: String(index), label: `Fleet ${index}`}));
    render(<SuggestionList id="suggestions" label="Workspace fleets" options={rows} active={7} onChoose={vi.fn()} />);
    expect(screen.getByRole("listbox")).toHaveAttribute("size", "6");
    expect(screen.getAllByRole("option")).toHaveLength(8);
  });
});
