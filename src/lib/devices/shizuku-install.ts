/** Auto-install Shizuku: progress text and the one failure that needs the person's say. */

export function isSignatureMismatch(error: string | null | undefined): boolean {
  return Boolean(error?.startsWith("SIGNATURE_MISMATCH"));
}

export function installStep(step: "downloading" | "downloaded" | "cached" | "installing", tag = "", warning?: string | null): string {
  if (step === "downloading") return "Downloading the latest release…";
  const extra = warning ? ` ${warning}` : "";
  if (step === "downloaded") return `Downloaded ${tag}.${extra}`;
  if (step === "cached") return `Cached ${tag}.${extra}`;
  return `Installing ${tag}…`;
}
