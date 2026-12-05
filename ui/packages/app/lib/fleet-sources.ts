/** Only the approved GitHub scope crosses into the chat; credentials never do. */
export type FleetSources = {
  repositories: readonly string[];
  access: "read" | "write" | null;
};

export function isGithubRepository(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(value)
    && !value.split("/").some(part => part === "." || part === "..");
}

export function fleetSources(config: unknown): FleetSources {
  const policy = config && typeof config === "object" && !Array.isArray(config) ? config as Record<string, unknown> : {};
  const repositories = Array.isArray(policy.repositories) ? policy.repositories.filter(isGithubRepository) : [];
  return {repositories: [...new Set(repositories)],
    access: policy.access === "read" || policy.access === "write" ? policy.access : null};
}
