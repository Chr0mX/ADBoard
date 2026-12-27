"use client";

import { BottomSheet } from "@/components/adboard-m/bottom-sheet";
import { TaskbarEditor, TaskbarReset } from "@/components/adboard/taskbar-editor";

/** The taskbar editor over whatever is open: from More, and from a long press on the bar itself. */
export function TaskbarSheet({ onClose }: { onClose: () => void }) {
  return (
    <BottomSheet title="Taskbar" onClose={onClose} dataSheet="taskbar">
      <TaskbarEditor />
      <div className="flex justify-end">
        <TaskbarReset />
      </div>
    </BottomSheet>
  );
}
