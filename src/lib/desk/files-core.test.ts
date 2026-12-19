import test from "node:test";
import assert from "node:assert/strict";
import { breadcrumbs, fileKind, formatSize, joinPath, parentPath, parseDetail, rangeBetween, sortItems } from "./files-core.ts";

test("kinds come from the extension", () => {
  assert.equal(fileKind("a.HEIC"), "image");
  assert.equal(fileKind("a.mp4"), "video");
  assert.equal(fileKind("x.apk"), "apk");
  assert.equal(fileKind("README"), "file");
  assert.equal(fileKind("DCIM", true), "folder");
});

test("sizes are short and readable", () => {
  assert.equal(formatSize(0), "");
  assert.equal(formatSize(512), "512 B");
  assert.equal(formatSize(1536), "1.5 KB");
  assert.equal(formatSize(73400320), "70 MB");
});

test("detail output parses into items with full paths", () => {
  const items = parseDetail("DCIM\t1\t0\t10\nIMG 1.jpg\t0\t482113\t20\n", "/sdcard/");
  assert.deepEqual(items[1], { name: "IMG 1.jpg", path: "/sdcard/IMG 1.jpg", dir: false, size: 482113, mtime: 20 });
  assert.equal(items[0].dir, true);
});

test("folders sort first, then by the chosen key", () => {
  const list = parseDetail("b.txt\t0\t5\t1\na.txt\t0\t9\t2\nz\t1\t0\t0\n", "/x");
  assert.deepEqual(sortItems(list, "name").map((i) => i.name), ["z", "a.txt", "b.txt"]);
  assert.deepEqual(sortItems(list, "size", true).map((i) => i.name), ["z", "a.txt", "b.txt"]);
  assert.deepEqual(sortItems(list, "date").map((i) => i.name), ["z", "b.txt", "a.txt"]);
});

test("paths and breadcrumbs", () => {
  assert.equal(parentPath("/sdcard/DCIM"), "/sdcard");
  assert.equal(parentPath("Downloads/a"), "Downloads");
  assert.equal(joinPath("/sdcard/", "a.jpg"), "/sdcard/a.jpg");
  assert.deepEqual(breadcrumbs("/sdcard/DCIM", true).map((c) => c.path), ["/", "/sdcard", "/sdcard/DCIM"]);
  assert.deepEqual(breadcrumbs("Downloads/a", false).map((c) => c.path), ["", "Downloads", "Downloads/a"]);
});

test("shift ranges are inclusive in either direction", () => {
  assert.deepEqual(rangeBetween(["a", "b", "c", "d"], "d", "b"), ["b", "c", "d"]);
  assert.deepEqual(rangeBetween(["a"], "x", "a"), ["a"]);
});
