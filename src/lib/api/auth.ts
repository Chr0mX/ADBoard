/**
 * Shared agent auth for HTTP and WebSocket calls.
 * The agent exposes GET /api/bootstrap (same-origin or allow-listed Origin)
 * and expects x-adboard-token (a `adboard-token.<hex>` subprotocol on WebSockets).
 */

import { httpErrorMessage } from "@/lib/api/http-error";
import type { AccessState, AccessValues } from "@/lib/desk/access-settings-core";
import type { McpDraft, McpState } from "@/lib/desk/mcp-settings-core";
import { decodeCreationOptions, decodeRequestOptions, encodeAssertion, encodeRegistration } from "@/lib/api/passkeys";
import type { Capabilities, Role } from "@/lib/access/access-core";

let cachedToken: string | null = null;
let tokenPromise: Promise<string> | null = null;

export function agentBaseUrl(): string | null {
  const raw = process.env.NEXT_PUBLIC_AGENT_URL?.trim();
  if (!raw) return null;
  if (raw === "same" || raw === "same-origin") return "";
  return raw.replace(/\/$/, "");
}

export function httpToWs(base: string): string {
  if (!base && typeof window !== "undefined") {
    const proto = window.location.protocol === "https:" ? "wss://" : "ws://";
    return `${proto}${window.location.host}`;
  }
  if (base.startsWith("https://")) return `wss://${base.slice("https://".length)}`;
  if (base.startsWith("http://")) return `ws://${base.slice("http://".length)}`;
  return base;
}

/** Fired on `window` when the agent says this browser is no longer signed in. The sign-in gate re-checks at once. */
export const SESSION_ENDED_EVENT = "adboard:session-ended";

/** Bootstrap answered 401: a password is set and this browser is not signed in. */
export class SignInRequiredError extends Error {}

/** Bootstrap answered 403 with `mustChangePassword`: the account has to choose a new password first. */
export class PasswordChangeRequiredError extends Error {}

export async function ensureAgentToken(): Promise<string | null> {
  const base = agentBaseUrl();
  if (base === null) return null;
  if (cachedToken) return cachedToken;
  if (!tokenPromise) {
    // credentials: the session cookie from /api/login (also cross-port in dev).
    tokenPromise = fetch(`${base}/api/bootstrap`, { cache: "no-store", credentials: "include" })
      .then(async (res) => {
        if (!res.ok) {
          const text = await res.text();
          const message = httpErrorMessage(res.status, text, `bootstrap failed: ${res.status}`);
          if (res.status === 401) throw new SignInRequiredError(message);
          if (res.status === 403 && /"mustChangePassword"\s*:\s*true/.test(text)) throw new PasswordChangeRequiredError(message);
          throw new Error(message);
        }
        const body = (await res.json()) as { token?: string };
        if (!body.token) {
          throw new Error("bootstrap did not return a token");
        }
        cachedToken = body.token;
        return body.token;
      })
      .catch((error) => {
        tokenPromise = null;
        // This browser's sign-in is over (an admin disabled the account, or the session ended): tell the page now.
        if (error instanceof SignInRequiredError && cachedToken === null && typeof window !== "undefined") {
          window.dispatchEvent(new Event(SESSION_ENDED_EVENT));
        }
        throw error;
      });
  }
  return tokenPromise;
}

/**
 * Drop the cached token. The agent makes a new one each time it starts, so a
 * page left open across a restart must fetch it again instead of retrying
 * with the old one until the user reloads.
 */
export function forgetAgentToken(): void {
  cachedToken = null;
  tokenPromise = null;
}

export function agentTokenSync(): string | null {
  return cachedToken;
}

/**
 * WebSocket subprotocols carrying the token. Browsers cannot set headers on a
 * WebSocket, and a ?token= query would end up in proxy and Cloudflare logs.
 * Hex keeps any ADBOARD_TOKEN value a valid protocol name.
 */
export function agentWsProtocols(): string[] {
  if (!cachedToken) return [];
  const hex = Array.from(new TextEncoder().encode(cachedToken), (b) => b.toString(16).padStart(2, "0")).join("");
  return ["adboard", `adboard-token.${hex}`];
}

export async function agentFetch(input: string, init?: RequestInit): Promise<Response> {
  const send = (token: string | null) => {
    const headers = new Headers(init?.headers);
    if (token) {
      headers.set("x-adboard-token", token);
    }
    return fetch(input, { ...init, headers });
  };
  const token = await ensureAgentToken();
  const response = await send(token);
  // A 401 with a token is usually a token from before the agent restarted:
  // fetch the new one and try once more. (A body that was a stream cannot be resent.)
  if (response.status === 401 && token && !(init?.body instanceof ReadableStream)) {
    forgetAgentToken();
    // Signed out (bootstrap refuses too): hand back the original 401 as before.
    const fresh = await ensureAgentToken().catch(() => null);
    if (fresh && fresh !== token) return send(fresh);
  }
  return response;
}

export async function agentWsUrl(pathAndQuery: string): Promise<string> {
  const base = agentBaseUrl();
  if (base === null) {
    throw new Error("agent is not configured");
  }
  await ensureAgentToken();
  const root = httpToWs(base);
  const path = pathAndQuery.startsWith("/") ? pathAndQuery : `/${pathAndQuery}`;
  return `${root}${path}`;
}

/** Sent as `x-adboard-csrf` on account changes; learned from the session and sign-in responses. */
let csrfToken: string | null = null;

export interface AgentSession {
  authRequired: boolean;
  authenticated: boolean;
  /** Signed in only because this is a direct visit from the ADBoard computer. */
  viaBypass?: boolean;
  /** `password`, `passkey` or `localhost_bypass`. */
  method?: string | null;
  csrf?: string | null;
  /** A passkey is registered, so the login page can offer it. */
  passkeyAvailable?: boolean;
  /** Reached through a proxy while no password is configured. */
  proxyBlocked: boolean;
  username?: string | null;
  displayName?: string | null;
  /** `global_admin` or `standard`; a direct visit from the ADBoard computer is a Global Admin. */
  role?: Role | null;
  isGlobalAdmin?: boolean;
  /** The account must choose a new password before anything else. */
  mustChangePassword?: boolean;
  /** Only one account exists, so a passkey sign-in needs no user name. */
  singleAccount?: boolean;
  /** What this person may open. Absent from older agents (which restrict nothing). */
  capabilities?: Capabilities;
  /** No account yet and this is a direct LAN visit: offer "Set password". */
  canSetPassword?: boolean;
  /** No account yet and this visitor is not on the ADBoard computer: the first password has to be set there. */
  localSetupRequired?: boolean;
}

export async function fetchAgentSession(): Promise<AgentSession | null> {
  const base = agentBaseUrl();
  if (base === null) return null;
  const res = await fetch(`${base}/api/session`, { cache: "no-store", credentials: "include" });
  // Older agents have no /api/session: behave as before (no sign-in).
  if (res.status === 404) return { authRequired: false, authenticated: false, proxyBlocked: false };
  if (!res.ok) throw new Error(httpErrorMessage(res.status, await res.text(), `session check failed: ${res.status}`));
  const session = (await res.json()) as AgentSession;
  if (session.csrf) csrfToken = session.csrf;
  return session;
}

/** What the sign-in answered besides "yes": the person may have to pick a new password before anything else. */
export interface SignedIn {
  mustChangePassword: boolean;
}

export async function signIn(username: string, password: string): Promise<SignedIn> {
  const base = agentBaseUrl() ?? "";
  const res = await fetch(`${base}/api/login`, {
    method: "POST",
    credentials: "include",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ username, password }),
  });
  if (!res.ok) throw new Error(httpErrorMessage(res.status, await res.text(), `sign-in failed: ${res.status}`));
  const body = (await res.json().catch(() => ({}))) as { csrf?: string; mustChangePassword?: boolean };
  csrfToken = body.csrf ?? null;
  cachedToken = null;
  tokenPromise = null;
  return { mustChangePassword: Boolean(body.mustChangePassword) };
}

/** Choose a first password with the one-time link an admin gave out. Signs the person in. */
export async function signInWithSetupLink(token: string, password: string): Promise<SignedIn> {
  const base = agentBaseUrl() ?? "";
  const res = await fetch(`${base}/api/login/setup`, {
    method: "POST",
    credentials: "include",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ token, password }),
  });
  if (!res.ok) throw new Error(httpErrorMessage(res.status, await res.text(), `setup failed: ${res.status}`));
  const body = (await res.json().catch(() => ({}))) as { csrf?: string; mustChangePassword?: boolean };
  csrfToken = body.csrf ?? null;
  cachedToken = null;
  tokenPromise = null;
  return { mustChangePassword: Boolean(body.mustChangePassword) };
}

export async function signOut(): Promise<void> {
  const base = agentBaseUrl() ?? "";
  try {
    await fetch(`${base}/api/logout`, { method: "POST", credentials: "include" });
  } finally {
    cachedToken = null;
    tokenPromise = null;
    csrfToken = null;
  }
}

/** An account call: cookie, JSON, and the CSRF header (fetched first if this page has not seen it yet). */
async function accountCall<T>(method: string, path: string, body?: unknown): Promise<T> {
  const base = agentBaseUrl() ?? "";
  if (method !== "GET" && !csrfToken) await fetchAgentSession().catch(() => null);
  const headers: Record<string, string> = {};
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (method !== "GET" && csrfToken) headers["x-adboard-csrf"] = csrfToken;
  const res = await fetch(`${base}${path}`, {
    method,
    credentials: "include",
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!res.ok) {
    const text = await res.text();
    let detail: unknown = null;
    try {
      detail = JSON.parse(text);
    } catch {
      /* plain text */
    }
    throw Object.assign(new Error(httpErrorMessage(res.status, text, `request failed: ${res.status}`)), { status: res.status, detail });
  }
  if (res.status === 204) return undefined as T;
  return (await res.json()) as T;
}

/** A failed account call: the HTTP status and, when the agent sent JSON, what it said (for example per-field errors). */
export type AccountCallError = Error & { status?: number; detail?: { fields?: Array<{ field: string; message: string }>; field?: string; variable?: string } | null };

/** Change the password (or set the first one on the LAN). Starts a new session. */
export async function changePassword(change: {
  currentPassword?: string;
  username?: string;
  newPassword: string;
}): Promise<void> {
  const result = await accountCall<{ csrf?: string }>("POST", "/api/account/password", change);
  if (result?.csrf) csrfToken = result.csrf;
  cachedToken = null;
  tokenPromise = null;
}

export interface PasskeyInfo {
  id: string;
  name: string;
  created: string;
  lastUsed: string | null;
}

export async function listPasskeys(): Promise<{ passkeys: PasskeyInfo[]; max: number; sessions: number }> {
  return accountCall("GET", "/api/account/passkeys");
}

/** Make a passkey on this device (shows the browser's prompt), then store it under `name`. */
export async function registerPasskey(name: string): Promise<PasskeyInfo> {
  const started = await accountCall<{ challengeId: string; options: Parameters<typeof decodeCreationOptions>[0] }>("POST", "/api/account/passkeys/options", {});
  const credential = (await navigator.credentials.create({ publicKey: decodeCreationOptions(started.options) })) as PublicKeyCredential | null;
  if (!credential) throw new DOMException("No credential", "NotAllowedError");
  return accountCall("POST", "/api/account/passkeys", { challengeId: started.challengeId, name, credential: encodeRegistration(credential) });
}

export async function renamePasskey(id: string, name: string): Promise<PasskeyInfo> {
  return accountCall("PATCH", `/api/account/passkeys/${encodeURIComponent(id)}`, { name });
}

export async function removePasskey(id: string): Promise<void> {
  await accountCall("DELETE", `/api/account/passkeys/${encodeURIComponent(id)}`);
}

/** Sign in with a registered passkey (browser prompt). Throws when it fails or is closed; the caller falls back to the password. */
export async function signInWithPasskey(username?: string): Promise<void> {
  const base = agentBaseUrl() ?? "";
  const post = (path: string, body: unknown) =>
    fetch(`${base}${path}`, { method: "POST", credentials: "include", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  const started = await post("/api/login/passkey/options", username?.trim() ? { username: username.trim() } : {});
  if (!started.ok) throw new Error(httpErrorMessage(started.status, await started.text(), `passkey sign-in failed: ${started.status}`));
  const { challengeId, options } = (await started.json()) as { challengeId: string; options: Parameters<typeof decodeRequestOptions>[0] };
  const credential = (await navigator.credentials.get({ publicKey: decodeRequestOptions(options) })) as PublicKeyCredential | null;
  if (!credential) throw new DOMException("No credential", "NotAllowedError");
  const verified = await post("/api/login/passkey/verify", { challengeId, credential: encodeAssertion(credential) });
  if (!verified.ok) throw new Error(httpErrorMessage(verified.status, await verified.text(), `passkey sign-in failed: ${verified.status}`));
  csrfToken = ((await verified.json().catch(() => ({}))) as { csrf?: string }).csrf ?? null;
  cachedToken = null;
  tokenPromise = null;
}

/** Sign out every other browser. Returns how many ended. */
export async function revokeOtherSessions(): Promise<number> {
  return (await accountCall<{ revoked: number }>("POST", "/api/account/sessions/revoke-others", {})).revoked;
}

export interface AuthLogEntry {
  ts: string;
  event: string;
  method: string;
  username: string;
  client_ip: string;
  socket_ip: string;
  forwarded?: string;
  proxy_trusted: boolean;
  user_agent?: string;
  reason?: string;
}

export interface AuthLogQuery {
  event?: string;
  user?: string;
  ip?: string;
  page?: number;
  size?: number;
}

export async function fetchAuthLog(query: AuthLogQuery): Promise<{ events: string[]; page: { entries: AuthLogEntry[]; total: number; page: number; size: number } }> {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) if (value !== undefined && value !== "") params.set(key, String(value));
  return accountCall("GET", `/api/auth/log?${params}`);
}

/** The proxy and skip-sign-in settings, with where each value comes from and what the agent sees for this request. */
export async function fetchAccessSettings(): Promise<AccessState> {
  return accountCall("GET", "/api/auth/settings");
}

/** Save the changed fields. Needs the account password again; applies at once. */
export async function saveAccessSettings(currentPassword: string, changes: Partial<AccessValues>): Promise<AccessState> {
  const state = await accountCall<AccessState & { csrf?: string }>("PUT", "/api/auth/settings", { currentPassword, ...changes });
  if (state.csrf) csrfToken = state.csrf;
  return state;
}

/** The MCP server's switches, account and address. */
export async function fetchMcpSettings(): Promise<McpState> {
  return accountCall("GET", "/api/auth/mcp");
}

/** Save the changed fields. Needs the account password again; applies at once. */
export async function saveMcpSettings(currentPassword: string, changes: Partial<McpDraft>): Promise<McpState> {
  return accountCall("PUT", "/api/auth/mcp", { currentPassword, ...changes });
}

/** A new MCP token, replacing any earlier one. `newToken` in the answer is the only place it appears. */
export async function createMcpToken(currentPassword: string): Promise<McpState> {
  return accountCall("POST", "/api/auth/mcp/token", { currentPassword });
}
