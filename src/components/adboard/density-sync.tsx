"use client";

import { usePathname } from "next/navigation";
import { useEffect } from "react";
import { useStoredString } from "@/hooks/use-stored-flag";
import { DENSITY_KEY, densityFor } from "@/lib/ui/density";

/** Keeps `data-density` on <html> equal to the saved choice. The first paint is handled by the small script in layout.tsx. */
export function DensitySync() {
  const [stored] = useStoredString(DENSITY_KEY);
  const density = densityFor(usePathname() ?? "/", stored);
  useEffect(() => {
    const root = document.documentElement;
    if (density === "comfortable") delete root.dataset.density;
    else root.dataset.density = density;
  }, [density]);
  return null;
}
