// The devices client with the follow record in front of it: every way this page drives a phone goes through here.

import type { DevicesClient } from "@/lib/api/client";
import { watchGesture, watchKey, watchNav, watchPointer, watchText, type Commit } from "./store";

async function told<T>(commit: Commit, sent: Promise<T>, taken: (result: NoInfer<T>) => boolean): Promise<T> {
  try {
    const result = await sent;
    commit(taken(result));
    return result;
  } catch (error) {
    commit(false);
    throw error;
  }
}

const accepted = (result: { targets?: { inject?: string }[] } | void) => !result?.targets?.some((t) => t.inject === "error");
const typed = (result: { results?: { ok: boolean }[] }) => !result.results?.some((r) => !r.ok);

export function followedClient(client: DevicesClient): DevicesClient {
  return {
    ...client,
    sendTap: (mode, targets, point) => {
      const down = watchPointer(targets, "down", point);
      down(true);
      return told(watchPointer(targets, "up", point), client.sendTap(mode, targets, point), accepted);
    },
    sendPointer: (mode, targets, phase, point, frameWidth, frameHeight, tool) =>
      told(watchPointer(targets, phase, point), client.sendPointer(mode, targets, phase, point, frameWidth, frameHeight, tool), accepted),
    sendGesture: (mode, targets, strokes) => told(watchGesture(targets, strokes), client.sendGesture(mode, targets, strokes), accepted),
    sendNav: (mode, targets, action) => told(watchNav(targets, action.type), client.sendNav(mode, targets, action), accepted),
    sendText: (mode, targets, text) => told(watchText(targets, text), client.sendText(mode, targets, text), typed),
    sendKey: (mode, targets, key) => {
      // A press is one step: the release goes with it on the followers.
      const commit = key.action === "down" ? watchKey(targets, key.keycode, key.metastate) : () => {};
      return told(commit, client.sendKey(mode, targets, key), typed);
    },
  };
}
