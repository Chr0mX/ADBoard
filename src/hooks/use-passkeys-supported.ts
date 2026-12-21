import { useSyncExternalStore } from "react";
import { passkeysSupported } from "@/lib/api/passkeys";

const subscribe = () => () => {};

/** Whether this browser can use passkeys here. `true` on the server so the static page and first paint match. */
export function usePasskeysSupported(): boolean {
  return useSyncExternalStore(subscribe, passkeysSupported, () => true);
}
