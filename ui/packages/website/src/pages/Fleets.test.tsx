import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import Fleets from "./Fleets";

it("explains authorization, sending a job, retrieving replies, and reading saved memory", () => {
  render(<Fleets />);
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Connect another AI agent to your fleet");
  expect(screen.getByRole("region", { name: "Connect to your workspace" })).toHaveTextContent("Bearer <api_key>");
  const job = screen.getByRole("region", { name: "Send a job and read the reply" });
  expect(job).toHaveTextContent("POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages");
  expect(job).toHaveTextContent("GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages");
  expect(job).toHaveTextContent("turn_id");
  expect(job).toHaveTextContent("operation_id");
  expect(screen.getByRole("region", { name: "Read saved notes" })).toHaveTextContent("/{fleet_id}/memories");
  expect(screen.getByRole("link", { name: "OpenAPI specification" })).toHaveAttribute("href", "/openapi.json");
});
