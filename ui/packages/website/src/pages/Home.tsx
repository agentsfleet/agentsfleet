import { SIGNUP_LABEL } from "../lib/marketing-copy";
import { DisplayLG } from "@agentsfleet/design-system";
import { ArrowRightIcon } from "@phosphor-icons/react/dist/ssr/ArrowRight";
import { linkTracking } from "../analytics/link-tracking";
import { SiteFooter } from "../components/SiteFooter";
import { CommonQuestions } from "../landing/CommonQuestions";
import { Connections } from "../landing/Connections";
import { LandingHeader } from "../landing/Navigation";
import { ReleaseDemo } from "../landing/ReleaseDemo";
import { Security } from "../landing/Security";

export default function Home({ waitlistUrl }: { waitlistUrl: string }) {
  return (
    <>
      <a className="skip" href="#content">Skip to content</a>
      <LandingHeader waitlistUrl={waitlistUrl} />
      <main id="content" tabIndex={-1}>
        <ReleaseDemo waitlistUrl={waitlistUrl} />
        <Security />
        <Connections />
        <CommonQuestions />
        <section className="wrap signup" aria-labelledby="signup-title">
          <div>
            <DisplayLG id="signup-title">Hand off your next release.</DisplayLG>
            <a className="button" href={waitlistUrl} target="_blank" rel="noopener noreferrer"
              {...linkTracking("closing_signup", "closing", "signup")}>
              {SIGNUP_LABEL} <ArrowRightIcon weight="bold" aria-hidden="true" />
            </a>
          </div>
          <div className="guffy-signup" aria-hidden="true" />
        </section>
      </main>
      <SiteFooter />
    </>
  );
}
