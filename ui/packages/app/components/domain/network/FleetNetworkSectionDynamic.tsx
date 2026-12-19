"use client";

import nextDynamic from "next/dynamic";

const FleetNetworkSectionDynamic = nextDynamic(
  () => import("./FleetNetworkSection").then(module => module.FleetNetworkSection),
  { ssr: false },
);

export default FleetNetworkSectionDynamic;
