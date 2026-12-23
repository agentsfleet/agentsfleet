import { REPOSITORY_PROVIDER } from "@/lib/api/fleet-detail";

/** Checkout repositories displayed in Summary when not already shown under Repositories. */
export type FleetSources = {
  repositories: readonly string[];
  access: "read" | "write" | null;
};

export function isGithubRepository(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(value)
    && !value.split("/").some(part => part === "." || part === "..");
}

export function isGitlabRepository(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9_.-]+(?:\/[A-Za-z0-9_.-]+)+$/.test(value)
    && !value.split("/").some(part => part === "." || part === "..");
}

export function repositoryHref(provider: string, repository: string): string | null {
  if (provider === REPOSITORY_PROVIDER.github && isGithubRepository(repository)) return `https://github.com/${repository}`;
  if (provider === REPOSITORY_PROVIDER.gitlab && isGitlabRepository(repository)) return `https://gitlab.com/${repository}`;
  return null;
}

export function fleetSources(config: unknown): FleetSources {
  const policy = config && typeof config === "object" && !Array.isArray(config) ? config as Record<string, unknown> : {};
  const repositories = Array.isArray(policy.repositories) ? policy.repositories.filter(isGithubRepository) : [];
  return {repositories: [...new Set(repositories)],
    access: policy.access === "read" || policy.access === "write" ? policy.access : null};
}
