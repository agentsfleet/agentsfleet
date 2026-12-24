import { render } from "@testing-library/react";
import { expect, it } from "vitest";
import { ServiceMark } from "./ServiceMark";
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

it("uses stable service IDs for native and hosted artwork, with a plug for new services", () => {
  const services = ["grafana-mcp", "Elasticsearch", "datadog", "sentry-mcp", "notion-mcp", "jira", "constructor"];
  const {container} = render(<>{services.map(service => <ServiceMark key={service} service={service} />)}</>);
  const icons = Array.from(container.querySelectorAll("svg"), svg => svg.innerHTML);
  expect(new Set(icons).size).toBe(services.length);
  expect(container.querySelector('[data-provider="grafana"]')).toBeTruthy();
  expect(container.querySelector('[data-provider="elastic"]')).toBeTruthy();
});

it("distinguishes hosted families without repeating the provider on a first-party model", () => {
  const {container} = render(<>
    <ProviderMark provider="openrouter" model="meta/muse-ember" />
    <ProviderMark provider="groq" model="openai/gpt-oss-120b" />
    <ProviderMark provider="fireworks" model="accounts/fireworks/models/kimi-k3p1-pro" />
    <ProviderMark provider="gemini" model="gemini-4-carbon" />
  </>);
  expect(Array.from(container.querySelectorAll("[data-model-family]"), mark => mark.getAttribute("data-model-family")))
    .toEqual(["meta", "openai", "kimi"]);
});

it("marks a service that needs sign-in or has failed, and leaves a working one plain", () => {
  const {container} = render(<>
    <ServiceMark service="notion" />
    <ServiceMark service="notion" state="sign-in" />
    <ServiceMark service="notion" state="failed" />
  </>);
  const states = Array.from(container.querySelectorAll(".service-mark"), mark =>
    ["sign-in", "failed"].filter(state => mark.classList.contains(state)));
  expect(states).toEqual([[], ["sign-in"], ["failed"]]);
});
