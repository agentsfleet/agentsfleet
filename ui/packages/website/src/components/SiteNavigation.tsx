import { SIGNUP_LABEL } from "../lib/marketing-copy";
import { BrandMark, Button, Nav, cn } from "@agentsfleet/design-system";
import { linkTracking } from "../analytics/link-tracking";
import { DOCS_URL } from "../lib/site-links";
import { SITE_CONTAINER } from "./site-classes";

const NAV_LINK =
  "inline-flex min-h-11 items-center rounded-xs font-semibold text-body-sm text-text-muted hover:text-text focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring";

const EXTERNAL_LINK = { target: "_blank", rel: "noopener noreferrer" };

function Wordmark() {
  return (
    <a
      className={cn(NAV_LINK, "shrink-0 gap-md text-body font-bold text-text")}
      href="/"
      aria-label="agentsfleet home"
      data-testid="brand-link"
      {...linkTracking("header_home", "header", "home")}
    >
      <BrandMark
        className="size-6"
        data-testid="brand-mark"
      />
      agentsfleet
    </a>
  );
}

export function SiteHeader({
  waitlistUrl,
}: {
  waitlistUrl: string;
}) {
  return (
    <header className="border-b border-border bg-surface-deep">
      <div
        className={cn(
          SITE_CONTAINER,
          "flex flex-wrap items-center justify-between gap-x-lg py-md md:grid md:grid-cols-[1fr_auto_1fr] md:py-lg",
        )}
      >
        <Wordmark />
        <Nav
          className="order-last flex basis-full flex-wrap justify-between gap-x-lg md:order-none md:gap-2xl"
          aria-label="Primary"
        >
          <a
            className={NAV_LINK}
            href="/#how-it-works"
            {...linkTracking("header_nav_product", "header", "product")}
          >
            Product
          </a>
          <a
            className={NAV_LINK}
            href="/#billing"
            {...linkTracking("header_billing", "header", "billing")}
          >
            Costs
          </a>
          <a
            className={NAV_LINK}
            href={DOCS_URL}
            {...linkTracking("header_nav_docs", "header", "docs")}
          >
            Docs
          </a>
        </Nav>
        <Button asChild className="ml-auto min-h-11 justify-self-end">
          <a
            href={waitlistUrl}
            {...EXTERNAL_LINK}
            data-testid="header-install-cta"
            {...linkTracking("header_signup", "header", "signup")}
          >
            {SIGNUP_LABEL}
          </a>
        </Button>
      </div>
    </header>
  );
}
