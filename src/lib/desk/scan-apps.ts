import { devicesClient } from "@/lib/api/client";
import type { Device } from "@/lib/devices/types";
import { parsePackages } from "@/lib/desk/apps";

/** The apps on a phone, by package id: the ones somebody installed, or every one. Throws a sentence to show. */
export async function scanApps(device: Device, system: boolean): Promise<string[]> {
  const response = await devicesClient.runCommand([device], "packages", system ? "all" : "user");
  const result = response.results[0];
  if (!result || !result.ok) throw new Error(result?.error || "The phone didn't answer. Check the cable and try again.");
  return parsePackages(result.output);
}
