import { useEffect, useState } from "react";

export const TEAM = ["Build", "Test", "Watch"] as const;
const SHEETS = ["guffy-flight", ...TEAM.map(role => "agent-" + role.toLowerCase() + "-motion")];

export function Guffy() {
  return <span className="bot-icon" aria-hidden="true" />;
}

export function Agent({ role }: { role: typeof TEAM[number] }) {
  return <i className={"desk-bot role-" + role.toLowerCase()} aria-hidden="true" />;
}

// Keep each still visible until its own animation is available.
export function useMotionSheets() {
  const [ready, setReady] = useState("release");
  useEffect(() => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const images = SHEETS.map(sheet => {
      const image = new Image();
      image.onload = () => setReady(previous => previous + " " + sheet);
      image.src = "/illustrations/" + sheet + ".webp";
      return image;
    });
    return () => {
      for (const image of images) image.onload = null;
    };
  }, []);
  return ready;
}
