/** iPhones on this computer (GET /api/ios/devices) and the checklist their WebDriverAgent bring-up shows. */

export type IosStep = "searching" | "trust" | "developerMode" | "mounting" | "findingWda" | "launching" | "waiting" | "ready" | "failed";

export interface IosPhone {
  id: string;
  serial: string;
  name: string;
  iosVersion: string;
  trusted: boolean;
  step: IosStep;
  message: string;
  /** True when the step is stuck and the message says what to do. */
  blocked: boolean;
  wdaPort: number | null;
  mjpegPort: number | null;
  attempts: number;
}

export interface IosDevices {
  phones: IosPhone[];
  /** Why nothing is searched for (a tool is missing), or null. */
  idleReason: string | null;
}

export type CheckState = "done" | "current" | "problem" | "pending";

export interface ChecklistRow {
  id: "usb" | "trust" | "developerMode" | "image" | "wdaInstalled" | "wdaRunning";
  label: string;
  state: CheckState;
}

const ROWS: Pick<ChecklistRow, "id" | "label">[] = [
  { id: "usb", label: "Phone found on USB" },
  { id: "trust", label: "Trusts this computer" },
  { id: "developerMode", label: "Developer Mode on" },
  { id: "image", label: "Developer Disk Image mounted" },
  { id: "wdaInstalled", label: "WebDriverAgent installed" },
  { id: "wdaRunning", label: "WebDriverAgent running" },
];

/** The row each step belongs to (the first row that is not finished). */
function currentRow(step: IosStep): number {
  switch (step) {
    case "searching":
    case "trust":
      return 1;
    case "developerMode":
      return 2;
    case "mounting":
      return 3;
    case "findingWda":
      return 4;
    case "launching":
    case "waiting":
    case "failed":
      return 5;
    case "ready":
      return ROWS.length;
  }
}

/** One row per prerequisite: done before the current step, the current one working or stuck, the rest pending. */
export function checklist(phone: Pick<IosPhone, "step" | "blocked">): ChecklistRow[] {
  const cur = currentRow(phone.step);
  const stuck = phone.blocked || phone.step === "failed";
  return ROWS.map((row, i) => ({
    ...row,
    state: i === 0 || i < cur ? "done" : i === cur ? (stuck ? "problem" : "current") : "pending",
  }));
}

/** One line for lists: "Ready", or what the phone is waiting for. */
export function summary(phone: Pick<IosPhone, "step" | "blocked" | "message">): string {
  if (phone.step === "ready") return "Ready";
  return phone.blocked || phone.step === "failed" ? "Needs attention" : "Starting";
}
