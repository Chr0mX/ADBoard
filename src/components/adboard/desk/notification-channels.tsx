"use client";

import { useEffect, useState, type ReactNode } from "react";
import { ChevronDown, ChevronRight, Send, Trash2 } from "lucide-react";
import { SwitchRow } from "@/components/ui/switch";
import { ConfirmDialog } from "@/components/adboard/desk/bits";
import {
  channelStates,
  testNotification,
  type ChannelUpdate,
  type NotificationSettings,
  type NotificationUpdate,
  type NotifyChannels,
} from "@/lib/events/client";
import {
  fetchPushBrowsers,
  readPushSupport,
  removePushBrowser,
  subscribeThisBrowser,
  thisBrowserId,
  unsubscribeThisBrowser,
  type PushList,
} from "@/lib/events/push";
import { channelStateText, type ChannelId, type ChannelState } from "@/lib/events/settings-core";
import { cn } from "@/lib/utils";

/* The notification pages' fields. Narrow card: label above a full-width dropdown. Wide card (@md): label beside a
   fixed-width dropdown. The card is the container, so the layout follows its width, not the screen's. */
export const fieldClass =
  "h-11 min-h-11 min-w-0 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] px-2 text-xs text-[var(--pc-ink)] outline-none focus-visible:border-[var(--pc-accent)]";
export const rowClass = "flex flex-col gap-2 py-1 @md:flex-row @md:items-center @md:justify-between";
export const dropdownClass = cn(fieldClass, "w-full @md:w-48 @md:shrink-0");
export const when = (ms?: number) => (ms ? new Date(ms).toLocaleString([], { dateStyle: "short", timeStyle: "short" }) : "never");
const muted = "text-xs text-[var(--pc-muted)]";

export interface Note {
  ok: boolean;
  text: string;
}

export function NoteLine({ note, ...rest }: { note: Note | null } & React.HTMLAttributes<HTMLParagraphElement>) {
  if (!note) return null;
  return (
    <p className={cn("text-xs", note.ok ? "text-[var(--pc-signal)]" : "text-[var(--pc-warn)]")} role="status" {...rest}>
      {note.text}
    </p>
  );
}

const NAMES: Record<ChannelId, string> = {
  discord: "Discord",
  ntfy: "ntfy",
  telegram: "Telegram",
  webhook: "Webhook",
  browsers: "Browsers and phones",
};

const STATE_TONE: Record<ChannelState, string> = {
  unset: "text-[var(--pc-muted)]",
  off: "text-[var(--pc-muted)]",
  on: "text-[var(--pc-signal)]",
  failing: "text-[var(--pc-warn)]",
};

type Save = (update: NotificationUpdate) => Promise<string | null>;

/** Where notifications go: one row per channel, opened to set it up. */
export function ChannelList({ settings, busy, save, reload }: { settings: NotificationSettings; busy: boolean; save: Save; reload: () => void }) {
  const [open, setOpen] = useState<ChannelId | null>(null);
  const channels = settings.channels;
  return (
    <ul className="flex flex-col divide-y divide-[var(--pc-line)] border-y border-[var(--pc-line)]" data-notify-channels>
      {channelStates(settings).map(({ id, state, status }) => {
        const shown = open === id;
        const Arrow = shown ? ChevronDown : ChevronRight;
        const props = { settings, busy, save, reload };
        return (
          <li key={id} data-channel={id} data-channel-state={state}>
            <button type="button" aria-expanded={shown} onClick={() => setOpen(shown ? null : id)} className="flex min-h-11 w-full items-center gap-2 py-1.5 text-left hover:bg-[var(--pc-accent-soft)]/50">
              <Arrow className="size-3.5 shrink-0 text-[var(--pc-muted)]" aria-hidden />
              <span className="min-w-0 flex-1 text-sm text-[var(--pc-ink)]">{NAMES[id]}</span>
              <span className={cn("shrink-0 text-xs", STATE_TONE[state])}>{channelStateText(state, status)}</span>
            </button>
            {shown && (
              <div className="flex flex-col gap-2 pb-3 pl-5.5" data-channel-body>
                {id === "discord" && <Discord {...props} />}
                {id === "webhook" && channels && <Webhook {...props} channel={channels.webhook} />}
                {id === "ntfy" && channels && <Ntfy {...props} channel={channels.ntfy} />}
                {id === "telegram" && channels && <Telegram {...props} channel={channels.telegram} />}
                {id === "browsers" && channels && <Browsers {...props} channel={channels.browsers} />}
                {state !== "unset" && status && (
                  <p className="text-meta text-[var(--pc-muted)]" data-channel-status>
                    Last delivered {when(status.lastOkAt)}
                    {status.failed ? `, ${status.failed} failed` : ""}
                    {status.dropped ? `, ${status.dropped} dropped` : ""}
                    {status.queued ? `, ${status.queued} waiting` : ""}
                    {status.lastError && (status.lastErrorAt ?? 0) > (status.lastOkAt ?? 0) && (
                      <span className="block text-[var(--pc-warn)]">
                        Last error ({when(status.lastErrorAt)}): {status.lastError}
                      </span>
                    )}
                  </p>
                )}
              </div>
            )}
          </li>
        );
      })}
    </ul>
  );
}

interface ChannelProps {
  settings: NotificationSettings;
  busy: boolean;
  save: Save;
  reload: () => void;
}

/** A labelled field. A saved secret is never shown: its label says that one is set. */
function Field({
  id,
  label,
  saved,
  secret,
  value,
  onChange,
  placeholder,
  hint,
}: {
  id: string;
  label: string;
  /** What is set already, e.g. "set (…5678)". */
  saved?: string | null;
  secret?: boolean;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  hint?: ReactNode;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <label className={muted} htmlFor={id}>
        {label}
        {saved && <span className="text-[var(--pc-signal)]">: {saved}. Type a new one to replace it.</span>}
      </label>
      <input
        id={id}
        type={secret ? "password" : "text"}
        autoComplete="off"
        spellCheck={false}
        value={value}
        placeholder={placeholder}
        onChange={(event) => onChange(event.target.value)}
        className={cn(fieldClass, "w-full font-mono")}
        data-mono
      />
      {hint && <p className="text-meta text-[var(--pc-muted)]">{hint}</p>}
    </div>
  );
}

const setHint = (set: boolean, hint?: string | null) => (set ? `set${hint ? ` (${hint})` : ""}` : null);

/** Save, test and remove: the same three buttons under every channel's fields. */
function Actions({
  id,
  ready,
  dirty,
  incomplete,
  busy,
  onSave,
  test,
  remove,
  reload,
}: {
  id: ChannelId;
  ready: boolean;
  dirty: boolean;
  /** Something is missing: nothing to save or test yet. */
  incomplete: boolean;
  busy: boolean;
  onSave: () => Promise<string | null>;
  test: () => Promise<string>;
  remove: { body: string; run: () => Promise<string | null> };
  reload: () => void;
}) {
  const [working, setWorking] = useState(false);
  const [note, setNote] = useState<Note | null>(null);
  const [removing, setRemoving] = useState(false);
  const name = NAMES[id];
  const run = async (task: () => Promise<string>) => {
    setWorking(true);
    setNote(null);
    try {
      setNote({ ok: true, text: await task() });
    } catch (error) {
      setNote({ ok: false, text: error instanceof Error ? error.message : "That did not work" });
    } finally {
      setWorking(false);
    }
  };
  const saved = async (task: () => Promise<string | null>, done: string) => {
    const problem = await task();
    if (problem) throw new Error(problem);
    return done;
  };
  const off = busy || working;
  return (
    <>
      <div className="flex flex-wrap gap-2">
        <button type="button" className="pc-toggle pc-toggle-md" disabled={off || !dirty || incomplete} onClick={() => void run(() => saved(onSave, "Saved."))} data-channel-save={id}>
          Save
        </button>
        <button
          type="button"
          className="pc-toggle pc-toggle-md gap-1.5"
          disabled={off || (dirty ? incomplete : !ready)}
          onClick={() => void run(test).then(reload)}
          data-channel-test={id}
        >
          <Send className="size-3.5" aria-hidden /> {working ? "Working…" : dirty ? "Test before saving" : "Send test"}
        </button>
        {ready && (
          <button type="button" className="pc-toggle pc-toggle-md" disabled={off} onClick={() => setRemoving(true)} data-channel-remove={id}>
            Remove
          </button>
        )}
      </div>
      <NoteLine note={note} data-channel-note={id} />
      {removing && (
        <ConfirmDialog
          title={`Remove ${name}?`}
          body={remove.body}
          confirmLabel="Remove"
          busy={off}
          onCancel={() => setRemoving(false)}
          onConfirm={() => {
            setRemoving(false);
            void run(() => saved(remove.run, "Removed."));
          }}
        />
      )}
    </>
  );
}

function Discord({ settings, busy, save, reload }: ChannelProps) {
  const [url, setUrl] = useState("");
  const typed = url.trim();
  return (
    <>
      <p className={muted}>In Discord: channel settings → Integrations → Webhooks → New Webhook → Copy Webhook URL.</p>
      {settings.webhookSet && (
        <SwitchRow label="Send to Discord" checked={settings.enabled} disabled={busy} onChange={(e) => void save({ enabled: e.target.checked })} data-notifications-enabled />
      )}
      <Field id="discord-webhook" label="Webhook URL" saved={setHint(settings.webhookSet, settings.webhookHint)} secret value={url} onChange={setUrl} placeholder="https://discord.com/api/webhooks/…" />
      <Actions
        id="discord"
        ready={settings.webhookSet}
        dirty={Boolean(typed)}
        incomplete={!typed}
        busy={busy}
        onSave={async () => {
          const problem = await save({ webhookUrl: typed });
          if (!problem) setUrl("");
          return problem;
        }}
        test={() => testNotification("discord", typed ? { webhookUrl: typed } : {})}
        remove={{
          body: `ADBoard stops posting to ${settings.webhookHint ? `the webhook ${settings.webhookHint}` : "Discord"} and forgets its address. To start again you paste the full URL again. Events are still recorded.`,
          run: () => save({ webhookUrl: "" }),
        }}
        reload={reload}
      />
    </>
  );
}

function Ntfy({ channel, busy, save, reload }: ChannelProps & { channel: NotifyChannels["ntfy"] }) {
  const [server, setServer] = useState(channel.server);
  const [topic, setTopic] = useState("");
  const [token, setToken] = useState("");
  const draft: NonNullable<ChannelUpdate["ntfy"]> = {
    ...(server.trim() !== channel.server ? { server: server.trim() } : {}),
    ...(topic.trim() ? { topic: topic.trim() } : {}),
    ...(token.trim() ? { token: token.trim() } : {}),
  };
  const dirty = Object.keys(draft).length > 0;
  return (
    <>
      <p className={muted}>
        ntfy sends notifications to its phone app. Choose a topic name that nobody can guess: on a public server, whoever knows the topic can read it.
      </p>
      {channel.topicSet && (
        <SwitchRow label="Send to ntfy" checked={channel.enabled} disabled={busy} onChange={(e) => void save({ channels: { ntfy: { enabled: e.target.checked } } })} data-channel-enabled="ntfy" />
      )}
      <Field id="ntfy-server" label="Server" value={server} onChange={setServer} placeholder="https://ntfy.sh" />
      <Field id="ntfy-topic" label="Topic" saved={setHint(channel.topicSet, channel.topicHint)} secret value={topic} onChange={setTopic} />
      <Field id="ntfy-token" label="Access token (only for a protected topic)" saved={setHint(channel.tokenSet)} secret value={token} onChange={setToken} placeholder="tk_…" />
      <Actions
        id="ntfy"
        ready={channel.topicSet}
        dirty={dirty}
        incomplete={!channel.topicSet && !topic.trim()}
        busy={busy}
        onSave={async () => {
          const problem = await save({ channels: { ntfy: { ...draft, ...(channel.topicSet ? {} : { enabled: true }) } } });
          if (!problem) {
            setTopic("");
            setToken("");
          }
          return problem;
        }}
        test={() => testNotification("ntfy", dirty ? { channels: { ntfy: draft } } : {})}
        remove={{ body: "ADBoard stops sending to ntfy and forgets the topic and the token. Events are still recorded.", run: () => save({ channels: { ntfy: { enabled: false, topic: "", token: "" } } }) }}
        reload={reload}
      />
    </>
  );
}

function Telegram({ channel, busy, save, reload }: ChannelProps & { channel: NotifyChannels["telegram"] }) {
  const [botToken, setBotToken] = useState("");
  const [chatId, setChatId] = useState("");
  const draft: NonNullable<ChannelUpdate["telegram"]> = { ...(botToken.trim() ? { botToken: botToken.trim() } : {}), ...(chatId.trim() ? { chatId: chatId.trim() } : {}) };
  const dirty = Object.keys(draft).length > 0;
  const ready = channel.botTokenSet && channel.chatIdSet;
  return (
    <>
      <p className={muted}>
        In Telegram: write /newbot to @BotFather and copy the token it gives you. Then write something to your new bot (or add it to a group) so it may answer there.
      </p>
      {ready && (
        <SwitchRow label="Send to Telegram" checked={channel.enabled} disabled={busy} onChange={(e) => void save({ channels: { telegram: { enabled: e.target.checked } } })} data-channel-enabled="telegram" />
      )}
      <Field id="telegram-token" label="Bot token" saved={setHint(channel.botTokenSet)} secret value={botToken} onChange={setBotToken} placeholder="123456789:AA…" />
      <Field
        id="telegram-chat"
        label="Chat ID"
        saved={setHint(channel.chatIdSet, channel.chatIdHint ? `…${channel.chatIdHint}` : null)}
        value={chatId}
        onChange={setChatId}
        placeholder="123456789 or @channelname"
        hint="Bots like @userinfobot tell you your own ID. A group's ID starts with a minus."
      />
      <Actions
        id="telegram"
        ready={ready}
        dirty={dirty}
        incomplete={!(channel.botTokenSet || botToken.trim()) || !(channel.chatIdSet || chatId.trim())}
        busy={busy}
        onSave={async () => {
          const problem = await save({ channels: { telegram: { ...draft, ...(ready ? {} : { enabled: true }) } } });
          if (!problem) {
            setBotToken("");
            setChatId("");
          }
          return problem;
        }}
        test={() => testNotification("telegram", dirty ? { channels: { telegram: draft } } : {})}
        remove={{ body: "ADBoard stops writing to Telegram and forgets the bot token and the chat. Events are still recorded.", run: () => save({ channels: { telegram: { enabled: false, botToken: "", chatId: "" } } }) }}
        reload={reload}
      />
    </>
  );
}

function Webhook({ channel, busy, save, reload }: ChannelProps & { channel: NotifyChannels["webhook"] }) {
  const [url, setUrl] = useState("");
  const [secret, setSecret] = useState("");
  // A saved header has no value here: the page only knows its name.
  const [headers, setHeaders] = useState<Array<{ name: string; value: string; saved: boolean }>>(() => channel.headerNames.map((name) => ({ name, value: "", saved: true })));
  const headersChanged = headers.length !== channel.headerNames.length || headers.some((h) => !h.saved || h.value);
  const kept = headers.filter((h) => h.name.trim()).map((h) => ({ name: h.name.trim(), ...(h.saved && !h.value ? {} : { value: h.value }) }));
  const draft: NonNullable<ChannelUpdate["webhook"]> = {
    ...(url.trim() ? { url: url.trim() } : {}),
    ...(secret.trim() ? { secret: secret.trim() } : {}),
    ...(headersChanged ? { headers: kept } : {}),
  };
  const dirty = Object.keys(draft).length > 0;
  const change = (index: number, patch: Partial<(typeof headers)[number]>) => setHeaders((all) => all.map((h, i) => (i === index ? { ...h, ...patch } : h)));
  return (
    <>
      <p className={muted}>ADBoard posts each event as JSON to an address of yours, such as Home Assistant, n8n or your own server.</p>
      {channel.urlSet && (
        <SwitchRow label="Send to the webhook" checked={channel.enabled} disabled={busy} onChange={(e) => void save({ channels: { webhook: { enabled: e.target.checked } } })} data-channel-enabled="webhook" />
      )}
      <Field id="webhook-url" label="Address" saved={setHint(channel.urlSet, channel.urlHint)} secret value={url} onChange={setUrl} placeholder="https://…" />
      <Field
        id="webhook-secret"
        label="Signing secret (optional)"
        saved={setHint(channel.secretSet)}
        secret
        value={secret}
        onChange={setSecret}
        hint="With a secret, each message carries X-ADBoard-Signature: the HMAC-SHA256 of its time stamp and body, so your server can tell it is genuine."
      />
      {channel.secretSet && (
        <button type="button" className="pc-toggle pc-toggle-sm self-start" disabled={busy} onClick={() => void save({ channels: { webhook: { secret: "" } } })}>
          Send without a signature
        </button>
      )}
      <fieldset className="flex min-w-0 flex-col gap-1.5" data-webhook-headers>
        <legend className={cn(muted, "mb-1")}>Extra headers (optional)</legend>
        {headers.map((header, index) => (
          <div key={index} className="flex items-center gap-2">
            <input aria-label={`Header ${index + 1} name`} value={header.name} disabled={header.saved} onChange={(e) => change(index, { name: e.target.value })} placeholder="Authorization" spellCheck={false} className={cn(fieldClass, "w-2/5 font-mono")} />
            <input
              aria-label={`Header ${index + 1} value`}
              type="password"
              autoComplete="off"
              value={header.value}
              onChange={(e) => change(index, { value: e.target.value })}
              placeholder={header.saved ? "Saved (not shown)" : "Value"}
              className={cn(fieldClass, "flex-1 font-mono")}
            />
            <button type="button" aria-label={`Remove header ${header.name || index + 1}`} className="pc-toggle pc-toggle-md" onClick={() => setHeaders((all) => all.filter((_, i) => i !== index))}>
              <Trash2 className="size-3.5" aria-hidden />
            </button>
          </div>
        ))}
        {headers.length < 10 && (
          <button type="button" className="pc-toggle pc-toggle-sm self-start" onClick={() => setHeaders((all) => [...all, { name: "", value: "", saved: false }])}>
            Add header
          </button>
        )}
      </fieldset>
      <Actions
        id="webhook"
        ready={channel.urlSet}
        dirty={dirty}
        incomplete={!channel.urlSet && !url.trim()}
        busy={busy}
        onSave={async () => {
          const problem = await save({ channels: { webhook: { ...draft, ...(channel.urlSet ? {} : { enabled: true }) } } });
          if (!problem) {
            setUrl("");
            setSecret("");
            setHeaders(kept.map(({ name }) => ({ name, value: "", saved: true })));
          }
          return problem;
        }}
        test={() => testNotification("webhook", dirty ? { channels: { webhook: draft } } : {})}
        remove={{
          body: "ADBoard stops posting to this address and forgets it, the signing secret and the headers. Events are still recorded.",
          run: async () => {
            const problem = await save({ channels: { webhook: { enabled: false, url: "", secret: "", headers: [] } } });
            if (!problem) setHeaders([]);
            return problem;
          },
        }}
        reload={reload}
      />
    </>
  );
}

const PUSH_HELP = {
  insecure: "Browsers allow this only on https:// pages and on the ADBoard computer itself (http://localhost). This page is neither. Open ADBoard through your HTTPS address to turn it on here.",
  "home-screen": "On an iPhone or iPad, first add ADBoard to the Home Screen (Share → Add to Home Screen), then open it from there and come back to this page.",
  unsupported: "This browser has no notifications for web pages.",
} as const;

function Browsers({ channel, busy, save, reload }: ChannelProps & { channel: NotifyChannels["browsers"] }) {
  const [list, setList] = useState<PushList | null>(null);
  const [mine, setMine] = useState<string | null>(null);
  const [note, setNote] = useState<Note | null>(null);
  const [working, setWorking] = useState(false);
  const [support] = useState(readPushSupport);
  const [tick, setTick] = useState(0);

  useEffect(() => {
    let live = true;
    Promise.all([fetchPushBrowsers(), thisBrowserId().catch(() => null)]).then(
      ([next, id]) => {
        if (!live) return;
        setList(next);
        setMine(id);
      },
      (error: unknown) => live && setNote({ ok: false, text: error instanceof Error ? error.message : "Could not load the browsers" }),
    );
    return () => {
      live = false;
    };
  }, [tick]);

  const run = async (task: () => Promise<unknown>, done: string) => {
    setWorking(true);
    setNote(null);
    try {
      await task();
      setNote({ ok: true, text: done });
    } catch (error) {
      setNote({ ok: false, text: error instanceof Error ? error.message : "That did not work" });
    } finally {
      setWorking(false);
      setTick((n) => n + 1);
      reload();
    }
  };

  // Subscribed here, and ADBoard still has it (it can be removed from another browser).
  const on = mine !== null && Boolean(list?.browsers.some((b) => b.id === mine));
  return (
    <>
      <p className={muted}>Notifications on this computer or phone, also when no ADBoard page is open. Each browser is turned on by itself.</p>
      {support === "ok" ? (
        <button
          type="button"
          className="pc-toggle pc-toggle-md self-start"
          disabled={busy || working || !list}
          onClick={() =>
            void (on
              ? run(unsubscribeThisBrowser, "This browser gets no more notifications.")
              : run(() => subscribeThisBrowser(list!.publicKey), "This browser gets notifications now. Send a test to see one."))
          }
          data-push-this={on ? "on" : "off"}
        >
          {working ? "Working…" : on ? "Turn off in this browser" : "Turn on in this browser"}
        </button>
      ) : (
        <p className="rounded-lg bg-[var(--pc-accent-soft)] px-3 py-2 text-xs text-[var(--pc-ink)]" data-push-support={support}>
          {PUSH_HELP[support]}
        </p>
      )}
      {list && list.browsers.length > 0 && (
        <>
          <SwitchRow label="Send to browsers and phones" checked={channel.enabled} disabled={busy} onChange={(e) => void save({ channels: { browsers: { enabled: e.target.checked } } })} data-channel-enabled="browsers" />
          <ul className="flex flex-col divide-y divide-[var(--pc-line)]" data-push-browsers>
            {list.browsers.map((browser) => (
              <li key={browser.id} className="flex min-h-11 items-center justify-between gap-2 py-1">
                <span className="flex min-w-0 flex-col">
                  <span className="truncate text-sm text-[var(--pc-ink)]">
                    {browser.label}
                    {browser.id === mine && <span className="text-[var(--pc-signal)]"> (this browser)</span>}
                  </span>
                  <span className="truncate text-meta text-[var(--pc-muted)]">
                    Added {when(browser.created)}
                    {browser.person ? ` by ${browser.person}` : ""}
                  </span>
                </span>
                <button
                  type="button"
                  className="pc-toggle pc-toggle-sm"
                  disabled={busy || working}
                  aria-label={`Remove ${browser.label}`}
                  onClick={() => void run(() => (browser.id === mine ? unsubscribeThisBrowser() : removePushBrowser(browser.id)), `${browser.label} gets no more notifications.`)}
                >
                  Remove
                </button>
              </li>
            ))}
          </ul>
          <button type="button" className="pc-toggle pc-toggle-md gap-1.5 self-start" disabled={busy || working} onClick={() => void run(() => testNotification("browsers"), "Sent to every browser in the list.")} data-channel-test="browsers">
            <Send className="size-3.5" aria-hidden /> Send test
          </button>
        </>
      )}
      <NoteLine note={note} data-channel-note="browsers" />
    </>
  );
}
