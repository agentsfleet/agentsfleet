import type {Manifest, Placement} from "./manifest";

export const APPROVED_REFERENCE_COMMIT = "5202d86153375138e7cc29c6a1317fc9e2e9edd81";
export const APPROVED_REFERENCE_SHA256 = "2cc13bd90373266dce3eb55827495e16d2b88a1461b2bb459a9ca588b465be32";

export const SIDEBAR_FLEETS = [
  {name: "Restore and verify", home: "linkwarden-restore"},
  {name: "Chat outcomes", home: "chat-outcomes"},
  {name: "Tool walkthrough", home: "tool-audit"},
] as const;

export type FileEvidence = {turnId: string; artifactId: string; sizeBytes: number; sha256: string};

export type Mode = "inventory" | "reference" | "fixtures" | "workspace";
export type VerificationLayer = "reference" | "visual-replay" | "react-render" | "live-execution";
export type Status = "PASS" | "FAIL" | "BLOCKED" | "UNVERIFIED" | "MANUAL";

export type Options = {
  mode: Mode;
  reference: string;
  output: string;
  manifest: Manifest;
  selected: Placement[];
  themes: ("dark" | "light")[];
  widths: number[];
  target?: string;
  baseline?: string;
  cases?: Record<string, {id: string; selector: string; files?: FileEvidence[]}>;
  motion: boolean;
  skipCoreChecks?: boolean;
};

export type Shot = {
  image: string;
  sha256: string;
  width: number;
  height: number;
  textHash: string;
  style: Record<string, string>;
  roles: string[];
  overflow: boolean;
};

export type Result = {
  key: string;
  fleet: string;
  home: string;
  section: string;
  route: string;
  title: string;
  theme: string;
  width: number;
  state: string;
  layer: VerificationLayer;
  status: Status;
  expected: string;
  observed: string;
  reason: string;
  reference?: Shot;
  actual?: Shot;
  diff?: string;
  pixels?: number;
  target?: string;
  id?: string;
  previous?: string;
  previousPixels?: number;
  previousDiff?: string;
};

export const FIXED_TIME = "2026-12-08T11:44:00Z";

// Approved chat surface colors from docs/human_app.html (c2b42e7e82) and ui/packages/app/app/globals.css.
export const COLORS = {
  dark: {
    amber: "rgb(223, 182, 152)",
    failure: "rgb(255, 182, 187)",
    muted: "rgb(163, 171, 183)",
    success: "rgb(182, 228, 200)",
  },
  light: {
    amber: "rgb(134, 81, 46)",
    failure: "rgb(149, 60, 73)",
    muted: "rgb(94, 104, 118)",
    success: "rgb(40, 102, 68)",
  },
} as const;

export function result(
  c: Placement,
  theme: string,
  width: number,
  state: string,
  layer: VerificationLayer = "reference",
): Result {
  const {fleet, home, section, route, title} = c;
  const key = JSON.stringify([home, section, route, state, theme, width]);
  return {
    key,
    fleet,
    home,
    section,
    route,
    title,
    theme,
    width,
    state,
    layer,
    status: "PASS",
    expected: c.expected.join(" · ") || c.prompts[0] || title,
    observed: "",
    reason: "",
  };
}

export function coreResult(
  home: string,
  fleet: string,
  checkId: string,
  title: string,
  theme: string,
  width: number,
  layer: VerificationLayer,
  expected: string,
): Result {
  const key = JSON.stringify([home, "Core checks", checkId, "check", theme, width]);
  return {
    key,
    fleet,
    home,
    section: "Core checks",
    route: checkId,
    title,
    theme,
    width,
    state: "check",
    layer,
    status: "PASS",
    expected,
    observed: "",
    reason: "",
  };
}

export function message(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

export function recordError(r: Result, reason: string, status: Status = "FAIL") {
  if (r.status !== "FAIL") r.status = status;
  r.reason = [r.reason, reason].filter(Boolean).join("\n");
}

export function differences(before: Result[], after: Result[]) {
  const old = new Map(before.map((r) => [r.key, r]));
  const changes = after.map((item) => {
    const prior = old.get(item.key);
    old.delete(item.key);
    const change = !prior
      ? "new"
      : prior.status !== "PASS" && item.status === "PASS"
        ? "resolved"
        : prior.status !== item.status ||
            prior.reason !== item.reason ||
            prior.actual?.sha256 !== item.actual?.sha256 ||
            prior.reference?.sha256 !== item.reference?.sha256
          ? "changed"
          : "unchanged";
    return {key: item.key, change, prior: prior?.status, status: item.status};
  });
  for (const item of old.values()) changes.push({key: item.key, change: "missing", prior: item.status, status: "BLOCKED"});
  return changes;
}
