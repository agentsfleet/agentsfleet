import { expect, test } from "bun:test";
import { readSnapshot, validateSnapshot } from "./manifest";

const profiles = await readSnapshot();
const notion = profiles.find(row => row.id === "notion-mcp");
if (!notion) throw new Error("Missing Notion fixture");

test("preserves both existing grants and validates all supported profiles", () => {
  expect(profiles.map(row => row.id)).toEqual(["apollo-mcp", "attio-mcp", "buffer-mcp", "clay-mcp",
    "hubspot-mcp", "notion-mcp", "sentry-mcp", "x-mcp"]);
  expect(notion.resource).toBe("https://mcp.notion.com/mcp");
  expect(profiles.find(row => row.id === "sentry-mcp")?.resource).toBe("https://mcp.sentry.dev/mcp");
  expect(profiles.filter(row => row.token).map(row => row.name)).toEqual(["Apollo", "Buffer", "X"]);
});

test("rejects unknown fields, collisions, missing approval and unsafe destinations", () => {
  expect(() => validateSnapshot([])).toThrow();
  expect(() => validateSnapshot([notion, notion])).toThrow();
  for (const change of [{name: "é".repeat(65)}, {resource: notion.resource + "?"},
    {resource: notion.resource + "#"}, {resource: notion.resource + "a".repeat(2048)}, {id: "github"}, {id: "app-fake-mcp"}, {client_secret: "never"},
    {client_auth: "unknown"}, {token_url: "https://other.example.com/token"},
    {authorize_url: "https://mcp.notion.com/auth?redirect_uri=other"}, {resource: "http://mcp.notion.com/mcp"},
    {resource: "https://user@mcp.notion.com/mcp"}, {scopes: ["injected scope"]}])
    expect(() => validateSnapshot([{...notion, ...change}])).toThrow();
  for (const host of ["127.0.0.1", "localhost", "internal.local", "[::1]", "169.254.169.254"])
    expect(() => validateSnapshot([{...notion, resource: "https://" + host}], {[notion.id]: ["https://" + host]})).toThrow();
});

test("a retired profile can share a resource with a new consent identity", () => {
  const next = { ...notion, id: "notion2-mcp", scopes: ["read"] };
  const origins = { [notion.id]: ["https://mcp.notion.com"], [next.id]: ["https://mcp.notion.com"] };
  expect(() => validateSnapshot([notion, next], origins)).toThrow("Duplicate");
  expect(validateSnapshot([{ ...notion, retired: true }, next], origins)).toHaveLength(2);
});
