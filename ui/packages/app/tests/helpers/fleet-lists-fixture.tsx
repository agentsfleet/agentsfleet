import type { ReactNode } from "react";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, vi } from "vitest";
import { TooltipProvider } from "@agentsfleet/design-system";
import { FleetDetailSchema, type FleetAccessEntry } from "@/lib/api/fleet-detail";
import type { Schedule } from "@/lib/api/schedule-types";
import type { FleetDetail } from "@/lib/types";
import { FleetListSections } from "@/components/domain/fleet/FleetListSections";
import { FleetWorkspace } from "@/components/domain/fleet/FleetWorkspace";
import { FleetNetworkSection } from "@/components/domain/network/FleetNetworkSection";
import { FleetModelSelect } from "@/components/domain/models/FleetModelSelect";
import { FLEET_DETAIL, FLEET_ID, MODEL, REPOSITORY_ID, RESTRICTION_ID, SCHEDULE, TRIGGER_ID, WORKSPACE, pageOf, response } from "./fleet-fixtures";

const identity = vi.hoisted(() => ({userId: "person" as string | null, isLoaded: true}));
const router = vi.hoisted(() => ({refresh: vi.fn()}));
export {identity, router};
vi.mock("next/navigation", () => ({useRouter: () => router}));
vi.mock("@/lib/auth/client", () => ({useCurrentUser: () => identity}));

export const BASE = `/live/v1/workspaces/${WORKSPACE}/fleets/${FLEET_ID}`;
export const PINNED_PATH = `${BASE}/memories?category=core`;
export const WEBHOOK = {id: TRIGGER_ID, kind: "webhook", source: "sentry", url: "https://api.example.test/v1/webhooks/fleet/sentry", created_at: "2026-11-24T10:00:00Z"};
export const GITHUB_ACCESS: FleetAccessEntry = {
  restriction_id: null, namespace: "vault", resource_type: "app", name: "github", label: "GitHub",
  host: null, status: "allowed", pending_gate_id: null, restricted_at: null,
};
export const SENTRY_ACCESS: FleetAccessEntry = {
  restriction_id: null, namespace: "vault", resource_type: "secret", name: "sentry", label: "sentry",
  host: "sentry.io", status: "allowed", pending_gate_id: null, restricted_at: null,
};
export const RESTRICTED_GRAFANA: FleetAccessEntry = {
  restriction_id: RESTRICTION_ID, namespace: "vault", resource_type: "secret", name: "grafana", label: "grafana",
  host: "randy.grafana.net", status: "restricted", pending_gate_id: null, restricted_at: "2026-11-24T10:00:00Z",
};
export const NOTION_MCP: FleetAccessEntry = {
  restriction_id: null, namespace: "mcp", resource_type: "mcp", name: "notion-mcp", label: "Notion",
  host: null, status: "allowed", pending_gate_id: null, restricted_at: null,
};
export const REPO = {
  id: REPOSITORY_ID, provider: "github", repository: "org/app", base_branch: "main", created_at: "2026-11-24T10:00:00Z",
};
export const PIN = {key: "evidence", content: "Always link the evidence.", category: "core", updated_at: "2026-11-24T10:00:00Z", visibility: "fleet", writer_fleet_id: FLEET_ID};
type Route = (init: RequestInit) => Response | Promise<Response>;
let routes: Map<string, Route>;
export let calls: {method: string; path: string; body?: unknown; headers?: HeadersInit}[];
export let detail: FleetDetail & {access?: readonly FleetAccessEntry[]};

export function serve(method: string, path: string, route: Route) {routes.set(`${method} ${path}`, route);}
export function lists({
  schedules = [SCHEDULE],
  triggers = [WEBHOOK],
  access = [GITHUB_ACCESS, RESTRICTED_GRAFANA],
  repositories = [REPO],
  pinned = [PIN],
}: {schedules?: Schedule[]; triggers?: unknown[]; access?: FleetAccessEntry[]; repositories?: unknown[]; pinned?: unknown[]} = {}) {
  detail = {...FleetDetailSchema.parse({...FLEET_DETAIL, triggers, repositories}), schedules, access};
  serve("GET", `${BASE}/schedules`, () => response(pageOf(schedules)));
  serve("GET", `${BASE}/triggers`, () => response({items: triggers}));
  serve("GET", `${BASE}/access`, () => response({items: access}));
  serve("GET", `${BASE}/repositories`, () => response({items: repositories}));
  serve("GET", PINNED_PATH, () => response({items: pinned, total: pinned.length, next_cursor: null}));
}
export function page(children: ReactNode = <><FleetListSections /><FleetNetworkSection /><FleetModelSelect label="Saved model" /></>, fleet = detail) {
  return render(<TooltipProvider><FleetWorkspace account="account" workspace={WORKSPACE} fleet={fleet} models={[MODEL, {...MODEL, ref: "model:other", label: "Other model"}]} viewer="person">{children}</FleetWorkspace></TooltipProvider>);
}
export const section = (name: string) => screen.getByRole("region", {name});
export const rowLabel = {selector: "summary .overflow-label > span"};

beforeEach(() => {
  routes = new Map(); calls = []; detail = {...FleetDetailSchema.parse(FLEET_DETAIL), schedules: []}; identity.userId = "person"; identity.isLoaded = true; router.refresh.mockClear();
  vi.stubGlobal("fetch", vi.fn(async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    calls.push({method, path, body: typeof init.body === "string" ? JSON.parse(init.body) : undefined, headers: init.headers});
    const route = routes.get(`${method} ${path}`);
    return route ? route(init) : response({user_message: `unrouted ${method} ${path}`}, 599);
  }));
});
afterEach(() => {cleanup(); vi.unstubAllGlobals();});
