import assert from "node:assert/strict";
import { test } from "node:test";
import { downloadFor, missingChecks, progressText, type IosToolsStatus } from "./ios-tools.ts";

const status: IosToolsStatus = {
  ready: false,
  folder: "C:\\ADBoard\\tools\\ios",
  checks: [
    { id: "usbmux", label: "Apple USB driver", ok: false, detail: "", action: "manual" },
    { id: "ffmpeg", label: "ffmpeg", ok: true, detail: "", action: "none" },
    { id: "wda", label: "WDA", ok: false, detail: "", action: "download" },
  ],
  download: { tool: "wda", state: "running", message: "Downloading", doneBytes: 3 * 1048576, totalBytes: 42 * 1048576 },
};

test("progress text names both sizes, or only the bytes so far", () => {
  assert.equal(progressText({ doneBytes: 0, totalBytes: null }), "");
  assert.equal(progressText({ doneBytes: 3 * 1048576, totalBytes: 42 * 1048576 }), "3.0 MB of 42 MB");
  assert.equal(progressText({ doneBytes: 12 * 1048576, totalBytes: null }), "12 MB");
});

test("missing rows list downloads before manual steps and skip what is fine", () => {
  assert.deepEqual(missingChecks(status).map((c) => c.id), ["wda", "usbmux"]);
});

test("a download is shown on its own tool only", () => {
  assert.equal(downloadFor(status, "wda")?.state, "running");
  assert.equal(downloadFor(status, "ffmpeg"), null);
});
