/**
 * Lets a `node --test` file import the app's own modules: `@/…` paths, imports without an ending, and TSX (compiled with
 * the TypeScript that is installed anyway). Import this first, then `await import("@/…")`. Components are drawn with
 * `renderToStaticMarkup`: no browser, so no effects and no clicks. For those see `scripts/macros-ui-check.mjs`.
 */
import { existsSync, readFileSync, statSync } from "node:fs";
import { registerHooks } from "node:module";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import ts from "typescript";

const src = path.join(path.dirname(fileURLToPath(import.meta.url)), "../..");
const isFile = (file) => existsSync(file) && statSync(file).isFile();

registerHooks({
  resolve(specifier, context, next) {
    const own = context.parentURL?.startsWith("file:") && !context.parentURL.includes("/node_modules/");
    const base = specifier.startsWith("@/")
      ? path.join(src, specifier.slice(2))
      : own && specifier.startsWith(".")
        ? path.join(path.dirname(fileURLToPath(context.parentURL)), specifier)
        : null;
    const file = base && [base, `${base}.ts`, `${base}.tsx`, `${base}/index.ts`].find(isFile);
    if (file) return { url: pathToFileURL(file).href, shortCircuit: true };
    // Next's packages leave the ending out of their export names.
    if (specifier.startsWith("next/") && !specifier.endsWith(".js")) return next(`${specifier}.js`, context);
    return next(specifier, context);
  },
  load(url, context, next) {
    if (!/^file:.*\.tsx?$/.test(url) || url.includes("/node_modules/")) return next(url, context);
    const { outputText } = ts.transpileModule(readFileSync(fileURLToPath(url), "utf8"), {
      fileName: fileURLToPath(url),
      compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.ReactJSX },
    });
    return { format: "module", source: outputText, shortCircuit: true };
  },
});
