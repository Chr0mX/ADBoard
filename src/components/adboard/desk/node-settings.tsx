"use client";

import { useCallback, useEffect, useState } from "react";
import {
  addController,
  getNode,
  listControllers,
  putNode,
  removeController,
  testController,
  updateController,
  type Controller,
  type NodeInfo,
} from "@/lib/api/node";
import { EMPTY_FORM, formInput, probeText, type ControllerForm, type NodeMode } from "@/lib/desk/node-core";
import { ConfirmDialog, PrimaryButton, TextField } from "@/components/adboard/desk/bits";
import { ControllerCompare } from "@/components/adboard/desk/controller-compare";
import { SwitchRow } from "@/components/ui/switch";

const small = "h-11 rounded-lg border border-[var(--pc-line)] px-3 text-sm disabled:opacity-50";
const muted = "text-xs text-[var(--pc-muted)]";

/** Told to the mode gate, so the page changes at once instead of at its next look. */
export const NODE_CHANGED_EVENT = "adboard:node-changed";

const message = (error: unknown) => (error instanceof Error ? error.message : "Request failed");

function useNode() {
  const [node, setNode] = useState<NodeInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    getNode().then(
      (next) => live && setNode(next),
      (failed: unknown) => live && setError(message(failed)),
    );
    return () => {
      live = false;
    };
  }, []);
  return { node, setNode, error, setError };
}

/** Settings → Node mode: Controller or Agent, applied at once. */
export function NodeModeBody() {
  const { node, setNode, error, setError } = useNode();
  const [confirm, setConfirm] = useState<NodeMode | null>(null);
  const [busy, setBusy] = useState(false);
  const [httpBase, setHttpBase] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);

  async function save(body: { mode?: NodeMode; httpBase?: string }) {
    setBusy(true);
    setError(null);
    setSaved(false);
    try {
      setNode(await putNode(body));
      setSaved(true);
      if (body.mode) window.dispatchEvent(new Event(NODE_CHANGED_EVENT));
    } catch (failed) {
      setError(message(failed));
    } finally {
      setBusy(false);
      setConfirm(null);
    }
  }

  if (!node) return <p className={muted}>{error ?? "Loading…"}</p>;
  return (
    <div className="flex flex-col gap-3" data-node-mode>
      <p className={muted}>
        Controller shows every phone and tool. Agent only serves this computer&apos;s phones to a controller, with a short page of its
        own. The change applies at once; no restart.
      </p>
      <div className="pc-segmented self-start" role="group" aria-label="Node mode">
        {(["controller", "agent"] as const).map((mode) => (
          <button
            key={mode}
            type="button"
            className="pc-segment px-4 text-sm"
            aria-pressed={node.mode === mode}
            disabled={busy || node.locked}
            onClick={() => node.mode !== mode && setConfirm(mode)}
            data-node-mode-choice={mode}
          >
            {mode === "controller" ? "Controller" : "Agent"}
          </button>
        ))}
      </div>
      {node.locked && (
        <p className="text-xs text-[var(--pc-warn)]">
          Read-only: set by {node.source === "cli" ? "the --role flag" : "ADBOARD_ROLE"} on the ADBoard computer.
        </p>
      )}
      {node.mode === "agent" && (
        <form
          className="flex flex-col gap-2"
          onSubmit={(event) => {
            event.preventDefault();
            void save({ httpBase: httpBase ?? node.httpBase });
          }}
        >
          <TextField
            label="Address the controller reaches this agent at"
            value={httpBase ?? node.httpBase}
            onChange={(value) => !node.httpBaseLocked && setHttpBase(value)}
            placeholder="http://192.168.1.20:3848"
          />
          <p className={muted}>
            {node.httpBaseLocked
              ? "Read-only: set by ADBOARD_HTTP_BASE."
              : "Video and commands from the controller go here. Left empty, only a controller on this computer can reach the agent."}
          </p>
          <button type="submit" className={`${small} self-start`} disabled={busy || node.httpBaseLocked || httpBase === null}>
            Save address
          </button>
        </form>
      )}
      {saved && <p className={muted} role="status">Saved.</p>}
      {error && <p className="text-xs text-[var(--pc-warn)]" role="alert">{error}</p>}
      {confirm && (
        <ConfirmDialog
          title={confirm === "agent" ? "Switch to Agent mode?" : "Switch to Controller mode?"}
          body={
            confirm === "agent"
              ? "Connected agents are disconnected, and macros, schedules, Quiet cycle and text reading pause. You can switch back from the agent page."
              : "This computer stops following its controller and shows every tool again."
          }
          confirmLabel="Switch"
          busy={busy}
          onCancel={() => setConfirm(null)}
          onConfirm={() => void save({ mode: confirm })}
        />
      )}
    </div>
  );
}

/** Settings → Controllers: other ADBoard controllers, and in Agent mode the one to follow. */
export function ControllersBody({ agent = false }: { agent?: boolean }) {
  const [list, setList] = useState<Controller[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState<{ id: string | null; form: ControllerForm } | null>(null);
  const [removing, setRemoving] = useState<Controller | null>(null);
  const [comparing, setComparing] = useState<Controller | null>(null);
  const [results, setResults] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState<string | null>(null);

  const reload = useCallback(async () => {
    try {
      setList(await listControllers());
    } catch (failed) {
      setError(message(failed));
    }
  }, []);
  useEffect(() => {
    // Loaded in the background: a controller that is down never holds up the page.
    void listControllers().then(setList, (failed: unknown) => setError(message(failed)));
  }, []);

  async function run(id: string, action: () => Promise<unknown>) {
    setBusy(id);
    setError(null);
    try {
      await action();
      await reload();
      return true;
    } catch (failed) {
      setError(message(failed));
      return false;
    } finally {
      setBusy(null);
    }
  }

  async function test(id: string) {
    setBusy(id);
    setResults((prev) => ({ ...prev, [id]: "Testing…" }));
    try {
      const probe = await testController(id);
      setResults((prev) => ({ ...prev, [id]: probeText(probe) }));
    } catch (failed) {
      setResults((prev) => ({ ...prev, [id]: message(failed) }));
    } finally {
      setBusy(null);
    }
  }

  async function submit() {
    if (!editing) return;
    const input = formInput(editing.form);
    const id = editing.id;
    if (await run("form", () => (id ? updateController(id, input) : addController(input)))) setEditing(null);
  }

  const set = (patch: Partial<ControllerForm>) => setEditing((now) => (now ? { ...now, form: { ...now.form, ...patch } } : now));
  const active = list?.find((c) => c.enabled)?.id;

  return (
    <div className="flex flex-col gap-3" data-controllers>
      <p className={muted}>
        {agent
          ? "This agent follows the first enabled controller. The token is the controller's ADBOARD_TOKEN."
          : "Other ADBoard controllers. In Agent mode this computer follows the first enabled one."}
      </p>
      {list?.length === 0 && <p className={muted}>No controllers saved.</p>}
      <ul className="flex flex-col gap-2">
        {list?.map((c) => (
          <li key={c.id} className="flex flex-col gap-2 rounded-xl border border-[var(--pc-line)] p-3" data-controller={c.id}>
            <div className="flex flex-wrap items-baseline justify-between gap-2">
              <span className="text-sm font-semibold text-[var(--pc-ink)]">{c.name}</span>
              <span className={muted}>
                {c.enabled ? (c.id === active ? "Enabled · followed in Agent mode" : "Enabled") : "Disabled"}
                {c.hasToken ? " · token saved" : " · no token"}
                {c.tlsVerify ? "" : " · certificate not checked"}
              </span>
            </div>
            <p className="break-all font-mono text-xs text-[var(--pc-ink)]">{c.url}</p>
            {(c.notes || c.tags.length > 0) && <p className={muted}>{[c.tags.join(", "), c.notes].filter(Boolean).join(" · ")}</p>}
            {results[c.id] && <p className={muted} role="status">{results[c.id]}</p>}
            <div className="flex flex-wrap gap-2">
              <button type="button" className={small} disabled={busy != null} onClick={() => void test(c.id)}>
                Test connection
              </button>
              {/* An agent keeps no macros of its own; without the token the other one shows its library to nobody. */}
              {!agent && (
                <button
                  type="button"
                  className={small}
                  disabled={busy != null || !c.hasToken}
                  title={c.hasToken ? undefined : "Save this controller's token first"}
                  onClick={() => setComparing(c)}
                  data-controller-compare
                >
                  Compare macros…
                </button>
              )}
              <button type="button" className={small} disabled={busy != null} onClick={() => void run(c.id, () => updateController(c.id, { enabled: !c.enabled }))}>
                {c.enabled ? "Disable" : "Enable"}
              </button>
              <button
                type="button"
                className={small}
                disabled={busy != null}
                onClick={() =>
                  setEditing({
                    id: c.id,
                    form: { ...EMPTY_FORM, ...c, token: "", clearToken: false, timeoutSecs: String(c.timeoutSecs), tags: c.tags.join(", ") },
                  })
                }
              >
                Edit
              </button>
              <button type="button" className={small} disabled={busy != null} onClick={() => setRemoving(c)}>
                Remove
              </button>
            </div>
          </li>
        ))}
      </ul>
      {comparing && <ControllerCompare controller={comparing} onClose={() => setComparing(null)} />}
      {!editing && (
        <button type="button" className={`${small} self-start`} onClick={() => setEditing({ id: null, form: EMPTY_FORM })} data-controller-add>
          Add controller
        </button>
      )}
      {editing && (
        <form
          className="flex flex-col gap-2 rounded-xl border border-[var(--pc-line)] p-3"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          <TextField label="Display name" value={editing.form.name} onChange={(name) => set({ name })} />
          <TextField label="Base URL" value={editing.form.url} onChange={(url) => set({ url })} placeholder="https://host/adboard" />
          <label className="flex flex-col gap-1 text-sm text-[var(--pc-ink)]">
            Token
            <input
              type="password"
              autoComplete="new-password"
              value={editing.form.token}
              placeholder={editing.id ? "Unchanged" : "ADBOARD_TOKEN of that controller"}
              onChange={(event) => set({ token: event.target.value })}
              className="h-11 min-h-11 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] px-2 text-xs text-[var(--pc-ink)]"
            />
          </label>
          {editing.id && (
            <SwitchRow label="Remove the saved token" checked={editing.form.clearToken} onChange={(event) => set({ clearToken: event.target.checked })} />
          )}
          <SwitchRow label="Enabled" checked={editing.form.enabled} onChange={(event) => set({ enabled: event.target.checked })} />
          <SwitchRow
            label="Verify TLS certificate"
            description="Switch off only for a self-signed certificate on your own network"
            checked={editing.form.tlsVerify}
            onChange={(event) => set({ tlsVerify: event.target.checked })}
          />
          <TextField label="Timeout (seconds)" value={editing.form.timeoutSecs} onChange={(timeoutSecs) => set({ timeoutSecs })} />
          <TextField label="Tags (comma separated)" value={editing.form.tags} onChange={(tags) => set({ tags })} />
          <TextField label="Notes" value={editing.form.notes} onChange={(notes) => set({ notes })} />
          <p className={muted}>Changing the server address drops the saved token unless you enter one.</p>
          <div className="flex flex-wrap gap-2">
            <PrimaryButton type="submit" disabled={busy != null}>
              {editing.id ? "Save" : "Add"}
            </PrimaryButton>
            <button type="button" className={small} onClick={() => setEditing(null)}>
              Cancel
            </button>
          </div>
        </form>
      )}
      {error && <p className="text-xs text-[var(--pc-warn)]" role="alert">{error}</p>}
      {removing && (
        <ConfirmDialog
          title={`Remove ${removing.name}?`}
          body="Its address and token are deleted from this computer."
          confirmLabel="Remove"
          busy={busy != null}
          onCancel={() => setRemoving(null)}
          onConfirm={() => void run(removing.id, () => removeController(removing.id)).then(() => setRemoving(null))}
        />
      )}
    </div>
  );
}
