import test from "node:test";
import assert from "node:assert/strict";
import { ago, hostLinkLines } from "./host-link.ts";
import type { HostInfo } from "./types.ts";

const now = 10_000_000_000;
const host: HostInfo = { hostId: "b", name: "PC B", os: "linux", status: "online", deviceCount: 1, local: false, lastSeenMs: now - 3000 };
const link = { reconnects: 0, connectedMs: now - 7_200_000, silences: 0, events: true };
const texts = (h: HostInfo) => hostLinkLines(h, now).map((line) => line.text);

test("the connection to another computer in words", () => {
  assert.deepEqual(texts({ ...host, link }), ["Connected for 2 h, last heard from 3 s ago"]);
  assert.deepEqual(texts({ ...host, status: "stale", lastSeenMs: now - 40_000, link: { ...link, silences: 2, silentMs: now - 600_000, reconnects: 1 } }), [
    "Not answering, last heard from 40 s ago.",
    "Since this controller started it connected again 1 time and stopped answering 2 times (last 10 min ago).",
  ]);
  assert.equal(texts({ ...host, status: "offline", link: { ...link, lostMs: now - 300_000 } })[0], "Not connected for 5 min. Its phones come back by themselves when it does.");
});

test("an older agent or controller leaves things out", () => {
  assert.deepEqual(texts(host), ["Connected, last heard from 3 s ago"]);
  assert.deepEqual(texts({ ...host, lastSeenMs: undefined }), ["Connected"]);
  assert.match(texts({ ...host, link: { ...link, events: false } })[1], /update ADBoard/);
  assert.deepEqual(texts({ ...host, local: true, link }), []);
});

test("times are rounded to what matters", () => {
  assert.deepEqual([-5, 0, 89_000, 90_000, 5_340_000, 5_400_000, 172_800_000].map(ago), ["0 s", "0 s", "89 s", "2 min", "89 min", "2 h", "2 days"]);
});
