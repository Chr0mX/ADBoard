"use client";

import { useEffect, useState, type FormEvent } from "react";
import { cn } from "@/lib/utils";
import {
  fetchPhoneAccess,
  listGroups,
  setPhoneAccess,
  setPhoneDetails,
  setPhoneGroups,
  type PhoneAccessScreen,
} from "@/lib/api/admin";
import { LEVEL_HELP, canAdminister, groupsOf, levelOf, personLabel, sourceText, type GroupRef, type Level } from "@/lib/access/access-core";
import { Checkbox } from "@/components/ui/checkbox";
import { PrimaryButton } from "@/components/adboard/desk/bits";
import type { Device } from "@/lib/devices/types";
import { Block, GroupBadges, Labelled, LevelBadge, LevelSelect, ModalFrame, Note, fieldClass } from "@/components/adboard/desk/access-ui";

function errorText(error: unknown, fallback: string): string {
  return error instanceof Error && error.message ? error.message : fallback;
}

/**
 * One phone's details: what you may do on it and why, its notes and groups. A phone's Full Admin (and a Global Admin)
 * can also rename it, change its notes and groups, and say who else may use it.
 */
export function PhoneDetailsDialog({ device, onClose }: { device: Device; onClose: () => void }) {
  const admin = canAdminister(device);
  const level = levelOf(device);
  const [screen, setScreen] = useState<PhoneAccessScreen | null>(null);
  const [directory, setDirectory] = useState<GroupRef[]>([]);
  const [tick, setTick] = useState(0);
  const [name, setName] = useState<string | null>(null);
  const [notes, setNotes] = useState<string | null>(null);
  const [groupIds, setGroupIds] = useState<Set<string> | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [message, setMessage] = useState<{ text: string; bad: boolean } | null>(null);

  useEffect(() => {
    if (!admin) return;
    let cancelled = false;
    Promise.all([fetchPhoneAccess(device.id), listGroups()])
      .then(([access, groups]) => {
        if (cancelled) return;
        setScreen(access);
        setDirectory(groups.directory);
        // Start the form from what the server holds, once; later reloads refresh the access list only.
        setName((current) => current ?? access.name);
        setNotes((current) => current ?? access.notes);
        setGroupIds((current) => current ?? new Set(access.groups.map((g) => g.id)));
      })
      .catch((error: unknown) => {
        if (!cancelled) setMessage({ text: errorText(error, "Could not load this phone's access."), bad: true });
      });
    return () => {
      cancelled = true;
    };
  }, [admin, device.id, tick]);

  const run = async (key: string, work: () => Promise<string>, reload = false) => {
    setBusy(key);
    setMessage(null);
    try {
      setMessage({ text: await work(), bad: false });
      if (reload) setTick((n) => n + 1);
    } catch (error) {
      setMessage({ text: errorText(error, "That did not work."), bad: true });
    } finally {
      setBusy(null);
    }
  };

  const saveDetails = (event: FormEvent) => {
    event.preventDefault();
    void run("details", async () => {
      await setPhoneDetails(device.id, { name: (name ?? "").trim(), notes: (notes ?? "").trim() });
      return "Saved. A blank name goes back to the phone's own name.";
    });
  };

  return (
    <ModalFrame title={device.name} onClose={onClose} wide>
      <div className="flex min-w-0 flex-col gap-1" data-phone-details>
        <p className="text-sm text-[var(--pc-muted)]">
          {[device.model, device.host].filter(Boolean).join(" · ")}
        </p>
        <span className="flex min-w-0 flex-wrap items-center gap-2 text-sm">
          <span className="text-[var(--pc-muted)]">Your access</span>
          <LevelBadge level={level} />
          <span className="text-meta text-[var(--pc-muted)]" data-access-source>
            {sourceText(device.access?.source)}
          </span>
        </span>
        <p className="text-xs text-[var(--pc-muted)]">{LEVEL_HELP[level]}</p>
        <GroupBadges groups={groupsOf(device)} className="mt-1" />
        {device.notes && <p className="mt-1 whitespace-pre-wrap text-sm text-[var(--pc-ink)]">{device.notes}</p>}
      </div>

      {admin && screen && (
        <>
          <form onSubmit={saveDetails} className="flex flex-col gap-3" data-phone-details-form>
            <Block title="Name and notes" help="The name replaces the phone's own name for everyone. Notes are visible to anyone who can see the phone.">
              <Labelled label="Name">
                <input value={name ?? ""} onChange={(e) => setName(e.target.value)} maxLength={80} placeholder="The phone's own name" className={fieldClass} />
              </Labelled>
              <Labelled label="Notes">
                <textarea value={notes ?? ""} onChange={(e) => setNotes(e.target.value)} maxLength={500} rows={2} className={cn(fieldClass, "h-auto min-h-16 py-2 pointer-fine:h-auto")} />
              </Labelled>
              <div>
                <PrimaryButton type="submit" disabled={busy !== null}>
                  Save name and notes
                </PrimaryButton>
              </div>
            </Block>
          </form>

          <Block title="Groups" help="Everyone with access to a group gets that access to this phone, unless a level is set on the phone itself.">
            {directory.length === 0 && <p className="text-xs text-[var(--pc-muted)]">There are no groups yet. A Global Admin makes them on the Groups page.</p>}
            <ul className="flex flex-col" data-phone-groups>
              {directory.map((group) => (
                <li key={group.id}>
                  <label className="pc-choice-row">
                    <Checkbox
                      checked={groupIds?.has(group.id) ?? false}
                      aria-label={`In group ${group.name}`}
                      onChange={(event) =>
                        setGroupIds((current) => {
                          const next = new Set(current ?? []);
                          if (event.target.checked) next.add(group.id);
                          else next.delete(group.id);
                          return next;
                        })
                      }
                    />
                    <GroupBadges groups={[group]} />
                  </label>
                </li>
              ))}
            </ul>
            {directory.length > 0 && (
              <div>
                <button
                  type="button"
                  className="pc-toggle pc-toggle-md"
                  disabled={busy !== null}
                  onClick={() =>
                    void run(
                      "groups",
                      async () => {
                        await setPhoneGroups(device.id, [...(groupIds ?? [])]);
                        return "Groups saved.";
                      },
                      true,
                    )
                  }
                >
                  Save groups
                </button>
              </div>
            )}
          </Block>

          <Block title="Who can use this phone" help="Set a level here to override what someone gets from groups. No Access hides the phone from them even if a group would show it.">
            {screen.users.length === 0 && <p className="text-xs text-[var(--pc-muted)]">There are no other users yet.</p>}
            <ul className="flex flex-col divide-y divide-[var(--pc-line)]" data-phone-access-list>
              {screen.users.map((user) => (
                <li key={user.id} data-phone-access-user={user.username} className="grid min-w-0 gap-2 py-2 sm:grid-cols-[minmax(0,1fr)_11rem] sm:items-center">
                  <span className="flex min-w-0 flex-col gap-1">
                    <span className="min-w-0 truncate text-sm text-[var(--pc-ink)]">{personLabel(user)}</span>
                    <span className="flex min-w-0 flex-wrap items-center gap-2 text-meta text-[var(--pc-muted)]">
                      <LevelBadge level={user.effective.level} />
                      <span>{sourceText(user.effective.source)}</span>
                    </span>
                  </span>
                  <LevelSelect
                    label={`Access for ${personLabel(user)}`}
                    value={user.override}
                    inheritLabel="Follow groups"
                    disabled={busy !== null}
                    onChange={(next: Level | null) =>
                      void run(
                        user.id,
                        async () => {
                          await setPhoneAccess(device.id, user.id, next);
                          return `${personLabel(user)} updated.`;
                        },
                        true,
                      )
                    }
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
