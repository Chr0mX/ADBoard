import assert from "node:assert/strict";
import { test } from "node:test";
import "../testing/tsx-loader.mjs";
import type { PhoneAction } from "./phone-kind.ts";

const { androidPhones, canDo, isIphone, isOlderIphone, leftOutLine, portraitPhones } = await import("./phone-kind.ts");

const s24 = { name: "S24" };
const iphone = { name: "iPhone 15", platform: "ios" as const };

test("a phone without a platform is an Android phone, as older agents send it", () => {
  assert.equal(isIphone(s24), false);
  assert.equal(isIphone({ platform: "android" }), false);
  assert.equal(isIphone(iphone), true);
  assert.equal(isIphone(null), false);
  assert.deepEqual(androidPhones([s24, iphone]), [s24]);
});

test("an Android phone can do everything", () => {
  for (const action of ["reconnect", "rotate", "restartAdb", "reboot", "shutdown"] as PhoneAction[]) {
    assert.equal(canDo(action, s24, "scrcpy"), true, action);
  }
});

test("an iPhone reconnects, and turns only on iOS 27 or later", () => {
  assert.equal(canDo("reconnect", iphone, "ios-mjpeg"), true);
  assert.equal(canDo("rotate", iphone, "ios-native"), true);
  assert.equal(canDo("rotate", iphone, "ios-mjpeg"), false);
  for (const action of ["restartAdb", "reboot", "shutdown"] as PhoneAction[]) {
    assert.equal(canDo(action, iphone, "ios-native"), false, action);
    assert.equal(canDo(action, iphone, "ios-mjpeg"), false, action);
  }
});

test("which iPhone it is comes from the agent, not from the phone's name or version", () => {
  assert.equal(isOlderIphone(iphone, "ios-mjpeg"), true);
  assert.equal(isOlderIphone(iphone, "ios-native"), false);
  assert.equal(isOlderIphone(iphone, undefined), false);
  assert.equal(isOlderIphone(s24, "ios-mjpeg"), false);
});

test("a question names the phones it leaves out", () => {
  assert.equal(leftOutLine([]), null);
  assert.equal(leftOutLine([iphone, { name: "Lab iPhone" }]), "Not on iPhone 15, Lab iPhone: an iPhone cannot do this.");
});

test("only a phone's own screen can be kept upright: no iPhone and no virtual display", () => {
  const phones = [{ id: "a", serial: "R5" }, { id: "b", serial: "R5#vd1" }, { id: "c", serial: "192.168.1.5:5555", platform: "android" as const }, { id: "d", serial: "UDID", platform: "ios" as const }];
  assert.deepEqual(portraitPhones(phones).map((phone) => phone.id), ["a", "c"]);
});
