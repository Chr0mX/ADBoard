/** Node mode and controller text without React. Runs under `node --test`. */

export type NodeMode = "controller" | "agent";

export function formatUptime(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return "—";
  const total = Math.floor(seconds);
  const days = Math.floor(total / 86_400);
  const hours = Math.floor((total % 86_400) / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  if (days) return `${days} d ${hours} h`;
  if (hours) return `${hours} h ${minutes} min`;
  if (minutes) return `${minutes} min`;
  return `${total} s`;
}

export interface ProbeLike {
  reachable: boolean;
  latencyMs: number | null;
  mode: string | null;
  version: string | null;
  protocol: number | null;
  compatible: string;
  auth: string;
  error: string | null;
}

const AUTH_TEXT: Record<string, string> = {
  ok: "token accepted",
  rejected: "token rejected",
  none: "no token saved",
  notSent: "token not sent: it would cross the internet without encryption",
};

export function probeText(probe: ProbeLike): string {
  if (!probe.reachable) return `Not reachable: ${probe.error ?? "no answer"}`;
  const compatible =
    probe.compatible === "yes" ? "compatible" : probe.compatible === "no" ? "incompatible protocol" : "compatibility unknown (older ADBoard)";
  return [
    `Reachable in ${probe.latencyMs ?? "?"} ms`,
    probe.mode ? `${probe.mode} mode` : "mode unknown",
    probe.version ? `version ${probe.version}` : "version unknown",
    compatible,
    AUTH_TEXT[probe.auth] ?? probe.auth,
  ].join(" · ");
}

export interface ControllerForm {
  name: string;
  url: string;
  token: string;
  /** Remove the saved token. */
  clearToken: boolean;
  enabled: boolean;
  tlsVerify: boolean;
  timeoutSecs: string;
  notes: string;
  tags: string;
}

export const EMPTY_FORM: ControllerForm = {
  name: "",
  url: "",
  token: "",
  clearToken: false,
  enabled: true,
  tlsVerify: true,
  timeoutSecs: "8",
  notes: "",
  tags: "",
};

/** What the form sends. An empty token field keeps the saved token. */
export function formInput(form: ControllerForm) {
  const token = form.token.trim();
  const timeout = Number.parseInt(form.timeoutSecs, 10);
  return {
    name: form.name.trim(),
    url: form.url.trim(),
    enabled: form.enabled,
    tlsVerify: form.tlsVerify,
    timeoutSecs: Number.isFinite(timeout) ? timeout : 8,
    notes: form.notes,
    tags: form.tags.split(",").map((tag) => tag.trim()).filter(Boolean),
    ...(form.clearToken ? { token: "" } : token ? { token } : {}),
  };
}
