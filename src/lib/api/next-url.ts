/**
 * The `?next=` value on the login page: where to go after signing in. Only a same-site path is accepted
 * (mirrors `proxy::safe_next` in the agent), so a crafted link cannot send a signed-in visitor elsewhere.
 */
export function safeNext(next: string | null | undefined): string | null {
  if (!next) return null;
  const value = next.trim();
  if (!value.startsWith("/") || value.startsWith("//") || value.includes("\\") || value.length > 1024) return null;
  if (/[\u0000-\u001f\u007f]/.test(value)) return null;
  const path = value.split(/[?#]/)[0].replace(/\/+$/, "");
  if (path === "/login" || path.startsWith("/api/") || path.startsWith("/ws")) return null;
  return value;
}

/** `/login/?next=<where the visitor was>`; just `/login/` when that place is not a safe target. */
export function loginUrl(here: string): string {
  const next = safeNext(here);
  return next ? `/login/?next=${encodeURIComponent(next)}` : "/login/";
}
