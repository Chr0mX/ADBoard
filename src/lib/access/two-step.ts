/** Text for two-step sign-in. Pure: runs under `node --test`. */

/** `ABCD EFGH …`, as authenticator apps show a key to be typed. */
export function groupSecret(secret: string): string {
  return secret.replace(/(.{4})(?=.)/g, "$1 ");
}

/** What the person typed is worth sending: six digits from the app, or a recovery code of sixteen characters. */
export function codeReady(input: string): boolean {
  const tidy = input.replace(/[\s-]/g, "");
  return /^\d{6}$/.test(tidy) || /^[0-9a-z]{16}$/i.test(tidy);
}

/** The text file the recovery codes are saved in. */
export function recoveryCodesFile(host: string, codes: readonly string[]): string {
  return `ADBoard recovery codes for ${host}\nEach one signs you in once, after your password, in place of the code from your app.\n\n${codes.join("\n")}\n`;
}
