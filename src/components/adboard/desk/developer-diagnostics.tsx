"use client";

import { useCallback, useEffect, useState } from "react";
import { devicesClient } from "@/lib/api/client";
import { agentBaseUrl } from "@/lib/api/auth";
import { useAgentLink } from "@/lib/api/agent-link";
import { getNode, type NodeInfo } from "@/lib/api/node";
import { filterProps, parseDiagnostics, rowsOf, type Diagnostics } from "@/lib/desk/diagnostics-core";
import { formatUptime } from "@/lib/desk/node-core";
import { androidPhones } from "@/lib/devices/phone-kind";
import type { Device } from "@/lib/devices/types";
import { EmptyState } from "@/components/adboard/desk/bits";

const card = "flex min-w-0 flex-col gap-2 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4";
const field = "h-11 min-h-11 min-w-0 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] px-2 text-xs text-[var(--pc-ink)]";
const button = "h-11 rounded-lg border border-[var(--pc-line)] px-3 text-sm disabled:opacity-50";
const muted = "text-xs text-[var(--pc-muted)]";
const pre = "max-h-96 overflow-auto whitespace-pre-wrap break-all rounded-xl border border-[var(--pc-line)] bg-[var(--pc-frame)] p-3 font-mono text-xs text-[var(--pc-ink)]";

const message = (error: unknown) => (error instanceof Error ? error.message : "Request failed");

async function diag(device: Device, section: string, filter?: string): Promise<string> {
  const response = await devicesClient.runCommand([device], "diag", section, filter);
  const result = response.results[0];
  if (!result?.ok) throw new Error(result?.error || "No result");
  return result.output || "";
}

function Table({ title, rows, note }: { title: string; rows: Array<[string, string]>; note?: string }) {
  return (
    <section className={card}>
      <h3 className="t-heading text-[var(--pc-ink)]">{title}</h3>
      <dl className="grid grid-cols-[9rem_minmax(0,1fr)] gap-y-1 text-sm">
        {rows.map(([label, value]) => (
          <div key={label} className="contents">
            <dt className="text-[var(--pc-muted)]">{label}</dt>
            <dd className="break-all font-mono text-xs text-[var(--pc-ink)]">{value}</dd>
          </div>
        ))}
      </dl>
      {note && <p className={muted}>{note}</p>}
    </section>
  );
}

/** How long `/api/health` takes from this page, and what the agent says about itself. */
function AgentLinkCard() {
  const link = useAgentLink();
  const [node, setNode] = useState<NodeInfo | null>(null);
  const [rtt, setRtt] = useState<string>("—");

  useEffect(() => {
    const base = agentBaseUrl();
    if (base === null) return;
    let live = true;
    const read = async () => {
      const started = performance.now();
      try {
        await fetch(`${base}/api/health`, { cache: "no-store" });
        if (live) setRtt(`${Math.round(performance.now() - started)} ms`);
      } catch {
        if (live) setRtt("no answer");
      }
      const next = await getNode().catch(() => null);
      if (live) setNode(next);
    };
    void read();
    const timer = window.setInterval(() => void read(), 5_000);
    return () => {
      live = false;
      window.clearInterval(timer);
    };
  }, []);

  return (
    <Table
      title="ADBoard agent and connection"
      rows={[
        ["Mode", node?.mode ?? "—"],
        ["Version", node ? `${node.version} (protocol ${node.protocol})` : "—"],
        ["Uptime", node ? formatUptime(node.uptimeSecs) : "—"],
        ["Page ↔ agent", link.phase],
        ["Round trip", rtt],
        ["Outages seen", String(link.outages)],
        ["Agent restarts seen", String(link.restarts)],
        ["Open pages", node ? String(node.browsers) : "—"],
        ["Connected agents", node ? String(node.agents) : "—"],
        ["MCP server", node ? (node.mcpEnabled ? "on" : "off") : "—"],
      ]}
      note="Round trip is one health request. Outages and restarts are counted since this page loaded."
    />
  );
}

function Getprop({ device }: { device: Device }) {
  const [text, setText] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const shown = text === null ? null : filterProps(text, query);

  async function load() {
    setBusy(true);
    setNote(null);
    try {
      setText(await diag(device, "getprop"));
    } catch (error) {
      setNote(message(error));
    } finally {
      setBusy(false);
    }
  }

  async function copy(value: string) {
    try {
      await navigator.clipboard.writeText(value);
      setNote("Copied.");
    } catch {
      // Plain http on a LAN has no clipboard.
      setNote("The browser refused the clipboard. Select the text instead.");
    }
  }

  return (
    <section className={card} data-getprop>
      <h3 className="t-heading text-[var(--pc-ink)]">System properties</h3>
      <div className="flex flex-wrap gap-2">
        <button type="button" className={button} disabled={busy} onClick={() => void load()}>
          {text === null ? "Read getprop" : "Read again"}
        </button>
        {text !== null && (
          <>
            <input aria-label="Search properties" className={`${field} flex-1`} placeholder="Search" value={query} onChange={(event) => setQuery(event.target.value)} />
            <button
              type="button"
              className={button}
              onClick={() => void copy(shown ?? "")}
            >
              Copy
            </button>
          </>
        )}
      </div>
      {note && <p className={muted} role="status">{note}</p>}
      {shown !== null && <pre className={pre}>{shown || "No match."}</pre>}
    </section>
  );
}

function LogSnapshot({ device }: { device: Device }) {
  const [level, setLevel] = useState("W");
  const [search, setSearch] = useState("");
  const [text, setText] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function load() {
    setBusy(true);
    setNote(null);
    try {
      setText(await diag(device, "logcat", `${level}|${search}`));
    } catch (error) {
      setNote(message(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className={card} data-logcat-snapshot>
      <h3 className="t-heading text-[var(--pc-ink)]">Logcat snapshot</h3>
      <form
        className="flex flex-wrap gap-2"
        onSubmit={(event) => {
          event.preventDefault();
          void load();
        }}
      >
        <select aria-label="Minimum level" className={field} value={level} onChange={(event) => setLevel(event.target.value)}>
          {["V", "D", "I", "W", "E", "F"].map((item) => (
            <option key={item}>{item}</option>
          ))}
        </select>
        <input aria-label="Filter lines" className={`${field} flex-1`} placeholder="Filter" value={search} onChange={(event) => setSearch(event.target.value)} />
        <button type="submit" className={button} disabled={busy}>
          Take snapshot
        </button>
      </form>
      <p className={muted}>The newest 400 lines at this level, at most 128 KB. The Logcat tab follows the log live.</p>
      {note && <p className="text-xs text-[var(--pc-warn)]" role="alert">{note}</p>}
      {text !== null && <pre className={pre}>{text || "No matching lines."}</pre>}
    </section>
  );
}

function Phone({ device, onHardware }: { device: Device; onHardware: (id: string) => void }) {
  const [data, setData] = useState<Diagnostics | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(
    () =>
      diag(device, "runtime").then(
        (text) => {
          const parsed = parseDiagnostics(text);
          setData(parsed);
          setError(parsed ? null : "The agent's answer could not be read.");
        },
        (failed: unknown) => setError(message(failed)),
      ),
    // The id names the phone; the object changes on every battery tick.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [device.id],
  );
  useEffect(() => {
    void load();
  }, [load]);

  return (
    <>
      <div className="flex flex-wrap items-center gap-3">
        <button
          type="button"
          className={button}
          disabled={busy}
          onClick={() => {
            setBusy(true);
            void load().finally(() => setBusy(false));
          }}
        >
          Refresh
        </button>
        <button type="button" className="h-11 text-sm text-[var(--pc-accent)]" onClick={() => onHardware(device.id)}>
          Hardware details are in Device management
        </button>
      </div>
      {error && <p className="text-xs text-[var(--pc-warn)]" role="alert">{error}</p>}
      {!data && !error && <p className={muted}>Reading {device.name}…</p>}
      {data && (
        <div className="grid min-w-0 gap-3 lg:grid-cols-2">
          <Table
            title="ADB and transport"
            rows={rowsOf(data.adb, [
              ["version", "ADB"],
              ["state", "State"],
              ["transport", "Transport"],
              ["serial", "Serial / endpoint"],
              ["details", "adb devices -l"],
            ])}
          />
          <Table
            title="scrcpy session"
            rows={[
              ...rowsOf(data.stream, [
                ["state", "Stream"],
                ["backend", "Backend"],
                ["serverVersion", "Server version"],
                ["codec", "Codec"],
                ["videoSize", "Video size"],
                ["maxSize", "Max size"],
                ["targetFps", "Target FPS"],
                ["sourceFps", "Source FPS (1 s)"],
                ["targetBitrate", "Target bitrate"],
                ["frames", "Frames"],
                ["keyframes", "Keyframes"],
                ["viewers", "Viewers"],
                ["virtualDisplays", "Virtual displays"],
              ]),
              ...rowsOf(data.display, [
                ["size", "Screen size"],
                ["density", "Density"],
                ["orientation", "Orientation"],
              ]),
            ]}
            note="A still screen sends few frames, so a low source FPS is normal. — means unset or not reported."
          />
          <Table
            title="Shizuku runtime"
            rows={rowsOf(data.shizuku, [
              ["installed", "Installed"],
              ["version", "Version"],
              ["fork", "Fork"],
              ["running", "Server running"],
              ["uid", "Privilege UID"],
              ["privilege", "Privilege"],
              ["binder", "Binder"],
            ])}
          />
          <Table
            title="Developer flags"
            rows={rowsOf(data.flags, [
              ["development_settings_enabled", "Developer options"],
              ["adb_enabled", "USB debugging"],
              ["adb_wifi_enabled", "Wireless debugging"],
              ["stay_on_while_plugged_in", "Stay awake plugged in"],
            ])}
          />
        </div>
      )}
      <Getprop device={device} />
      <LogSnapshot device={device} />
    </>
  );
}

/** Developer → Diagnostics: runtime facts for developing against a phone. All read-only. */
export function DeveloperDiagnostics({
  devices,
  preferred,
  onHardware,
}: {
  devices: Device[];
  preferred: Device | null;
  onHardware: (deviceId: string) => void;
}) {
  const android = androidPhones(devices);
  const [picked, setPicked] = useState(preferred?.id ?? "");
  const device = android.find((d) => d.id === picked) ?? android.find((d) => d.status === "online") ?? android[0] ?? null;

  return (
    <div className="flex min-w-0 flex-col gap-3" data-developer-diagnostics>
      <AgentLinkCard />
      {!device && <EmptyState title="No Android phones">Connect a phone to read its diagnostics.</EmptyState>}
      {device && (
        <>
          <label className="flex flex-col gap-1 text-sm text-[var(--pc-ink)] sm:max-w-xs">
            Phone
            <select className={field} value={device.id} onChange={(event) => setPicked(event.target.value)}>
              {android.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.name}
                </option>
              ))}
            </select>
          </label>
          {device.status === "online" ? (
            <Phone key={device.id} device={device} onHardware={onHardware} />
          ) : (
            <EmptyState title={`${device.name} is ${device.status}`}>Reconnect it to read diagnostics.</EmptyState>
          )}
        </>
      )}
    </div>
  );
}
