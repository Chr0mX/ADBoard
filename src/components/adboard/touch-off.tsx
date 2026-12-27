import { cn } from "@/lib/utils";

/** Touch stays off until it is turned on again, also after a reload: a picture that takes no taps says why, and gives them back. */
export function TouchOff({ onTurnOn, className }: { onTurnOn: () => void; className?: string }) {
  return (
    <button
      type="button"
      data-touch-off
      onClick={onTurnOn}
      className={cn(
        "pointer-events-auto inline-flex min-h-8 items-center gap-1.5 rounded-full border border-white/20 bg-black/75 px-3 text-xs text-white outline-none focus-visible:ring-2 focus-visible:ring-[var(--pc-accent)] pointer-coarse:min-h-11",
        className,
      )}
    >
      Touch is off
      <span className="font-semibold underline underline-offset-2">Turn on</span>
    </button>
  );
}
