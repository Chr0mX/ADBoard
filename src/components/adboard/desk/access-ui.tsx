"use client";

import { useEffect, useId, useRef, type ReactNode } from "react";
import { useBackCloses } from "@/hooks/use-back-closes";
import { useFocusTrap } from "@/hooks/use-focus-trap";
import { ChoiceGroup } from "@/components/ui/choice-group";
import { phoneSheetProps } from "@/components/ui/body-portal";
import { createPortal } from "react-dom";
import { Check, Eye, ShieldCheck } from "lucide-react";
import { cn } from "@/lib/utils";
import {
  GROUP_COLORS,
  GROUP_COLOR_NAMES,
  LEVEL_LABEL,
  LEVELS,
  ROLE_LABEL,
  readableOn,
  type GroupRef,
  type Level,
  type Role,
  type UserStatus,
} from "@/lib/access/access-core";

/** The same look as the cards on the Settings page. */
export const CARD = "flex min-w-0 flex-col gap-2 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4";

export const fieldClass =
  "h-11 min-h-11 min-w-0 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] px-3 text-sm text-[var(--pc-ink)] outline-none focus-visible:border-[var(--pc-accent)] pointer-fine:h-9 pointer-fine:min-h-9";

/** A group as a tag: its colour as a dot and a tint, the name in the normal text colour so it reads on any theme. */
export function GroupBadge({ group, className }: { group: GroupRef; className?: string }) {
  return (
    <span
      data-group-badge={group.id}
      title={`Group: ${group.name}`}
      className={cn("inline-flex max-w-full items-center gap-1.5 rounded-full border px-2 py-0.5 text-meta text-[var(--pc-ink)]", className)}
      style={{
        borderColor: `color-mix(in srgb, ${group.color} 55%, transparent)`,
        backgroundColor: `color-mix(in srgb, ${group.color} 16%, transparent)`,
      }}
    >
      <span aria-hidden className="size-2 shrink-0 rounded-full" style={{ backgroundColor: group.color }} />
      <span className="min-w-0 truncate">{group.name}</span>
    </span>
  );
}

export function GroupBadges({ groups, className }: { groups: readonly GroupRef[]; className?: string }) {
  if (groups.length === 0) return null;
  return (
    <span data-card-groups className={cn("flex min-w-0 flex-wrap gap-1", className)}>
      {groups.map((group) => (
        <GroupBadge key={group.id} group={group} />
      ))}
    </span>
  );
}

const LEVEL_TONE: Record<Level, string> = {
  none: "text-[var(--pc-muted)]",
  view: "text-[var(--pc-muted)]",
  control: "text-[var(--pc-ink)]",
  admin: "text-[var(--pc-signal)]",
};

/** What a person may do on a phone, as a small badge. */
export function LevelBadge({ level, className }: { level: Level; className?: string }) {
  return (
    <span
      data-level={level}
      className={cn("inline-flex shrink-0 items-center gap-1 rounded-full border border-[var(--pc-line)] px-2 py-0.5 text-meta", LEVEL_TONE[level], className)}
    >
      {level === "view" && <Eye className="size-3" aria-hidden />}
      {level === "admin" && <ShieldCheck className="size-3" aria-hidden />}
      {LEVEL_LABEL[level]}
    </span>
  );
}

export function RoleBadge({ role }: { role: Role }) {
  return (
    <span
      data-role={role}
      className={cn(
        "inline-flex shrink-0 items-center gap-1 rounded-full border px-2 py-0.5 text-meta",
        role === "global_admin" ? "border-[var(--pc-accent)] text-[var(--pc-accent)]" : "border-[var(--pc-line)] text-[var(--pc-muted)]",
      )}
    >
      {role === "global_admin" && <ShieldCheck className="size-3" aria-hidden />}
      {ROLE_LABEL[role]}
    </span>
  );
}

export function StatusBadge({ status }: { status: UserStatus }) {
  return (
    <span data-status={status} className={cn("inline-flex shrink-0 items-center gap-1.5 text-meta", status === "active" ? "text-[var(--pc-signal)]" : "text-[var(--pc-muted)]")}>
      <span aria-hidden className={cn("size-1.5 rounded-full", status === "active" ? "bg-[var(--pc-signal)]" : "bg-[var(--pc-muted)]")} />
      {status === "active" ? "Active" : "Disabled"}
    </span>
  );
}

/** A level picker. `inherit` adds a first choice that clears what was set (for example "Follow groups"). */
export function LevelSelect({
  value,
  onChange,
  inheritLabel,
  disabled,
  label,
  levels = LEVELS,
}: {
  value: Level | null;
  onChange: (value: Level | null) => void;
  inheritLabel?: string;
  disabled?: boolean;
  label: string;
  /** The choices offered (a group has no explicit "No Access": not being granted is the same thing). */
  levels?: readonly Level[];
}) {
  return (
    <select
      aria-label={label}
      value={value ?? "inherit"}
      disabled={disabled}
      onChange={(event) => onChange(event.target.value === "inherit" ? null : (event.target.value as Level))}
      className={cn(fieldClass, "px-2")}
    >
      {inheritLabel && <option value="inherit">{inheritLabel}</option>}
      {levels.map((level) => (
        <option key={level} value={level}>
          {LEVEL_LABEL[level]}
        </option>
      ))}
    </select>
  );
}

/** A modal like the account dialog: Escape closes it, the backdrop does not (so a half-filled form is not lost). */
export function ModalFrame({
  title,
  onClose,
  children,
  wide = false,
  footer,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
  wide?: boolean;
  footer?: ReactNode;
}) {
  const titleId = useId();
  const frame = useRef<HTMLElement>(null);
  useFocusTrap(frame);
  useBackCloses(onClose);
  useEffect(() => {
    frame.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      // A confirmation opened on top handles its own Escape first.
      if (document.querySelector("[data-confirm-open]")) return;
      event.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);
  // On the document body, not inside the page: the page and the mobile navigation sit in their own stacking layers.
  if (typeof document === "undefined") return null;
  return createPortal(
    <div role="dialog" aria-modal="true" aria-labelledby={titleId} data-access-dialog className="fixed inset-0 z-[var(--z-modal)] flex items-center justify-center bg-black/60 p-3 sm:p-4" {...phoneSheetProps()}>
      <section
        ref={frame}
        tabIndex={-1}
        className={cn(
          "flex max-h-[calc(100dvh-1.5rem)] w-full flex-col gap-4 overflow-y-auto rounded-2xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4 shadow-lg outline-none sm:p-6",
          wide ? "max-w-2xl" : "max-w-lg",
        )}
      >
        <div className="flex items-start justify-between gap-3">
          <h2 id={titleId} className="font-display text-xl font-semibold text-[var(--pc-ink)]">
            {title}
          </h2>
          <button type="button" onClick={onClose} aria-label="Close" className="pc-toggle pc-toggle-sm shrink-0">
            Close
          </button>
        </div>
        {children}
        {footer && <div className="flex flex-wrap justify-end gap-2">{footer}</div>}
      </section>
    </div>,
    document.body,
  );
}

/** One labelled block inside a dialog or card. */
export function Block({ title, help, children }: { title: string; help?: ReactNode; children: ReactNode }) {
  return (
    <section className="flex min-w-0 flex-col gap-2">
      <h3 className="text-sm font-medium text-[var(--pc-ink)]">{title}</h3>
      {help && <p className="text-xs text-[var(--pc-muted)]">{help}</p>}
      {children}
    </section>
  );
}

export function Labelled({ label, children, htmlFor }: { label: string; children: ReactNode; htmlFor?: string }) {
  return (
    <label htmlFor={htmlFor} className="flex min-w-0 flex-col gap-1 text-sm text-[var(--pc-muted)]">
      {label}
      {children}
    </label>
  );
}

/** A status line under a form: green for what happened, the warning colour for what went wrong. */
export function Note({ message }: { message: { text: string; bad: boolean } | null }) {
  if (!message) return null;
  return (
    <p role={message.bad ? "alert" : "status"} className={cn("text-sm", message.bad ? "text-[var(--pc-warn)]" : "text-[var(--pc-signal)]")}>
      {message.text}
    </p>
  );
}

/** Pick one of a few colours for a group. */
export function ColorPicker({ value, onChange }: { value: string; onChange: (color: string) => void }) {
  return (
    <ChoiceGroup label="Group colour" className="flex flex-wrap gap-2">
      {GROUP_COLORS.map((color) => (
        <button
          key={color}
          type="button"
          role="radio"
          aria-checked={value.toLowerCase() === color}
          aria-label={GROUP_COLOR_NAMES[color]}
          onClick={() => onChange(color)}
          className="flex size-9 items-center justify-center rounded-full border border-[var(--pc-line)] outline-none focus-visible:ring-2 focus-visible:ring-[var(--pc-accent)]"
          style={{ backgroundColor: color }}
        >
          {value.toLowerCase() === color && <Check className="size-4" style={{ color: readableOn(color) }} aria-hidden />}
        </button>
      ))}
    </ChoiceGroup>
  );
}
