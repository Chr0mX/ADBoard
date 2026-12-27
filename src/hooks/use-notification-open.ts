"use client";

import { useEffect, useRef } from "react";

/**
 * Somebody tapped an ADBoard notification: show Events. The service worker tells an open page with a message; a page it
 * had to open is told in the address (`?open=events`, desktop only: the phone app has an address per page).
 */
export function useNotificationOpen(openEvents: () => void) {
  const open = useRef(openEvents);
  useEffect(() => {
    open.current = openEvents;
  });
  useEffect(() => {
    const url = new URL(window.location.href);
    if (url.searchParams.get("open") === "events") {
      url.searchParams.delete("open");
      window.history.replaceState(window.history.state, "", url);
      open.current();
    }
    if (!("serviceWorker" in navigator)) return;
    const onMessage = (event: MessageEvent) => {
      if ((event.data as { type?: string } | null)?.type === "adboard-open-events") open.current();
    };
    navigator.serviceWorker.addEventListener("message", onMessage);
    return () => navigator.serviceWorker.removeEventListener("message", onMessage);
  }, []);
}
