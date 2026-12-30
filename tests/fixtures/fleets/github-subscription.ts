// Both clients must constrain the subscription to the one authorized sandbox.
export function githubSubscription(repository: string, baseBranch: string): string {
  const trigger = {kind: "app_event", source: "github", repositories: [repository], events: ["pull_request", "issue_comment"]};
  return [
    "GitHub is connected. Do not request access or modify the repository.",
    "Subscribe only to " + repository + " for pull requests targeting " + baseBranch + " and issue comments.",
    "Call trigger_add once with exactly this JSON including the repositories array.",
    JSON.stringify(trigger),
    "Omitting repositories would subscribe to every repository. Never create an unfiltered trigger.",
  ].join("\n");
}
