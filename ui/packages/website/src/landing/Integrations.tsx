import { Button } from "@agentsfleet/design-system";
import { useInteractive } from "./use-interactive";

const INTEGRATIONS = [
  { name: "GitHub", icon: "github-white.svg", job: "pull-request" },
  { name: "Slack", icon: "slack.png", job: "slack" },
  { name: "Linear", icon: "linear.svg", job: "issue" },
  { name: "Jira", icon: "jira.svg", job: "issue" },
  { name: "Zoho Desk", icon: "zoho-desk.svg", job: "support" },
];

export function Integrations() {
  const interactive = useInteractive();
  return (
    <nav className="wrap integrations" aria-label="Explore examples by integration">
      <span>Works with</span>
      {INTEGRATIONS.map(({ name, icon, job }) => (
        <Button key={name} type="button" variant="ghost" disabled={!interactive} onClick={() => showExample(job)}>
          <img src={"/illustrations/" + icon} alt="" width="24" height="24" />
          {name}
        </Button>
      ))}
    </nav>
  );
}

function showExample(job: string) {
  const choice = document.getElementById("pick-" + job);
  choice?.click();
  choice?.focus({ preventScroll: true });
  document.getElementById("works-with")?.scrollIntoView({ block: "start" });
}
