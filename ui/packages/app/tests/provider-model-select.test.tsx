import { SOURCE_URL, VERIFIED_AT } from "@/tests/helpers/catalogue-fixtures";
import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { LibraryModel } from "@/lib/api/model-library-types";
import {
  CATALOGUE_STATUS,
  type CatalogueStatus,
} from "@/app/(dashboard)/w/[workspaceId]/settings/models/components/catalogue-status";

// Catalogue-backed model picker. With a catalogue it constrains to a <Select>
// (provider-scoped or provider-agnostic); when empty it degrades to a free-text
// <Input>; while the catalogue is IN FLIGHT it holds a disabled select rather
// than letting the empty array pick the input shape. The catalogue comes from
// useModelCatalogue, mocked here so every branch is deterministic.

const { catalogueState } = vi.hoisted(() => ({
  catalogueState: { models: [] as LibraryModel[], status: "ready" as CatalogueStatus, preload: vi.fn(), preloadAdvanced: vi.fn(),
    nextCursor: null as string | null, advancedNextCursor: null as string | null,
    error: null as string | null, retry: vi.fn(), loadMore: vi.fn() },
}));

vi.mock("@/app/(dashboard)/w/[workspaceId]/settings/models/components/ModelCatalogueProvider", () => ({
  useModelCatalogue: () => catalogueState,
  // These suites exercise form shape, not prefetch policy — that has its own
  // suite in model-catalogue-provider.test.tsx. Hover speculation is off so a
  // stray pointer event cannot perturb the call counts asserted below.
  maySpeculateOnHover: () => false,
}));
vi.mock("@agentsfleet/design-system", async () => {
  const actual = await vi.importActual<typeof import("@agentsfleet/design-system")>("@agentsfleet/design-system");
  return {
    ...actual,
    // Native-select stub so Radix Select options and onValueChange are directly
    // observable in happy-dom without portal/pointer mechanics.
    Select: ({
      children,
      value,
      onValueChange,
      disabled,
    }: React.PropsWithChildren<{ value?: string; onValueChange?: (v: string) => void; disabled?: boolean }>) =>
      React.createElement(
        "div",
        { "data-select": "1", "data-value": value },
        React.createElement(
          "select",
          {
            "data-select-native": "1",
            value,
            disabled,
            onChange: (e: React.ChangeEvent<HTMLSelectElement>) => onValueChange?.(e.target.value),
          },
          children,
        ),
      ),
    SelectTrigger: ({ children, id, ...rest }: React.PropsWithChildren<{ id?: string }> & Record<string, unknown>) =>
      React.createElement("span", { "data-select-trigger": "1", id, ...rest }, children),
    SelectValue: ({ placeholder, children, className }: React.PropsWithChildren<{ placeholder?: string; className?: string }>) =>
      children
        ? React.createElement("span", { "data-select-value": "1", className }, children)
        : React.createElement("span", { "data-select-placeholder": "1" }, placeholder),
    SelectContent: ({ children }: React.PropsWithChildren) =>
      React.createElement("span", { "data-select-content": "1" }, children),
    SelectItem: ({ children, value }: React.PropsWithChildren<{ value: string }>) =>
      React.createElement("option", { value }, children),
  };
});

import ProviderModelSelect from "@/app/(dashboard)/w/[workspaceId]/settings/models/components/ProviderModelSelect";

const cap = (id: string, provider: string, displayName = id): LibraryModel => ({
  id,
  provider,
  display_name: displayName,
  advanced: false,
  context_cap_tokens: 1,
  input_nanos_per_mtok: "1",
  cached_input_nanos_per_mtok: "1",
  output_nanos_per_mtok: "1",
  context_source_url: SOURCE_URL, context_verified_at: VERIFIED_AT, prices: [],
});

beforeEach(() => {
  vi.clearAllMocks();
  catalogueState.models = [];
  catalogueState.status = CATALOGUE_STATUS.ready;
  catalogueState.error = null;
  catalogueState.nextCursor = null;
  catalogueState.advancedNextCursor = null;
});
afterEach(() => cleanup());

describe("ProviderModelSelect", () => {
  it("opens model evidence in a separate card when the compact form requests it", () => {
    catalogueState.models = [cap("release-model", "openai")];
    render(<ProviderModelSelect id="compact-model" provider="openai" model="release-model" onModelChange={() => {}} details="popover" />);
    const trigger = screen.getByRole("button", {name: "Model details"});
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText("Context cap (tokens)")).toBeNull();
    fireEvent.click(trigger);
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("Context cap (tokens)")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", {name: "Close model details"}));
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
  });
  it.each(["gpt-6.1-sol", "gpt-5.6-terra"])("offers all model choices while retaining %s without a visibility switch", (model) => {
    const terra = { ...cap("gpt-5.6-terra", "openai", "GPT-5.6 Terra"), advanced: true };
    catalogueState.models = [cap("gpt-6.1-sol", "openai"), terra];
    const onModelChange = vi.fn();
    render(<ProviderModelSelect id="advanced-model" provider="openai" model={model} onModelChange={onModelChange} />);
    expect(screen.queryByRole("switch", { name: "Show advanced models" })).toBeNull();
    expect(screen.getByRole("option", { name: /Terra/ })).toBeTruthy();
    expect(document.querySelector("[data-select]")?.getAttribute("data-value")).toBe(model);
    expect(onModelChange).not.toHaveBeenCalled();
  });

  it("retries the failed query without clearing the selection", () => {
    catalogueState.status = CATALOGUE_STATUS.error;
    catalogueState.error = "Catalogue validation failed: invalid price";
    const change = vi.fn();
    render(<ProviderModelSelect id="load-error" model="retained-id" onModelChange={change} />);
    expect(screen.getByRole("alert").textContent).toContain(catalogueState.error);
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(catalogueState.retry).toHaveBeenCalledOnce();
    expect(screen.getByRole("textbox")).toHaveProperty("value", "retained-id");
    expect(change).not.toHaveBeenCalled();
  });

  it("keeps an uncatalogued selection when another page has not loaded it yet", () => {
    catalogueState.models = [cap("first", "openai")];
    const change = vi.fn();
    render(<ProviderModelSelect id="later-selection" provider="openai" model="later" onModelChange={change} />);
    expect(screen.getByRole("option", { name: "later" })).toBeTruthy();
    expect(document.querySelector("[data-select-value]")?.textContent).toBe("later");
    expect(change).not.toHaveBeenCalled();
  });

  it("retains a selected ID through an empty in-flight catalogue", () => {
    catalogueState.status = CATALOGUE_STATUS.loading;
    const change = vi.fn();
    render(<ProviderModelSelect id="loading-selection" model="current-id" onModelChange={change} />);
    expect(document.querySelector("[data-select-value]")?.textContent).toBe("current-id");
    expect(change).not.toHaveBeenCalled();
  });

  it("keeps both catalogue pages reachable without a visibility switch", () => {
    catalogueState.nextCursor = "normal-page";
    const view = render(<ProviderModelSelect id="pages" model="" onModelChange={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Load more models" }));
    expect(catalogueState.loadMore).toHaveBeenLastCalledWith(true);
    catalogueState.nextCursor = null;
    catalogueState.advancedNextCursor = "advanced-page";
    view.rerender(<ProviderModelSelect id="pages" model="" onModelChange={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Load more models" }));
    expect(catalogueState.loadMore).toHaveBeenLastCalledWith(true);
    catalogueState.advancedNextCursor = null;
    view.rerender(<ProviderModelSelect id="pages" model="" onModelChange={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Load more models" })).toBeNull();
  });

  it("holds a stable, disabled select while the catalogue is in flight", () => {
    // The catalogue loads on dialog-open intent, so a cold open renders this
    // state for the round-trip. It must NOT be the free-text input: swapping
    // control identity when the catalogue lands drops focus and visually
    // orphans anything already typed.
    catalogueState.status = CATALOGUE_STATUS.loading;
    render(React.createElement(ProviderModelSelect, { id: "m", model: "", onModelChange: vi.fn() }));
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.getByText("Loading models…")).toBeTruthy();
  });

  it("degrades to a free-text input when the catalogue is empty, firing onModelChange", () => {
    const onModelChange = vi.fn();
    render(
      React.createElement(ProviderModelSelect, { id: "m", model: "", onModelChange }),
    );
    const input = screen.getByLabelText("Model") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "claude-x" } });
    expect(onModelChange).toHaveBeenCalledWith("claude-x");
  });

  it("renders a provider-scoped select when the catalogue has matching models", () => {
    catalogueState.models = [cap("a1", "anthropic"), cap("o1", "openai")];
    render(
      React.createElement(ProviderModelSelect, {
        id: "m",
        provider: "anthropic",
        model: "a1",
        onModelChange: vi.fn(),
        label: "Pick model",
      }),
    );
    // Provider-scoped → only the anthropic model is an option.
    expect(screen.getByRole("option", { name: "a1" })).toBeTruthy();
    expect(screen.queryByRole("option", { name: "o1" })).toBeNull();
    // Custom label is applied.
    expect(screen.getByLabelText("Pick model")).toBeTruthy();
  });

  it("retains the selected name and exact identifier, including the inspection title and option details", () => {
    catalogueState.models = [cap("claude-sonnet-5", "anthropic", "Sonnet 5"), cap("openai/gpt-5-mini", "openai", "GPT-5 Mini")];
    render(React.createElement(ProviderModelSelect, { id: "m", model: "claude-sonnet-5", onModelChange: vi.fn() }));

    const value = document.querySelector("[data-select-value]");
    expect(value?.textContent).toBe("Sonnet 5 claude-sonnet-5");
    expect(screen.getByTitle("claude-sonnet-5").textContent).toBe("Sonnet 5 claude-sonnet-5");
    const option = screen.getByRole("option", { name: "GPT-5 Mini openai/gpt-5-mini" });
    expect(option.querySelector(".flex-col")?.lastElementChild?.textContent).toBe("openai/gpt-5-mini");
  });

  it("renders a provider-agnostic option list when no provider is given", () => {
    catalogueState.models = [cap("a1", "anthropic"), cap("o1", "openai")];
    render(
      React.createElement(ProviderModelSelect, { id: "m", model: "", onModelChange: vi.fn() }),
    );
    expect(screen.getByText("a1")).toBeTruthy();
    expect(screen.getByText("o1")).toBeTruthy();
  });

  it("does not invent model suggestions when the catalogue has no rows for the provider", () => {
    catalogueState.models = [];
    render(
      React.createElement(ProviderModelSelect, {
        id: "m",
        provider: "anthropic",
        model: "",
        onModelChange: vi.fn(),
      }),
    );
    expect(screen.queryByText("claude-sonnet-5-5")).toBeNull();
    expect(screen.getByRole("textbox")).toBeTruthy();
  });

  it("allows an exact custom identifier for a provider absent from the catalogue", () => {
    catalogueState.models = [];
    const onModelChange = vi.fn();
    render(
      React.createElement(ProviderModelSelect, {
        id: "m",
        provider: "some-uncatalogued-provider",
        model: "",
        onModelChange,
      }),
    );
    const input = screen.getByLabelText("Model") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "custom-model" } });
    expect(onModelChange).toHaveBeenCalledWith("custom-model");
  });
});
