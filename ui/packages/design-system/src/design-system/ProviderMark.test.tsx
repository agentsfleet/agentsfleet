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
