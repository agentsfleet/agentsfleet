import { useRef, useState } from "react";
import { Button, Card } from "@agentsfleet/design-system";
import { GithubLogoIcon } from "@phosphor-icons/react/dist/ssr/GithubLogo";
import { StackIcon } from "@phosphor-icons/react/dist/ssr/Stack";
import { FleetSummary } from "./FleetSummary";

type Access = "pending" | "approved" | "denied";

const ACCESS_STATUS: Record<Access, string> = {
  pending: "GitHub access requested",
  approved: "GitHub access approved",
  denied: "GitHub access denied",
};

export function ProductDemo() {
  const [access, setAccess] = useState<Access>("pending");

  return (
    <Card asChild className="w-full max-w-[28rem] rounded-lg p-0">
      <figure aria-label="Example fleet conversation">
        <figcaption className="flex items-center gap-md border-b border-border px-xl py-lg text-label font-semibold">
          <StackIcon aria-hidden="true" className="size-4 shrink-0 text-pulse" />
          Release watch example
        </figcaption>
        <div className="grid gap-lg bg-background p-xl">
          <p className="justify-self-end rounded-md bg-muted px-lg py-md text-conversation leading-conversation">
            <span className="sr-only">You: </span>
            Tell me when a pull request merges in acme/web.
          </p>
          <p className="text-label text-text-muted">
            <span className="sr-only">Release watch: </span>
            I’ll need access to the repository.
          </p>
          <AccessRequest access={access} onAccess={setAccess} />
        </div>
        <FleetSummary approved={access === "approved"} />
      </figure>
    </Card>
  );
}

function AccessRequest({ access, onAccess }: { access: Access; onAccess: (access: Access) => void }) {
  const primary = useRef<HTMLButtonElement>(null);
  const pending = access === "pending";
  return (
    <div className="flex flex-wrap items-center justify-between gap-md border-t border-border pt-lg">
      <div className="flex min-w-0 items-center gap-md">
        <GithubLogoIcon aria-hidden="true" className="size-4 shrink-0 text-text-muted" />
        <div>
          <output className="block text-label font-semibold">{ACCESS_STATUS[access]}</output>
          <p className="text-label text-text-muted">
            <span className="font-mono">acme/web</span> · Read access
          </p>
        </div>
      </div>
      <div className="flex flex-wrap gap-md">
        <Button
          ref={primary}
          variant={pending ? "default" : "outline"}
          size="compact"
          onClick={() => onAccess(pending ? "approved" : "pending")}
        >
          {pending ? "Approve" : "Reset example"}
        </Button>
        {pending && (
          <Button
            variant="outline"
            size="compact"
            onClick={() => {
              primary.current?.focus({ preventScroll: true });
              onAccess("denied");
            }}
          >
            Deny
          </Button>
        )}
      </div>
    </div>
  );
}
