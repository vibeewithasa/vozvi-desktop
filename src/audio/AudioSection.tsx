import { useState } from "react";
import { Assistance } from "../assistant/Assistance";
import { LocalSetup } from "../assistant/LocalSetup";
import type { ChatGptView, Settings } from "../assistant/assistant";
import { CapturePanel } from "./CapturePanel";
import { OutputDevicePicker } from "./OutputDevicePicker";
import type { DeviceSelection } from "./outputDevices";

/** Owns the in-memory output selection shared by the picker and the capture panel. */
export function AudioSection() {
  const [selection, setSelection] = useState<DeviceSelection>({ kind: "systemDefault" });
  const [capturing, setCapturing] = useState(false);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [chat, setChat] = useState<ChatGptView | null>(null);
  const [chatBusy, setChatBusy] = useState(false);

  return (
    <>
      <LocalSetup active={capturing} onSettings={setSettings}
        chat={chat} onChat={setChat} chatBusy={chatBusy} onChatBusy={setChatBusy} />
      <OutputDevicePicker
        selection={selection}
        onSelectionChange={setSelection}
        disabled={capturing}
      />
      <CapturePanel selection={selection} onActiveChange={setCapturing} assist startDisabled={!settings || chatBusy} />
      <Assistance active={capturing} settings={settings} chat={chat} onChat={setChat} chatBusy={chatBusy} />
    </>
  );
}
