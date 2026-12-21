/**
 * The "Access and proxy" settings form without React: the same checks the agent makes (so mistakes show before
 * Save), what changed, and the suggested values. The agent has the last word.
 */

export type BypassMode = "auto" | "on" | "off";
export type TrustMode = "off" | "hops" | "list";

export interface AccessValues {
  publicOrigin: string;
  trustProxy: string;
  rpId: string;
  bypassLocalhost: BypassMode;
}

export type SourceInfo = { kind: "env"; name: string } | { kind: "saved" } | { kind: "default" };

export interface AccessState {
  saved: AccessValues;
  effective: { publicOrigin: string; trustProxy: string; rpId: string; bypassMode: BypassMode; bypassEffective: boolean };
  sources: { publicOrigin: SourceInfo; trustProxy: SourceInfo; rpId: SourceInfo; bypassLocalhost: SourceInfo };
  detected: {
    clientIp: string;
    socketIp: string;
    forwardedPresent: boolean;
    forwarded: string | null;
    proxyTrusted: boolean;
    https: boolean;
    origin: string;
    rpId: string;
    viaBypass: boolean;
  };
  passkeys: number;
  warnings: Array<{ code: string; level: "warn" | "info"; message: string; suggest: { trustProxy?: string; bypassLocalhost?: BypassMode } | null }>;
  changed?: string[];
}

export type FieldKey = keyof AccessValues;
export type FieldErrors = Partial<Record<FieldKey, string>>;

function isIpv4(text: string): boolean {
  const parts = text.split(".");
  return parts.length === 4 && parts.every((p) => /^\d{1,3}$/.test(p) && Number(p) <= 255);
}

function isIpv6(text: string): boolean {
  if (!text.includes(":") || !/^[0-9a-fA-F:.]+$/.test(text)) return false;
  try {
    new URL(`http://[${text}]/`);
    return true;
  } catch {
    return false;
  }
}

/** `10.0.0.0/8`, `fd00::/8` or a single address. */
export function isIpOrCidr(entry: string): boolean {
  const [ip, prefix, extra] = entry.split("/");
  if (extra !== undefined || !ip) return false;
  const v4 = isIpv4(ip);
  if (!v4 && !isIpv6(ip)) return false;
  if (prefix === undefined) return true;
  return /^\d{1,3}$/.test(prefix) && Number(prefix) <= (v4 ? 32 : 128);
}

export function validateTrust(text: string): string | null {
  const value = text.trim();
  if (!value || value.toLowerCase() === "off") return null;
  if (/^\d+$/.test(value)) return Number(value) <= 8 ? null : "Use a number of proxies from 1 to 8.";
  const items = value.split(",").map((s) => s.trim()).filter(Boolean);
  if (items.length === 0 || items.length > 32) return "List up to 32 addresses, separated by commas.";
  for (const item of items) {
    if (item.toLowerCase() !== "loopback" && !isIpOrCidr(item)) return `"${item}" is not an IP address or a range like 10.0.0.0/8.`;
  }
  return null;
}

export function parsePublicOrigin(text: string): URL | null {
  try {
    const url = new URL(text.trim());
    const ok =
      (url.protocol === "https:" || url.protocol === "http:") &&
      !!url.hostname &&
      !url.username &&
      !url.password &&
      (url.pathname === "/" || url.pathname === "") &&
      !url.search &&
      !url.hash;
    return ok ? url : null;
  } catch {
    return null;
  }
}

export function validateRpId(rp: string, publicHost: string | null): string | null {
  const value = rp.trim().toLowerCase();
  if (!value) return null;
  const chars = /^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$/.test(value) && !isIpv4(value) && !isIpv6(value);
  if (!chars || value.length > 253) return "Use a domain name such as example.com (no https://, port or path).";
  if (publicHost && publicHost !== value && !publicHost.endsWith(`.${value}`)) {
    return `The passkey domain must be the public address's domain (${publicHost}) or a parent of it.`;
  }
  return null;
}

/** `effectivePublicHost` is the host of the environment's public address when this form does not control it. */
export function validateAccess(draft: AccessValues, effectivePublicHost: string | null = null): FieldErrors {
  const errors: FieldErrors = {};
  let host = effectivePublicHost;
  if (draft.publicOrigin.trim()) {
    const url = parsePublicOrigin(draft.publicOrigin);
    if (!url) errors.publicOrigin = "Enter the address people type, like https://adboard.example.com (no path).";
    else host = url.hostname.toLowerCase();
  }
  const trust = validateTrust(draft.trustProxy);
  if (trust) errors.trustProxy = trust;
  const rp = validateRpId(draft.rpId, host);
  if (rp) errors.rpId = rp;
  return errors;
}

/** What the form shows for a trusted-proxy text. */
export function splitTrust(text: string): { mode: TrustMode; value: string } {
  const value = text.trim();
  if (!value || value.toLowerCase() === "off" || value === "0") return { mode: "off", value: "" };
  if (/^\d+$/.test(value)) return { mode: "hops", value };
  return { mode: "list", value };
}

export function joinTrust(mode: TrustMode, value: string): string {
  return mode === "off" ? "" : value.trim();
}

/** The fields that differ, and only those (a field the environment pins is never sent). */
export function changedFields(saved: AccessValues, draft: AccessValues, locked: Partial<Record<FieldKey, boolean>>): Partial<AccessValues> {
  const out: Partial<AccessValues> = {};
  const norm = (v: string) => v.trim();
  if (!locked.publicOrigin && norm(saved.publicOrigin) !== norm(draft.publicOrigin)) out.publicOrigin = draft.publicOrigin.trim();
  if (!locked.trustProxy && norm(saved.trustProxy) !== norm(draft.trustProxy)) out.trustProxy = draft.trustProxy.trim();
  if (!locked.rpId && norm(saved.rpId).toLowerCase() !== norm(draft.rpId).toLowerCase()) out.rpId = draft.rpId.trim();
  if (!locked.bypassLocalhost && saved.bypassLocalhost !== draft.bypassLocalhost) out.bypassLocalhost = draft.bypassLocalhost;
  return out;
}

/** Would this save turn skip-sign-in on, or could it make existing passkeys stop working? Ask before saving. */
export function riskyChanges(state: AccessState, changes: Partial<AccessValues>): { bypassOn: boolean; passkeys: boolean } {
  // Work out what the bypass would be after the save (Automatic follows whether a proxy is configured).
  const publicAfter = (changes.publicOrigin ?? state.effective.publicOrigin).trim();
  const trustAfter = splitTrust(changes.trustProxy ?? state.effective.trustProxy).mode;
  const mode = changes.bypassLocalhost ?? state.effective.bypassMode;
  const bypassAfter = mode === "on" ? true : mode === "off" ? false : !(publicAfter || trustAfter !== "off");
  const bypassOn = bypassAfter && !state.effective.bypassEffective;
  const hostOf = (text: string) => parsePublicOrigin(text)?.hostname.toLowerCase() ?? "";
  const domainChanged =
    (changes.rpId !== undefined && changes.rpId.toLowerCase() !== state.saved.rpId.toLowerCase()) ||
    (changes.publicOrigin !== undefined && hostOf(changes.publicOrigin) !== hostOf(state.saved.publicOrigin));
  return { bypassOn, passkeys: state.passkeys > 0 && domainChanged };
}

export function sourceLabel(source: SourceInfo): string {
  return source.kind === "env" ? `Set by ${source.name} on the ADBoard computer` : source.kind === "saved" ? "Saved here" : "Default";
}

export const BYPASS_LABELS: Record<BypassMode, string> = {
  auto: "Automatic",
  on: "Always on",
  off: "Always off",
};
