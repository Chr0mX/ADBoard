"use client";

import { useEffect, useMemo, useState } from "react";
import { agentBaseUrl, agentFetch } from "@/lib/api/auth";
import { cronError, nextCronRuns, type MacroSchedule } from "@/lib/macro/automation";

const browserOffset = () => -new Date().getTimezoneOffset();

export interface CronAnswer {
  next: number[];
  error?: string;
  /** The ADBoard computer's offset from UTC in minutes. */
  offset: number | null;
}

/** Ask the ADBoard computer, whose clock cron times follow. Without an agent this browser's own clock is the one. */
async function askCron(expression: string, count: number): Promise<CronAnswer> {
  const local = (): CronAnswer => {
    const error = cronError(expression);
    return { next: error ? [] : nextCronRuns(expression, Date.now(), count), error: error ?? undefined, offset: browserOffset() };
  };
  const base = agentBaseUrl();
  if (base === null) return local();
  try {
    const res = await agentFetch(`${base}/api/macro/cron?expr=${encodeURIComponent(expression)}&count=${count}`, { cache: "no-store" });
    const body = (await res.json()) as { next?: number[]; utcOffsetMinutes?: number; error?: string };
    return res.ok ? { next: body.next ?? [], offset: body.utcOffsetMinutes ?? null } : { next: [], error: body.error ?? "Not a cron expression", offset: null };
  } catch {
    return { ...local(), offset: null };
  }
}

/** The clock, for texts such as "in 5 min". */
export function useNow(everyMs = 15_000) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), everyMs);
    return () => window.clearInterval(timer);
  }, [everyMs]);
  return now;
}

const ANY_TIME = "* * * * *";
const REFRESH_MS = 60_000;

/** The next run of each cron schedule on the ADBoard computer's clock, and how far that clock is from UTC. */
export function useHostClock(schedules: readonly MacroSchedule[]) {
  const [answer, setAnswer] = useState<{ next: Record<string, number | null>; offset: number | null }>({ next: {}, offset: null });
  const wanted = useMemo(
    () => [...new Set(schedules.filter((s) => s.enabled && s.kind === "cron").map((s) => (s.cron ?? "").trim()))].filter((c) => !cronError(c)).sort().join("\n"),
    [schedules],
  );
  useEffect(() => {
    let live = true;
    const expressions = wanted ? wanted.split("\n") : [];
    const ask = async () => {
      // One is always asked, for the clock.
      const answers = await Promise.all((expressions.length ? expressions : [ANY_TIME]).map((c) => askCron(c, 1)));
      if (!live) return;
      setAnswer({
        next: Object.fromEntries(expressions.map((c, i) => [c, answers[i].next[0] ?? null])),
        offset: answers.find((a) => a.offset !== null)?.offset ?? null,
      });
    };
    void ask();
    const timer = window.setInterval(() => void ask(), REFRESH_MS);
    return () => {
      live = false;
      window.clearInterval(timer);
    };
  }, [wanted]);
  return { hostNext: answer.next, hostOffset: answer.offset };
}

/** The next three runs of what is being typed, or what is wrong with it. Null while the answer is on its way. */
export function useCronPreview(expression: string, active: boolean) {
  const [preview, setPreview] = useState<(CronAnswer & { expression: string }) | null>(null);
  useEffect(() => {
    if (!active) return;
    let live = true;
    const timer = window.setTimeout(() => {
      void askCron(expression, 3).then((answer) => live && setPreview({ ...answer, expression }));
    }, 250);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [expression, active]);
  return preview?.expression === expression ? preview : null;
}

export { browserOffset };
