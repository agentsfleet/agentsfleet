// The daemon enforces authorization. The dashboard uses the same permissions
// to avoid sending unreadable lists to the browser.
export const SCOPE = {
  /** Edit a fleet — among others, its shared-memory grants (`PATCH …/memory-access`). */
  FLEET_WRITE: "fleet:write",
  /** Read a fleet's details and triggers. */
  FLEET_READ: "fleet:read",
  /** Read a fleet's schedules. */
  SCHEDULE_READ: "schedule:read",
  /** Read a fleet's effective workspace access and restrictions. */
  ACCESS_READ: "access:read",
} as const;

// Each grant includes all lower rungs in afd_auth/src/scope.rs HIERARCHY.
const SCOPE_INCLUDES = new Map<string, readonly string[]>([
  ["fleet:admin", ["fleet:write", "fleet:read"]],
  ["fleet:write", ["fleet:read"]],
  ["schedule:write", ["schedule:read"]],
  ["secret:write", ["secret:read"]],
  ["apikey:admin", ["apikey:write", "apikey:read"]],
  ["apikey:write", ["apikey:read"]],
  ["access:write", ["access:read"]],
  ["app:write", ["app:read"]],
  ["model:admin", ["model:read"]],
  ["platform-key:admin", ["platform-key:read"]],
  ["runner:write", ["runner:read"]],
  ["approval:resolve", ["approval:read"]],
]);

// Match afd_auth::scope::parse_claim. Only an ASCII space separates grants.
// Treating tabs or newlines as separators could expose data the daemon denies.
export function parseScopeClaim(raw: unknown): ReadonlySet<string> {
  const held = new Set<string>();
  if (typeof raw !== "string") return held;
  for (const scope of raw.split(" ")) {
    if (!scope) continue;
    held.add(scope);
    for (const implied of SCOPE_INCLUDES.get(scope) ?? []) held.add(implied);
  }
  return held;
}
