import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { allReport, skippedByReason, PHONE_DISPLAY_LABEL, RESET_LABEL, OWN_SIZE, PHONE_SIZES, referenceSize, resizeCopy, resizeTargets, sizeText } from "./display-size.ts";

const phone = (name: string, extra: Record<string, unknown> = {}) =>
  ({ name, serial: name.toUpperCase(), status: "online", ...extra }) as { name: string; serial: string; status: "online" | "offline"; platform?: "ios" };

describe("sizes", () => {
  it("are written one way everywhere", () => {
    assert.equal(sizeText(900, 1600), "900 × 1600");
    assert.equal(sizeText(900, 1600, 320), "900 × 1600, 320 dpi");
    assert.deepEqual(referenceSize(900, 1600, 320), { label: "900 × 1600, 320 dpi", arg: "900x1600@320" });
  });

  it("keep the ids an older version saved", () => {
    assert.deepEqual(PHONE_SIZES.map((size) => size.id), ["native", "900x1600", "1080x1920", "1080x2400", "900x1600@320"]);
    assert.equal(PHONE_SIZES[0].arg, OWN_SIZE);
  });
});

describe("which phones are resized", () => {
  it("only online phones with a screen of their own", () => {
    const { phones, skipped } = resizeTargets([
      phone("S24"),
      phone("S9", { status: "offline" }),
      phone("S24 (virtual 1)", { serial: "S24#vd1" }),
      phone("iPhone 15", { platform: "ios" }),
      phone("Lab phone"),
    ], (device) => device.name !== "Lab phone");
    assert.deepEqual(phones.map((p) => p.name), ["S24"]);
    assert.deepEqual(skipped.map((p) => p.name), ["S24 (virtual 1)", "iPhone 15", "Lab phone"], "an offline phone is not worth naming");
  });
});

describe("what the card shows", () => {
  const at = (width: number, height: number) => ({ resolution: { width, height } });
  it("a size counts as in use only while every phone reports it", () => {
    const size = PHONE_SIZES[4];
    assert.ok(allReport(size, [at(900, 1600)]));
    assert.ok(!allReport(size, [at(900, 1600), at(1080, 2400)]), "one phone was changed elsewhere");
    assert.ok(!allReport(size, []));
  });

  it("puts the phones left out together by reason", () => {
    assert.deepEqual(skippedByReason([{ name: "A", why: "x" }, { name: "B", why: "y" }, { name: "C", why: "x" }]), [{ why: "x", names: ["A", "C"] }, { why: "y", names: ["B"] }]);
  });

  it("the question names the control that undoes it", () => {
    assert.ok(resizeCopy("all", PHONE_SIZES[1], [phone("S24")], []).lines.some((line) => line.includes(`under ${PHONE_DISPLAY_LABEL} (Settings, Stream)`)));
  });
});

describe("the confirmation", () => {
  const two = [phone("S24"), phone("S9")];
  const size = PHONE_SIZES[2];

  it("says whose screens change, and names them", () => {
    const all = resizeCopy("all", size, two, []);
    assert.equal(all.title, "Change the screen size of all 2 online phones?");
    assert.match(all.lines[0], /^S24, S9: set to 1080 × 1920 \(16:9\)\.$/);
    assert.match(all.lines[1], /not only the ones you are controlling/);
    const macro = resizeCopy("macro", referenceSize(900, 1600, 320), two, []);
    assert.equal(macro.title, "Change the screen size of this macro's 2 phones?");
    assert.match(macro.lines[1], /ticked for this macro/);
  });

  it("uses one phone's name instead of a count", () => {
    assert.equal(resizeCopy("all", size, [two[0]], []).title, "Change the screen size of S24?");
  });

  it("names the choice that undoes it, and does not when undoing", () => {
    assert.ok(resizeCopy("macro", size, two, []).lines.some((line) => line.includes(RESET_LABEL)));
    const undo = resizeCopy("all", PHONE_SIZES[0], two, []);
    assert.equal(undo.title, "Put all 2 online phones back to their own screen size?");
    assert.ok(!undo.lines.some((line) => line.startsWith("To undo")));
  });

  it("says what is left out", () => {
    const many = Array.from({ length: 6 }, (_, i) => ({ name: `V${i}`, why: "keeps the size it was made with" }));
    const last = resizeCopy("all", size, two, many).lines.at(-1) ?? "";
    assert.match(last, /^Not changed: V0 \(keeps the size it was made with\)/);
    assert.match(last, /and 2 more\.$/);
  });
});
