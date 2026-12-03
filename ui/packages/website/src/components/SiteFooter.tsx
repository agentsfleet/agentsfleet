import { DiscordLogoIcon } from "@phosphor-icons/react/dist/ssr/DiscordLogo";
import type { ReactNode } from "react";
import { linkTracking } from "../analytics/link-tracking";
import { SUPPORT_EMAIL } from "../lib/contact";
import { CREATOR_URL, DISCORD_URL, DOCS_URL, GITHUB_URL } from "../lib/site-links";

const newTab = { target: "_blank", rel: "noopener noreferrer" };

function FooterFrame({ homeHref, children }: { homeHref: string; children: ReactNode }) {
  return (
    <footer className="site-footer" data-testid="footer">
      <div className="footer-inner">
        <div className="footer-identity">
          <div className="footer-brand">
            <a className="footer-home" href={homeHref} aria-label="agentsfleet home" {...linkTracking("footer_home", "footer", "home")}>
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
        {...linkTracking("footer_github", "footer", "github")}
      >
        <img src="/illustrations/github-white.svg" width="22" height="22" alt="" />
      </a>
      <a
        href={DISCORD_URL}
        aria-label="Join agentsfleet on Discord"
        title="Join agentsfleet on Discord"
        {...newTab}
        {...linkTracking("footer_discord", "footer", "discord")}
      >
        <DiscordLogoIcon size={22} weight="fill" aria-hidden="true" />
      </a>
    </nav>
  );
}

function PlainTextLink() {
  return <a href="/llms.txt" type="text/plain" {...linkTracking("footer_llms", "footer", "llms")}>llms.txt</a>;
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
      <a href={`${DOCS_URL}/`} {...linkTracking("footer_docs", "footer", "docs")}>Docs</a>
      <PlainTextLink />
      <a href="/privacy" {...linkTracking("footer_privacy", "footer", "privacy")}>Privacy</a>
      <a href="/terms" {...linkTracking("footer_terms", "footer", "terms")}>Terms</a>
      <FooterResources />
      {waitlistUrl && (
        <a href={waitlistUrl} {...newTab} {...linkTracking("footer_signup", "footer", "signup")}>Get in touch</a>
      )}
    </FooterFrame>
  );
}

function FooterResources() {
  return (
    <details className="footer-resources">
      <summary>Resources</summary>
      <div className="footer-resource-links">
        <a href="/agents" {...linkTracking("footer_agents", "footer", "agents")}>Agent connection guide</a>
        <a href="/openapi.json" type="application/json" {...linkTracking("footer_openapi_json", "footer", "openapi_json")}>OpenAPI specification</a>
        <a href={`${GITHUB_URL}/blob/main/playbooks/SELF_HOST.md`} {...linkTracking("footer_self_host", "footer", "self_host")}>Self-hosting guide</a>
        <a href={`${GITHUB_URL}#contributing`} {...linkTracking("footer_contributing", "footer", "contributing")}>Contribute</a>
        <a href={`${GITHUB_URL}/blob/main/LICENSE`} {...linkTracking("footer_license", "footer", "license")}>MIT license</a>
        <a href={`mailto:${SUPPORT_EMAIL}`} {...linkTracking("footer_contact", "footer", "contact")}>Contact</a>
      </div>
    </details>
  );
}
