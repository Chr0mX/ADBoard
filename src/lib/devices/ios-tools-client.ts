import { agentBaseUrl, agentFetch } from "@/lib/api/auth";
import { NO_AGENT } from "@/lib/events/client";
import type { IosToolsStatus } from "@/lib/devices/ios-tools";

function base(): string {
  const url = agentBaseUrl();
  if (url === null) throw new Error(`iPhone tools need the ADBoard app on this computer. ${NO_AGENT}`);
  return url;
}

async function failure(res: Response): Promise<Error> {
  const text = (await res.text().catch(() => "")).trim();
  return new Error(text || `ADBoard said ${res.status}`);
}

export async function getIosTools(): Promise<IosToolsStatus> {
  const res = await agentFetch(`${base()}/api/ios/tools`, { cache: "no-store" });
  if (!res.ok) throw await failure(res);
  return (await res.json()) as IosToolsStatus;
}

/** Ask the ADBoard computer to download one tool. Progress comes from `getIosTools`. */
export async function startIosToolDownload(tool: string): Promise<void> {
  const res = await agentFetch(`${base()}/api/ios/tools/${encodeURIComponent(tool)}/download`, { method: "POST" });
  if (!res.ok) throw await failure(res);
}

import type { IosDevices } from "@/lib/devices/ios-devices";

export async function getIosDevices(): Promise<IosDevices> {
  const res = await agentFetch(`${base()}/api/ios/devices`, { cache: "no-store" });
  if (!res.ok) throw await failure(res);
  return (await res.json()) as IosDevices;
}

/** Start WebDriverAgent again on one iPhone. */
export async function restartIosPhone(id: string): Promise<void> {
  const res = await agentFetch(`${base()}/api/ios/devices/${encodeURIComponent(id)}/restart`, { method: "POST" });
  if (!res.ok) throw await failure(res);
}

/** Press Home on the iPhone through WebDriverAgent: the quick check that control works. */
export async function pressIosHome(id: string): Promise<void> {
  const res = await agentFetch(`${base()}/api/ios/devices/${encodeURIComponent(id)}/home`, { method: "POST" });
  if (!res.ok) throw await failure(res);
}
