"use client";

import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import { KeyRound } from "lucide-react";
import { cn } from "@/lib/utils";
import {
  createUser,
  deleteUser,
  fetchUserAccess,
  issueSetupLink,
  listGroups,
  listUserPasskeys,
  listUsers,
  resetUserPassword,
  resetUserTwoStep,
  revokeUserPasskey,
  setGroupAccess,
  setPhoneAccess,
  updateUser,
  type GroupInfo,
  type UserAccess,
  type UserPasskey,
} from "@/lib/api/admin";
import {
  MIN_PASSWORD,
  ago,
  lockoutReason,
  passwordProblem,
  personLabel,
  setupLinkUrl,
  sortUsers,
  sourceText,
  type Level,
  type Role,
  type UserRow,
  type UserStatus,
} from "@/lib/access/access-core";
import { ChoiceGroup } from "@/components/ui/choice-group";
import { ConfirmDialog, EmptyState, PanelFrame, PrimaryButton } from "@/components/adboard/desk/bits";
import {
  Block,
  CARD,
  GroupBadges,
  Labelled,
  LevelBadge,
  LevelSelect,
  ModalFrame,
  Note,
  RoleBadge,
  StatusBadge,
  fieldClass,
} from "@/components/adboard/desk/access-ui";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";

function when(text: string | null | undefined): string {
  if (!text) return "never";
  const date = new Date(text);
  return Number.isNaN(date.getTime()) ? text : date.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

function errorText(error: unknown, fallback: string): string {
  return error instanceof Error && error.message ? error.message : fallback;
}

/** Everyone who can sign in: who they are, what they may do, when they last came and from where. Global Admins only. */
export function UsersPanel() {
  const [users, setUsers] = useState<UserRow[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  const [query, setQuery] = useState("");
  const [creating, setCreating] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [accessId, setAccessId] = useState<string | null>(null);
  const reload = useCallback(() => setTick((n) => n + 1), []);

  useEffect(() => {
    let cancelled = false;
    listUsers()
      .then((rows) => {
        if (cancelled) return;
        setUsers(rows);
        setLoadError(null);
      })
      .catch((error: unknown) => {
        if (!cancelled) setLoadError(errorText(error, "Could not load the users."));
      });
    return () => {
      cancelled = true;
    };
  }, [tick]);

  const shown = useMemo(() => {
    const needle = query.trim().toLowerCase();
    const rows = sortUsers(users ?? []);
    return needle ? rows.filter((u) => `${u.username} ${u.displayName} ${u.notes}`.toLowerCase().includes(needle)) : rows;
  }, [users, query]);
  const editing = users?.find((u) => u.id === editingId) ?? null;
  const accessUser = users?.find((u) => u.id === accessId) ?? null;

  return (
    <PanelFrame title="Users" panel="users" clean description="People who can sign in to ADBoard, and what each may do.">
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        <input
          type="search"
          aria-label="Search users"
          placeholder="Search users"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          className={cn(fieldClass, "min-w-0 flex-1 sm:max-w-xs sm:flex-none")}
        />
        <button type="button" className="pc-toggle pc-toggle-md" onClick={reload}>
          Refresh
        </button>
        <PrimaryButton className="ml-auto" onClick={() => setCreating(true)}>
          Add user
        </PrimaryButton>
      </div>

      {loadError && (
        <p role="alert" className="text-sm text-[var(--pc-warn)]">
          {loadError}
        </p>
      )}
      {users && shown.length === 0 && (
        <EmptyState title={query ? "No one matches that search." : "No users yet."}>
          {query ? "Try a different name." : "Add the first person and choose what they may do."}
        </EmptyState>
      )}

      <ul className={cn(CARD, "gap-0 divide-y divide-[var(--pc-line)] p-0")} data-users-list>
        {shown.map((user) => (
          <li key={user.id} data-user-row={user.username} className="grid min-w-0 gap-2 p-3 sm:grid-cols-[minmax(0,2fr)_minmax(0,1.5fr)_auto] sm:items-center sm:gap-4">
            <div className="flex min-w-0 flex-col gap-1">
              <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                <span className="min-w-0 truncate text-sm font-medium text-[var(--pc-ink)]">{personLabel(user)}</span>
                {user.displayName.trim() && <span className="truncate text-meta text-[var(--pc-muted)]">@{user.username}</span>}
                <RoleBadge role={user.role} />
                <StatusBadge status={user.status} />
              </span>
              {(user.mustChangePassword || user.setupPending || !user.hasPassword || user.passkeys > 0 || user.twoStep) && (
                <span className="flex flex-wrap items-center gap-x-3 text-meta text-[var(--pc-muted)]">
                  {user.setupPending && <span>Setup link waiting</span>}
                  {!user.hasPassword && !user.setupPending && <span>No password set</span>}
                  {user.mustChangePassword && <span>Must change password</span>}
                  {user.passkeys > 0 && (
                    <span className="inline-flex items-center gap-1">
                      <KeyRound className="size-3" aria-hidden />
                      {user.passkeys} passkey{user.passkeys === 1 ? "" : "s"}
                    </span>
                  )}
                  {user.twoStep && <span>Two-step sign-in</span>}
                </span>
              )}
            </div>
            <div className="min-w-0 text-meta text-[var(--pc-muted)]" data-user-last-login>
              {user.lastLogin ? (
                <>
                  <span className="block text-[var(--pc-ink)]" title={when(user.lastLogin.ts)}>
                    Last sign-in {ago(user.lastLogin.ts)}
                  </span>
                  <span className="block truncate font-mono">{user.lastLogin.ip}</span>
                </>
              ) : (
                <span>Never signed in</span>
              )}
            </div>
            <div className="flex flex-wrap gap-2 sm:justify-end">
              <button type="button" className="pc-toggle pc-toggle-sm" onClick={() => setEditingId(user.id)} aria-label={`Edit ${personLabel(user)}`}>
                Edit
              </button>
              <button type="button" className="pc-toggle pc-toggle-sm" onClick={() => setAccessId(user.id)} aria-label={`Phone access for ${personLabel(user)}`}>
                Phone access
              </button>
            </div>
          </li>
        ))}
      </ul>

      {creating && (
        <CreateUserDialog
          onClose={() => setCreating(false)}
          onCreated={() => {
            reload();
          }}
        />
      )}
      {editing && users && <EditUserDialog user={editing} users={users} onClose={() => setEditingId(null)} onChanged={reload} />}
      {accessUser && <UserAccessDialog user={accessUser} onClose={() => setAccessId(null)} />}
    </PanelFrame>
  );
}

// ---- create ----

/** The one-time link, ready to copy. Shown once: only a hash of it is kept. */
function SetupLink({ token, hours }: { token: string; hours?: number }) {
  const url = setupLinkUrl(window.location.origin, token);
  const [copied, setCopied] = useState(false);
  return (
    <div className="flex min-w-0 flex-col gap-2" data-setup-link>
      <p className="text-sm text-[var(--pc-muted)]">
        Send this link to the person. It works once{hours ? ` and expires after ${hours} hours` : ""}, and it will not be shown again.
      </p>
      <div className="flex min-w-0 flex-wrap gap-2">
        <input readOnly aria-label="Setup link" value={url} onFocus={(event) => event.currentTarget.select()} className={cn(fieldClass, "min-w-0 flex-1 font-mono text-xs")} />
        <button
          type="button"
          className="pc-toggle pc-toggle-md"
          onClick={() => {
            void navigator.clipboard
              ?.writeText(url)
              .then(() => setCopied(true))
              .catch(() => setCopied(false));
          }}
        >
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
    </div>
  );
}

function CreateUserDialog({ onClose, onCreated }: { onClose: () => void; onCreated: () => void }) {
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [notes, setNotes] = useState("");
  const [role, setRole] = useState<Role>("standard");
  const [status, setStatus] = useState<UserStatus>("active");
  const [mode, setMode] = useState<"password" | "link">("password");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [mustChange, setMustChange] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [created, setCreated] = useState<{ name: string; token: string | null; hours?: number } | null>(null);

  const problem = !username.trim() ? "Enter a username." : mode === "password" ? passwordProblem(password, confirm) : null;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (problem || busy) {
      setError(problem);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const row = await createUser({
        username: username.trim(),
        displayName: displayName.trim(),
        notes: notes.trim(),
        role,
        status,
        password: mode === "password" ? password : undefined,
        mustChangePassword: mode === "password" && mustChange,
      });
      onCreated();
      setCreated({ name: personLabel(row), token: row.setupToken ?? null, hours: row.setupHours });
    } catch (err) {
      setError(errorText(err, "Could not create the user."));
    } finally {
      setBusy(false);
    }
  };

  if (created) {
    return (
      <ModalFrame
        title="User added"
        onClose={onClose}
        footer={<PrimaryButton onClick={onClose}>Done</PrimaryButton>}
      >
        <p className="text-sm text-[var(--pc-ink)]">
          <strong>{created.name}</strong> can sign in{created.token ? " once they have chosen a password." : "."}
        </p>
        {created.token ? (
          <SetupLink token={created.token} hours={created.hours} />
        ) : (
          <p className="text-sm text-[var(--pc-muted)]">
            {mustChange ? "They will be asked to choose their own password the first time they sign in." : "Give them the password you set."} They see no phones until you give them access: use Phone access.
          </p>
        )}
      </ModalFrame>
    );
  }

  return (
    <ModalFrame title="Add user" onClose={onClose}>
      <form onSubmit={submit} className="flex flex-col gap-3" data-create-user>
        <Labelled label="Username">
          <input autoFocus autoCapitalize="none" autoComplete="off" value={username} onChange={(e) => setUsername(e.target.value)} className={fieldClass} />
        </Labelled>
        <Labelled label="Display name (optional)">
          <input value={displayName} onChange={(e) => setDisplayName(e.target.value)} maxLength={80} className={fieldClass} />
        </Labelled>
        <Labelled label="Notes (optional)">
          <textarea value={notes} onChange={(e) => setNotes(e.target.value)} maxLength={500} rows={2} className={cn(fieldClass, "h-auto min-h-16 py-2 pointer-fine:h-auto")} />
        </Labelled>
        <div className="grid gap-3 sm:grid-cols-2">
          <Labelled label="Role">
            <select value={role} onChange={(e) => setRole(e.target.value as Role)} className={cn(fieldClass, "px-2")} aria-label="Role">
              <option value="standard">Standard: only the phones they are given</option>
              <option value="global_admin">Global Admin: everything</option>
            </select>
          </Labelled>
          <Labelled label="Account">
            <select value={status} onChange={(e) => setStatus(e.target.value as UserStatus)} className={cn(fieldClass, "px-2")} aria-label="Account status">
              <option value="active">Active</option>
              <option value="disabled">Disabled (cannot sign in yet)</option>
            </select>
          </Labelled>
        </div>
        <Block title="First sign-in">
          <ChoiceGroup label="First sign-in" className="flex flex-wrap gap-2">
            {(
              [
                ["password", "Set a password now"],
                ["link", "Send a one-time setup link"],
              ] as const
            ).map(([id, label]) => (
              <button key={id} type="button" role="radio" aria-checked={mode === id} className="pc-toggle pc-toggle-md" onClick={() => setMode(id)}>
                {label}
              </button>
            ))}
          </ChoiceGroup>
          {mode === "password" ? (
            <>
              <div className="grid gap-3 sm:grid-cols-2">
                <Labelled label="Password">
                  <input type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} className={fieldClass} />
                </Labelled>
                <Labelled label="Confirm password">
                  <input type="password" autoComplete="new-password" value={confirm} onChange={(e) => setConfirm(e.target.value)} className={fieldClass} />
                </Labelled>
              </div>
              <label className="pc-choice-row">
                <input type="checkbox" className="pc-checkbox" checked={mustChange} onChange={(e) => setMustChange(e.target.checked)} />
                <span className="min-w-0 flex-1">Ask them to choose their own password at first sign-in</span>
              </label>
              <p className="text-xs text-[var(--pc-muted)]">At least {MIN_PASSWORD} characters.</p>
            </>
          ) : (
            <p className="text-xs text-[var(--pc-muted)]">You get a link to send them. They open it and choose their own password; it works once.</p>
          )}
        </Block>
        {error && (
          <p role="alert" className="text-sm text-[var(--pc-warn)]">
            {error}
          </p>
        )}
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="h-11 min-h-11 rounded-xl border border-[var(--pc-line)] px-3 text-sm" onClick={onClose}>
            Cancel
          </button>
          <PrimaryButton type="submit" disabled={busy}>
            {busy ? "Adding…" : "Add user"}
          </PrimaryButton>
        </div>
      </form>
    </ModalFrame>
  );
}

// ---- edit ----

function EditUserDialog({ user, users, onClose, onChanged }: { user: UserRow; users: UserRow[]; onClose: () => void; onChanged: () => void }) {
  const session = useAgentSessionInfo();
  const [username, setUsername] = useState(user.username);
  const [displayName, setDisplayName] = useState(user.displayName);
  const [notes, setNotes] = useState(user.notes);
  const [role, setRole] = useState<Role>(user.role);
  const [status, setStatus] = useState<UserStatus>(user.status);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ text: string; bad: boolean } | null>(null);
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [mustChange, setMustChange] = useState(true);
  const [link, setLink] = useState<{ token: string; hours: number } | null>(null);
  const [passkeys, setPasskeys] = useState<UserPasskey[] | null>(null);
  const [passkeyTick, setPasskeyTick] = useState(0);
  const [confirming, setConfirming] = useState<null | { kind: "delete" } | { kind: "two-step" } | { kind: "passkey"; passkey: UserPasskey }>(null);

  useEffect(() => {
    let cancelled = false;
    listUserPasskeys(user.id)
      .then((rows) => {
        if (!cancelled) setPasskeys(rows);
      })
      .catch(() => {
        if (!cancelled) setPasskeys([]);
      });
    return () => {
      cancelled = true;
    };
  }, [user.id, passkeyTick]);

  const isSelf = session.username?.toLowerCase() === user.username.toLowerCase();
  const demoteBlock = role !== user.role && role === "standard" ? lockoutReason(users, user.id, "demote") : null;
  const disableBlock = status !== user.status && status === "disabled" ? lockoutReason(users, user.id, "disable") : null;
  const deleteBlock = lockoutReason(users, user.id, "delete");
  const profileBlock = demoteBlock ?? disableBlock;

  const run = async (work: () => Promise<string>) => {
    setBusy(true);
    setMessage(null);
    try {
      setMessage({ text: await work(), bad: false });
      onChanged();
    } catch (error) {
      setMessage({ text: errorText(error, "That did not work."), bad: true });
    } finally {
      setBusy(false);
    }
  };

  const saveProfile = (event: FormEvent) => {
    event.preventDefault();
    if (profileBlock) return;
    const changes: Parameters<typeof updateUser>[1] = {};
    if (username.trim() !== user.username) changes.username = username.trim();
    if (displayName.trim() !== user.displayName) changes.displayName = displayName.trim();
    if (notes.trim() !== user.notes) changes.notes = notes.trim();
    if (role !== user.role) changes.role = role;
    if (status !== user.status) changes.status = status;
    if (Object.keys(changes).length === 0) {
      setMessage({ text: "Nothing to save.", bad: false });
      return;
    }
    void run(async () => {
      await updateUser(user.id, changes);
      return status === "disabled" && user.status !== "disabled" ? "Saved. They were signed out and their phone connections closed." : "Saved.";
    });
  };

  const passwordIssue = password || confirm ? passwordProblem(password, confirm) : null;

  return (
    <ModalFrame title={`Edit ${personLabel(user)}`} onClose={onClose} wide>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-meta text-[var(--pc-muted)]" data-user-facts>
        <span>Added {when(user.created)}</span>
        <span>{user.lastLogin ? `Last sign-in ${when(user.lastLogin.ts)} from ${user.lastLogin.ip}` : "Never signed in"}</span>
        <span>
          {user.sessions} browser{user.sessions === 1 ? "" : "s"} signed in
        </span>
      </div>

      <form onSubmit={saveProfile} className="flex flex-col gap-3" data-edit-user>
        <Block title="Profile">
          <div className="grid gap-3 sm:grid-cols-2">
            <Labelled label="Username">
              <input autoCapitalize="none" value={username} onChange={(e) => setUsername(e.target.value)} className={fieldClass} />
            </Labelled>
            <Labelled label="Display name">
              <input value={displayName} onChange={(e) => setDisplayName(e.target.value)} maxLength={80} className={fieldClass} />
            </Labelled>
          </div>
          <Labelled label="Notes">
            <textarea value={notes} onChange={(e) => setNotes(e.target.value)} maxLength={500} rows={2} className={cn(fieldClass, "h-auto min-h-16 py-2 pointer-fine:h-auto")} />
          </Labelled>
          <div className="grid gap-3 sm:grid-cols-2">
            <Labelled label="Role">
              <select value={role} onChange={(e) => setRole(e.target.value as Role)} className={cn(fieldClass, "px-2")} aria-label="Role">
                <option value="standard">Standard</option>
                <option value="global_admin">Global Admin</option>
              </select>
            </Labelled>
            <Labelled label="Account">
              <select value={status} onChange={(e) => setStatus(e.target.value as UserStatus)} className={cn(fieldClass, "px-2")} aria-label="Account status">
                <option value="active">Active</option>
                <option value="disabled">Disabled</option>
              </select>
            </Labelled>
          </div>
          {profileBlock && (
            <p role="alert" className="text-sm text-[var(--pc-warn)]" data-lockout>
              {profileBlock}
            </p>
          )}
          {isSelf && status === "disabled" && !profileBlock && <p className="text-xs text-[var(--pc-warn)]">This is your own account: you will be signed out.</p>}
          <div>
            <PrimaryButton type="submit" disabled={busy || Boolean(profileBlock)}>
              Save changes
            </PrimaryButton>
          </div>
        </Block>
      </form>

      <Block title="Password" help="Resetting signs this person out of every browser. Setting one yourself is fine for a first sign-in; a link lets them choose their own.">
        <div className="grid gap-3 sm:grid-cols-2">
          <Labelled label="New password">
            <input type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} className={fieldClass} />
          </Labelled>
          <Labelled label="Confirm password">
            <input type="password" autoComplete="new-password" value={confirm} onChange={(e) => setConfirm(e.target.value)} className={fieldClass} />
          </Labelled>
        </div>
        <label className="pc-choice-row">
          <input type="checkbox" className="pc-checkbox" checked={mustChange} onChange={(e) => setMustChange(e.target.checked)} />
          <span className="min-w-0 flex-1">They must choose a new password at next sign-in</span>
        </label>
        {passwordIssue && <p className="text-xs text-[var(--pc-warn)]">{passwordIssue}</p>}
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            className="pc-toggle pc-toggle-md"
            disabled={busy || !password || Boolean(passwordIssue)}
            onClick={() =>
              void run(async () => {
                await resetUserPassword(user.id, password, mustChange);
                setPassword("");
                setConfirm("");
                return "Password reset. Their browsers were signed out.";
              })
            }
          >
            Reset password
          </button>
          <button
            type="button"
            className="pc-toggle pc-toggle-md"
            disabled={busy}
            onClick={() =>
              void run(async () => {
                setLink(await issueSetupLink(user.id).then((r) => ({ token: r.setupToken, hours: r.hours })));
                return "A new one-time link was made.";
              })
            }
          >
            Make a one-time setup link
          </button>
        </div>
        {link && <SetupLink token={link.token} hours={link.hours} />}
      </Block>

      <Block title="Passkeys" help="Revoking a passkey stops it signing in; the password still works.">
        {passkeys && passkeys.length === 0 && <p className="text-xs text-[var(--pc-muted)]">No passkeys.</p>}
        <ul className="flex flex-col divide-y divide-[var(--pc-line)]" data-user-passkeys>
          {(passkeys ?? []).map((passkey) => (
            <li key={passkey.id} className="flex min-w-0 flex-wrap items-center gap-2 py-2">
              <KeyRound className="size-4 shrink-0 text-[var(--pc-muted)]" aria-hidden />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm text-[var(--pc-ink)]">{passkey.name}</span>
                <span className="block text-meta text-[var(--pc-muted)]">
                  Added {when(passkey.created)} · Last used {when(passkey.lastUsed)}
                </span>
              </span>
              <button type="button" className="pc-toggle pc-toggle-sm" disabled={busy} onClick={() => setConfirming({ kind: "passkey", passkey })} aria-label={`Revoke ${passkey.name}`}>
                Revoke
              </button>
            </li>
          ))}
        </ul>
      </Block>

      {user.twoStep && (
        <Block title="Two-step sign-in" help="On: a code from their app is asked for after the password. Turn it off only when they have lost the phone and the recovery codes.">
          <div>
            <button type="button" className="pc-toggle pc-toggle-md" disabled={busy} onClick={() => setConfirming({ kind: "two-step" })}>
              Turn off for {personLabel(user)}
            </button>
          </div>
        </Block>
      )}

      <Note message={message} />

      <Block title="Delete" help="Removes the account, its passkeys and everything it was given access to. Their browsers are signed out at once.">
        {deleteBlock && (
          <p className="text-sm text-[var(--pc-warn)]" data-lockout>
            {deleteBlock}
          </p>
        )}
        <div>
          <button type="button" className="pc-toggle pc-toggle-md" disabled={busy || Boolean(deleteBlock)} onClick={() => setConfirming({ kind: "delete" })}>
            Delete user…
          </button>
        </div>
      </Block>

      {confirming?.kind === "delete" && (
        <ConfirmDialog
          title={`Delete ${personLabel(user)}?`}
          body="They are signed out immediately and their phone connections close. This cannot be undone."
          confirmLabel="Delete"
          requirePhrase={user.username}
          busy={busy}
          onCancel={() => setConfirming(null)}
          onConfirm={() => {
            setConfirming(null);
            setBusy(true);
            deleteUser(user.id)
              .then(() => {
                onChanged();
                onClose();
              })
              .catch((error: unknown) => {
                setMessage({ text: errorText(error, "Could not delete the user."), bad: true });
                setBusy(false);
              });
          }}
        />
      )}
      {confirming?.kind === "two-step" && (
        <ConfirmDialog
          title={`Turn off two-step sign-in for ${personLabel(user)}?`}
          body="Their password alone will sign them in until they set it up again. Make sure it is really them who asked."
          confirmLabel="Turn off"
          busy={busy}
          onCancel={() => setConfirming(null)}
          onConfirm={() => {
            setConfirming(null);
            void run(async () => {
              await resetUserTwoStep(user.id);
              return "Two-step sign-in is off for them.";
            });
          }}
        />
      )}
      {confirming?.kind === "passkey" && (
        <ConfirmDialog
          title="Revoke this passkey?"
          body={`"${confirming.passkey.name}" will no longer sign ${personLabel(user)} in.`}
          confirmLabel="Revoke"
          busy={busy}
          onCancel={() => setConfirming(null)}
          onConfirm={() => {
            const target = confirming.passkey;
            setConfirming(null);
            void run(async () => {
              await revokeUserPasskey(user.id, target.id);
              setPasskeyTick((n) => n + 1);
              return `Passkey "${target.name}" revoked.`;
            });
          }}
        />
      )}
    </ModalFrame>
  );
}

// ---- what a user may do on each phone ----

function UserAccessDialog({ user, onClose }: { user: UserRow; onClose: () => void }) {
  const [data, setData] = useState<UserAccess | null>(null);
  const [groups, setGroups] = useState<GroupInfo[]>([]);
  const [tick, setTick] = useState(0);
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [message, setMessage] = useState<{ text: string; bad: boolean } | null>(null);
  const isAdmin = user.role === "global_admin";

  useEffect(() => {
    let cancelled = false;
    Promise.all([fetchUserAccess(user.id), listGroups()])
      .then(([access, list]) => {
        if (cancelled) return;
        setData(access);
        setGroups(list.groups);
      })
      .catch((error: unknown) => {
        if (!cancelled) setMessage({ text: errorText(error, "Could not load their access."), bad: true });
      });
    return () => {
      cancelled = true;
    };
  }, [user.id, tick]);

  const change = async (key: string, work: () => Promise<void>, done: string) => {
    setBusy(key);
    setMessage(null);
    try {
      await work();
      setMessage({ text: done, bad: false });
      setTick((n) => n + 1);
    } catch (error) {
      setMessage({ text: errorText(error, "That did not work."), bad: true });
    } finally {
      setBusy(null);
    }
  };

  const grantOf = (groupId: string): Level | null => data?.groupGrants.find((g) => g.groupId === groupId)?.level ?? null;
  const phones = (data?.phones ?? []).filter((phone) => !filter || phone.groups.some((g) => g.id === filter));
  const name = personLabel(user);

  return (
    <ModalFrame title={`Phone access: ${name}`} onClose={onClose} wide>
      {isAdmin ? (
        <p className="text-sm text-[var(--pc-muted)]">Global Admins have full access to every phone, so there is nothing to grant. Make {name} a Standard user to limit what they see.</p>
      ) : (
        <>
          <p className="text-sm text-[var(--pc-muted)]">
            With no access set, {name} sees no phones. A setting on a phone beats the groups it is in; with several groups the highest level wins.
          </p>
          {groups.length > 0 && (
            <Block title="Groups" help="Access given to a group applies to every phone in it.">
              <ul className="flex flex-col divide-y divide-[var(--pc-line)]" data-user-group-grants>
                {groups.map((group) => (
                  <li key={group.id} className="flex min-w-0 flex-wrap items-center gap-2 py-2">
                    <span className="min-w-0 flex-1">
                      <GroupBadges groups={[group]} />
                      <span className="mt-0.5 block text-meta text-[var(--pc-muted)]">
                        {group.members.length} phone{group.members.length === 1 ? "" : "s"}
                      </span>
                    </span>
                    <div className="w-40 shrink-0">
                      <LevelSelect
                        label={`Access to group ${group.name}`}
                        value={grantOf(group.id)}
                        inheritLabel="Not set"
                        levels={["view", "control", "admin"]}
                        disabled={busy !== null}
                        onChange={(level) => void change(group.id, () => setGroupAccess(group.id, user.id, level), `Group ${group.name} updated.`)}
                      />
                    </div>
                  </li>
                ))}
              </ul>
            </Block>
          )}
          <Block title="Phones">
            {groups.length > 0 && (
              <select aria-label="Show phones in group" value={filter} onChange={(event) => setFilter(event.target.value)} className={cn(fieldClass, "w-full px-2 sm:w-64")}>
                <option value="">All phones</option>
                {groups.map((group) => (
                  <option key={group.id} value={group.id}>
                    {group.name}
                  </option>
                ))}
              </select>
            )}
            {data && phones.length === 0 && <EmptyState title="No phones to show." />}
            <ul className="flex flex-col divide-y divide-[var(--pc-line)]" data-user-phone-access>
              {phones.map((phone) => (
                <li key={phone.id} data-phone-access={phone.id} className="grid min-w-0 gap-2 py-2 sm:grid-cols-[minmax(0,1fr)_11rem] sm:items-center">
                  <div className="flex min-w-0 flex-col gap-1">
                    <span className="min-w-0 truncate text-sm text-[var(--pc-ink)]">{phone.name}</span>
                    <GroupBadges groups={phone.groups} />
                    <span className="flex min-w-0 flex-wrap items-center gap-2 text-meta text-[var(--pc-muted)]">
                      <LevelBadge level={phone.effective.level} />
                      <span data-access-source>{sourceText(phone.effective.source)}</span>
                    </span>
                  </div>
                  <LevelSelect
                    label={`Access to ${phone.name}`}
                    value={phone.override}
                    inheritLabel="Follow groups"
                    disabled={busy !== null}
                    onChange={(level) => void change(phone.id, () => setPhoneAccess(phone.id, user.id, level), `${phone.name} updated.`)}
                  />
                </li>
              ))}
            </ul>
          </Block>
        </>
      )}
      <Note message={message} />
    </ModalFrame>
  );
}
