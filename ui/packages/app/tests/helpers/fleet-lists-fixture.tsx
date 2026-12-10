import type { ReactNode } from "react";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, vi } from "vitest";
import { TooltipProvider } from "@agentsfleet/design-system";
import { FleetDetailSchema, type NativeFleetDetail } from "@/lib/api/fleet-detail";
import { FleetListSections } from "@/components/domain/fleet/FleetListSections";
import { FleetWorkspace } from "@/components/domain/fleet/FleetWorkspace";
import { FleetNetworkSection } from "@/components/domain/network/FleetNetworkSection";
import { FleetModelSelect } from "@/components/domain/models/FleetModelSelect";
import { FLEET_DETAIL, FLEET_ID, GRANT_ID, MODEL, SCHEDULE, TRIGGER_ID, WORKSPACE, response } from "./fleet-fixtures";

const identity = vi.hoisted(() => ({userId: "person" as string | null, isLoaded: true}));
const router = vi.hoisted(() => ({refresh: vi.fn()}));
export {identity, router};
vi.mock("next/navigation", () => ({useRouter: () => router}));
vi.mock("@/lib/auth/client", () => ({useCurrentUser: () => identity}));

export const BASE = `/live/v1/workspaces/${WORKSPACE}/fleets/${FLEET_ID}`;
export const WEBHOOK = {id: TRIGGER_ID, kind: "webhook", source: "sentry", url: "https://api.example.test/v1/webhooks/fleet/sentry", created_at: "2026-11-24T10:00:00Z"};
export const GITHUB = {id: GRANT_ID, kind: "integration", name: "github", status: "approved", scope: {repositories: ["org/app", "org/web"], access: "write"}};
export const SENTRY = {id: "0199a801-1000-7000-8000-0000000000d1", kind: "secret", name: "sentry", status: "approved"};
export const PENDING = {id: "0199a801-1000-7000-8000-0000000000d3", kind: "secret", name: "grafana", status: "pending"};
export const PIN = {key: "evidence", content: "Always link the evidence.", category: "core", updated_at: "2026-11-24T10:00:00Z", visibility: "fleet", writer_fleet_id: FLEET_ID};
type Route = (init: RequestInit) => Response | Promise<Response>;
let routes: Map<string, Route>;
export let calls: {method: string; path: string; body?: unknown; headers?: HeadersInit}[];
export let detail: NativeFleetDetail;

export function serve(method: string, path: string, route: Route) {routes.set(`${method} ${path}`, route);}
export function lists({
  schedules = [SCHEDULE],
  triggers = [WEBHOOK],
  grants = [GITHUB, PENDING],
  pinned = [PIN],
  output_provider = null,
  output_address = null,
  output_mode = null,
}: {
  schedules?: unknown[];
  triggers?: unknown[];
  grants?: unknown[];
  pinned?: unknown[];
  output_provider?: string | null;
  output_address?: string | null;
  output_mode?: "always" | "quiet_ok" | null;
} = {}) {
  detail = FleetDetailSchema.parse({...FLEET_DETAIL, schedules, triggers, grants, output_provider, output_address, output_mode});
  serve("GET", `${BASE}/schedules`, () => response({schedules}));
  serve("GET", `${BASE}/triggers`, () => response({items: triggers}));
  serve("GET", `${BASE}/integration-grants`, () => response({items: grants}));
  serve("GET", `${BASE}/memories?limit=100`, () => response({items: pinned, total: pinned.length, next_cursor: null}));
}
export function page(children: ReactNode = <><FleetListSections /><FleetNetworkSection /><FleetModelSelect label="Saved model" /></>, fleet = detail) {
  return render(<TooltipProvider><FleetWorkspace account="account" workspace={WORKSPACE} fleet={fleet} models={[MODEL, {...MODEL, ref: "model:other", label: "Other model"}]} viewer="person">{children}</FleetWorkspace></TooltipProvider>);
}
export const section = (name: string) => screen.getByRole("region", {name});
export const rowLabel = {selector: "summary .overflow-label > span"};

beforeEach(() => {
  routes = new Map(); calls = []; detail = FleetDetailSchema.parse(FLEET_DETAIL); identity.userId = "person"; identity.isLoaded = true; router.refresh.mockClear();
  vi.stubGlobal("fetch", vi.fn(async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    calls.push({method, path, body: typeof init.body === "string" ? JSON.parse(init.body) : undefined, headers: init.headers});
    const route = routes.get(`${method} ${path}`);
    return route ? route(init) : response({user_message: `unrouted ${method} ${path}`}, 599);
  }));
});
afterEach(() => {cleanup(); vi.unstubAllGlobals();});
