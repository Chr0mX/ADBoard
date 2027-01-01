/*
 * From the iPhone's Home Screen app to Safari and back to the same phone. iOS refuses picture-in-picture to every Home
 * Screen app (WebKit bug 303885), and opens it in Safari only for a tap made there: so the address says which phone was
 * meant, and the page asks for that tap. Pure.
 */

const PARAM = "popout";

/** ADBoard's Control page, asking to pop out this phone. */
export function popOutAddress(origin: string, deviceId: string): string {
  return `${origin}/m/control/?${PARAM}=${encodeURIComponent(deviceId)}`;
}

/** The address that makes iOS open Safari. Apple does not document it, and it exists for https only: else null. */
export function inSafari(address: string): string | null {
  return address.startsWith("https://") ? `x-safari-${address}` : null;
}

/** The phone an address asks for, and the address without the question. */
export function readPopOutAsk(href: string): { deviceId: string; rest: string } | null {
  const url = new URL(href);
  const deviceId = url.searchParams.get(PARAM);
  if (!deviceId || deviceId.length > 200) return null;
  url.searchParams.delete(PARAM);
  return { deviceId, rest: `${url.pathname}${url.search}${url.hash}` };
}
