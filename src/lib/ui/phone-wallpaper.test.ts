import assert from "node:assert/strict";
import { test } from "node:test";
import { phoneWallpaper } from "./phone-wallpaper.ts";

test("a phone's placeholder is one hue, from a muted shade to near black", () => {
  const css = phoneWallpaper(200);
  const hues = [...css.matchAll(/hsl\((\d+) /g)].map((m) => Number(m[1]));
  assert.deepEqual(hues, [200, 200], "no second hue");
  assert.match(css, /hsl\(200 32% 20%\), hsl\(200 26% 9%\)/);
});

test("any hue value becomes a valid one", () => {
  assert.match(phoneWallpaper(400), /hsl\(40 /);
  assert.match(phoneWallpaper(-20), /hsl\(340 /);
});
