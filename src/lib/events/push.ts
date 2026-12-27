"use client";

import { agentBaseUrl, agentFetch } from "@/lib/api/auth";
import { responseError } from "@/lib/api/http-error";
import { NO_AGENT } from "@/lib/events/client";
import { browserLabel, pushSupport, type PushSupport } from "@/lib/events/settings-core";
import { readStandalone } from "@/lib/pwa/standalone";

/*
 * Notifications in this browser while no ADBoard page is open (Web Push). The browser makes an address at its own push
 * service; ADBoard keeps it and posts encrypted messages there. `/` and `/m/` have their own service workers, so each
 * asks and subscribes for itself.
 */

export interface PushBrowser {
  id: string;
  label: string;
  app: "desktop" | "mobile" | string;
  created: number;
  /** Added by the person looking at the list. */
  mine: boolean;
  person: string | null;
}

export interface PushList {
  publicKey: string;
  browsers: PushBrowser[];
}

async function call(path: string, init?: RequestInit): Promise<Response> {
  const base = agentBaseUrl();
  if (base === null) throw new Error(NO_AGENT);
  const res = await agentFetch(`${base}/api/notifications/push${path}`, { cache: "no-store", ...init });
  if (!res.ok) throw await responseError(res, "ADBoard refused");
  return res;
}

export async function fetchPushBrowsers(): Promise<PushList> {
  return (await call("")).json() as Promise<PushList>;
}

export async function removePushBrowser(id: string): Promise<void> {
  await call(`/${encodeURIComponent(id)}`, { method: "DELETE" });
}

export function readPushSupport(): PushSupport {
  if (typeof window === "undefined") return "unsupported";
  const touchMac = /Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1;
  return pushSupport({
    secure: window.isSecureContext,
    worker: "serviceWorker" in navigator,
    push: "PushManager" in window && "Notification" in window,
    ios: /iPhone|iPad|iPod/.test(navigator.userAgent) || touchMac,
    standalone: readStandalone(),
  });
}

/** The page's own worker. `ready` never settles when there is none (a development build), so it is not waited for long. */
async function registration(): Promise<ServiceWorkerRegistration> {
  const ready = await Promise.race([navigator.serviceWorker.ready, new Promise<null>((resolve) => setTimeout(() => resolve(null), 5000))]);
  if (!ready) throw new Error("This page's service worker is not running. Reload the page and try again.");
  return ready;
}

/** How ADBoard names an address: it never sends the address itself back. */
async function addressId(endpoint: string): Promise<string> {
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(endpoint)));
  return [...hash.slice(0, 16)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** The id of this browser in the list, when it subscribed. */
export async function thisBrowserId(): Promise<string | null> {
  if (readPushSupport() !== "ok") return null;
  const current = await (await navigator.serviceWorker.getRegistration())?.pushManager.getSubscription();
  return current ? addressId(current.endpoint) : null;
}

function keyBytes(base64url: string): Uint8Array<ArrayBuffer> {
  const text = atob(base64url.replace(/-/g, "+").replace(/_/g, "/"));
  const bytes = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i += 1) bytes[i] = text.charCodeAt(i);
  return bytes;
}

/** Ask the person, then tell ADBoard the address. Must start from a click, or the browser does not ask. */
export async function subscribeThisBrowser(publicKey: string): Promise<void> {
  const answer = await Notification.requestPermission();
  if (answer !== "granted") {
    throw new Error(
      answer === "denied"
        ? "Notifications are blocked for this page. Allow them in the browser's site settings, then try again."
        : "The browser's question was closed without an answer.",
    );
  }
  const worker = await registration();
  const options: PushSubscriptionOptionsInit = { userVisibleOnly: true, applicationServerKey: keyBytes(publicKey) };
  let subscription: PushSubscription;
  try {
    subscription = await worker.pushManager.subscribe(options);
  } catch {
    // An address made for another key (ADBoard was set up again) has to go first.
    await (await worker.pushManager.getSubscription())?.unsubscribe();
    subscription = await worker.pushManager.subscribe(options);
  }
  const { endpoint, keys } = subscription.toJSON();
  await call("", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ endpoint, keys, label: browserLabel(navigator.userAgent), app: location.pathname.startsWith("/m") ? "mobile" : "desktop" }),
  });
}

export async function unsubscribeThisBrowser(): Promise<void> {
  const subscription = await (await navigator.serviceWorker.getRegistration())?.pushManager.getSubscription();
  if (!subscription) return;
  const id = await addressId(subscription.endpoint);
  await subscription.unsubscribe();
  await removePushBrowser(id);
}
