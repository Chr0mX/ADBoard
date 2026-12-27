import { agentBaseUrl, agentFetch } from "@/lib/api/auth";
import { responseError } from "@/lib/api/http-error";
import { NO_AGENT } from "@/lib/events/client";
import type { Rule } from "@/lib/events/settings-core";

/** Automatic actions, kept and carried out by ADBoard (`/api/rules`, Global Admin only). */

export interface RuleStanding {
  lastAt?: number;
  lastOk?: boolean;
  lastPhone?: string;
  /** Runs in the last hour, on all phones. */
  runsHour: number;
  /** Times the hourly limit stopped it since ADBoard started. */
  capped: number;
}

export interface RulesState {
  enabled: boolean;
  rules: Rule[];
  status: Record<string, RuleStanding>;
  triggers: string[];
  scripts: Array<{ id: string; name: string }>;
  limits: { minCooldownSecs: number; maxCooldownSecs: number; maxPerHour: number; maxRules: number };
}

async function call(init?: RequestInit): Promise<RulesState> {
  const base = agentBaseUrl();
  if (base === null) throw new Error(NO_AGENT);
  const res = await agentFetch(`${base}/api/rules`, { cache: "no-store", ...init });
  if (!res.ok) throw await responseError(res, "ADBoard did not take the rules");
  return (await res.json()) as RulesState;
}

export const fetchRules = () => call();

export const saveRules = (change: { enabled?: boolean; rules?: Rule[] }) =>
  call({ method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify(change) });
