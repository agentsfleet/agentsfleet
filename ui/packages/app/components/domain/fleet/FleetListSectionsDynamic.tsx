"use client";

import nextDynamic from "next/dynamic";

const FleetListSectionsDynamic = nextDynamic(
  () => import("./FleetListSections").then(module => module.FleetListSections),
  { ssr: false },
);

export default FleetListSectionsDynamic;
