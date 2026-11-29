/** iPhone helper tools (GET /api/ios/tools): what is missing and the download that fetches it. */

export type IosToolAction = "none" | "download" | "manual";

export interface IosToolCheck {
  id: "usbmux" | "ffmpeg" | "pymobiledevice3" | "wda";
  label: string;
  ok: boolean;
  detail: string;
  action: IosToolAction;
}

export interface IosDownload {
  tool: string;
  state: "running" | "done" | "error";
  message: string;
  doneBytes: number;
  totalBytes: number | null;
}

export interface IosToolsStatus {
  ready: boolean;
  folder: string;
  checks: IosToolCheck[];
  download: IosDownload | null;
}

/** "42 MB of 100 MB", "12 MB" when the size is unknown, "" before any bytes. */
export function progressText(download: Pick<IosDownload, "doneBytes" | "totalBytes">): string {
  const mb = (n: number) => `${n >= 10 * 1024 * 1024 ? Math.round(n / 1048576) : (n / 1048576).toFixed(1)} MB`;
  if (download.doneBytes <= 0) return "";
  return download.totalBytes ? `${mb(download.doneBytes)} of ${mb(download.totalBytes)}` : mb(download.doneBytes);
}

/** The download shown on a row: only the tool's own, whether it runs, finished or failed. */
export function downloadFor(status: IosToolsStatus, id: string): IosDownload | null {
  return status.download && status.download.tool === id ? status.download : null;
}

/** The rows that need the person: what is missing, downloads first. */
export function missingChecks(status: IosToolsStatus): IosToolCheck[] {
  const order: Record<IosToolAction, number> = { download: 0, manual: 1, none: 2 };
  return status.checks.filter((c) => !c.ok).sort((a, b) => order[a.action] - order[b.action]);
}
