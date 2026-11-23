import { invoke } from "@tauri-apps/api/core";

export type OutputDevice = { id: string; name: string; isDefault: boolean };

export type OutputDeviceList = {
  devices: OutputDevice[];
  /** Windows default for the Console role, when it is an active device. */
  defaultId: string | null;
  /** Windows default for the Communications role, when it is an active device. */
  communicationsId: string | null;
};

/**
 * In-memory choice. Both defaults are resolved only when capture starts and are
 * never bound to an endpoint ID: `systemDefault` follows the Windows Console
 * role, `communicationsDefault` follows the Communications role.
 */
export type DeviceSelection =
  | { kind: "systemDefault" }
  | { kind: "communicationsDefault" }
  | { kind: "endpoint"; id: string };

export type SelectionStatus =
  | "systemDefaultAvailable"
  | "systemDefaultUnavailable"
  | "communicationsDefaultAvailable"
  | "communicationsDefaultUnavailable"
  | "endpointAvailable"
  | "endpointUnavailable";

export const listOutputDevices = () =>
  invoke<OutputDeviceList>("list_output_devices");

export const validateDeviceSelection = (selection: DeviceSelection) =>
  invoke<SelectionStatus>("validate_device_selection", { selection });