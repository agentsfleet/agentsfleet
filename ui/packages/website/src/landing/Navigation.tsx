import { BrandMark, Button } from "@agentsfleet/design-system";
import { MoonStarsIcon } from "@phosphor-icons/react/dist/ssr/MoonStars";
import { SunIcon } from "@phosphor-icons/react/dist/ssr/Sun";
import { useState } from "react";
import { useInteractive } from "./use-interactive";
import { SIGNUP_LABEL } from "../lib/marketing-copy";
import { linkTracking } from "../analytics/link-tracking";
import { DOCS_URL, GITHUB_URL } from "../lib/site-links";

export function LandingHeader({ waitlistUrl }: { waitlistUrl: string }) {
  return (
    <header className="masthead">
      <div className="wrap mast">
        <a
          className="wordmark"
          data-testid="brand-link"
          href="#top"
          aria-label="agentsfleet home"
          {...linkTracking("header_home", "header", "home")}
        >
          <BrandMark />
          agentsfleet
        </a>
        <MainNavigation />
        <div className="mast-actions">
          <ThemeSwitch />
          <a
            className="repo-link"
            href={GITHUB_URL}
            title="Open source on GitHub"
            {...linkTracking("header_github", "header", "github")}
          >
            <img src="/illustrations/github-white.svg" alt="" width="24" height="24" />
            <span className="sr-only">Open source on GitHub</span>
          </a>
          <a
            className="button button-small"
            data-testid="header-install-cta"
            href={waitlistUrl}
            target="_blank"
            rel="noopener noreferrer"
            {...linkTracking("header_signup", "header", "signup")}
          >
            {SIGNUP_LABEL}
          </a>
        </div>
      </div>
    </header>
  );
}

function MainNavigation() {
  return (
    <nav className="primary-nav" aria-label="Main navigation">
      <a href="#how-it-works" {...linkTracking("header_nav_product", "header", "product")}>
        How it works
      </a>
      <a href="#security" {...linkTracking("header_security", "header", "security")}>
        Security
      </a>
      <a href="#works-with" {...linkTracking("header_connections", "header", "connections")}>
        Use cases
      </a>
      <a href="#pricing" {...linkTracking("header_faq", "header", "faq")}>FAQ</a>
      <a href={`${DOCS_URL}/`} {...linkTracking("header_nav_docs", "header", "docs")}>
        Docs
      </a>
    </nav>
  );
}

function ThemeSwitch() {
  const [dark, setDark] = useState(true);
  const interactive = useInteractive();
  const label = dark ? "Switch to light theme" : "Switch to dark theme";

  function toggleTheme() {
    document.documentElement.dataset.theme = dark ? "light" : "dark";
    document.querySelector('meta[name="theme-color"]')?.setAttribute("content", dark ? "#e3eef3" : "#08121f");
    setDark(!dark);
  }

  return (
    <Button variant="ghost" type="button" className="theme-switch" disabled={!interactive}
      aria-label={label} title={label} onClick={toggleTheme}>
      {dark ? <SunIcon aria-hidden="true" /> : <MoonStarsIcon aria-hidden="true" />}
    </Button>
  );
}
