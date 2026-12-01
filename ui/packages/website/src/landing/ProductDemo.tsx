import { Card } from "@agentsfleet/design-system";
import { ArrowUpRightIcon } from "@phosphor-icons/react/dist/ssr/ArrowUpRight";
import { CaretDownIcon } from "@phosphor-icons/react/dist/ssr/CaretDown";
import { CheckCircleIcon } from "@phosphor-icons/react/dist/ssr/CheckCircle";
import { StackIcon } from "@phosphor-icons/react/dist/ssr/Stack";
import { linkTracking } from "../analytics/link-tracking";
import { TEXT_LINK } from "../components/site-classes";
import { DOCS_URL } from "../config";
import { RELEASE_WATCH_TASK } from "../lib/marketing-copy";
import { FleetSummary } from "./FleetSummary";

const PULL_REQUEST = "https://github.com/agentsfleet/linkwarden/pull/5";

export function ProductDemo() {
  return (
    <Card asChild className="w-full max-w-[24rem] rounded-lg p-0">
      <figure aria-label="Release watch example">
        <figcaption className="flex flex-wrap items-center justify-between gap-sm border-b border-border px-xl py-lg text-label">
          <span className="flex items-center gap-sm font-semibold">
            <StackIcon aria-hidden="true" className="size-4 shrink-0 text-pulse" />
            Release watch example
          </span>
          <span className="flex items-center gap-xs text-success">
            <CheckCircleIcon aria-hidden="true" className="size-4 shrink-0" />
            Complete
          </span>
        </figcaption>

        <div className="grid gap-md bg-background px-xl py-lg">
          <p className="text-heading font-semibold leading-heading">Pull request #5 merged</p>
          <p className="text-conversation leading-conversation text-text-muted">
            The change adds a test to check that pull request titles display correctly.
          </p>
          <a className={`${TEXT_LINK} inline-flex w-fit items-center gap-xs text-label font-semibold text-pulse`}
            href={PULL_REQUEST} {...linkTracking("release_watch_source", "hero", "github")}>
            View pull request <ArrowUpRightIcon aria-hidden="true" className="size-3" />
          </a>
        </div>

        <FleetSummary />

        <details className="group border-t border-border px-xl">
          <summary className="flex min-h-11 cursor-pointer list-none items-center justify-between gap-md rounded-sm text-label font-semibold focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring [&::-webkit-details-marker]:hidden">
            How this ran
            <CaretDownIcon aria-hidden="true" className="size-4 shrink-0 text-text-muted group-open:rotate-180" />
          </summary>
          <div className="grid gap-md pb-lg text-label leading-conversation text-text-muted">
            <p>{RELEASE_WATCH_TASK.replace("[your GitHub repository]", "agentsfleet/linkwarden")}</p>
            <p>The person who set up Release watch approved read access to this repository.</p>
            <a className={`${TEXT_LINK} w-fit text-pulse`} href={`${DOCS_URL}/quickstart`}
              {...linkTracking("release_watch_quickstart", "hero", "docs")}>
              How to start a fleet
            </a>
          </div>
        </details>
      </figure>
    </Card>
  );
}
