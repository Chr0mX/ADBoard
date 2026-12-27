"use client";

import { useEffect, useState } from "react";
import { devicesClient } from "@/lib/api/client";
import { getEvents, getNode, type NodeEvent, type NodeInfo } from "@/lib/api/node";
import { formatUptime } from "@/lib/desk/node-core";
import type { Device } from "@/lib/devices/types";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";
import { ControllersBody, NodeModeBody } from "@/components/adboard/desk/node-settings";
import { EmptyState } from "@/components/adboard/desk/bits";
import { WirelessAdb } from "@/components/adboard/wireless-adb";
import { RecoveryDialog } from "@/components/adboard/recovery-dialog";
import { RECOVERY } from "@/lib/ui/phone-recovery";
import { BrandMark } from "@/components/brand/brand-logo";
import { sentenceCase } from "@/lib/utils";

const TABS = [
  { id: "status", label: "Status" },
  { id: "devices", label: "Phones" },
  { id: "log", label: "Log" },
  { id: "settings", label: "Settings" },
] as const;

const card = "flex min-w-0 flex-col gap-2 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4";
const muted = "text-xs text-[var(--pc-muted)]";
const REFRESH_MS = 5_000;

/** Poll `load` while the page is open; a failure keeps the last answer and says why. */
function usePolled<T>(load: () => Promise<T>) {
  const [value, setValue] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    const read = () =>
      load().then(
        (next) => {
          if (!live) return;
          setValue(next);
          setError(null);
        },
        (failed: unknown) => live && setError(failed instanceof Error ? failed.message : "Request failed"),
      );
    void read();
    const timer = window.setInterval(() => void read(), REFRESH_MS);
    return () => {
      live = false;
      window.clearInterval(timer);
    };
  }, [load]);
  return { value, error };
}

const loadDevices = () => devicesClient.listDevices();
const loadEvents = () => getEvents(50);

function Status() {
  const { value: node, error } = usePolled<NodeInfo>(getNode);
  if (!node) return <p className={muted}>{error ?? "Loading…"}</p>;
  const link = node.link;
  const rows: Array<[string, string]> = [
    ["Name", node.hostName],
    ["Node id", node.hostId],
    ["Mode", "Agent"],
    ["Version", `${node.version} (protocol ${node.protocol})`],
    ["Uptime", formatUptime(node.uptimeSecs)],
    ["Controller", node.uplink ?? (link && link.state !== "off" ? "configured" : "none configured")],
    ["Link", link ? sentenceCase(link.state) : "—"],
    ["Reconnects", link ? String(Math.max(0, link.connections - 1)) : "—"],
  ];
  return (
    <section className={card} data-agent-status>
      <h2 className="t-heading">This agent</h2>
      <dl className="grid grid-cols-[8rem_minmax(0,1fr)] gap-y-1 text-sm">
        {rows.map(([label, text]) => (
          <div key={label} className="contents">
            <dt className="text-[var(--pc-muted)]">{label}</dt>
            <dd className="break-all font-mono text-xs text-[var(--pc-ink)]">{text}</dd>
          </div>
        ))}
      </dl>
      {link?.lastError && <p className="text-xs text-[var(--pc-warn)]">{link.lastError}</p>}
      {node.uplinkFromEnv && <p className={muted}>The controller address is set by ADBOARD_CONTROLLER_URL; the saved list is not used.</p>}
      {error && <p className="text-xs text-[var(--pc-warn)]">{error}</p>}
    </section>
  );
}

function Phones({ admin }: { admin: boolean }) {
  const { value: devices, error } = usePolled<Device[]>(loadDevices);
  const [note, setNote] = useState<string | null>(null);
  const [asking, setAsking] = useState<Device | null>(null);
  const reconnect = async (device: Device) => {
    setAsking(null);
    try {
      const response = await devicesClient.runCommand([device], "reconnect");
      const failed = response.results.find((r) => !r.ok);
      setNote(failed ? failed.error || "Failed" : `${RECOVERY.reconnect.label}: sent to ${device.name}.`);
    } catch (failed) {
      setNote(failed instanceof Error ? failed.message : "Request failed");
    }
  };
  return (
    <>
      <section className={card} data-agent-devices>
        <h2 className="t-heading">Phones on this computer</h2>
        {devices?.length === 0 && <EmptyState title="No phones">Plug a phone in by USB, or add one over Wi-Fi below.</EmptyState>}
        <ul className="flex flex-col gap-2">
          {devices?.map((device) => (
            <li key={device.id} className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--pc-line)] p-3">
              <span className="min-w-0">
                <span className="block text-sm font-semibold text-[var(--pc-ink)]">{device.name}</span>
                <span className={`block break-all font-mono ${muted}`}>
                  {device.serial} · {device.connection === "usb" ? "USB" : "Network"} · {device.battery}% battery
                </span>
              </span>
              <span className="flex items-center gap-2">
                <span className={`text-xs ${device.status === "online" ? "text-[var(--pc-signal)]" : "text-[var(--pc-warn)]"}`}>
                  {sentenceCase(device.status)}
                </span>
                {admin && (
                  <button type="button" className="h-11 rounded-lg border border-[var(--pc-line)] px-3 text-sm" onClick={() => setAsking(device)}>
                    {RECOVERY.reconnect.label}
                  </button>
                )}
              </span>
            </li>
          ))}
        </ul>
        {note && <p className={muted} role="status">{note}</p>}
        {error && <p className="text-xs text-[var(--pc-warn)]">{error}</p>}
        {asking && <RecoveryDialog reconnect={[asking]} onCancel={() => setAsking(null)} onConfirm={() => void reconnect(asking)} />}
      </section>
      {admin && (
        <section className={card}>
          <h2 className="t-heading">Wireless ADB</h2>
          <WirelessAdb initialOpen />
        </section>
      )}
    </>
  );
}

function Log() {
  const { value: events, error } = usePolled<NodeEvent[]>(loadEvents);
  return (
    <section className={card} data-agent-log>
      <h2 className="t-heading">Recent events</h2>
      {events?.length === 0 && <p className={muted}>Nothing yet.</p>}
      <ul className="flex flex-col gap-1 font-mono text-xs">
        {events?.map((event) => (
          <li key={event.id} className={event.severity === "info" ? "text-[var(--pc-ink)]" : "text-[var(--pc-warn)]"}>
            <span className="text-[var(--pc-muted)]">{new Date(event.at).toLocaleString()}</span> {event.summary}
          </li>
        ))}
      </ul>
      {error && <p className="text-xs text-[var(--pc-warn)]">{error}</p>}
    </section>
  );
}

/** The whole page of a node in Agent mode: status, phones, a short log, and the settings that matter here. */
export function AgentApp() {
  const session = useAgentSessionInfo();
  const admin = session.isGlobalAdmin;
  const [tab, setTab] = useState<(typeof TABS)[number]["id"]>("status");
  const tabs = TABS.filter((item) => admin || item.id === "status" || item.id === "devices");

  useEffect(() => {
    document.title = "ADBoard Agent";
  }, []);

  return (
    <div className="pc-shell fixed inset-0 flex flex-col overflow-hidden pt-[env(safe-area-inset-top)]" data-agent-app>
      <header className="flex shrink-0 items-center gap-2 border-b border-[var(--pc-line)] px-3 py-2">
        <BrandMark className="size-7 shrink-0" />
        <h1 className="t-heading min-w-0 flex-1 truncate text-[var(--pc-ink)]">ADBoard Agent</h1>
        {session.authRequired && !session.viaBypass && (
          <button type="button" className="h-11 rounded-lg border border-[var(--pc-line)] px-3 text-sm" onClick={session.signOut}>
            Sign out
          </button>
        )}
      </header>
      <nav aria-label="Agent pages" className="flex shrink-0 flex-wrap gap-2 px-3 py-2">
        {tabs.map((item) => (
          <button
            key={item.id}
            type="button"
            aria-pressed={tab === item.id}
            className="pc-toggle pc-toggle-md px-3 text-sm"
            onClick={() => setTab(item.id)}
          >
            {item.label}
          </button>
        ))}
      </nav>
      <main className="min-h-0 flex-1 overflow-y-auto px-3 pb-[max(0.75rem,env(safe-area-inset-bottom))]">
        <div className="mx-auto flex max-w-2xl flex-col gap-3">
          {tab === "status" && <Status />}
          {tab === "devices" && <Phones admin={admin} />}
          {tab === "log" && <Log />}
          {tab === "settings" && (
            <>
              <section className={card}>
                <h2 className="t-heading">Node mode</h2>
                <NodeModeBody />
              </section>
              <section className={card}>
                <h2 className="t-heading">Controller connection</h2>
                <ControllersBody agent />
              </section>
              {(session.authRequired || session.canSetPassword) && (
                <button type="button" className="h-11 self-start rounded-lg border border-[var(--pc-line)] px-3 text-sm" onClick={session.openAccount}>
                  {session.authRequired ? "Account and password" : "Set password"}
                </button>
              )}
            </>
          )}
        </div>
      </main>
    </div>
  );
}
