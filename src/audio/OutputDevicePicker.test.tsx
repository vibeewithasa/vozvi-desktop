import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

// The native layer emits "devices-changed"; the tests fire the registered handlers directly.
const deviceChangedHandlers: Array<() => void> = [];
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((_name: string, handler: () => void) => {
    deviceChangedHandlers.push(handler);
    return Promise.resolve(() => {
      const i = deviceChangedHandlers.indexOf(handler);
      if (i >= 0) deviceChangedHandlers.splice(i, 1);
    });
  }),
}));

import { invoke } from "@tauri-apps/api/core";
import { LocaleProvider } from "../i18n";
import { LOCALE_STORAGE_KEY } from "../i18n/storage";
import { OutputDevicePicker } from "./OutputDevicePicker";
import type { DeviceSelection, OutputDeviceList, SelectionStatus } from "./outputDevices";

const list = (overrides: Partial<OutputDeviceList> = {}): OutputDeviceList => ({
  devices: [
    { id: "spk", name: "Speakers", isDefault: true },
    { id: "hs", name: "Headset", isDefault: false },
  ],
  defaultId: "spk",
  communicationsId: "spk",
  ...overrides,
});

type Backend = {
  list: () => Promise<OutputDeviceList>;
  validate: () => Promise<SelectionStatus>;
};

function backend(b: Partial<Backend> = {}) {
  const impl: Backend = {
    list: () => Promise.resolve(list()),
    validate: () => Promise.resolve("endpointAvailable"),
    ...b,
  };
  vi.mocked(invoke).mockImplementation((command: string) =>
    command === "list_output_devices" ? impl.list() : impl.validate(),
  );
}

function Harness({ disabled = false }: { disabled?: boolean }) {
  const [selection, setSelection] = useState<DeviceSelection>({ kind: "systemDefault" });
  return (
    <OutputDevicePicker selection={selection} onSelectionChange={setSelection} disabled={disabled} />
  );
}

function mount(locale: "en" | "es" = "en", disabled = false) {
  window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
  return render(
    <LocaleProvider>
      <Harness disabled={disabled} />
    </LocaleProvider>,
  );
}

const radio = (name: RegExp | string) => screen.findByRole("radio", { name });
const calls = (command: string) =>
  vi.mocked(invoke).mock.calls.filter(([c]) => c === command).length;

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  window.localStorage.clear();
});
afterEach(cleanup);

describe("OutputDevicePicker", () => {
  it("shows a loading state, then the devices with the Windows default marked", async () => {
    backend();
    mount();
    expect(screen.getByText("Loading audio devices…")).toBeTruthy();
    expect(await radio(/Speakers \(Windows default\)/)).toBeTruthy();
    expect(await radio("Headset")).toBeTruthy();
    expect(screen.queryByText("Loading audio devices…")).toBeNull();
  });

  it("selects the system default initially and states the current device", async () => {
    backend();
    mount();
    const systemDefault = await radio(/System default/);
    expect((systemDefault as HTMLInputElement).checked).toBe(true);
    expect(systemDefault.closest("label")?.textContent).toContain("currently Speakers");
  });

  it("selects an explicit device and returns to the system default", async () => {
    backend();
    mount();
    const headset = (await radio("Headset")) as HTMLInputElement;
    await userEvent.click(headset);
    expect(headset.checked).toBe(true);
    const systemDefault = (await radio(/System default/)) as HTMLInputElement;
    await userEvent.click(systemDefault);
    expect(systemDefault.checked).toBe(true);
    expect(headset.checked).toBe(false);
  });

  it("is operable with the keyboard", async () => {
    backend();
    mount();
    const systemDefault = (await radio(/System default/)) as HTMLInputElement;
    const headset = (await radio("Headset")) as HTMLInputElement;
    await userEvent.tab();
    expect(document.activeElement).toBe(systemDefault);
    await userEvent.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}"); // communications, Speakers, Headset
    expect(document.activeElement).toBe(headset);
    expect(headset.checked).toBe(true);
  });

  it("refreshes the list on demand", async () => {
    backend();
    mount();
    await radio("Headset");
    await userEvent.click(screen.getByRole("button", { name: "Refresh devices" }));
    await waitFor(() => expect(calls("list_output_devices")).toBe(2));
  });

  it("keeps a vanished explicit device selected and shows it as unavailable, never switching to the default", async () => {
    let call = 0;
    backend({
      list: () =>
        Promise.resolve(
          ++call === 1
            ? list()
            : list({ devices: [{ id: "spk", name: "Speakers", isDefault: true }] }),
        ),
    });
    mount();
    await userEvent.click(await radio("Headset"));
    await userEvent.click(screen.getByRole("button", { name: "Refresh devices" }));
    expect(await screen.findByText(/The selected output device is not available/)).toBeTruthy();
    const gone = (await radio("Headset (unavailable)")) as HTMLInputElement;
    expect(gone.checked).toBe(true);
    expect(gone.disabled).toBe(true);
    expect(((await radio(/System default/)) as HTMLInputElement).checked).toBe(false);
    // It leaves this state only when the user chooses another output.
    await userEvent.click(await radio(/System default/));
    await waitFor(() => expect(screen.queryByRole("radio", { name: "Headset (unavailable)" })).toBeNull());
    expect(screen.queryByText(/The selected output device is not available/)).toBeNull();
  });

  it("refreshes by itself when Windows reports a device change, keeping the selection", async () => {
    let devices = list();
    backend({ list: () => Promise.resolve(devices) });
    mount();
    await userEvent.click(await radio("Headset"));
    expect(screen.queryByRole("radio", { name: "Dock" })).toBeNull();
    devices = list({
      devices: [...list().devices, { id: "dock", name: "Dock", isDefault: false }],
    });
    expect(deviceChangedHandlers).toHaveLength(1);
    deviceChangedHandlers[0]();
    expect(await radio("Dock")).toBeTruthy();
    expect(((await radio("Headset")) as HTMLInputElement).checked).toBe(true);
    expect(screen.queryByText("Loading audio devices…")).toBeNull(); // refreshed in place
  });

  it("an explicit device that comes back is selectable and no longer unavailable", async () => {
    let present = true;
    backend({
      list: () =>
        Promise.resolve(
          present ? list() : list({ devices: [{ id: "spk", name: "Speakers", isDefault: true }] }),
        ),
    });
    mount();
    await userEvent.click(await radio("Headset"));
    present = false;
    deviceChangedHandlers[0]();
    expect(await radio("Headset (unavailable)")).toBeTruthy();
    present = true;
    deviceChangedHandlers[0]();
    const back = (await radio("Headset")) as HTMLInputElement;
    expect(back.checked).toBe(true);
    expect(back.disabled).toBe(false);
    expect(screen.queryByText(/not available/)).toBeNull();
  });

  it("names the unavailable device in Spanish", async () => {
    let present = true;
    backend({
      list: () =>
        Promise.resolve(
          present ? list() : list({ devices: [{ id: "spk", name: "Speakers", isDefault: true }] }),
        ),
    });
    mount("es");
    await userEvent.click(await radio("Headset"));
    present = false;
    deviceChangedHandlers[0]();
    expect(await radio("Headset (no disponible)")).toBeTruthy();
    expect(await screen.findByText(/El dispositivo de salida seleccionado no está disponible/)).toBeTruthy();
  });
  it("shows an empty state when there are no active devices", async () => {
    backend({
      list: () => Promise.resolve(list({ devices: [], defaultId: null, communicationsId: null })),
    });
    mount();
    expect(await screen.findByText(/No active audio output devices were found/)).toBeTruthy();
    expect(screen.queryByRole("radio")).toBeNull();
  });

  it("shows a recoverable error and succeeds after refreshing", async () => {
    let fail = true;
    backend({
      list: () => (fail ? Promise.reject(new Error("boom")) : Promise.resolve(list())),
    });
    mount();
    expect((await screen.findByRole("alert")).textContent).toBe(
      "Audio devices could not be listed. Try refreshing.",
    );
    fail = false;
    await userEvent.click(screen.getByRole("button", { name: "Refresh devices" }));
    expect(await radio("Headset")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("offers the communications default separately from the console default", async () => {
    backend({ list: () => Promise.resolve(list({ communicationsId: "hs" })) });
    mount();
    const comms = (await radio(/Windows communications default/)) as HTMLInputElement;
    expect(comms.closest("label")?.textContent).toContain("currently Headset");
    expect(comms.disabled).toBe(false);
    expect((await radio(/System default/)).closest("label")?.textContent).toContain(
      "currently Speakers",
    );
    await userEvent.click(comms);
    expect(comms.checked).toBe(true);
    expect(((await radio(/System default/)) as HTMLInputElement).checked).toBe(false);
  });

  it("shows the same device for both roles when they match", async () => {
    backend();
    mount();
    const comms = await radio(/Windows communications default/);
    expect(comms.closest("label")?.textContent).toContain("currently Speakers");
  });

  it("disables the communications option when Windows has none, without substituting", async () => {
    backend({ list: () => Promise.resolve(list({ communicationsId: null })) });
    mount();
    const comms = (await radio(/Windows communications default/)) as HTMLInputElement;
    expect(comms.disabled).toBe(true);
    expect(comms.closest("label")?.textContent).toContain("no communications device available");
  });

  it("explains that the meeting app's real output must be selected", async () => {
    backend();
    mount();
    expect(await screen.findByText(/Select the output your meeting app actually plays through/)).toBeTruthy();
  });
  it("locks the choice and refresh while a capture is running", async () => {
    backend();
    mount("en", true);
    const headset = (await radio("Headset")) as HTMLInputElement;
    expect(headset.matches(":disabled")).toBe(true); // disabled through the fieldset
    expect((screen.getByRole("button", { name: "Refresh devices" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("renders in Spanish", async () => {
    backend();
    mount("es");
    expect(await screen.findByRole("heading", { name: "Salida de audio" })).toBeTruthy();
    expect(await radio(/Speakers \(Predeterminado de Windows\)/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Actualizar dispositivos" })).toBeTruthy();
    expect(screen.getByText(/dispositivo de reproducción de Windows/)).toBeTruthy();
    expect(screen.getByText(/Las aplicaciones de reuniones no siempre usan/)).toBeTruthy();
    expect(await radio(/Predeterminado de comunicaciones de Windows/)).toBeTruthy();
  });

  describe("refresh ordering", () => {
    type Deferred = {
      resolve: (l: OutputDeviceList) => void;
      reject: (e: Error) => void;
    };
    /** Every list_output_devices call becomes a promise the test settles by hand. */
    function controlled() {
      const pending: Deferred[] = [];
      let running = 0;
      let maxRunning = 0;
      backend({
        list: () => {
          running++;
          maxRunning = Math.max(maxRunning, running);
          return new Promise<OutputDeviceList>((resolve, reject) =>
            pending.push({
              resolve: (l) => {
                running--;
                resolve(l);
              },
              reject: (e) => {
                running--;
                reject(e);
              },
            }),
          );
        },
      });
      return { pending, maxRunning: () => maxRunning };
    }
    const withDock = () =>
      list({ devices: [...list().devices, { id: "dock", name: "Dock", isDefault: false }] });

    it("coalesces overlapping initial, manual and automatic refreshes into one trailing request", async () => {
      const c = controlled();
      mount();
      await waitFor(() => expect(c.pending).toHaveLength(1)); // initial load in flight
      await waitFor(() => expect(deviceChangedHandlers).toHaveLength(1));
      await userEvent.click(screen.getByRole("button", { name: "Refresh devices" }));
      for (let i = 0; i < 5; i++) deviceChangedHandlers[0]();
      expect(c.pending).toHaveLength(1); // nothing else started while one is in flight
      // The old answer arrives first and is shown; the trailing request has the newest data.
      c.pending[0].resolve(list());
      await radio("Headset");
      await waitFor(() => expect(c.pending).toHaveLength(2));
      expect(screen.queryByRole("radio", { name: "Dock" })).toBeNull();
      c.pending[1].resolve(withDock());
      expect(await radio("Dock")).toBeTruthy();
      expect(calls("list_output_devices")).toBe(2); // 1 initial + 1 coalesced trailing
      expect(c.maxRunning()).toBe(1);
    });

    it("ignores the failure of a superseded request", async () => {
      const c = controlled();
      mount();
      await waitFor(() => expect(c.pending).toHaveLength(1));
      await waitFor(() => expect(deviceChangedHandlers).toHaveLength(1));
      deviceChangedHandlers[0](); // a newer request is now queued
      c.pending[0].reject(new Error("stale"));
      await waitFor(() => expect(c.pending).toHaveLength(2));
      expect(screen.queryByRole("alert")).toBeNull();
      c.pending[1].resolve(list());
      expect(await radio("Headset")).toBeTruthy();
      expect(screen.queryByRole("alert")).toBeNull();
    });

    it("keeps the last list when an automatic refresh fails, but reports a failed manual refresh", async () => {
      const c = controlled();
      mount();
      await waitFor(() => expect(c.pending).toHaveLength(1));
      c.pending[0].resolve(list());
      await radio("Headset");
      deviceChangedHandlers[0]();
      await waitFor(() => expect(c.pending).toHaveLength(2));
      c.pending[1].reject(new Error("automatic"));
      await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
      expect(await radio("Headset")).toBeTruthy(); // the last known list stays
      await userEvent.click(screen.getByRole("button", { name: "Refresh devices" }));
      await waitFor(() => expect(c.pending).toHaveLength(3));
      c.pending[2].reject(new Error("manual"));
      expect(await screen.findByRole("alert")).toBeTruthy();
    });

    it("keeps an explicit selection and its unavailable state accurate across overlapping refreshes", async () => {
      const c = controlled();
      mount();
      await waitFor(() => expect(c.pending).toHaveLength(1));
      c.pending[0].resolve(list());
      await userEvent.click(await radio("Headset"));
      // Event: the headset is gone. A manual refresh is queued behind it and finds it again.
      deviceChangedHandlers[0]();
      await userEvent.click(screen.getByRole("button", { name: "Refresh devices" }));
      await waitFor(() => expect(c.pending).toHaveLength(2));
      c.pending[1].resolve(list({ devices: [{ id: "spk", name: "Speakers", isDefault: true }] }));
      await waitFor(() => expect(c.pending).toHaveLength(3));
      c.pending[2].resolve(list());
      const headset = (await radio("Headset")) as HTMLInputElement;
      expect(headset.checked).toBe(true);
      expect(screen.queryByText(/not available/)).toBeNull();
      expect(((await radio(/System default/)) as HTMLInputElement).checked).toBe(false);
    });

    it("never shows the raw endpoint ID for a device without a name", async () => {
      backend({
        list: () =>
          Promise.resolve(
            list({
              devices: [
                { id: "raw-endpoint-secret-id", name: "", isDefault: false },
                { id: "spk", name: "Speakers", isDefault: true },
              ],
            }),
          ),
      });
      mount();
      expect(await radio("Unnamed output device")).toBeTruthy();
      expect(screen.queryByText(/secret-id/)).toBeNull();
    });

    it("refreshes by event while the choice is locked during a capture, without unlocking it", async () => {
      let devices = list();
      backend({ list: () => Promise.resolve(devices) });
      mount("en", true);
      await radio("Headset");
      devices = withDock();
      deviceChangedHandlers[0]();
      const dock = (await radio("Dock")) as HTMLInputElement;
      expect(dock.matches(":disabled")).toBe(true);
    });
  });
});
