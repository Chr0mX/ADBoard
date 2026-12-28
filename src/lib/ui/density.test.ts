import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { appKeyFor } from "./app-key.ts";
import { DENSITY_KEY, densityBootScript, densityFor, parseDensity } from "./density.ts";

test("compact only when it was chosen", () => {
  for (const raw of [null, undefined, "", "Compact", "1", "comfortable"]) assert.equal(parseDensity(raw), "comfortable", String(raw));
  assert.equal(parseDensity("compact"), "compact");
});

test("the script in <head> does the same as the page, and the phone app stays as it is", () => {
  for (const pathname of ["/", "/login", "/m", "/m/", "/m/control/", "/macros", "/more"]) {
    for (const raw of [null, "compact", "comfortable", "x"]) {
      const dataset: Record<string, string> = {};
      vm.runInNewContext(densityBootScript(), {
        document: { documentElement: { dataset } },
        location: { pathname },
        localStorage: { getItem: (key: string) => (key === DENSITY_KEY ? raw : null) },
      });
      assert.equal(dataset.density ?? "comfortable", densityFor(pathname, raw), `${pathname} ${raw}`);
    }
  }
  assert.doesNotThrow(() =>
    vm.runInNewContext(densityBootScript(), {
      localStorage: {
        getItem() {
          throw new Error("denied");
        },
      },
    }),
  );
});

test("the phone app stores its own layout under its own names", () => {
  assert.equal(appKeyFor("/", "adboard-phone-view"), "adboard-phone-view");
  assert.equal(appKeyFor("/m/control/", "adboard-phone-view"), "adboard-m-phone-view");
  assert.equal(appKeyFor("/macros", "adboard-phone-view"), "adboard-phone-view");
});
