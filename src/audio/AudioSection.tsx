import { useState } from "react";
import { CapturePanel } from "./CapturePanel";
import { OutputDevicePicker } from "./OutputDevicePicker";
import type { DeviceSelection } from "./outputDevices";

/** Owns the in-memory output selection shared by the picker and the capture panel. */
export function AudioSection() {
  const [selection, setSelection] = useState<DeviceSelection>({ kind: "systemDefault" });
  const [capturing, setCapturing] = useState(false);

  return (
    <>
      <OutputDevicePicker
        selection={selection}
        onSelectionChange={setSelection}
        disabled={capturing}
      />
      <CapturePanel selection={selection} onActiveChange={setCapturing} />
    </>
  );
}
