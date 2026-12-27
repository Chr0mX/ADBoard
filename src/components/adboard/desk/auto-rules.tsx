"use client";

import { useCallback, useEffect, useState } from "react";
import { Pencil, Trash2 } from "lucide-react";
import { Checkbox } from "@/components/ui/checkbox";
import { Switch, SwitchRow } from "@/components/ui/switch";
import { ConfirmDialog, EmptyState, TargetChecks } from "@/components/adboard/desk/bits";
import { useDesk } from "@/components/adboard/desk/desk-context";
import { fieldClass, NoteLine, when, type Note } from "@/components/adboard/desk/notification-channels";
import { IconButton } from "@/components/adboard/macros/fields";
import { listGroups, type GroupInfo } from "@/lib/api/admin";
import { NO_AGENT, hasAgent } from "@/lib/events/client";
import { fetchRules, saveRules, type RulesState, type RuleStanding } from "@/lib/events/rules";
import { ACTION_LABEL, PAUSES, TRIGGER_LABEL, actionsFor, defaultRuleName, describeRule, describeScope, pauseLabel, ruleProblem, type Rule, type RuleAction } from "@/lib/events/settings-core";
import { cn } from "@/lib/utils";

const labelClass = "flex min-w-0 flex-col gap-1 text-xs text-[var(--pc-muted)]";

function newRule(): Rule {
  return {
    id: `rule-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
    name: "",
    enabled: true,
    trigger: { kind: "app.crashed", devices: [], groups: [] },
    action: { type: "relaunch" },
    cooldownSecs: 300,
    maxPerHour: 5,
  };
}

/** Settings → Automatic actions: when something happens to a phone, ADBoard does one thing about it. */
export function AutoRulesBody() {
  const { devices } = useDesk();
  const agent = hasAgent();
  const [state, setState] = useState<RulesState | null>(null);
  const [groups, setGroups] = useState<GroupInfo[]>([]);
  const [draft, setDraft] = useState<Rule | null>(null);
  const [removing, setRemoving] = useState<Rule | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<Note | null>(null);

  const load = useCallback(() => fetchRules().then(setState, (error: unknown) => setNote({ ok: false, text: error instanceof Error ? error.message : "Could not load the rules" })), []);
  useEffect(() => {
    if (!agent) return;
    const first = setTimeout(() => {
      void load();
      // Without accounts there are no groups to choose from.
      listGroups().then((list) => setGroups(list.groups), () => {});
    }, 0);
    // "Last run" moves while the page is open.
    const timer = setInterval(() => {
      if (document.visibilityState === "visible") void load();
    }, 15_000);
    return () => {
      clearTimeout(first);
      clearInterval(timer);
    };
  }, [agent, load]);

  const save = async (change: { enabled?: boolean; rules?: Rule[] }) => {
    setBusy(true);
    setNote(null);
    try {
      setState(await saveRules(change));
      return true;
    } catch (error) {
      setNote({ ok: false, text: error instanceof Error ? error.message : "Could not save" });
      return false;
    } finally {
      setBusy(false);
    }
  };

  if (!agent) return <p className="text-xs text-[var(--pc-muted)]">{NO_AGENT}.</p>;
  if (!state) return <NoteLine note={note ?? { ok: true, text: "Loading…" }} />;
  const { rules, scripts, limits } = state;

  return (
    <div className="@container flex flex-col gap-3" data-auto-rules>
      <SwitchRow
        label="Automatic actions"
        description="Off: no rule runs, whatever its own switch says. Every action is written to Events."
        checked={state.enabled}
        disabled={busy}
        onChange={(event) => void save({ enabled: event.target.checked })}
        data-rules-enabled
      />
      {rules.length === 0 && !draft && (
        <EmptyState
          title="No rules yet."
          action={
            <button type="button" className="pc-toggle pc-toggle-md" onClick={() => setDraft(newRule())} data-rule-add>
              Add a rule
            </button>
          }
        >
          For example: when a game crashes, open it again.
        </EmptyState>
      )}
      {rules.length > 0 && (
        <ul className="flex flex-col divide-y divide-[var(--pc-line)] border-y border-[var(--pc-line)]" data-rule-list>
          {rules.map((rule) => (
            <li key={rule.id} className="flex items-center gap-3 py-2" data-rule={rule.id}>
              <Switch
                checked={rule.enabled}
                disabled={busy}
                aria-label={`Turn on ${rule.name}`}
                onChange={() => void save({ rules: rules.map((r) => (r.id === rule.id ? { ...r, enabled: !r.enabled } : r)) })}
              />
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="truncate text-sm text-[var(--pc-ink)]">{rule.name}</span>
                <span className="text-meta text-[var(--pc-muted)]">
                  {describeRule(rule, scripts)}. {describeScope(rule, devices, groups)}. At most {rule.maxPerHour} an hour, {pauseLabel(rule.cooldownSecs)} apart.
                </span>
                <Standing standing={state.status[rule.id]} />
              </span>
              <IconButton label={`Edit ${rule.name}`} onClick={() => setDraft(rule)} disabled={busy}>
                <Pencil className="size-4" />
              </IconButton>
              <IconButton label={`Delete ${rule.name}`} tone="danger" onClick={() => setRemoving(rule)} disabled={busy}>
                <Trash2 className="size-4" />
              </IconButton>
            </li>
          ))}
        </ul>
      )}
      {draft ? (
        <RuleForm
          key={draft.id}
          rule={draft}
          groups={groups}
          state={state}
          busy={busy}
          onCancel={() => setDraft(null)}
          onSave={async (next) => {
            const known = rules.some((r) => r.id === next.id);
            if (await save({ rules: known ? rules.map((r) => (r.id === next.id ? next : r)) : [...rules, next] })) setDraft(null);
          }}
        />
      ) : (
        rules.length > 0 &&
        rules.length < limits.maxRules && (
          <button type="button" className="pc-toggle pc-toggle-md self-start" disabled={busy} onClick={() => setDraft(newRule())} data-rule-add>
            Add a rule
          </button>
        )
      )}
      <NoteLine note={note} data-rules-note />
      {removing && (
        <ConfirmDialog
          title={`Delete “${removing.name}”?`}
          body="The rule stops at once. What it did stays in Events."
          confirmLabel="Delete"
          busy={busy}
          onCancel={() => setRemoving(null)}
          onConfirm={() => void save({ rules: rules.filter((r) => r.id !== removing.id) }).then(() => setRemoving(null))}
        />
      )}
    </div>
  );
}

function Standing({ standing }: { standing: RuleStanding | undefined }) {
  if (!standing || (!standing.lastAt && !standing.runsHour && !standing.capped)) return null;
  return (
    <span className="text-meta text-[var(--pc-muted)]" data-rule-standing>
      {standing.lastAt ? (
        <>
          Last run {when(standing.lastAt)}
          {standing.lastPhone ? ` on ${standing.lastPhone}` : ""}
          {standing.lastOk === false && <span className="text-[var(--pc-warn)]">, failed</span>}
        </>
      ) : (
        "Ran before ADBoard was restarted"
      )}
      {standing.runsHour > 0 && `, ${standing.runsHour} in the last hour`}
      {standing.capped > 0 && <span className="text-[var(--pc-caution-text)]">, stopped by its hourly limit {standing.capped === 1 ? "once" : `${standing.capped} times`}</span>}
    </span>
  );
}

function RuleForm({
  rule,
  groups,
  state,
  busy,
  onCancel,
  onSave,
}: {
  rule: Rule;
  groups: GroupInfo[];
  state: RulesState;
  busy: boolean;
  onCancel: () => void;
  onSave: (rule: Rule) => Promise<void>;
}) {
  const { devices } = useDesk();
  const [draft, setDraft] = useState(rule);
  const [some, setSome] = useState(rule.trigger.devices.length + rule.trigger.groups.length > 0);
  const { trigger, action } = draft;
  const setTrigger = (change: Partial<Rule["trigger"]>) => setDraft((d) => ({ ...d, trigger: { ...d.trigger, ...change } }));
  const setAction = (next: RuleAction) => setDraft((d) => ({ ...d, action: next }));
  const pickAction = (type: RuleAction["type"]): RuleAction => (type === "runScript" ? { type, scriptId: state.scripts[0]?.id ?? "" } : { type });
  const actions = actionsFor(trigger.kind);
  const nobody = some && trigger.devices.length + trigger.groups.length === 0;
  const problem = nobody ? "Tick at least one phone or group." : ruleProblem(draft);
  const pauses = PAUSES.some((p) => p.secs === draft.cooldownSecs) ? PAUSES : [...PAUSES, { secs: draft.cooldownSecs, label: pauseLabel(draft.cooldownSecs) }].sort((a, b) => a.secs - b.secs);

  return (
    <form
      className="flex flex-col gap-3 rounded-xl border border-[var(--pc-line)] p-3"
      data-rule-form
      onSubmit={(event) => {
        event.preventDefault();
        if (problem) return;
        void onSave({
          ...draft,
          name: draft.name.trim() || defaultRuleName(draft, state.scripts),
          trigger: some ? trigger : { ...trigger, devices: [], groups: [] },
        });
      }}
    >
      <label className={labelClass}>
        Name (optional)
        <input value={draft.name} maxLength={60} onChange={(e) => setDraft({ ...draft, name: e.target.value })} className={cn(fieldClass, "w-full")} placeholder="Open the game again" data-rule-name />
      </label>
      <div className="grid gap-3 @md:grid-cols-2">
        <label className={labelClass}>
          When
          <select
            value={trigger.kind}
            onChange={(e) => {
              const kind = e.target.value;
              setDraft((d) => ({
                ...d,
                trigger: { ...d.trigger, kind, package: kind === "app.crashed" ? d.trigger.package : undefined },
                action: actionsFor(kind).includes(d.action.type) ? d.action : pickAction(actionsFor(kind)[0]),
              }));
            }}
            className={cn(fieldClass, "w-full")}
            data-rule-trigger
          >
            {state.triggers.map((kind) => (
              <option key={kind} value={kind}>
                {TRIGGER_LABEL[kind] ?? kind}
              </option>
            ))}
          </select>
        </label>
        <label className={labelClass}>
          Do this
          <select value={action.type} onChange={(e) => setAction(pickAction(e.target.value as RuleAction["type"]))} className={cn(fieldClass, "w-full")} data-rule-action>
            {actions.map((type) => (
              <option key={type} value={type}>
                {ACTION_LABEL[type]}
              </option>
            ))}
          </select>
        </label>
        {trigger.kind === "app.crashed" && (
          <label className={labelClass}>
            Only this app (optional)
            <input value={trigger.package ?? ""} onChange={(e) => setTrigger({ package: e.target.value.trim() || undefined })} spellCheck={false} placeholder="com.example.game" className={cn(fieldClass, "w-full font-mono")} data-rule-package />
          </label>
        )}
        {action.type === "relaunch" && (
          <label className={labelClass}>
            {trigger.kind === "app.crashed" ? "App to open (empty: the one that crashed)" : "App to open"}
            <input value={action.package ?? ""} onChange={(e) => setAction({ type: "relaunch", package: e.target.value.trim() || undefined })} spellCheck={false} placeholder="com.example.game" className={cn(fieldClass, "w-full font-mono")} data-rule-relaunch />
          </label>
        )}
        {action.type === "runScript" && (
          <label className={labelClass}>
            Script
            <select value={action.scriptId} onChange={(e) => setAction({ type: "runScript", scriptId: e.target.value })} className={cn(fieldClass, "w-full")} data-rule-script>
              {!state.scripts.some((s) => s.id === action.scriptId) && <option value={action.scriptId}>{state.scripts.length ? "Choose a script" : "No saved scripts yet"}</option>}
              {state.scripts.map((script) => (
                <option key={script.id} value={script.id}>
                  {script.name}
                </option>
              ))}
            </select>
          </label>
        )}
        <label className={labelClass}>
          Pause between two runs on a phone
          <select value={draft.cooldownSecs} onChange={(e) => setDraft({ ...draft, cooldownSecs: Number(e.target.value) })} className={cn(fieldClass, "w-full")} data-rule-cooldown>
            {pauses.map((p) => (
              <option key={p.secs} value={p.secs}>
                {p.label}
              </option>
            ))}
          </select>
        </label>
        <label className={labelClass}>
          Most runs an hour on a phone
          <select value={draft.maxPerHour} onChange={(e) => setDraft({ ...draft, maxPerHour: Number(e.target.value) })} className={cn(fieldClass, "w-full")} data-rule-max>
            {Array.from({ length: state.limits.maxPerHour }, (_, i) => i + 1).map((n) => (
              <option key={n} value={n}>
                {n}
              </option>
            ))}
          </select>
        </label>
      </div>
      <fieldset className="flex flex-col gap-1">
        <legend className="mb-1 text-xs text-[var(--pc-muted)]">Phones</legend>
        <div className="pc-segmented self-start" role="radiogroup" aria-label="Phones">
          {[false, true].map((only) => (
            <label key={String(only)} className="pc-segment px-4 text-sm">
              <input type="radio" name="rule-phones" className="sr-only" checked={some === only} onChange={() => setSome(only)} data-rule-scope={only ? "some" : "all"} />
              {only ? "Only these" : "Every phone"}
            </label>
          ))}
        </div>
        {some && (
          <div className="mt-1 flex flex-col gap-2">
            {groups.length > 0 && (
              <fieldset className="flex flex-col gap-1">
                <legend className="mb-1 text-meta text-[var(--pc-muted)]">Groups (also phones added to them later)</legend>
                {groups.map((group) => (
                  <label key={group.id} className="pc-choice-row">
                    <Checkbox
                      checked={trigger.groups.includes(group.id)}
                      onChange={() => setTrigger({ groups: trigger.groups.includes(group.id) ? trigger.groups.filter((g) => g !== group.id) : [...trigger.groups, group.id] })}
                    />
                    <span className="font-medium">{group.name}</span>
                    <span className="ml-auto text-meta text-[var(--pc-muted)]">
                      {group.memberCount} phone{group.memberCount === 1 ? "" : "s"}
                    </span>
                  </label>
                ))}
              </fieldset>
            )}
            <TargetChecks devices={devices} checked={new Set(trigger.devices)} onChange={(next) => setTrigger({ devices: [...next] })} compare={false} />
          </div>
        )}
      </fieldset>
      {action.type === "pauseMacro" && <p className="text-xs text-[var(--pc-muted)]">Stops the macro on every phone that plays it. Turn its schedules on again in Macros.</p>}
      {action.type === "reconnectAdb" && <p className="text-xs text-[var(--pc-muted)]">Helps a phone that ADB still knows. A phone that was unplugged stays away until it is plugged in.</p>}
      <div className="flex flex-wrap items-center gap-2">
        <button type="submit" className="pc-toggle pc-toggle-md" disabled={busy || Boolean(problem)} data-rule-save>
          Save rule
        </button>
        <button type="button" className="pc-toggle pc-toggle-md" onClick={onCancel}>
          Cancel
        </button>
        {problem && <span className="text-xs text-[var(--pc-muted)]" data-rule-problem>{problem}</span>}
      </div>
    </form>
  );
}
