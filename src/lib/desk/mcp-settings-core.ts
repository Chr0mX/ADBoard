/**
 * The "MCP server" settings card without React: what would be saved, what must be chosen first, and the lines shown
 * beside the address. The agent checks all of it again and has the last word.
 */
import type { SourceInfo } from "./access-settings-core";

export type McpRole = "global_admin" | "standard";

export interface McpAccount {
  id: string;
  username: string;
  displayName: string;
  role: McpRole;
}

export interface McpState {
  enabled: boolean;
  control: boolean;
  remote: boolean;
  /** The account the token acts as. No `id` when the environment names one that does not exist. */
  account: { id: string | null; username: string | null } | null;
  accounts: McpAccount[];
  token: { set: boolean; createdAt: number | null };
  sources: { enabled: SourceInfo; control: SourceInfo; remote: SourceInfo; account: SourceInfo; token: SourceInfo };
  url: string;
  /** Where ADBoard listens: "all", "loopback" or one address. */
  bind: string;
  /** Switched on, but every client is refused: why. */
  problem: string | null;
  changed?: string[];
  /** Only in the answer to making a token. */
  newToken?: string;
}

export interface McpDraft {
  enabled: boolean;
  control: boolean;
  remote: boolean;
  userId: string;
}

export function draftOf(state: McpState): McpDraft {
  return { enabled: state.enabled, control: state.control, remote: state.remote, userId: state.account?.id ?? "" };
}

export const isLocked = (source: SourceInfo): boolean => source.kind === "env";

/** The fields to send: what differs from the settings in force, leaving out what the environment pins. */
export function changedFields(state: McpState, draft: McpDraft): Partial<McpDraft> {
  const now = draftOf(state);
  const out: Partial<McpDraft> = {};
  if (!isLocked(state.sources.enabled) && now.enabled !== draft.enabled) out.enabled = draft.enabled;
  if (!isLocked(state.sources.control) && now.control !== draft.control) out.control = draft.control;
  if (!isLocked(state.sources.remote) && now.remote !== draft.remote) out.remote = draft.remote;
  if (!isLocked(state.sources.account) && now.userId !== draft.userId) out.userId = draft.userId;
  return out;
}

/** Why this cannot be saved yet, as a line under the account. */
export function accountNeeded(state: McpState, draft: McpDraft): string | null {
  return draft.enabled && !draft.userId && !isLocked(state.sources.account) ? "Choose the account MCP acts as." : null;
}

/** Switching the server on with no token yet makes one first. A token from the environment is not made here. */
export function needsNewToken(state: McpState, draft: McpDraft): boolean {
  return draft.enabled && !state.token.set && !isLocked(state.sources.token);
}

/** Changes that widen what a client can do, to be asked about before saving. */
export function riskyChanges(changes: Partial<McpDraft>): { control: boolean; remote: boolean } | null {
  const risk = { control: changes.control === true, remote: changes.remote === true };
  return risk.control || risk.remote ? risk : null;
}

/** What to know about the address shown, given where ADBoard listens. */
export function addressNotes(state: McpState): string[] {
  const notes: string[] = [];
  const local = /^https?:\/\/(127\.0\.0\.1|localhost|\[::1\])[:/]/.test(state.url);
  if (!state.remote) {
    notes.push("Only programs on the ADBoard computer can use this address.");
    if (state.bind !== "all" && state.bind !== "loopback") {
      notes.push(`ADBoard listens on ${state.bind} only (ADBOARD_BIND), so this address does not reach it. Allow other computers, or change ADBOARD_BIND.`);
    }
    return notes;
  }
  if (local) notes.push("From another computer, use the ADBoard computer's address in place of 127.0.0.1.");
  if (state.url.startsWith("http:")) notes.push("This address is not HTTPS, so the token travels unencrypted.");
  if (state.bind === "loopback") notes.push("ADBoard listens on this computer only (ADBOARD_BIND), so other computers still cannot connect.");
  return notes;
}

/** The command that adds this server to Claude Code. */
export function claudeCommand(url: string, token: string): string {
  return `claude mcp add --transport http adboard ${url} --header "Authorization: Bearer ${token}"`;
}

export function accountLabel(account: McpAccount): string {
  const name = account.displayName && account.displayName !== account.username ? `${account.displayName} (${account.username})` : account.username;
  return `${name} · ${account.role === "global_admin" ? "Global Admin" : "Standard"}`;
}
