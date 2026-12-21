"use client";

import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import { cn } from "@/lib/utils";
import {
  changeGroupMembers,
  createGroup,
  deleteGroup,
  fetchGroupAccess,
  listGroups,
  setGroupAccess,
  updateGroup,
  type AccessRowGroup,
  type GroupInfo,
  type GroupList,
} from "@/lib/api/admin";
import { GROUP_COLORS, groupsOf, personLabel, type Level } from "@/lib/access/access-core";
import { Checkbox } from "@/components/ui/checkbox";
import { ConfirmDialog, EmptyState, PanelFrame, PrimaryButton } from "@/components/adboard/desk/bits";
import { useDesk } from "@/components/adboard/desk/desk-context";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";
import {
  Block,
  CARD,
  ColorPicker,
  GroupBadge,
  GroupBadges,
  Labelled,
  LevelSelect,
  ModalFrame,
  Note,
  fieldClass,
} from "@/components/adboard/desk/access-ui";

function errorText(error: unknown, fallback: string): string {
  return error instanceof Error && error.message ? error.message : fallback;
}

/**
 * Groups organise phones, and double as tags: each phone in a group wears its badge in the phone list. Global Admins make,
 * rename and delete groups; whoever is Full Admin on a group manages its phones and who has access through it.
 */
export function GroupsPanel() {
  const session = useAgentSessionInfo();
  const [list, setList] = useState<GroupList | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  const reload = useCallback(() => setTick((n) => n + 1), []);
  const [editing, setEditing] = useState<GroupInfo | "new" | null>(null);
  const [phonesOf, setPhonesOf] = useState<string | null>(null);
  const [accessOf, setAccessOf] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    listGroups()
      .then((result) => {
        if (cancelled) return;
        setList(result);
        setLoadError(null);
      })
      .catch((error: unknown) => {
        if (!cancelled) setLoadError(errorText(error, "Could not load the groups."));
      });
    return () => {
      cancelled = true;
    };
  }, [tick]);

  const groups = list?.groups ?? [];
  const directory = list?.directory ?? [];
  const phonesGroup = groups.find((g) => g.id === phonesOf) ?? null;
  const accessGroup = groups.find((g) => g.id === accessOf) ?? null;
  const readOnly = directory.filter((entry) => !groups.some((g) => g.id === entry.id));

  return (
    <PanelFrame title="Groups" panel="groups" clean description="Put phones in groups. A group is also a tag: its badge shows on each of its phones.">
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        <button type="button" className="pc-toggle pc-toggle-md" onClick={reload}>
          Refresh
        </button>
        {session.isGlobalAdmin && (
          <PrimaryButton className="ml-auto" onClick={() => setEditing("new")}>
            New group
          </PrimaryButton>
        )}
      </div>

      {loadError && (
        <p role="alert" className="text-sm text-[var(--pc-warn)]">
          {loadError}
        </p>
      )}
      {list && groups.length === 0 && (
        <EmptyState title="No groups to manage.">
          {session.isGlobalAdmin
            ? "Make a group, then add phones to it and give people access through it."
            : "You manage a group when a Global Admin makes you its Full Admin. You can put a phone you administer in any group from the phone's menu, under Details and access."}
        </EmptyState>
      )}

      <ul className="grid min-w-0 gap-3 sm:grid-cols-2 xl:grid-cols-3" data-groups-list>
        {groups.map((group) => (
          <li key={group.id} data-group-row={group.name} className={CARD}>
            <div className="flex min-w-0 items-center gap-2">
              <GroupBadge group={group} className="text-sm" />
              <span className="ml-auto shrink-0 text-meta text-[var(--pc-muted)]">
                {group.members.length} phone{group.members.length === 1 ? "" : "s"}
              </span>
            </div>
            <div className="mt-1 flex flex-wrap gap-2">
              <button type="button" className="pc-toggle pc-toggle-sm" onClick={() => setPhonesOf(group.id)} aria-label={`Phones in ${group.name}`}>
                Phones
              </button>
              <button type="button" className="pc-toggle pc-toggle-sm" onClick={() => setAccessOf(group.id)} aria-label={`Who has access through ${group.name}`}>
                Access
              </button>
              <button type="button" className="pc-toggle pc-toggle-sm" onClick={() => setEditing(group)} aria-label={`Rename or recolour ${group.name}`}>
                {session.isGlobalAdmin ? "Rename, colour, delete" : "Rename, colour"}
              </button>
            </div>
          </li>
        ))}
      </ul>

      {readOnly.length > 0 && (
        <Block title="Other groups" help="You are not an admin of these. You can still put a phone you administer in one.">
          <span className="flex flex-wrap gap-1.5">
            {readOnly.map((group) => (
              <GroupBadge key={group.id} group={group} />
            ))}
          </span>
        </Block>
      )}

      {editing && (
        <GroupEditDialog
          group={editing === "new" ? null : editing}
          canDelete={session.isGlobalAdmin}
          onClose={() => setEditing(null)}
          onChanged={reload}
        />
      )}
      {phonesGroup && <GroupPhonesDialog group={phonesGroup} onClose={() => setPhonesOf(null)} onChanged={reload} />}
      {accessGroup && <GroupAccessDialog group={accessGroup} onClose={() => setAccessOf(null)} />}
    </PanelFrame>
  );
}

function GroupEditDialog({ group, canDelete, onClose, onChanged }: { group: GroupInfo | null; canDelete: boolean; onClose: () => void; onChanged: () => void }) {
  const [name, setName] = useState(group?.name ?? "");
  const [color, setColor] = useState(group?.color ?? GROUP_COLORS[0]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!name.trim()) {
      setError("Enter a name.");
      return;
    }
    setBusy(true);
    setError(null);
    const work = group ? updateGroup(group.id, { name: name.trim(), color }) : createGroup(name.trim(), color);
    work
      .then(() => {
        onChanged();
        onClose();
      })
      .catch((err: unknown) => {
        setError(errorText(err, "Could not save the group."));
        setBusy(false);
      });
  };

  return (
    <ModalFrame title={group ? `Edit ${group.name}` : "New group"} onClose={onClose}>
      <form onSubmit={submit} className="flex flex-col gap-3" data-group-form>
        <Labelled label="Name">
          <input autoFocus value={name} onChange={(e) => setName(e.target.value)} maxLength={40} className={fieldClass} />
        </Labelled>
        <Labelled label="Colour">
          <ColorPicker value={color} onChange={setColor} />
        </Labelled>
        <div className="flex min-w-0 items-center gap-2 text-sm text-[var(--pc-muted)]">
          Preview
          <GroupBadge group={{ id: "preview", name: name.trim() || "Group name", color }} />
        </div>
        {error && (
          <p role="alert" className="text-sm text-[var(--pc-warn)]">
            {error}
          </p>
        )}
        <div className="flex flex-wrap items-center justify-end gap-2">
          {group && canDelete && (
            <button type="button" className="pc-toggle pc-toggle-md mr-auto" disabled={busy} onClick={() => setConfirming(true)}>
              Delete group…
            </button>
          )}
          <button type="button" className="h-11 min-h-11 rounded-xl border border-[var(--pc-line)] px-3 text-sm" onClick={onClose}>
            Cancel
          </button>
          <PrimaryButton type="submit" disabled={busy}>
            {group ? "Save" : "Create group"}
          </PrimaryButton>
        </div>
      </form>
      {confirming && group && (
        <ConfirmDialog
          title={`Delete ${group.name}?`}
          body="The phones stay as they are. People lose any access this group gave them, and the badge disappears from its phones."
          confirmLabel="Delete group"
          busy={busy}
          onCancel={() => setConfirming(false)}
          onConfirm={() => {
            setConfirming(false);
            setBusy(true);
            deleteGroup(group.id)
              .then(() => {
                onChanged();
                onClose();
              })
              .catch((err: unknown) => {
                setError(errorText(err, "Could not delete the group."));
                setBusy(false);
              });
          }}
        />
      )}
    </ModalFrame>
  );
}

/** Tick the phones that belong in the group; Save adds and removes the difference in one go. */
function GroupPhonesDialog({ group, onClose, onChanged }: { group: GroupInfo; onClose: () => void; onChanged: () => void }) {
  const desk = useDesk();
  const initial = useMemo(() => new Set(group.members), [group.members]);
  const [checked, setChecked] = useState<Set<string>>(() => new Set(group.members));
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ text: string; bad: boolean } | null>(null);

  const phones = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return desk.devices.filter((d) => !needle || `${d.name} ${d.model}`.toLowerCase().includes(needle));
  }, [desk.devices, query]);
  const add = [...checked].filter((id) => !initial.has(id));
  const remove = [...initial].filter((id) => !checked.has(id));
  const changed = add.length + remove.length;

  const set = (ids: string[], on: boolean) =>
    setChecked((current) => {
      const next = new Set(current);
      for (const id of ids) {
        if (on) next.add(id);
        else next.delete(id);
      }
      return next;
    });

  return (
    <ModalFrame
      title={`Phones in ${group.name}`}
      onClose={onClose}
      footer={
        <>
          <button type="button" className="h-11 min-h-11 rounded-xl border border-[var(--pc-line)] px-3 text-sm" onClick={onClose}>
            Cancel
          </button>
          <PrimaryButton
            disabled={busy || changed === 0}
            onClick={() => {
              setBusy(true);
              setMessage(null);
              changeGroupMembers(group.id, { add, remove })
                .then(() => {
                  onChanged();
                  onClose();
                })
                .catch((err: unknown) => {
                  setMessage({ text: errorText(err, "Could not change the group."), bad: true });
                  setBusy(false);
                });
            }}
          >
            {changed === 0 ? "No changes" : `Save (${add.length ? `+${add.length}` : ""}${add.length && remove.length ? " " : ""}${remove.length ? `−${remove.length}` : ""})`}
          </PrimaryButton>
        </>
      }
    >
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        <input type="search" aria-label="Search phones" placeholder="Search phones" value={query} onChange={(e) => setQuery(e.target.value)} className={cn(fieldClass, "min-w-0 flex-1")} />
        <button type="button" className="pc-toggle pc-toggle-md" onClick={() => set(phones.map((p) => p.id), true)}>
          Select shown
        </button>
        <button type="button" className="pc-toggle pc-toggle-md" onClick={() => set(phones.map((p) => p.id), false)}>
          Clear shown
        </button>
      </div>
      {phones.length === 0 && <EmptyState title="No phones to show." />}
      <ul className="flex flex-col" data-group-phones>
        {phones.map((phone) => (
          <li key={phone.id}>
            <label className="pc-choice-row">
              <Checkbox checked={checked.has(phone.id)} data-group-phone={phone.id} onChange={(event) => set([phone.id], event.target.checked)} aria-label={`${phone.name} in ${group.name}`} />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm">{phone.name}</span>
                <GroupBadges groups={groupsOf(phone).filter((g) => g.id !== group.id)} className="mt-0.5" />
              </span>
            </label>
          </li>
        ))}
      </ul>
      <Note message={message} />
    </ModalFrame>
  );
}

/** Who has access through this group, and at what level. Applies to every phone in the group. */
function GroupAccessDialog({ group, onClose }: { group: GroupInfo; onClose: () => void }) {
  const [users, setUsers] = useState<AccessRowGroup[] | null>(null);
  const [tick, setTick] = useState(0);
  const [busy, setBusy] = useState<string | null>(null);
  const [message, setMessage] = useState<{ text: string; bad: boolean } | null>(null);

  useEffect(() => {
    let cancelled = false;
    fetchGroupAccess(group.id)
      .then((rows) => {
        if (!cancelled) setUsers(rows);
      })
      .catch((error: unknown) => {
        if (!cancelled) setMessage({ text: errorText(error, "Could not load who has access."), bad: true });
      });
    return () => {
      cancelled = true;
    };
  }, [group.id, tick]);

  const change = (userId: string, level: Level | null) => {
    setBusy(userId);
    setMessage(null);
    setGroupAccess(group.id, userId, level)
      .then(() => {
        setMessage({ text: "Saved.", bad: false });
        setTick((n) => n + 1);
      })
      .catch((error: unknown) => setMessage({ text: errorText(error, "Could not change that."), bad: true }))
      .finally(() => setBusy(null));
  };

  return (
    <ModalFrame title={`Access through ${group.name}`} onClose={onClose}>
      <p className="text-sm text-[var(--pc-muted)]">
        What someone has here applies to every phone in the group. A level set on one phone for that person wins over it, and with several groups the highest level wins. Global Admins always have everything.
      </p>
      {users && users.length === 0 && <EmptyState title="No other users yet." />}
      <ul className="flex flex-col divide-y divide-[var(--pc-line)]" data-group-access>
        {(users ?? []).map((user) => (
          <li key={user.id} data-group-access-user={user.username} className="flex min-w-0 flex-wrap items-center gap-2 py-2">
            <span className="min-w-0 flex-1 truncate text-sm text-[var(--pc-ink)]">{personLabel(user)}</span>
            <div className="w-40 shrink-0">
              <LevelSelect label={`Access for ${personLabel(user)}`} value={user.level} inheritLabel="Not set" levels={["view", "control", "admin"]} disabled={busy !== null} onChange={(level) => change(user.id, level)} />
            </div>
          </li>
        ))}
      </ul>
      <Note message={message} />
    </ModalFrame>
  );
}
