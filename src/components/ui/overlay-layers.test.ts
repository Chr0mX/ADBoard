import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "../../..");
const read = (file: string) => readFileSync(path.join(root, file), "utf8");

// The phone app's bottom navigation sits in its own stacking layer. A `fixed` dialog rendered inside the page can never
// rise above it, so these dialogs are rendered on the document body. This guards against going back to inline rendering.
const PORTALED = [
  "src/components/adboard/desk/files/files-panel.tsx",
  "src/components/adboard/desk/bits.tsx",
  "src/components/adboard/macros/import-dialog.tsx",
  "src/components/adboard/desk/app-editor.tsx",
  "src/components/adboard/virtual-display-dialog.tsx",
];

for (const file of PORTALED) {
  test(`${file} renders its overlay on the document body`, () => {
    const src = read(file);
    assert.match(src, /<BodyPortal>/, "overlay must be wrapped in BodyPortal");
    assert.equal((src.match(/<BodyPortal>/g) ?? []).length, (src.match(/<\/BodyPortal>/g) ?? []).length, "BodyPortal tags must balance");
    assert.match(src, /phoneSheetProps\(\)/, "overlay must carry the phone-app scope so text sizes and field sizes match");
  });
}

test("the Files panel row menu and text dialog are both portaled", () => {
  const src = read("src/components/adboard/desk/files/files-panel.tsx");
  assert.equal((src.match(/<BodyPortal>/g) ?? []).length, 2);
});

test("touch screens get 44 px minimums in the desktop Files panel and its transfer tray", () => {
  const css = read("src/app/globals.css");
  const block = css.match(/@media \(pointer: coarse\) \{\s*:is\(\[data-file-pane\], \[data-transfer-tray\]\)[\s\S]*?\n\}/);
  assert.ok(block, "coarse-pointer rule for the Files panel is missing");
  assert.match(block[0], /min-height: 2\.75rem/);
  assert.match(block[0], /min-width: 2\.75rem/);
});
