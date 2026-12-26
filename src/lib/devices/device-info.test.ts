import assert from "node:assert/strict";
import { test } from "node:test";
import {
  androidText,
  band,
  batteryText,
  ipv4Addresses,
  linkSpeedText,
  macText,
  parseTags,
  relativeTime,
  screenText,
  signalText,
  usageText,
  vpnText,
} from "./device-info.ts";

test("Android shows release, API level and patch", () => {
  assert.equal(androidText("15", 35, "2026-10-01"), "15 (API 35) · 2026-10-01");
  assert.equal(androidText("14"), "14");
  assert.equal(androidText(null), "—");
});

test("an older agent's empty snapshot reads as dashes, not zeros", () => {
  assert.equal(batteryText({}), "—");
  assert.equal(batteryText({}, 50), "50%");
  assert.equal(usageText(null, 10), "—");
  assert.equal(screenText({}), "—");
  assert.equal(linkSpeedText({}), "—");
  assert.equal(vpnText({}), "—");
  assert.equal(macText({}), "—");
});

test("battery, band and speeds", () => {
  assert.equal(
    batteryText({ batteryLevel: 81, chargingStatus: "Charging", powerSource: "AC", batteryHealth: "Good", voltageMv: 4213 }),
    "81% · Charging (AC) · Good · 4.21 V",
  );
  assert.deepEqual([band(2437), band(5180), band(5955), band(undefined)], ["2.4 GHz", "5 GHz", "6 GHz", null]);
  assert.equal(signalText({ rssiDbm: -58, frequencyMhz: 5180 }), "-58 dBm · 5 GHz");
  assert.equal(linkSpeedText({ txMbps: 433, rxMbps: 433 }), "433 / 433 Mbps");
  assert.equal(linkSpeedText({ txMbps: 433, rxMbps: 6 }), "Tx 433 · Rx 6 Mbps");
});

test("addresses, times and tags", () => {
  const ipv4 = [
    { interface: "wlan0", address: "a" },
    { interface: "rmnet0", address: "b" },
    { interface: "eth0", address: "c" },
  ];
  assert.deepEqual(ipv4Addresses({ ipv4 }).map((a) => a.address), ["a", "c"]);
  assert.equal(relativeTime(0, 7_200_000), "2 h ago");
  assert.deepEqual(parseTags(" a, b ,a,"), ["a", "b"]);
});
