/** Developer → Diagnostics text without React. Runs under `node --test`. */

export interface Diagnostics {
  adb?: Record<string, unknown>;
  stream?: Record<string, unknown>;
  display?: Record<string, unknown>;
  shizuku?: Record<string, unknown>;
  flags?: Record<string, unknown>;
}

export function parseDiagnostics(text: string | undefined): Diagnostics | null {
  if (!text) return null;
  try {
    const value: unknown = JSON.parse(text);
    return value && typeof value === "object" && !Array.isArray(value) ? (value as Diagnostics) : null;
  } catch {
    return null;
  }
}

/** A missing or empty value is shown as unknown, never as zero or "off". */
export function show(value: unknown): string {
  if (value === null || value === undefined || value === "") return "—";
  if (typeof value === "boolean") return value ? "yes" : "no";
  return String(value);
}

export function rowsOf(section: Record<string, unknown> | undefined, labels: ReadonlyArray<readonly [string, string]>): Array<[string, string]> {
  return labels.map(([key, label]) => [label, show(section?.[key])]);
}

export function filterProps(text: string, query: string): string {
  const needle = query.trim().toLowerCase();
  if (!needle) return text;
  return text
    .split("\n")
    .filter((line) => line.toLowerCase().includes(needle))
    .join("\n");
}
