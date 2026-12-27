"use client";

import { useEffect, useRef, type HTMLAttributes, type KeyboardEvent } from "react";
import { nextIndex } from "@/lib/ui/roving";

const ROLES = {
  radio: { group: "radiogroup", item: "radio", chosen: "aria-checked" },
  tabs: { group: "tablist", item: "tab", chosen: "aria-selected" },
  list: { group: "listbox", item: "option", chosen: "aria-selected" },
} as const;

/**
 * Buttons of which one is chosen: radio buttons, tabs or a list. The buttons say what they are (`role`) and which is
 * chosen (`aria-checked` or `aria-selected`); this gives the group its keyboard. Tab stops once, at the chosen one. The
 * arrows, Home and End move and choose. With `confirm` they only move, and Space or Enter chooses: for a choice that acts
 * on phones the moment it is made.
 */
export function ChoiceGroup({
  kind = "radio",
  label,
  confirm = false,
  children,
  ...rest
}: {
  kind?: keyof typeof ROLES;
  label: string;
  confirm?: boolean;
} & Omit<HTMLAttributes<HTMLDivElement>, "role" | "aria-label" | "onKeyDown" | "onFocus" | "onBlur"> & { [data: `data-${string}`]: string | undefined }) {
  const group = useRef<HTMLDivElement>(null);
  const { group: role, item, chosen } = ROLES[kind];

  const items = () => Array.from(group.current?.querySelectorAll<HTMLButtonElement>(`[role="${item}"]`) ?? []);
  /** Makes `stop`, or else the chosen item, the one Tab goes to. */
  const settle = (stop?: Element | null) => {
    const all = items();
    const usable = all.filter((button) => !button.disabled);
    const at = usable.find((button) => button === stop) ?? usable.find((button) => button.getAttribute(chosen) === "true") ?? usable[0];
    for (const button of all) button.tabIndex = button === at ? 0 : -1;
  };
  // The items are the caller's, so what they became is read after every render.
  useEffect(() => settle(document.activeElement));

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const usable = items().filter((button) => !button.disabled);
    const now = usable.indexOf(event.target as HTMLButtonElement);
    const next = now < 0 ? null : nextIndex(event.key, now, usable.length);
    if (next === null) return;
    event.preventDefault();
    usable[next].focus();
    if (!confirm) usable[next].click();
  };

  return (
    <div
      {...rest}
      ref={group}
      role={role}
      aria-label={label}
      onKeyDown={onKeyDown}
      onFocus={(event) => settle(event.target)}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget)) settle();
      }}
    >
      {children}
    </div>
  );
}
