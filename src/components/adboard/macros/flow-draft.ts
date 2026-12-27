"use client";

import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { agentBaseUrl } from "@/lib/api/auth";
import type { MacroTab } from "@/lib/macro/core";
import { addTab, patchTab } from "@/lib/macro/store";
import { newFlow } from "@/lib/macro/flow-core";
import type { Flow, FlowIssue } from "@/lib/macro/flow-types";
import { FlowRequestError, convertTab, validateFlow } from "@/lib/macro/flow";

/*
 * The studio edits a draft and saves it as one revision, so typing does not
 * fill the version history with every keystroke. Drafts are per tab and
 * survive moving between sections.
 */

const drafts = new Map<string, Flow>();
const listeners = new Set<() => void>();
const notify = () => listeners.forEach((listener) => listener());
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export interface FlowDraft {
  flow: Flow;
  dirty: boolean;
  edit: (change: (flow: Flow) => Flow) => void;
  save: () => void;
  discard: () => void;
}

export function useFlowDraft(tab: MacroTab): FlowDraft {
  const draft = useSyncExternalStore(subscribe, () => drafts.get(tab.id) ?? null, () => null);
  const current = () => drafts.get(tab.id) ?? tab.flow ?? newFlow();
  return {
    flow: draft ?? tab.flow ?? newFlow(),
    dirty: draft !== null,
    edit: (change) => {
      drafts.set(tab.id, change(current()));
      notify();
    },
    save: () => {
      const next = drafts.get(tab.id);
      if (!next) return;
      patchTab(tab.id, (t) => ({ ...t, steps: [], flow: { ...next, revision: (t.flow?.revision ?? 0) + 1 } }));
      drafts.delete(tab.id);
      notify();
    },
    discard: () => {
      drafts.delete(tab.id);
      notify();
    },
  };
}

/** The agent's verdict on the flow being edited (empty without an agent). */
export function useFlowIssues(flow: Flow): FlowIssue[] {
  const [result, setResult] = useState<{ of: string; issues: FlowIssue[] }>({ of: "", issues: [] });
  // With pictures in it a flow is a lot of text: not again for every frame of the page.
  const key = useMemo(() => JSON.stringify(flow), [flow]);
  useEffect(() => {
    if (agentBaseUrl() === null) return;
    let live = true;
    const timer = setTimeout(() => {
      validateFlow(JSON.parse(key) as Flow).then(
        (verdict) => live && setResult({ of: key, issues: verdict.issues }),
        // A Standard User may not ask; the run still checks.
        () => live && setResult({ of: key, issues: [] }),
      );
    }, 400);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [key]);
  return result.issues;
}

/** A new flow copy of an original macro (which stays as it is). Returns what to tell the person. */
export async function makeFlowCopy(tab: MacroTab): Promise<string> {
  try {
    const { flow, warnings } = await convertTab(tab);
    const copy = addTab({
      name: `${tab.name} flow`,
      reference: { ...tab.reference },
      stop: { ...tab.stop },
      orientation: tab.orientation,
      targetIds: [...tab.targetIds],
      ...(tab.group ? { group: tab.group } : {}),
      flow,
    });
    if (!copy) return "There is no room for another macro.";
    return [`Made “${copy.name}”; “${tab.name}” is unchanged.`, ...warnings].join(" ");
  } catch (error) {
    const refused = error instanceof FlowRequestError ? error.refused : [];
    return refused.length ? `Not converted. ${refused.join("; ")}.` : error instanceof Error ? error.message : "Could not make a flow copy.";
  }
}
