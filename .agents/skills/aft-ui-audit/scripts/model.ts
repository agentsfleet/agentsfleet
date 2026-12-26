import type {Manifest, Placement} from "./manifest";

export const THEMES = ["dark", "light"] as const;
export type Theme = (typeof THEMES)[number];
/** The page's own status colors, read from it in each theme. */
export type Colors = {attention: string; failure: string; success: string};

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
  themes: Theme[];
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
