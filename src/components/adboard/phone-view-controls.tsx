"use client";

import { Search, X } from "lucide-react";
import type { ReactNode } from "react";
import { fieldClass } from "@/components/adboard/desk/access-ui";
import type { PhoneViewState } from "@/hooks/use-phone-view";
import { GROUPINGS, SORTS, WITHOUT_GROUP, type Choice, type PhoneView } from "@/lib/devices/phone-view";
import { cn } from "@/lib/utils";

const ANY: Choice = { id: "", name: "Any" };

function Pick({
  label,
  name,
  value,
  choices,
  onPick,
}: {
  label: string;
  name: keyof PhoneView;
  value: string;
  choices: Choice[];
  onPick: (patch: Partial<PhoneView>) => void;
}) {
  return (
    <label className="flex min-w-0 flex-col gap-1 text-meta text-[var(--pc-muted)]">
      {label}
      <select
        value={value}
        onChange={(event) => onPick({ [name]: event.target.value })}
        className={cn(fieldClass, "w-full px-2 text-xs", value && choices[0] === ANY && "border-[var(--pc-accent)]")}
        data-phone-view={name}
      >
        {choices.map((choice) => (
          <option key={choice.id} value={choice.id}>
            {choice.name}
          </option>
        ))}
      </select>
    </label>
  );
}

const entries = (names: Record<string, string>): Choice[] => Object.entries(names).map(([id, name]) => ({ id, name }));

/** Filters, order and headings. A filter that has only one possible answer is not asked. */
export function PhoneViewFields({ state, className }: { state: PhoneViewState; className?: string }) {
  const { view, choices, change } = state;
  return (
    <div className={cn("grid grid-cols-2 gap-2", className)} data-phone-view-fields>
      {(choices.statuses.length > 1 || view.status) && (
        <Pick
          label="Status"
          name="status"
          value={view.status}
          // One chosen earlier that no phone has now is still listed, or the box could not show it.
          choices={[
            ANY,
            ...choices.statuses,
            ...(view.status && !choices.statuses.some((s) => s.id === view.status) ? [{ id: view.status, name: `${view.status[0].toUpperCase()}${view.status.slice(1)} (none now)` }] : []),
          ]}
          onPick={change}
        />
      )}
      {choices.groups.length > 0 && (
        <Pick label="Group" name="group" value={view.group} choices={[ANY, ...choices.groups, { id: WITHOUT_GROUP, name: "No group" }]} onPick={change} />
      )}
      {choices.tags.length > 0 && <Pick label="Tag" name="tag" value={view.tag} choices={[ANY, ...choices.tags]} onPick={change} />}
      {choices.hosts.length > 1 && <Pick label="Computer" name="host" value={view.host} choices={[ANY, ...choices.hosts]} onPick={change} />}
      {choices.platforms.length > 1 && <Pick label="Android or iPhone" name="platform" value={view.platform} choices={[ANY, ...choices.platforms]} onPick={change} />}
      {choices.kinds.length > 1 && <Pick label="Kind" name="kind" value={view.kind} choices={[ANY, ...choices.kinds]} onPick={change} />}
      <Pick label="Sort by" name="sort" value={view.sort} choices={entries(SORTS)} onPick={change} />
      <Pick label="Group by" name="groupBy" value={view.groupBy} choices={entries(GROUPINGS)} onPick={change} />
    </div>
  );
}

export function PhoneSearch({ state, className }: { state: PhoneViewState; className?: string }) {
  return (
    <div className={cn("relative min-w-0", className)}>
      <Search aria-hidden className="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-[var(--pc-muted)]" />
      <input
        type="text"
        inputMode="search"
        enterKeyHint="search"
        value={state.search}
        onChange={(event) => state.setSearch(event.target.value)}
        onKeyDown={(event) => {
          if (event.key !== "Escape" || !state.search) return;
          // First Escape empties the box; the sheet around it stays open.
          event.stopPropagation();
          state.setSearch("");
        }}
        placeholder="Search phones"
        aria-label="Search phones by name, model, serial or address"
        spellCheck={false}
        autoCapitalize="off"
        autoCorrect="off"
        className={cn(fieldClass, "w-full pl-8", state.search && "pr-11 pointer-fine:pr-9")}
        data-phone-search
      />
      {state.search && (
        <button
          type="button"
          aria-label="Clear the search"
          onClick={() => state.setSearch("")}
          className="absolute inset-y-0 right-0 flex w-11 items-center justify-center text-[var(--pc-muted)] hover:text-[var(--pc-ink)] pointer-fine:w-9"
        >
          <X className="size-3.5" aria-hidden />
        </button>
      )}
    </div>
  );
}

/** "3 of 5 phones shown", with the way back. Nothing while every phone is shown. `children`: what else to say about it. */
export function PhonesShown({ state, children, className }: { state: PhoneViewState; children?: ReactNode; className?: string }) {
  if (!state.narrowed) return null;
  return (
    <p className={cn("flex min-w-0 flex-wrap items-center gap-x-2 text-meta text-[var(--pc-muted)]", className)} role="status" data-phones-shown={state.shown.length}>
      <span>
        {state.shown.length === 0 ? "No phone matches." : `${state.shown.length} of ${state.total} shown.`} {children}
      </span>
      <button
        type="button"
        onClick={state.showAll}
        className="min-h-6 shrink-0 rounded text-[var(--pc-ink)] underline underline-offset-2 focus-visible:outline-2 focus-visible:outline-[var(--pc-accent)] pointer-coarse:min-h-11 pointer-coarse:min-w-11"
        data-phones-show-all
      >
        Show all
      </button>
    </p>
  );
}
