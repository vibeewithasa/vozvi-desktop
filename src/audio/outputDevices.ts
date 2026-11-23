import { invoke } from "@tauri-apps/api/core";

export type OutputDevice = { id: string; name: string; isDefault: boolean };

export type OutputDeviceList = {
  devices: OutputDevice[];
  /** Windows default for the Console role, when it is an active device. */
  defaultId: string | null;
  /** Windows default for the Communications role, when it is an active device. */
  communicationsId: string | null;
};

/** In-memory choice. `systemDefault` is resolved only when capture starts. */
export type DeviceSelection =
  | { kind: "systemDefault" }
  | { kind: "endpoint"; id: string };

export type SelectionStatus =
  | "systemDefaultAvailable"
  | "systemDefaultUnavailable"
  | "endpointAvailable"
  | "endpointUnavailable";

export const listOutputDevices = () =>
  invoke<OutputDeviceList>("list_output_devices");

export const validateDeviceSelection = (selection: DeviceSelection) =>
  invoke<SelectionStatus>("validate_device_selection", { selection });