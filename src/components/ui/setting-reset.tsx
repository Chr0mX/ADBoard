"use client";

import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

/**
 * A setting, and under it the way back when it is not on its default any more. Nothing shows while it is.
 * `name` completes "Reset …" for a screen reader; `to` is what the default is, in the words the setting uses.
 */
export function SettingReset({
  changed,
  name,
  to,
  onReset,
  disabled,
  inset = false,
  children,
}: {
  changed: boolean;
  name: string;
  to: string;
  onReset: () => void;
  disabled?: boolean;
  /** Around a switch row, whose text is set in a little. */
  inset?: boolean;
  children?: ReactNode;
}) {
  if (!changed && !children) return null;
  return (
    <div className="flex min-w-0 flex-col">
      {children}
      {changed && (
        <p className={cn("flex flex-wrap items-center gap-x-2 text-meta text-[var(--pc-muted)]", inset && "px-2 pb-1")} data-setting-changed={name}>
          <span>Changed. The default is {to}.</span>
          <button
            type="button"
            disabled={disabled}
            aria-label={`Reset ${name} to the default, ${to}`}
            onClick={onReset}
            className="min-h-6 rounded text-[var(--pc-ink)] underline underline-offset-2 focus-visible:outline-2 focus-visible:outline-[var(--pc-accent)] disabled:opacity-45 pointer-coarse:min-h-11 pointer-coarse:min-w-11"
            data-setting-reset={name}
          >
            Reset
          </button>
        </p>
      )}
    </div>
  );
}
