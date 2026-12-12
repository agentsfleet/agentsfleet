import { SIGNUP_LABEL } from "../lib/marketing-copy";
import { DiscordLogoIcon } from "@phosphor-icons/react/dist/ssr/DiscordLogo";
import type { ReactNode } from "react";
import { footerLinkTracking } from "../analytics/link-tracking";
import { SUPPORT_EMAIL } from "../lib/contact";
import { CREATOR_URL, DISCORD_URL, DOCS_URL, GITHUB_URL } from "../lib/site-links";

const newTab = { target: "_blank", rel: "noopener noreferrer" };

function FooterFrame({ homeHref, children }: { homeHref: string; children: ReactNode }) {
  return (
    <footer className="site-footer" data-testid="footer">
      <div className="footer-inner">
        <div className="footer-identity">
          <div className="footer-brand">
            <a className="footer-home" href={homeHref} aria-label="agentsfleet home" {...footerLinkTracking("home")}>
              <img src="/favicon.svg" width="26" height="26" alt="" />agentsfleet
            </a>
            <a className="footer-credit" href={CREATOR_URL} rel="author">Created by @indykish</a>
          </div>
          <CommunityLinks />
        </div>
        <nav className="footer-links" aria-label="Footer navigation">{children}</nav>
      </div>
    </footer>
  );
}

function CommunityLinks() {
  return (
    <nav className="footer-social" aria-label="Community">
      <a
        href={GITHUB_URL}
        aria-label="Source on GitHub"
        title="Source on GitHub"
        {...newTab}
        {...footerLinkTracking("github")}
      >
        <img src="/illustrations/github-white.svg" width="22" height="22" alt="" />
      </a>
      <a
        href={DISCORD_URL}
        aria-label="Join agentsfleet on Discord"
        title="Join agentsfleet on Discord"
        {...newTab}
        {...footerLinkTracking("discord")}
      >
        <DiscordLogoIcon size={22} weight="fill" aria-hidden="true" />
      </a>
    </nav>
  );
}

function PlainTextLink() {
  return <a href="/llms.txt" type="text/plain" {...footerLinkTracking("llms")}>llms.txt</a>;
}

export function GuideFooter() {
  return (
    <FooterFrame homeHref="/">
      <a href={`${DOCS_URL}/api-reference/introduction`}>API documentation</a>
      <PlainTextLink />
      <a href="/llms-full.txt" type="text/plain">llms-full.txt</a>
    </FooterFrame>
  );
}

export function SiteFooter({ waitlistUrl }: { waitlistUrl?: string }) {
  return (
    <FooterFrame homeHref={waitlistUrl ? "/" : "#top"}>
      <a href={`${DOCS_URL}/`} {...footerLinkTracking("docs")}>Docs</a>
      <PlainTextLink />
      <a href="/privacy" {...footerLinkTracking("privacy")}>Privacy</a>
      <a href="/terms" {...footerLinkTracking("terms")}>Terms</a>
      <FooterResources />
      {waitlistUrl && (
        <a href={waitlistUrl} {...newTab} {...footerLinkTracking("signup")}>{SIGNUP_LABEL}</a>
      )}
    </FooterFrame>
  );
}

function FooterResources() {
  return (
    <details className="footer-resources">
      <summary>Resources</summary>
      <div className="footer-resource-links">
        <a href="/agents" {...footerLinkTracking("agents")}>Agent connection guide</a>
        <a href="/openapi.json" type="application/json" {...footerLinkTracking("openapi_json")}>OpenAPI specification</a>
        <a href={`${GITHUB_URL}/blob/main/playbooks/SELF_HOST.md`} {...footerLinkTracking("self_host")}>Self-hosting guide</a>
        <a href={`${GITHUB_URL}#contributing`} {...footerLinkTracking("contributing")}>Contribute</a>
        <a href={`${GITHUB_URL}/blob/main/LICENSE`} {...footerLinkTracking("license")}>MIT license</a>
        <a href={`mailto:${SUPPORT_EMAIL}`} {...footerLinkTracking("contact")}>Contact</a>
      </div>
    </details>
  );
}
