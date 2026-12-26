"use client";

import { useEffect, useState, type ReactNode } from "react";
import { agentBaseUrl } from "@/lib/api/auth";
import { AgentApp } from "@/components/adboard/agent-app";
import { NODE_CHANGED_EVENT } from "@/components/adboard/desk/node-settings";
import type { NodeMode } from "@/lib/desk/node-core";

const RECHECK_MS = 10_000;

/**
 * Shows the agent page instead of the app while this node is in Agent mode. `/api/health` is open and cheap; a
 * failed look keeps what is on screen (the app shows its own connection error).
 */
export function NodeGate({ children }: { children: ReactNode }) {
  const [mode, setMode] = useState<NodeMode | null>(() => (agentBaseUrl() === null ? "controller" : null));

  useEffect(() => {
    const base = agentBaseUrl();
    if (base === null) return;
    let live = true;
    const look = () =>
      fetch(`${base}/api/health`, { cache: "no-store" })
        .then((res) => (res.ok ? res.json() : Promise.reject(new Error(String(res.status)))))
        .then((health: { role?: string }) => {
          if (live) setMode(health.role === "agent" ? "agent" : "controller");
        })
        .catch(() => {
          if (live) setMode((now) => now ?? "controller");
        });
    void look();
    const timer = window.setInterval(() => void look(), RECHECK_MS);
    window.addEventListener(NODE_CHANGED_EVENT, look);
    return () => {
      live = false;
      window.clearInterval(timer);
      window.removeEventListener(NODE_CHANGED_EVENT, look);
    };
  }, []);

  if (mode === null) return <p className="p-4 text-xs text-[var(--pc-muted)]">Connecting…</p>;
  return mode === "agent" ? <AgentApp /> : <>{children}</>;
}
