import { render } from "@testing-library/react";
import { expect, it } from "vitest";
import { ProviderMark } from "./ProviderMark";

it("distinguishes the platform and provider, supports app artwork and accepts unknown catalog ids", () => {
  const { container, getByText } = render(<>
    <ProviderMark provider="platform" />
    <ProviderMark provider="openai" />
    <ProviderMark provider="constructor" />
    <ProviderMark provider="jira"><i>Ticket</i></ProviderMark>
  </>);
  const paths = Array.from(container.querySelectorAll("path"), node => node.getAttribute("d"));
  expect(new Set(paths).size).toBe(3);
  expect(getByText("Ticket").closest('[aria-hidden="true"]')).toBeTruthy();
});

it("shows a distinct host glyph for every curated provider and a single Qwen family mark", () => {
  const providers = ["qwen", "blazeinfer", "openrouter", "fireworks", "meta", "groq", "mistral", "anthropic", "openai", "gemini", "custom"];
  const {container} = render(<>{providers.map(provider =>
    <ProviderMark key={provider} provider={provider} model="qwen/qwen4-35b-a3b" />)}</>);
  const paths = Array.from(container.querySelectorAll("span > svg:first-child path"), node => node.getAttribute("d"));
  expect(new Set(paths).size).toBe(providers.length);
  expect(container.querySelectorAll('[data-model-family="qwen"]')).toHaveLength(providers.length - 1);
});
