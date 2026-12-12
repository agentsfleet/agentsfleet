import {
  trackNavigationClicked,
  trackSignupStarted,
} from "./posthog";

export function linkTracking(source: string, surface: string, target: string) {
  return {
    "data-source": source,
    onClick() {
      if (target === "signup")
        trackSignupStarted({ source, surface, mode: "humans" });
      else trackNavigationClicked({ source, surface, target });
    },
  };
}

export function footerLinkTracking(target: string) {
  return { ...linkTracking(`footer_${target}`, "footer", target), "data-footer-target": target };
}

export function bindStaticFooterLinks(root: ParentNode) {
  const signup = root.querySelector<HTMLAnchorElement>('a[data-source="agent_guide_signup"]');
  if (signup) signup.onclick = linkTracking("agent_guide_signup", "agent_guide", "signup").onClick;
  for (const link of root.querySelectorAll<HTMLAnchorElement>("footer a[data-footer-target]")) {
    const target = link.dataset.footerTarget;
    if (target) link.onclick = footerLinkTracking(target).onClick;
  }
}
