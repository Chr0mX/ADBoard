import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { createSheetHistory } from "./sheet-history.ts";

/** A browser tab: a list of entries, each with an address and (one star each) how many sheets are open at it. */
function browser(start: string[] = ["/m/control/"]) {
  const entries = start.map((entry) => ({ url: entry.replace(/\*+$/, ""), depth: entry.match(/\*/g)?.length ?? 0 }));
  let at = entries.length - 1;
  const jobs: Array<() => void> = [];
  let moved = () => {};
  const go = (steps: number) => {
    if (at + steps < 0) return void (tab.exited = true);
    at = Math.min(entries.length - 1, at + steps);
    moved();
  };
  const tab = {
    exited: false,
    history: createSheetHistory({
      depth: () => entries[at].depth,
      push: (depth) => {
        entries.splice(at + 1);
        entries.push({ url: entries[at].url, depth });
        at++;
      },
      back: (steps) => jobs.push(() => go(-steps)),
      later: (run) => jobs.push(run),
    }),
    /** Let every planned job run, as the browser does between taps. */
    idle() {
      for (let job = jobs.shift(); job; job = jobs.shift()) job();
    },
    pressBack() {
      go(-1);
      tab.idle();
    },
    navigate(url: string) {
      const replace = tab.history.leaving();
      jobs.push(() => {
        if (replace) entries[at] = { url, depth: 0 };
        else {
          entries.splice(at + 1);
          entries.push({ url, depth: 0 });
          at++;
        }
      });
    },
    urls: () => entries.map((entry) => entry.url + "*".repeat(entry.depth)),
    here: () => entries[at].url + "*".repeat(entries[at].depth),
  };
  moved = () => tab.history.moved();
  return tab;
}

/** A sheet as the page has it: open until closed, by its own button or by Back. */
function sheet(tab: ReturnType<typeof browser>, refuse = false) {
  const state = { open: true, asked: 0 };
  const gone = tab.history.opened(() => {
    state.asked++;
    if (!refuse) close();
  });
  const close = () => {
    state.open = false;
    gone();
  };
  return { state, close };
}

describe("Back in the phone app", () => {
  it("closes the open sheet and stays on the page", () => {
    const tab = browser();
    const taskbar = sheet(tab);
    tab.idle();
    assert.deepEqual(tab.urls(), ["/m/control/", "/m/control/*"]);
    tab.pressBack();
    assert.equal(taskbar.state.open, false);
    assert.equal(tab.exited, false);
    assert.equal(tab.here(), "/m/control/");
  });

  it("leaves the page once no sheet is open: closing with X leaves nothing behind", () => {
    const tab = browser();
    const taskbar = sheet(tab);
    tab.idle();
    taskbar.close();
    tab.idle();
    assert.equal(tab.here(), "/m/control/");
    tab.pressBack();
    assert.equal(tab.exited, true);
  });

  it("closes a question on top of a sheet first, then the sheet", () => {
    const tab = browser();
    const macros = sheet(tab);
    tab.idle();
    const question = sheet(tab);
    tab.idle();
    assert.equal(tab.here(), "/m/control/**");
    tab.pressBack();
    assert.deepEqual([question.state.open, macros.state.open], [false, true]);
    tab.pressBack();
    assert.equal(macros.state.open, false);
    assert.equal(tab.exited, false);
  });

  it("changes nothing when one sheet replaces another in the same tap", () => {
    const tab = browser();
    const menu = sheet(tab);
    tab.idle();
    menu.close();
    const editor = sheet(tab);
    tab.idle();
    assert.deepEqual(tab.urls(), ["/m/control/", "/m/control/*"]);
    assert.equal(editor.state.open, true);
    tab.pressBack();
    assert.equal(editor.state.open, false);
  });

  it("keeps a page opened from inside a sheet: the page takes the sheet's place", () => {
    const tab = browser();
    const dock = sheet(tab);
    tab.idle();
    tab.navigate("/m/macros/");
    dock.close();
    tab.idle();
    assert.deepEqual(tab.urls(), ["/m/control/", "/m/macros/"]);
    tab.pressBack();
    assert.equal(tab.here(), "/m/control/");
  });

  it("gives a sheet that would not close its entry back", () => {
    const tab = browser();
    const editor = sheet(tab, true);
    tab.idle();
    tab.pressBack();
    assert.deepEqual([editor.state.open, editor.state.asked], [true, 1]);
    assert.equal(tab.here(), "/m/control/*", "Back can ask it again");
  });

  it("skips the entry of a sheet that a reload closed", () => {
    const tab = browser(["/m/control/", "/m/control/*"]);
    tab.history.started();
    tab.idle();
    assert.equal(tab.here(), "/m/control/");
  });

  it("keeps the entry of a sheet that is open again after a reload", () => {
    const tab = browser(["/m/control/", "/m/control/*"]);
    const dock = sheet(tab);
    tab.history.started();
    tab.idle();
    assert.deepEqual(tab.urls(), ["/m/control/", "/m/control/*"]);
    tab.pressBack();
    assert.equal(dock.state.open, false);
  });

  it("skips a stale entry when coming back to it from another page", () => {
    const tab = browser(["/m/control/", "/m/control/*", "/m/macros/"]);
    tab.pressBack();
    assert.equal(tab.here(), "/m/control/");
    assert.equal(tab.exited, false);
  });
});
