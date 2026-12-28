"use client";

import { Check, Copy, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from "react";
import { fetchAbsentDevices, fetchDeviceInfo } from "@/lib/api/device-info";
import { listGroups, setPhoneDetails, setPhoneGroups } from "@/lib/api/admin";
import { canAdminister, groupsOf, type GroupRef } from "@/lib/access/access-core";
import {
  DASH,
  SHIZUKU_TEXT,
  androidText,
  batteryText,
  ipv4Addresses,
  linkSpeedText,
  macText,
  networkTypeText,
  orientationText,
  parseTags,
  relativeTime,
  screenText,
  signalText,
  uptimeText,
  usageText,
  vpnText,
  type DeviceInfo,
  type DeviceInfoSnapshot,
} from "@/lib/devices/device-info";
import type { Device } from "@/lib/devices/types";
import { EmptyState, PrimaryButton } from "@/components/adboard/desk/bits";
import { GroupBadges, Note, fieldClass } from "@/components/adboard/desk/access-ui";
import { Checkbox } from "@/components/ui/checkbox";
import { copyText } from "@/lib/ui/copy-text";
import { cn, sentenceCase } from "@/lib/utils";

/** The inspected phone is read again this often while the page is in front. */
const POLL_MS = 15_000;

const errorText = (error: unknown) => (error instanceof Error ? error.message : "Request failed");

function CopyButton({ text, label }: { text: string; label: string }) {
  const [state, setState] = useState<"idle" | "done" | "failed">("idle");
  useEffect(() => {
    if (state === "idle") return;
    const timer = window.setTimeout(() => setState("idle"), 2000);
    return () => window.clearTimeout(timer);
  }, [state]);
  return (
    <button
      type="button"
      aria-label={`Copy ${label}`}
      data-copy={label}
      onClick={() => void copyText(text).then(() => setState("done"), () => setState("failed"))}
      className="inline-flex h-11 min-w-11 shrink-0 items-center justify-center gap-1 rounded-lg border border-[var(--pc-line)] px-2 text-xs text-[var(--pc-muted)] pointer-fine:h-8 pointer-fine:min-w-8"
    >
      {state === "done" ? <Check className="size-4" aria-hidden /> : <Copy className="size-4" aria-hidden />}
      <span role="status">{state === "done" ? "Copied" : state === "failed" ? "Failed" : ""}</span>
    </button>
  );
}

type Row = { label: string; value: ReactNode; copy?: string };

function Card({ title, rows, muted, children }: { title: string; rows: Row[]; muted: boolean; children?: ReactNode }) {
  return (
    <section className="flex min-w-0 flex-col gap-2 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4" data-info-card={title}>
      <h4 className="t-heading text-[var(--pc-ink)]">{title}</h4>
      <dl className={cn("grid grid-cols-[minmax(0,7rem)_minmax(0,1fr)] items-baseline gap-x-2 gap-y-1 text-sm", muted && "opacity-60")}>
        {rows.map((row) => (
          <div key={row.label} className="contents">
            <dt className="text-[var(--pc-muted)]">{row.label}</dt>
            <dd className="flex min-w-0 flex-wrap items-center gap-2 font-mono text-xs text-[var(--pc-ink)]" data-info={row.label}>
              <span className="min-w-0 [overflow-wrap:anywhere]">{row.value}</span>
              {row.copy && <CopyButton text={row.copy} label={row.label} />}
            </dd>
          </div>
        ))}
      </dl>
      {children}
    </section>
  );
}

/** Group, tags and notes. A phone's Full Admin edits them; everyone else reads them. */
function FleetDetails({ device }: { device: Device }) {
  const admin = canAdminister(device);
  const [directory, setDirectory] = useState<GroupRef[] | null>(null);
  const [groupIds, setGroupIds] = useState(() => new Set(groupsOf(device).map((g) => g.id)));
  const [tags, setTags] = useState(() => (device.tags ?? []).join(", "));
  const [notes, setNotes] = useState(device.notes ?? "");
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ text: string; bad: boolean } | null>(null);

  function edit() {
    setGroupIds(new Set(groupsOf(device).map((g) => g.id)));
    setTags((device.tags ?? []).join(", "));
    setNotes(device.notes ?? "");
    setMessage(null);
    setEditing(true);
    listGroups().then(
      (groups) => setDirectory(groups.directory),
      () => setDirectory([]),
    );
  }

  async function save(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setMessage(null);
    try {
      await setPhoneDetails(device.id, { notes: notes.trim(), tags: parseTags(tags) });
      const before = groupsOf(device).map((g) => g.id).sort().join();
      if (directory?.length && [...groupIds].sort().join() !== before) await setPhoneGroups(device.id, [...groupIds]);
      setMessage({ text: "Saved.", bad: false });
      setEditing(false);
    } catch (error) {
      setMessage({ text: errorText(error), bad: true });
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex min-w-0 flex-col gap-2 border-t border-[var(--pc-line)] pt-2 text-sm" data-fleet-details>
      {!editing ? (
        <>
          <p className="flex flex-wrap items-center gap-2">
            <span className="text-[var(--pc-muted)]">Group</span>
            {groupsOf(device).length ? <GroupBadges groups={groupsOf(device)} /> : <span>{DASH}</span>}
          </p>
          <p className="[overflow-wrap:anywhere]">
            <span className="text-[var(--pc-muted)]">Tags </span>
            {(device.tags ?? []).join(", ") || DASH}
          </p>
          <p className="whitespace-pre-wrap [overflow-wrap:anywhere]">
            <span className="text-[var(--pc-muted)]">Notes </span>
            {device.notes || DASH}
          </p>
          <button type="button" className="pc-toggle pc-toggle-md self-start px-3 text-sm" disabled={!admin} onClick={edit}>
            Edit group, tags and notes
          </button>
          {!admin && <p className="text-xs text-[var(--pc-muted)]">Only a Full Admin of this phone can change these.</p>}
        </>
      ) : (
        <form className="flex flex-col gap-2" onSubmit={save}>
          {directory === null && <p className="text-xs text-[var(--pc-muted)]">Loading groups…</p>}
          {directory?.length === 0 && <p className="text-xs text-[var(--pc-muted)]">No groups to choose from. A Global Admin makes them on the Groups page.</p>}
          {directory?.map((group) => (
            <label key={group.id} className="pc-choice-row">
              <Checkbox
                checked={groupIds.has(group.id)}
                aria-label={`In group ${group.name}`}
                onChange={() =>
                  setGroupIds((current) => {
                    const next = new Set(current);
                    if (next.has(group.id)) next.delete(group.id);
                    else next.add(group.id);
                    return next;
                  })
                }
              />
              <GroupBadges groups={[group]} />
            </label>
          ))}
          <label className="flex flex-col gap-1">
            Tags (comma separated)
            <input className={fieldClass} value={tags} onChange={(event) => setTags(event.target.value)} />
          </label>
          <label className="flex flex-col gap-1">
            Notes
            <textarea
              className={cn(fieldClass, "h-auto min-h-16 py-2 pointer-fine:h-auto")}
              rows={2}
              maxLength={500}
              value={notes}
              onChange={(event) => setNotes(event.target.value)}
            />
          </label>
          <div className="flex flex-wrap gap-2">
            <PrimaryButton type="submit" disabled={busy}>
              {busy ? "Saving…" : "Save"}
            </PrimaryButton>
            <button type="button" className="pc-toggle pc-toggle-md px-3 text-sm" disabled={busy} onClick={() => setEditing(false)}>
              Cancel
            </button>
          </div>
        </form>
      )}
      <Note message={message} />
    </div>
  );
}

function Details({
  device,
  snapshot,
  offline,
  onShizuku,
}: {
  /** Null for an unplugged phone known only from its snapshot. */
  device: Device | null;
  snapshot: DeviceInfoSnapshot | null;
  offline: boolean;
  onShizuku: () => void;
}) {
  const info: DeviceInfo = snapshot?.info ?? {};
  const net = info.network ?? {};
  const ios = device?.platform === "ios";
  const serial = device?.serial ?? snapshot?.serial ?? "";
  const name = device?.name ?? snapshot?.name ?? "";
  const model = info.model || device?.model || snapshot?.model || DASH;
  const brand = info.manufacturer ? sentenceCase(info.manufacturer) : null;
  const addresses = ipv4Addresses(net);
  const refresh = info.refreshRateHz ?? device?.fps;
  const resolution = device ? `${device.resolution.width} × ${device.resolution.height}` : DASH;
  const temperature = info.temperatureC ?? device?.temperatureC;
  const network: Row[] = [
    addresses.length
      ? { label: "IPv4", value: addresses.map((a) => `${a.address} (${a.interface})`).join(", "), copy: addresses[0].address }
      : { label: "IPv4", value: DASH },
    ...(net.ipv6?.length ? [{ label: "IPv6", value: net.ipv6.map((a) => a.address).join(", ") }] : []),
    { label: "Network", value: networkTypeText(net) },
    ...(net.kind === "wifi"
      ? [
          { label: "Wi-Fi SSID", value: net.ssid || DASH },
          { label: "Signal", value: signalText(net) },
          { label: "Link speed", value: linkSpeedText(net) },
        ]
      : []),
    { label: "Gateway", value: net.gateway || DASH },
    { label: "DNS", value: net.dns?.join(", ") || DASH },
    { label: "MAC", value: macText(net) },
    {
      label: "VPN",
      value: net.vpnActive ? <span className="rounded-md border border-[var(--pc-warn)] px-1 text-[var(--pc-warn)]">{vpnText(net)}</span> : vpnText(net),
    },
    ...(net.carrier ? [{ label: "Carrier", value: net.carrier }] : []),
  ];
  const shizuku = info.shizuku ? (SHIZUKU_TEXT[info.shizuku] ?? info.shizuku) : DASH;
  const chip = info.hardware ?? {};
  const panel = chip.panelWidth && chip.panelHeight ? `${chip.panelWidth} × ${chip.panelHeight}${chip.panelDensity ? ` at ${chip.panelDensity} dpi` : ""}` : null;
  const hardware: Row[] = [
    ["Product code", chip.productCode],
    ["Chip", chip.chip],
    ["CPU", chip.cpu],
    ["Panel", panel],
    ["Rear camera", chip.rearCamera],
    ["Front camera", chip.frontCamera],
    ["Full charge", chip.batteryFullMah ? `${chip.batteryFullMah} mAh` : null],
  ].flatMap(([label, value]) => (value ? [{ label: label as string, value }] : []));

  return (
    <div className="grid min-w-0 items-start gap-3 md:grid-cols-2" data-device-info>
      <Card
        title="Identity"
        muted={offline}
        rows={[
          { label: "Name", value: name },
          { label: "Model", value: `${brand ? `${brand} ` : ""}${model}${info.spoofed ? " (spoofed)" : ""}` },
          ...(info.romModel ? [{ label: "ROM reports", value: info.romModel }] : []),
          ...(info.vendorModel ? [{ label: "Vendor partition says", value: info.vendorModel }] : []),
          ...(info.modelCheck?.mismatches?.length ? [{ label: `Not a ${info.modelCheck.name ?? info.modelCheck.model}`, value: info.modelCheck.mismatches.join("; ") }] : []),
          { label: ios ? "iOS" : "Android", value: androidText(info.androidRelease || device?.androidVersion, info.apiLevel, info.securityPatch) },
          { label: "Serial", value: serial, copy: serial },
          { label: "CPU ABI", value: info.cpuAbi || DASH },
        ]}
      >
        {device && <FleetDetails key={device.id} device={device} />}
      </Card>
      <Card
        title="Display and state"
        muted={offline}
        rows={[
          { label: "Resolution", value: resolution },
          { label: "Density", value: info.densityDpi ? `${info.densityDpi} dpi` : DASH },
          { label: "Refresh Rate", value: refresh ? `${Math.round(refresh)} Hz` : DASH },
          { label: "Orientation", value: orientationText(info) },
          { label: "Screen", value: screenText(info) },
          { label: "Locale", value: info.locale || DASH },
          { label: "Timezone", value: info.timezone || DASH },
        ]}
      />
      <Card
        title="Health and hardware"
        muted={offline}
        rows={[
          { label: "Battery", value: batteryText(info, device?.battery) },
          { label: "Temperature", value: temperature != null ? `${Math.round(temperature)}°C` : DASH },
          { label: "RAM", value: usageText(info.ramUsedBytes, info.ramTotalBytes) },
          { label: "Storage", value: usageText(info.storageUsedBytes, info.storageTotalBytes) },
          { label: "Uptime", value: uptimeText(info.uptimeSecs) },
        ]}
      />
      {hardware.length > 0 && <Card title="Real hardware" muted={offline} rows={hardware} />}
      <Card title="Network" muted={offline} rows={network} />
      <Card
        title="Connection and agent"
        muted={offline}
        rows={[
          {
            label: "Connection",
            value: device ? (device.connection === "usb" ? "USB" : "Network") : DASH,
          },
          ...(info.wirelessEndpoint ? [{ label: "Wireless endpoint", value: info.wirelessEndpoint, copy: info.wirelessEndpoint }] : []),
          { label: "Host", value: device?.host ?? snapshot?.host ?? DASH },
          { label: "ADB", value: !offline ? "Connected" : sentenceCase(device?.status ?? "offline") },
          {
            label: "Shizuku",
            value: (
              <button type="button" className="rounded-md border border-[var(--pc-line)] px-2 py-1" disabled={!device || !canAdminister(device)} onClick={onShizuku}>
                {shizuku}
              </button>
            ),
          },
          ...(offline ? [{ label: "Last Seen", value: snapshot?.lastSeenMs ? new Date(snapshot.lastSeenMs).toLocaleString() : DASH }] : []),
        ]}
      />
    </div>
  );
}

function Skeleton() {
  return (
    <div className="grid gap-3 md:grid-cols-2" aria-label="Loading device information" data-info-skeleton>
      {[0, 1, 2, 3].map((i) => (
        <div key={i} className="h-40 animate-pulse rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)]" />
      ))}
    </div>
  );
}

/** One phone's header, polling and cards. Keyed by phone, so nothing of the last one is ever shown for this one. */
function Inspected({ device, saved, id, onShizuku }: { device: Device | null; saved: DeviceInfoSnapshot | null; id: string; onShizuku: () => void }) {
  const [snapshot, setSnapshot] = useState<DeviceInfoSnapshot | null>(saved);
  const [loading, setLoading] = useState(!saved);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const present = device !== null;
  const online = device?.status === "online";

  const load = useCallback(
    (refresh: boolean) =>
      fetchDeviceInfo(id, refresh).then(
        (next) => {
          if (next) setSnapshot(next);
          setError(next?.error ?? null);
          setLoading(false);
          setNow(Date.now());
        },
        (failed: unknown) => {
          setError(errorText(failed));
          setLoading(false);
        },
      ),
    [id],
  );

  useEffect(() => {
    void load(false);
    const timer = window.setInterval(() => {
      setNow(Date.now());
      if (online && document.visibilityState === "visible") void load(false);
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [load, online]);

  const offline = !online;
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="t-heading min-w-0 [overflow-wrap:anywhere] text-[var(--pc-ink)]" data-inspecting>
          Inspecting: {device?.name ?? snapshot?.name}
        </h3>
        <button
          type="button"
          className="pc-toggle pc-toggle-md gap-2 px-3 text-sm"
          disabled={refreshing || !present || !online}
          onClick={() => {
            setRefreshing(true);
            void load(true).finally(() => setRefreshing(false));
          }}
          data-info-refresh
        >
          <RefreshCw className={cn("size-4", refreshing && "animate-spin")} aria-hidden />
          {refreshing ? "Refreshing…" : "Refresh"}
        </button>
      </div>
      {offline && (
        <p className="text-xs text-[var(--pc-warn)]" data-info-offline>
          {sentenceCase(device?.status ?? "offline")}
          {snapshot?.lastSeenMs ? ` · Last seen ${relativeTime(snapshot.lastSeenMs, now)}` : " · no saved details yet"}
        </p>
      )}
      {error && <p className="text-xs text-[var(--pc-warn)]" role="alert">{error}</p>}
      {loading ? <Skeleton /> : <Details device={device} snapshot={snapshot} offline={offline} onShizuku={onShizuku} />}
    </div>
  );
}

/** Device Management → Information: pick one phone, see its cards. */
export function DeviceInformation({
  devices,
  inspectedId,
  onPick,
  onShizuku,
}: {
  devices: Device[];
  inspectedId: string | null;
  onPick: (id: string) => void;
  onShizuku: () => void;
}) {
  const [absent, setAbsent] = useState<DeviceInfoSnapshot[]>([]);
  // Which phones are connected: the saved list is asked again only when that changes.
  const fleet = devices.map((d) => d.id).join();
  useEffect(() => {
    let live = true;
    fetchAbsentDevices().then(
      (list) => live && setAbsent(list),
      () => live && setAbsent([]),
    );
    return () => {
      live = false;
    };
  }, [fleet]);

  const gone = absent.filter((a) => !devices.some((d) => d.id === a.deviceId));
  const entries = [
    ...devices.map((d) => ({ id: d.id, name: d.name, status: d.status as string })),
    ...gone.map((a) => ({ id: a.deviceId, name: a.name, status: "offline" })),
  ];
  const id = entries.some((e) => e.id === inspectedId) ? inspectedId! : (entries[0]?.id ?? null);
  if (!id) return <EmptyState title="No phones">Connect a phone by USB, or add one in the Wireless tab.</EmptyState>;

  return (
    <div className="grid min-w-0 items-start gap-3 lg:grid-cols-[14rem_minmax(0,1fr)]">
      <ul className="flex min-w-0 gap-2 overflow-x-auto pb-1 lg:flex-col lg:overflow-visible" aria-label="Phone to inspect" data-device-rail>
        {entries.map((entry) => (
          <li key={entry.id} className="shrink-0">
            <button
              type="button"
              aria-pressed={id === entry.id}
              onClick={() => onPick(entry.id)}
              data-inspect={entry.id}
              className="pc-toggle pc-toggle-md w-full min-w-40 flex-col !items-start px-3 py-1 text-left"
            >
              <span className="text-sm">{entry.name}</span>
              <span className={`text-meta ${entry.status === "online" ? "text-[var(--pc-signal)]" : "text-[var(--pc-warn)]"}`}>
                {sentenceCase(entry.status)}
              </span>
            </button>
          </li>
        ))}
      </ul>
      <Inspected
        key={id}
        id={id}
        device={devices.find((d) => d.id === id) ?? null}
        saved={gone.find((a) => a.deviceId === id) ?? null}
        onShizuku={onShizuku}
      />
    </div>
  );
}
