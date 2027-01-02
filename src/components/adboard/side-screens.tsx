"use client";

import { ScreenTile } from "@/components/adboard/screen-grid";
import type { Device } from "@/lib/devices/types";
import { sideLayout } from "@/lib/ui/side-screens";

/** Small live screens of the other phones being controlled, left and right of the big one. A click brings one to the middle. */
export function SideScreens({
  devices,
  width,
  height,
  top,
  onFocus,
}: {
  devices: Device[];
  /** The free space of one side. */
  width: number;
  height: number;
  /** Kept clear for the badges in the corner. */
  top: number;
  onFocus: (deviceId: string) => void;
}) {
  const shape = (device: Device) => {
    const { width: w, height: h } = device.resolution;
    return w > 0 && h > 0 ? Math.min(w, h) / Math.max(w, h) : 9 / 16;
  };
  const layout = sideLayout(devices.length, width, height - top, Math.min(...devices.map(shape)));
  if (!layout) return null;
  const sides = [
    { side: "left", list: devices.slice(0, layout.left) },
    { side: "right", list: devices.slice(layout.left, layout.left + layout.right) },
  ] as const;
  return sides.map(({ side, list }) => {
    const more = side === (layout.right > 0 ? "right" : "left") ? layout.more : 0;
    if (list.length === 0) return null;
    return (
      <div
        key={side}
        role="group"
        aria-label={`Other controlled phones, ${side}`}
        data-side-screens={side}
        className="absolute bottom-0 flex flex-col items-center justify-center gap-1"
        style={{ [side]: 0, top, width }}
      >
        <div className="flex flex-wrap content-center items-center justify-center gap-2" style={{ width: layout.cols * layout.tileW + (layout.cols - 1) * 8 }}>
          {list.map((device) => (
            <div key={device.id} style={{ width: layout.tileW }} className="flex flex-col">
              <ScreenTile device={device} isActive={false} label={`Bring ${device.name} to the middle`} onSelect={({ deviceId }) => onFocus(deviceId)} />
            </div>
          ))}
        </div>
        {more > 0 && (
          <p className="text-meta text-[var(--pc-muted)]" data-side-more>
            {more} more in Grid
          </p>
        )}
      </div>
    );
  });
}
