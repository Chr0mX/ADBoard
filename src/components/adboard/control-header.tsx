"use client";

import { Fragment, useEffect, useRef } from "react";
import { useVisibleSections, type DeskSection } from "@/components/adboard/desk/desk-context";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";
import { useEventAlerts } from "@/lib/events/client";
import { BrandLogo } from "@/components/brand/brand-logo";

/** The first system page: everything before it is a work area. */
const SYSTEM_FROM: DeskSection = "hosts";

interface ControlHeaderProps {
  onlineCount: number;
  totalCount: number;
  section: DeskSection;
  onSection: (section: DeskSection) => void;
}

export function ControlHeader({ onlineCount, totalCount, section, onSection }: ControlHeaderProps) {
  const session = useAgentSessionInfo();
  const sections = useVisibleSections();
  const alerts = useEventAlerts();
  const badge = section !== "events" && alerts.unseen > 0 ? alerts.unseen : 0;
  // If the tabs do not fit, the bar scrolls: keep the current tab in view.
  const navRef = useRef<HTMLElement>(null);
  useEffect(() => {
    const nav = navRef.current;
    // Only when the bar really overflows: scrolling an element into view also moves
    // the browser's keyboard starting point, which would skip the first tab stops.
    if (!nav || nav.scrollWidth <= nav.clientWidth + 1) return;
    const tab = nav.querySelector<HTMLElement>('[aria-current="page"]');
    if (tab) nav.scrollLeft = Math.max(0, tab.offsetLeft - (nav.clientWidth - tab.offsetWidth) / 2);
  }, [section]);
  return (
    <header className="relative z-10 flex shrink-0 flex-nowrap items-center gap-2 border-b border-[var(--pc-line)] px-3 py-1 sm:px-4">
      <h1 className="shrink-0 text-[var(--pc-ink)]" data-brand>
        <BrandLogo className="block h-6 w-auto" />
      </h1>

      {/* ~390px: native select — no horizontal scroll for seven sections */}
      <label className="min-w-0 flex-1 sm:hidden">
        <span className="sr-only">Section</span>
        <select
          data-section-select
          aria-label="Sections"
          value={section}
          onChange={(event) => onSection(event.target.value as DeskSection)}
          className="h-11 w-full min-w-0 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] px-2.5 text-sm text-[var(--pc-ink)]"
        >
          {sections.map((item) => (
            <option key={item.id} value={item.id}>
              {item.label}
              {item.id === "events" && badge > 0 ? ` (${badge} new)` : ""}
            </option>
          ))}
        </select>
      </label>

      <nav
        ref={navRef}
        aria-label="Sections"
        data-section-nav
        className="hidden min-w-0 flex-1 gap-1 overflow-x-auto sm:flex"
      >
        {sections.map((item) => (
          <Fragment key={item.id}>
          {/* Work areas first, then the system pages (the order is unchanged). */}
          {item.id === SYSTEM_FROM && <span aria-hidden className="mx-1.5 my-2 w-px shrink-0 bg-[var(--pc-line)]" />}
          <button
            type="button"
            data-section-tab={item.id}
            aria-current={section === item.id ? "page" : undefined}
            className={`relative inline-flex h-11 min-w-11 shrink-0 items-center justify-center rounded-md px-2.5 text-sm leading-5 pointer-fine:h-9 pointer-fine:min-w-0 ${
              section === item.id
                ? "font-semibold text-[var(--pc-ink)] after:absolute after:inset-x-2 after:bottom-0 after:h-0.5 after:rounded-full after:bg-[var(--pc-accent)] after:content-['']"
                : "text-[var(--pc-muted)] hover:bg-[var(--pc-accent-soft)] hover:text-[var(--pc-ink)]"
            }`}
            onClick={() => onSection(item.id)}
          >
            {item.label}
            {item.id === "events" && badge > 0 && (
              <span
                data-events-badge={badge}
                title={`${badge} new warning${badge === 1 ? "" : "s"} or error${badge === 1 ? "" : "s"}`}
                className="ml-1.5 inline-flex items-center gap-1 text-meta tabular-nums text-[var(--pc-muted)]"
              >
                <span
                  aria-hidden
                  className={`size-1.5 rounded-full ${alerts.worst === "warning" ? "bg-[var(--pc-caution)]" : "bg-[var(--pc-warn)]"}`}
                />
                {badge}
                <span className="sr-only"> new {badge === 1 ? "problem" : "problems"}</span>
              </span>
            )}
          </button>
          </Fragment>
        ))}
      </nav>
      <div className="flex shrink-0 items-center gap-2">
        <span
          className={`inline-block h-2 w-2 rounded-full ${
            onlineCount > 0 ? "bg-[var(--pc-signal)]" : "bg-[var(--pc-warn)]"
          }`}
          aria-hidden
        />
        <span className="text-xs text-[var(--pc-ink)]">
          <span className="sm:hidden">
            {onlineCount}/{totalCount}
          </span>
          <span className="hidden sm:inline">
            {onlineCount}/{totalCount} online
          </span>
        </span>
        {session.canSetPassword && (
          <button
            type="button"
            data-set-password
            onClick={session.openAccount}
            className="inline-flex h-11 items-center rounded-md px-2.5 text-sm text-[var(--pc-muted)] pointer-fine:h-9 hover:bg-[var(--pc-accent-soft)] hover:text-[var(--pc-ink)]"
          >
            Set password
          </button>
        )}
        {session.authRequired && (
          <>
            <button
              type="button"
              data-account
              onClick={session.openAccount}
              title="Change password"
              className="inline-flex h-11 items-center rounded-md px-2.5 text-sm text-[var(--pc-muted)] pointer-fine:h-9 hover:bg-[var(--pc-accent-soft)] hover:text-[var(--pc-ink)]"
            >
              {session.username ?? "Account"}
            </button>
            <button
              type="button"
              data-sign-out
              onClick={session.signOut}
              className="inline-flex h-11 items-center rounded-md px-2.5 text-sm text-[var(--pc-muted)] pointer-fine:h-9 hover:bg-[var(--pc-accent-soft)] hover:text-[var(--pc-ink)]"
            >
              Sign out
            </button>
          </>
        )}
      </div>
    </header>
  );
}
