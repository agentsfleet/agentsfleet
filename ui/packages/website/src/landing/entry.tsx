import { StrictMode, useEffect } from "react";
import { hydrateRoot } from "react-dom/client";
import { initAnalytics } from "../analytics/posthog";
import { PUBLIC_ACCESS_URL } from "../config";
import Home from "../pages/Home";

initAnalytics();

hydrateRoot(
  document.getElementById("root")!,
  <StrictMode>
    <Home waitlistUrl={PUBLIC_ACCESS_URL} />
    <PictureMotion />
  </StrictMode>,
);

function PictureMotion() {
  useEffect(() => {
    if (!("IntersectionObserver" in window) || !matchMedia("(prefers-reduced-motion: no-preference)").matches) return;
    const observer = new IntersectionObserver(entries => {
      for (const { target, isIntersecting } of entries) {
        if (isIntersecting) {
          target.classList.add("in-view");
          observer.unobserve(target);
        }
      }
    }, { threshold: 0.15 });
    for (const picture of document.querySelectorAll(".hero-art, .audience-art, .exchange")) {
      observer.observe(picture);
    }
    return () => observer.disconnect();
  }, []);
  return null;
}
