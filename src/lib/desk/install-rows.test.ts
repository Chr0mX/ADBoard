import assert from "node:assert/strict";
import { test } from "node:test";
import { apkItems } from "./files-core.ts";
import { installRows } from "./install-rows.ts";
import type { Device, InstallBroadcast } from "../devices/types.ts";

const entry = (name: string, dir = false) => ({ name, path: `APKs/${name}`, dir, size: 1 });

test("only folders and .apk files are offered, folders first and by name", () => {
  const items = apkItems([entry("b10.apk"), entry("notes.txt"), entry("B2.APK"), entry("split.apks"), entry("bundle.xapk"), entry("Old.apk.zip"), entry("games", true)]);
  assert.deepEqual(items.map((item) => item.name), ["games", "B2.APK", "b10.apk"]);
  assert.equal(items[1].path, "APKs/B2.APK");
});

test("every phone gets a line saying what happened to it", () => {
  const devices = ["a", "b", "c", "d"].map((id) => ({ id, name: id.toUpperCase() }) as Device);
  const result = { targets: [{ deviceId: "a", inject: "ok" }, { deviceId: "b", inject: "error", detail: "no space" }] } as unknown as InstallBroadcast;
  const rows = installRows(devices, new Set(["a", "b", "c"]), result);
  assert.deepEqual(rows.map((row) => `${row.deviceName} ${row.state} ${row.detail}`), ["A ok Installed", "B error no space", "C error Failed", "D skipped Skipped"]);
});
