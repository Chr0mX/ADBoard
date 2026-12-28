import assert from "node:assert/strict";
import { test } from "node:test";
import { LIBRARY_FORMAT as FORMAT_OF_LIBRARIES, exportLibraryFile, parseLibraryFile } from "./adboard-files.ts";
import { INSTANCE_VERSION, LIBRARY_FORMAT, buildInstanceFile, instanceFileName, partText, readInstanceFile } from "./instance-core.ts";

const tab = { id: "t1", name: "Farm", steps: [], targetIds: ["s24"], flow: { schema: 2, revision: 1, limits: {}, steps: [] } };
const library = exportLibraryFile({
  touchMacros: { version: 1, tabs: [tab], activeId: "t1" } as never,
  shellLibrary: { apps: [], macros: [{ id: "m1", name: "Tidy", folder: "Custom", steps: [] }], variables: { a: "b" }, deviceVariables: {}, tags: {}, groups: [], profiles: {}, history: [] } as never,
  automation: { queue: [], schedules: [], assignments: { s24: "t1" } },
});

test("a full backup goes out and comes back whole", () => {
  const settings = { version: 1, phones: { s24: { name: "Desk" } } };
  const file = readInstanceFile(buildInstanceFile(library, settings, new Date("2026-12-28T10:00:00Z")));
  assert.equal(file.exportedAt, "2026-12-28T10:00:00.000Z");
  assert.deepEqual(file.settings, settings);
  // The library inside is an ordinary library file.
  assert.equal(LIBRARY_FORMAT, FORMAT_OF_LIBRARIES);
  const back = parseLibraryFile(file.library!);
  assert.deepEqual(back.touchMacros.tabs, [tab]);
  assert.equal(back.shellLibrary.macros[0].name, "Tidy");
  assert.deepEqual(back.automation.assignments, { s24: "t1" });
  assert.equal(instanceFileName(new Date(2026, 0, 5)), "adboard-backup-2026-01-05.json");
});

test("other files are refused with what they are", () => {
  assert.throws(() => readInstanceFile("no"), /not JSON/);
  assert.throws(() => readInstanceFile(library), /Import library/);
  assert.throws(() => readInstanceFile("{}"), /not a full backup/);
  assert.throws(() => readInstanceFile("[]"), /not a full backup/);
  const with_ = (change: object) => JSON.stringify({ format: "adboard-instance", version: INSTANCE_VERSION, settings: {}, ...change });
  assert.throws(() => readInstanceFile(with_({ version: 2 })), /newer ADBoard/);
  assert.throws(() => readInstanceFile(with_({ version: "x" })), /no version/);
  assert.throws(() => readInstanceFile(with_({ library: { format: "other" } })), /damaged/);
  assert.throws(() => readInstanceFile(with_({ settings: null })), /empty/);
  assert.equal(readInstanceFile(`\uFEFF${with_({})}`).library, null);
});

test("a part says what a restore does to it", () => {
  const part = { id: "phones", added: 0, changed: 0, removed: 0, kept: 0 };
  assert.equal(partText(part), "nothing to do");
  assert.equal(partText({ ...part, added: 2, removed: 1, kept: 1 }), "2 added, 1 removed, 1 stays as it is here");
  assert.equal(partText({ ...part, id: "monitoring", changed: 1 }), "set as in the backup");
});
