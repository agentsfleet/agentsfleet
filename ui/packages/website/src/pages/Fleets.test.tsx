import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import Fleets from "./Fleets";
import { GuideFooter } from "../components/SiteFooter";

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

it("offers the same agent guides, creator and community in the static guide footer", () => {
  render(<GuideFooter />);
  expect(screen.getByRole("link", { name: "llms.txt" })).toHaveAttribute("href", "/llms.txt");
  expect(screen.getByRole("link", { name: "llms-full.txt" })).toHaveAttribute("type", "text/plain");
  expect(screen.getByRole("link", { name: "Created by @indykish" })).toHaveAttribute("href", "https://github.com/indykish");
  expect(screen.getByRole("link", { name: "Source on GitHub" })).toHaveAttribute("href", "https://github.com/agentsfleet/agentsfleet");
  expect(screen.getByRole("link", { name: "Join agentsfleet on Discord" })).toHaveAttribute("href", "https://discord.gg/H9hH2nqQjh");
});
