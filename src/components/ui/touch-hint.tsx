import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

/** What a mouse reads by hovering, as a line of text on screens where nothing can hover (phones and tablets). */
export function TouchHint({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <span className={cn("hidden text-meta leading-snug text-[var(--pc-muted)] [@media(hover:none)]:block", className)} data-touch-hint>
      {children}
    </span>
  );
}
