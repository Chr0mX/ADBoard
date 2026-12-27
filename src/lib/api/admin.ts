/**
 * Calls for the Users and Groups pages and the per-phone access screens. They use the browser's own API token (like every
 * other agent call), so the agent decides what each person may do: a refused call throws with the agent's message.
 */

import { agentBaseUrl, agentFetch } from "@/lib/api/auth";
import { httpErrorMessage } from "@/lib/api/http-error";
import type { Effective, GroupRef, Level, Role, UserRow, UserStatus } from "@/lib/access/access-core";

export type AdminCallError = Error & { status?: number };

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  const base = agentBaseUrl();
  if (base === null) throw new Error("ADBoard is not connected to an agent.");
  const res = await agentFetch(`${base}${path}`, {
    method,
    cache: "no-store",
    headers: body === undefined ? undefined : { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!res.ok) {
    throw Object.assign(new Error(httpErrorMessage(res.status, await res.text(), `request failed: ${res.status}`)), { status: res.status });
  }
  if (res.status === 204) return undefined as T;
  return (await res.json()) as T;
}

// ---- users ----

export async function listUsers(): Promise<UserRow[]> {
  return (await call<{ users: UserRow[] }>("GET", "/api/users")).users;
}

export interface NewUserInput {
  username: string;
  displayName: string;
  notes: string;
  role: Role;
  status: UserStatus;
  /** Leave out to give the person a one-time setup link instead. */
  password?: string;
  mustChangePassword: boolean;
}

export async function createUser(input: NewUserInput): Promise<UserRow> {
  return call("POST", "/api/users", input);
}

export type UserChanges = Partial<{ username: string; displayName: string; notes: string; role: Role; status: UserStatus; mustChangePassword: boolean }>;

export async function updateUser(id: string, changes: UserChanges): Promise<UserRow> {
  return call("PATCH", `/api/users/${encodeURIComponent(id)}`, changes);
}

export async function deleteUser(id: string): Promise<void> {
  await call("DELETE", `/api/users/${encodeURIComponent(id)}`);
}

export async function resetUserPassword(id: string, password: string, mustChange: boolean): Promise<UserRow> {
  return call("POST", `/api/users/${encodeURIComponent(id)}/password`, { password, mustChange });
}

export async function issueSetupLink(id: string): Promise<{ setupToken: string; hours: number }> {
  return call("POST", `/api/users/${encodeURIComponent(id)}/setup-link`, {});
}

export interface UserPasskey {
  id: string;
  name: string;
  created: string;
  lastUsed: string | null;
}

export async function listUserPasskeys(id: string): Promise<UserPasskey[]> {
  return (await call<{ passkeys: UserPasskey[] }>("GET", `/api/users/${encodeURIComponent(id)}/passkeys`)).passkeys;
}

export async function revokeUserPasskey(id: string, passkeyId: string): Promise<void> {
  await call("DELETE", `/api/users/${encodeURIComponent(id)}/passkeys/${encodeURIComponent(passkeyId)}`);
}

/** Turn two-step sign-in off for somebody who lost the phone and the recovery codes. */
export async function resetUserTwoStep(id: string): Promise<void> {
  await call("DELETE", `/api/users/${encodeURIComponent(id)}/two-step`);
}

export interface UserAccessPhone {
  id: string;
  name: string;
  model: string;
  groups: GroupRef[];
  effective: Effective;
  /** What is set on the phone itself for this person (`none` is an explicit No Access), or null. */
  override: Level | null;
}

export interface UserAccess {
  user: UserRow;
  phones: UserAccessPhone[];
  groupGrants: Array<{ groupId: string; level: Level }>;
}

export async function fetchUserAccess(id: string): Promise<UserAccess> {
  return call("GET", `/api/users/${encodeURIComponent(id)}/access`);
}

/** Names only: who a phone's or group's Full Admin can give access to. */
export interface DirectoryUser {
  id: string;
  username: string;
  displayName: string;
}

export async function fetchUserDirectory(): Promise<DirectoryUser[]> {
  return (await call<{ users: DirectoryUser[] }>("GET", "/api/users/directory")).users;
}

// ---- groups ----

export interface GroupInfo extends GroupRef {
  members: string[];
  memberCount: number;
}

export interface GroupList {
  /** The groups this person administers (all of them for a Global Admin). */
  groups: GroupInfo[];
  /** Every group's name and colour, to pick from. */
  directory: GroupRef[];
}

export async function listGroups(): Promise<GroupList> {
  return call("GET", "/api/groups");
}

export async function createGroup(name: string, color?: string): Promise<GroupInfo> {
  return call("POST", "/api/groups", { name, color });
}

export async function updateGroup(id: string, changes: { name?: string; color?: string }): Promise<GroupInfo> {
  return call("PATCH", `/api/groups/${encodeURIComponent(id)}`, changes);
}

export async function deleteGroup(id: string): Promise<void> {
  await call("DELETE", `/api/groups/${encodeURIComponent(id)}`);
}

export async function changeGroupMembers(id: string, change: { add?: string[]; remove?: string[] }): Promise<{ added: string[]; removed: string[] }> {
  return call("PUT", `/api/groups/${encodeURIComponent(id)}/members`, { add: change.add ?? [], remove: change.remove ?? [] });
}

// ---- who has access (phones and groups) ----

export interface AccessRowGroup extends DirectoryUser {
  level: Level | null;
}

export interface AccessRowPhone extends DirectoryUser {
  override: Level | null;
  effective: Effective;
}

export async function fetchGroupAccess(id: string): Promise<AccessRowGroup[]> {
  return (await call<{ users: AccessRowGroup[] }>("GET", `/api/groups/${encodeURIComponent(id)}/access`)).users;
}

export async function setGroupAccess(id: string, userId: string, level: Level | null): Promise<void> {
  await call("PUT", `/api/groups/${encodeURIComponent(id)}/access`, { userId, level });
}

export interface PhoneAccessScreen {
  phone: string;
  users: AccessRowPhone[];
  groups: GroupRef[];
  name: string;
  notes: string;
}

export async function fetchPhoneAccess(phone: string): Promise<PhoneAccessScreen> {
  return call("GET", `/api/phones/${encodeURIComponent(phone)}/access`);
}

export async function setPhoneAccess(phone: string, userId: string, level: Level | null): Promise<void> {
  await call("PUT", `/api/phones/${encodeURIComponent(phone)}/access`, { userId, level });
}

export async function setPhoneDetails(phone: string, details: { name?: string; notes?: string; tags?: string[] }): Promise<{ id: string; name: string; notes: string; tags?: string[] }> {
  return call("PUT", `/api/phones/${encodeURIComponent(phone)}/meta`, details);
}

export async function setPhoneGroups(phone: string, groupIds: string[]): Promise<GroupRef[]> {
  return (await call<{ groups: GroupRef[] }>("PUT", `/api/phones/${encodeURIComponent(phone)}/groups`, { groupIds })).groups;
}
