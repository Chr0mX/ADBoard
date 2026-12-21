/**
 * What this browser's person may reach on the agent, for code that is not a component (the shared-store sync, the event
 * poll). The sign-in gate sets it before the app mounts. It only saves requests the agent would refuse anyway: the agent
 * decides every one of them.
 */
let globalAdmin = true;

export function setGlobalAdminSession(value: boolean): void {
  globalAdmin = value;
}

export function isGlobalAdminSession(): boolean {
  return globalAdmin;
}

/** Everyone may read the macro library (to run it); every other shared store is a Global Admin's. */
export function sharedStoreReadable(name: string): boolean {
  return globalAdmin || name === "macros";
}

/** Only a Global Admin saves shared stores. */
export function sharedStoreWritable(): boolean {
  return globalAdmin;
}
