import { useId } from "react";
import { Button, CopyButton, DisplayLG, DisplayXL, List, ListItem, Section, cn } from "@agentsfleet/design-system";
import { ArrowRightIcon } from "@phosphor-icons/react/dist/ssr/ArrowRight";
import { linkTracking } from "../analytics/link-tracking";
import { trackInteractionClicked } from "../analytics/posthog";
import { Pricing } from "../components/Pricing";
import { SiteLayout } from "../components/SiteLayout";
import { SECTION_SPACING, SITE_CONTAINER, TEXT_LINK } from "../components/site-classes";
import { CommonQuestions } from "../landing/CommonQuestions";
import { ProductDemo } from "../landing/ProductDemo";
import { FIRST_MESSAGE_FLOW, FLEET_DEFINITION, FLEET_RESULT, LOOP_ANCHOR_ID, RELEASE_WATCH_TASK } from "../lib/marketing-copy";

type HomeProps = { waitlistUrl: string };

export default function Home({ waitlistUrl }: HomeProps) {
  return (
    <SiteLayout waitlistUrl={waitlistUrl} landing>
      <Hero waitlistUrl={waitlistUrl} />
      <Workflow />
      <CommonQuestions />
      <Pricing waitlistUrl={waitlistUrl} />
    </SiteLayout>
  );
}

function Hero({ waitlistUrl }: HomeProps) {
  const heading = useId();
  return (
    <Section className="landing-hero block" aria-labelledby={heading}>
      <div className={cn(SITE_CONTAINER, "grid gap-2xl py-3xl sm:gap-3xl sm:py-5xl lg:grid-cols-[minmax(0,1fr)_minmax(20rem,24rem)] lg:items-center lg:gap-5xl")}>
        <div className="grid justify-items-start gap-xl">
          <DisplayXL id={heading} className="max-w-measure text-balance font-title">
            Give an agent a job it can keep doing.
          </DisplayXL>
          <p className="max-w-[32rem] text-pretty text-heading leading-heading text-text-muted">
            <strong className="block text-balance font-semibold text-text">{FLEET_DEFINITION}</strong>
            <span className="mt-sm block">{FLEET_RESULT}</span>
          </p>
          <div className="flex flex-wrap items-center gap-md">
            <Button asChild wrap className="min-h-11">
              <a
                href={waitlistUrl}
                target="_blank"
                rel="noopener noreferrer"
                {...linkTracking("hero_signup", "hero", "signup")}
              >
                Join waitlist <ArrowRightIcon aria-hidden="true" />
              </a>
            </Button>
            <CopyButton
              value={RELEASE_WATCH_TASK}
              label="Copy this task"
              showLabel
              className="min-h-11"
              onClick={() => trackInteractionClicked({ source: "release_watch_copy", surface: "hero", target: "release_watch" })}
            />
          </div>
        </div>
        <ProductDemo />
      </div>
    </Section>
  );
}

function Workflow() {
  const heading = useId();
  return (
    <Section variant="divided" id={LOOP_ANCHOR_ID} aria-labelledby={heading} className="scroll-mt-xl border-y border-border bg-card">
      <div className={cn(SITE_CONTAINER, SECTION_SPACING, "grid gap-2xl")}>
        <div className="flex flex-wrap items-baseline justify-between gap-md">
          <DisplayLG id={heading} className="font-title">How fleets work</DisplayLG>
          <a
            className={cn(TEXT_LINK, "font-semibold text-pulse")}
            href="/agents"
            {...linkTracking("workflow_terminal", "workflow", "agents")}
          >
            Start from your terminal
          </a>
        </div>
        <List variant="ordered" className="grid list-none gap-xl space-y-0 pl-0 md:grid-cols-3 md:gap-3xl">
          {FIRST_MESSAGE_FLOW.map(({ title, description }) => (
            <ListItem key={title} className="grid content-start gap-md border-t border-border pt-lg">
              <h3 className="text-heading font-title">{title}</h3>
              <p className="max-w-prose text-conversation leading-conversation text-text-muted">{description}</p>
            </ListItem>
          ))}
        </List>
      </div>
    </Section>
  );
}
