// Git branch and repository path validation helpers mirroring the daemon's
// authoritative `afd_api_wire::valid_base_branch` rules.

const MAX_BRANCH_LENGTH = 255;
const BRANCH_ENCODER = new TextEncoder();
const FORBIDDEN_BRANCH_CHARS = /[\p{White_Space}\p{Cc}~^:?*\\[]/u;
const INVALID_BRANCH_MESSAGE = "Enter a Git branch name such as main or feature/login.";

/** Returns an error sentence when `raw` is not a valid Git branch name, or `null` if valid. */
export function validateBranchName(raw: string): string | null {
  const name = raw.trim();
  if (name.length === 0) return INVALID_BRANCH_MESSAGE;
  if (BRANCH_ENCODER.encode(name).length > MAX_BRANCH_LENGTH) return INVALID_BRANCH_MESSAGE;
  if (
    name === "HEAD" ||
    name === "@" ||
    name.startsWith("-") ||
    name.endsWith(".") ||
    name.includes("..") ||
    name.includes("@{") ||
    FORBIDDEN_BRANCH_CHARS.test(name)
  ) {
    return INVALID_BRANCH_MESSAGE;
  }
  const parts = name.split("/");
  if (parts.some((part) => part.length === 0 || part.startsWith(".") || part.toLowerCase().endsWith(".lock"))) {
    return INVALID_BRANCH_MESSAGE;
  }
  return null;
}

/** Splits an `owner/name` repository path into its two segments. */
export function splitRepository(fullName: string): { readonly owner: string; readonly name: string } | null {
  const parts = fullName.split("/");
  if (parts.length !== 2) return null;
  const [owner, name] = parts;
  if (!owner || !name) return null;
  return { owner, name };
}

/** Case-insensitive comparison for GitHub `owner/repo` identifiers. */
export function isSameRepository(a: string, b: string): boolean {
  return a.toLowerCase() === b.toLowerCase();
}

// The daemon checks all providers against one fleet limit and checkout folder namespace.
export function repositorySelectionProblem(names: readonly string[]): string | null {
  if (names.length > 50) return "Choose up to 50 repositories per fleet.";
  const folders = new Set<string>();
  for (const name of names) {
    const folder = name.slice(name.lastIndexOf("/") + 1).toLowerCase();
    if (folders.has(folder)) return `Two repositories use the folder “${folder}”. Choose only one.`;
    folders.add(folder);
  }
  return null;
}
