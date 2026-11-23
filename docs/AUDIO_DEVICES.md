# Audio output device discovery and selection (F1-01)

Status: **implemented** (discovery and selection only). WASAPI Loopback capture (F1-02) and automatic device-change recovery (F1-05) are **not implemented**. Nothing in this feature opens, streams, captures or stores audio.

## Scope

- Lists active Windows playback (render) endpoints, shows which one Windows treats as the default, lets the user choose "System default", "Windows communications default" or one explicit device, and refreshes on demand.
- Output endpoints only. Capture endpoints (microphones) are not enumerated and `eCapture` is never used.
- The selection lives in frontend memory and is lost on restart. There is no persistence (no SQLite or settings file) until a separate design decision.
- The interface language, this selection and the future interview transcription language are three independent settings.

## Windows API and roles

Native Rust through the `windows` crate (Core Audio): `IMMDeviceEnumerator::EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)` for the list, `GetDefaultAudioEndpoint(eRender, role)` for defaults, `IMMDevice::GetId` for the endpoint ID and the `PKEY_Device_FriendlyName` property for the name. COM is initialized per call on a worker thread (multithreaded apartment) and released afterwards; genuine initialization failures are returned as errors, and `RPC_E_CHANGED_MODE` (thread already in another apartment mode) is tolerated without uninitializing COM that this call did not initialize. Unsafe code is limited to those interop calls in `src-tauri/src/audio_devices.rs`; no COM pointer crosses IPC.

Windows has separate default roles, and the development machine has different console and communications endpoints, so both are offered explicitly:

- **System default** uses the **`eConsole`** role: the device Windows sound settings call "Default Device".
- **Windows communications default** uses the **`eCommunications`** role ("Default Communications Device"). It is reported separately and never assumed equal to the console default. If Windows has no communications device, the option is shown as unavailable (disabled) and the console device is never substituted.
- `eMultimedia` is not queried; Windows normally keeps it equal to the console default.

Meeting applications do not always use the Windows communications default (many follow their own output setting). The UI therefore tells the user to select the output the meeting app actually plays through; selecting an explicit device is the unambiguous choice.
## IPC contract

Commands are registered in `src-tauri/src/lib.rs`. No raw audio, filesystem or network access is exposed, and the Tauri capability stays `core:default`.

| Command | Argument | Returns |
|---|---|---|
| `list_output_devices` | none | `{ devices: [{ id, name, isDefault }], defaultId, communicationsId }` (`defaultId` and `communicationsId` are `null` when not an active device) |
| `validate_device_selection` | `{ kind: "systemDefault" }`, `{ kind: "communicationsDefault" }` or `{ kind: "endpoint", id }` | `systemDefaultAvailable`, `systemDefaultUnavailable`, `communicationsDefaultAvailable`, `communicationsDefaultUnavailable`, `endpointAvailable` or `endpointUnavailable` |

Both are async and run enumeration on a worker thread, so the UI never blocks. Errors are returned as English developer-facing strings; the UI shows a localized generic message instead.

## Selection semantics

- **System default** (`eConsole`) and **communications default** (`eCommunications`): "use whatever Windows' default for that role is when a capture session starts". Resolved IDs are shown for information only and are never stored as the selection.
- **Explicit endpoint**: a specific endpoint ID, validated against the currently active devices. If the chosen device disappears (detected on refresh), the UI falls back to System default and says so.
- A default that is not an active device is treated as no default (`systemDefaultUnavailable`).
- Live device-change notifications are not implemented (F1-05); the user refreshes manually.

## Tests

- Rust (`audio_devices.rs`): mapping, default detection, missing default, inactive default, empty list, explicit and invalid IDs, console versus communications (different, same, and no communications device), JSON contract. One real-Windows test is `#[ignore]` because its result depends on the machine: `cargo test --manifest-path src-tauri/Cargo.toml -- --ignored`.
- Frontend (`src/audio/OutputDevicePicker.test.tsx`): loading, default marking, explicit selection and return to default, keyboard operation, refresh, vanished device, empty and error states, calls-device note, Spanish rendering. Translation completeness is covered in `src/App.test.tsx`.
- CI runs the Rust tests (without the ignored one) and the frontend tests. CI does not exercise real audio devices.

## Manual Windows verification

1. Build and run: `corepack pnpm tauri build --no-bundle`, then open `src-tauri\target\release\vozvi-desktop.exe`.
2. The language buttons are at the top right, visible without scrolling at the default window size. The "Audio output" section lists your active playback devices; "System default" and "Windows communications default" name the current device for each role (they may differ), and the console default device also shows "(Windows default)".
3. Choose another device, then return to "System default". Use the arrow keys on the radio group to confirm keyboard operation.
4. Change the Windows default in Sound settings, press "Refresh devices" and confirm the label follows it.
5. Disable the device you selected in Sound settings, press "Refresh devices" and confirm the notice and the fall back to System default.
6. Switch the interface language and confirm the section is translated.
7. Confirm nothing is captured: the app should not appear in the Windows microphone-use indicator, and the text states that no audio is captured.

Machines with a single playback device can only verify steps 2, 3 (default only) and 6.

## Known limitations

- Windows only; other platforms return an error and are unsupported.
- No persistence and no live device-change events.
- Friendly names come from the driver and may be long or duplicated.
- The `csp: null` issue in [SECURITY.md](SECURITY.md) is unrelated to this feature and remains release-blocking.
