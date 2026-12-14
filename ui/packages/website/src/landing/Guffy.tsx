import { useEffect, useState } from "react";

export const TEAM = ["Build", "Test", "Watch"] as const;
const FLIGHT = ["guffy-flight"];
const DEMO = TEAM.map(role => "agent-" + role.toLowerCase() + "-motion");

export function Guffy() {
  return <span className="bot-icon" aria-hidden="true" />;
}

export function Agent({ role }: { role: typeof TEAM[number] }) {
  return <i className={"desk-bot role-" + role.toLowerCase()} aria-hidden="true" />;
}

// Defer the three team sprites until the first frame of the demo.
export function useMotionSheets(started: boolean) {
  const flight = useSheets(FLIGHT, true);
  const team = useSheets(DEMO, started);
  return "release" + flight + team;
}

// Keep each still visible until its own animation is available.
function useSheets(sheets: string[], active: boolean) {
  const [ready, setReady] = useState("");
  useEffect(() => {
    if (!active || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const images = sheets.map(sheet => {
      const image = new Image();
      image.onload = () => setReady(previous => previous + " " + sheet);
      image.src = "/illustrations/" + sheet + ".webp";
      return image;
    });
    return () => {
      for (const image of images) image.onload = null;
    };
  }, [active, sheets]);
  return ready;
}
