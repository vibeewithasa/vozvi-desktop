//! Windows audio OUTPUT device discovery and selection checks (F1-01).
//!
//! Discovery only: this module never opens, streams or captures audio.
//! It enumerates active render (playback) endpoints. Capture/microphone
//! endpoints are deliberately not enumerated.
//!
//! "System default" means the Windows default render endpoint for the
//! `Console` role at the moment a later capture session starts; it is never
//! stored as a permanent endpoint ID. The `Console` role is the device shown as
//! "Default Device" in Windows sound settings. The `Communications` role can be
//! a different device, so it is reported separately and never assumed equal.

use serde::{Deserialize, Serialize};

/// One active playback endpoint, as exposed to the frontend.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
    /// True when this is the current Windows default (`Console` role).
    pub is_default: bool,
}

/// Active playback endpoints plus the current default endpoint IDs.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct OutputDeviceList {
    pub devices: Vec<OutputDevice>,
    /// Current default for the `Console` role, if it is one of `devices`.
    pub default_id: Option<String>,
    /// Current default for the `Communications` role, if it is one of `devices`.
    pub communications_id: Option<String>,
}

/// What the user chose. Kept in the frontend; this crate only validates it.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DeviceSelection {
    /// Windows default for the `Console` role, resolved at capture start.
    SystemDefault,
    /// Windows default for the `Communications` role, resolved at capture start.
    CommunicationsDefault,
    Endpoint {
        id: String,
    },
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum SelectionStatus {
    /// System default selected and Windows currently has a default output.
    SystemDefaultAvailable,
    /// System default selected but there is no usable default output right now.
    SystemDefaultUnavailable,
    /// Communications default selected and Windows currently has one.
    CommunicationsDefaultAvailable,
    /// Communications default selected but there is no communications output right now.
    CommunicationsDefaultUnavailable,
    /// The explicit endpoint is currently active.
    EndpointAvailable,
    /// The explicit endpoint is missing or inactive (unplugged, disabled, invalid ID).
    EndpointUnavailable,
}

/// Raw endpoint data as read from Windows, before mapping.
#[derive(Clone, Debug, PartialEq)]
pub struct RawEndpoint {
    pub id: String,
    pub name: String,
}

/// Maps raw endpoints and default IDs into the public contract.
/// A default ID that is not among the active endpoints is treated as no default.
pub fn map_devices(
    raw: Vec<RawEndpoint>,
    console_default: Option<&str>,
    communications_default: Option<&str>,
) -> OutputDeviceList {
    let active = |id: Option<&str>| {
        id.filter(|candidate| raw.iter().any(|e| e.id == *candidate))
            .map(str::to_owned)
    };
    let default_id = active(console_default);
    let communications_id = active(communications_default);
    let devices = raw
        .into_iter()
        .map(|e| OutputDevice {
            is_default: default_id.as_deref() == Some(e.id.as_str()),
            id: e.id,
            name: e.name,
        })
        .collect();
    OutputDeviceList {
        devices,
        default_id,
        communications_id,
    }
}

/// Validates a selection against a freshly enumerated list.
pub fn check_selection(list: &OutputDeviceList, selection: &DeviceSelection) -> SelectionStatus {
    match selection {
        DeviceSelection::SystemDefault => {
            if list.default_id.is_some() {
                SelectionStatus::SystemDefaultAvailable
            } else {
                SelectionStatus::SystemDefaultUnavailable
            }
        }
        DeviceSelection::CommunicationsDefault => {
            if list.communications_id.is_some() {
                SelectionStatus::CommunicationsDefaultAvailable
            } else {
                SelectionStatus::CommunicationsDefaultUnavailable
            }
        }
        DeviceSelection::Endpoint { id } => {
            if list.devices.iter().any(|d| d.id == *id) {
                SelectionStatus::EndpointAvailable
            } else {
                SelectionStatus::EndpointUnavailable
            }
        }
    }
}

/// Why a selection could not be turned into a concrete endpoint.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum ResolveError {
    /// Windows has no default render endpoint for the requested role.
    NoDefault,
    /// The endpoint ID is empty, too long or contains control characters; it is never passed
    /// to Windows.
    MalformedId,
    EndpointNotFound,
    EndpointInactive,
    /// The endpoint exists but is not a render (output) endpoint, for example a microphone.
    NotRenderEndpoint,
    Api(String),
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ResolveError::NoDefault => write!(f, "no default output device for this role"),
            ResolveError::MalformedId => write!(f, "the output device ID is malformed"),
            ResolveError::EndpointNotFound => {
                write!(f, "the selected output device was not found")
            }
            ResolveError::EndpointInactive => {
                write!(f, "the selected output device is not active")
            }
            ResolveError::NotRenderEndpoint => {
                write!(f, "the selected endpoint is not an output device")
            }
            ResolveError::Api(e) => write!(f, "audio device resolution failed: {e}"),
        }
    }
}

/// Longest endpoint ID accepted. Real IDs are about 55 characters; the limit only keeps absurd
/// input away from the native call.
const MAX_ENDPOINT_ID_CHARS: usize = 512;

/// Rejects IDs that cannot be Windows endpoint IDs before any native call is made.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn validate_endpoint_id(id: &str) -> Result<(), ResolveError> {
    if id.is_empty()
        || id.trim().is_empty()
        || id.chars().count() > MAX_ENDPOINT_ID_CHARS
        || id.chars().any(char::is_control)
    {
        return Err(ResolveError::MalformedId);
    }
    Ok(())
}

/// Data-flow direction of an endpoint as reported by `IMMEndpoint::GetDataFlow`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum Flow {
    Render,
    Capture,
    Other,
}

/// The output-only contract at the native boundary: an endpoint may be used for loopback only
/// if it is a render endpoint and active. The direction is checked first, so an input device
/// is reported as such whatever its state.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn check_endpoint(flow: Flow, active: bool) -> Result<(), ResolveError> {
    if flow != Flow::Render {
        return Err(ResolveError::NotRenderEndpoint);
    }
    if !active {
        return Err(ResolveError::EndpointInactive);
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) mod native {
    pub(crate) use super::ResolveError;
    use super::{
        DeviceSelection, Flow, OutputDeviceList, RawEndpoint, check_endpoint, map_devices,
        validate_endpoint_id,
    };
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE_ACTIVE, IMMDevice, IMMDeviceEnumerator, IMMEndpoint, MMDeviceEnumerator,
        eCapture, eCommunications, eConsole, eRender,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize, STGM_READ,
    };
    use windows::core::{Interface, PCWSTR};

    /// Balances a successful `CoInitializeEx` with `CoUninitialize`.
    pub(crate) struct ComGuard(bool);

    impl ComGuard {
        /// Initializes COM (multithreaded apartment) for the current thread.
        ///
        /// - `S_OK` / `S_FALSE`: this call took a COM reference; the guard releases it.
        /// - `RPC_E_CHANGED_MODE`: the thread already runs in another apartment mode
        ///   (for example a UI thread). COM is usable, but this call did not initialize
        ///   anything, so the guard must not uninitialize it.
        /// - Any other failure is a genuine initialization error and is returned.
        pub(crate) fn init() -> Result<Self, String> {
            // SAFETY: plain COM initialization for the current thread.
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr.is_ok() {
                Ok(ComGuard(true))
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(ComGuard(false))
            } else {
                Err(format!(
                    "COM initialization failed: {}",
                    windows::core::Error::from(hr)
                ))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: matches the successful CoInitializeEx in `init`.
                unsafe { CoUninitialize() };
            }
        }
    }

    pub(crate) fn endpoint_id(device: &IMMDevice) -> windows::core::Result<String> {
        // SAFETY: GetId returns a CoTaskMem-allocated string that we free below.
        unsafe {
            let raw = device.GetId()?;
            let id = raw.to_string();
            CoTaskMemFree(Some(raw.0.cast()));
            Ok(id?)
        }
    }

    pub(crate) fn friendly_name(device: &IMMDevice) -> windows::core::Result<String> {
        // SAFETY: read-only property store access on a valid device.
        unsafe {
            let store = device.OpenPropertyStore(STGM_READ)?;
            let value = store.GetValue(&PKEY_Device_FriendlyName)?;
            Ok(value.to_string())
        }
    }

    /// ID of the default render endpoint for a role, or None when there is none.
    fn default_id(
        enumerator: &IMMDeviceEnumerator,
        role: windows::Win32::Media::Audio::ERole,
    ) -> Option<String> {
        // SAFETY: valid enumerator; an error (for example no device) means no default.
        unsafe { enumerator.GetDefaultAudioEndpoint(eRender, role) }
            .ok()
            .and_then(|d| endpoint_id(&d).ok())
    }

    /// Resolves a selection to a concrete active **render** endpoint right now.
    /// Never falls back to a different device, and never returns an input endpoint: the
    /// direction is read from `IMMEndpoint::GetDataFlow` before the device is handed out, so
    /// no audio client can be activated on a microphone through this path.
    pub(crate) fn resolve_device(
        enumerator: &IMMDeviceEnumerator,
        selection: &DeviceSelection,
    ) -> Result<IMMDevice, ResolveError> {
        let default_for = |role| {
            // SAFETY: valid enumerator.
            unsafe { enumerator.GetDefaultAudioEndpoint(eRender, role) }.map_err(|e| {
                if e.code() == ERROR_NOT_FOUND_HRESULT {
                    ResolveError::NoDefault
                } else {
                    ResolveError::Api(e.to_string())
                }
            })
        };
        let device = match selection {
            DeviceSelection::SystemDefault => default_for(eConsole)?,
            DeviceSelection::CommunicationsDefault => default_for(eCommunications)?,
            DeviceSelection::Endpoint { id } => {
                validate_endpoint_id(id)?;
                let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
                // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call.
                unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) }
                    .map_err(|_| ResolveError::EndpointNotFound)?
            }
        };
        ensure_active_render(&device)?;
        Ok(device)
    }

    /// Reads the data-flow direction and the state of `device` and applies `check_endpoint`.
    /// Only property reads: no audio client is activated.
    pub(crate) fn ensure_active_render(device: &IMMDevice) -> Result<(), ResolveError> {
        let api = |e: windows::core::Error| ResolveError::Api(e.to_string());
        let endpoint: IMMEndpoint = device.cast().map_err(api)?;
        // SAFETY: valid endpoint interface.
        let flow = match unsafe { endpoint.GetDataFlow() }.map_err(api)? {
            f if f == eRender => Flow::Render,
            f if f == eCapture => Flow::Capture,
            _ => Flow::Other,
        };
        // SAFETY: valid device.
        let state = unsafe { device.GetState() }.map_err(api)?;
        check_endpoint(flow, state == DEVICE_STATE_ACTIVE)
    }
    /// HRESULT_FROM_WIN32(ERROR_NOT_FOUND), returned when a role has no default device.
    const ERROR_NOT_FOUND_HRESULT: windows::core::HRESULT =
        windows::core::HRESULT(0x80070490u32 as i32);

    pub fn list() -> Result<OutputDeviceList, String> {
        let _com = ComGuard::init()?;
        let run = || -> windows::core::Result<OutputDeviceList> {
            // SAFETY: COM is initialized for this thread by `_com`.
            let enumerator: IMMDeviceEnumerator =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
            let collection =
                unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
            let count = unsafe { collection.GetCount()? };
            let mut raw = Vec::with_capacity(count as usize);
            for index in 0..count {
                let device = unsafe { collection.Item(index)? };
                let id = endpoint_id(&device)?;
                // A device whose name cannot be read is still listed, with an empty name: the
                // UI shows a neutral localized label, never the raw endpoint ID.
                let name = friendly_name(&device)
                    .ok()
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_default();
                raw.push(RawEndpoint { id, name });
            }
            let console = default_id(&enumerator, eConsole);
            let communications = default_id(&enumerator, eCommunications);
            Ok(map_devices(
                raw,
                console.as_deref(),
                communications.as_deref(),
            ))
        };
        run().map_err(|e| format!("failed to enumerate audio output devices: {e}"))
    }
}

/// Enumerates active output endpoints (blocking; call from a worker thread).
#[cfg(windows)]
pub fn list_output_devices() -> Result<OutputDeviceList, String> {
    native::list()
}

#[cfg(not(windows))]
pub fn list_output_devices() -> Result<OutputDeviceList, String> {
    Err("audio output enumeration is only implemented for Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(id: &str, name: &str) -> RawEndpoint {
        RawEndpoint {
            id: id.into(),
            name: name.into(),
        }
    }

    fn sample() -> OutputDeviceList {
        map_devices(
            vec![raw("a", "Speakers"), raw("b", "Headset")],
            Some("a"),
            Some("b"),
        )
    }

    #[test]
    fn maps_endpoints_and_marks_the_console_default() {
        let list = sample();
        assert_eq!(list.devices.len(), 2);
        assert!(list.devices[0].is_default);
        assert!(!list.devices[1].is_default);
        assert_eq!(list.default_id.as_deref(), Some("a"));
    }

    #[test]
    fn communications_default_is_kept_separate_from_console_default() {
        let list = sample();
        assert_eq!(list.default_id.as_deref(), Some("a"));
        assert_eq!(list.communications_id.as_deref(), Some("b"));
    }

    #[test]
    fn missing_default_yields_no_default() {
        let list = map_devices(vec![raw("a", "Speakers")], None, None);
        assert_eq!(list.default_id, None);
        assert!(list.devices.iter().all(|d| !d.is_default));
    }

    #[test]
    fn default_that_is_not_active_is_ignored() {
        let list = map_devices(vec![raw("a", "Speakers")], Some("gone"), Some("gone"));
        assert_eq!(list.default_id, None);
        assert_eq!(list.communications_id, None);
        assert!(list.devices.iter().all(|d| !d.is_default));
    }

    #[test]
    fn empty_list_maps_to_empty() {
        let list = map_devices(vec![], None, None);
        assert_eq!(list, OutputDeviceList::default());
    }

    #[test]
    fn system_default_is_available_only_with_a_default() {
        assert_eq!(
            check_selection(&sample(), &DeviceSelection::SystemDefault),
            SelectionStatus::SystemDefaultAvailable
        );
        let none = map_devices(vec![], None, None);
        assert_eq!(
            check_selection(&none, &DeviceSelection::SystemDefault),
            SelectionStatus::SystemDefaultUnavailable
        );
    }

    #[test]
    fn explicit_endpoint_is_validated_against_the_active_list() {
        let ok = DeviceSelection::Endpoint { id: "b".into() };
        let missing = DeviceSelection::Endpoint { id: "zzz".into() };
        let empty = DeviceSelection::Endpoint { id: String::new() };
        assert_eq!(
            check_selection(&sample(), &ok),
            SelectionStatus::EndpointAvailable
        );
        assert_eq!(
            check_selection(&sample(), &missing),
            SelectionStatus::EndpointUnavailable
        );
        assert_eq!(
            check_selection(&sample(), &empty),
            SelectionStatus::EndpointUnavailable
        );
    }

    #[test]
    fn explicit_endpoint_in_an_empty_list_is_unavailable() {
        let none = map_devices(vec![], None, None);
        let sel = DeviceSelection::Endpoint { id: "a".into() };
        assert_eq!(
            check_selection(&none, &sel),
            SelectionStatus::EndpointUnavailable
        );
    }

    #[test]
    fn selection_deserializes_from_the_frontend_contract() {
        let a: DeviceSelection = serde_json::from_str(r#"{"kind":"systemDefault"}"#).unwrap();
        let b: DeviceSelection = serde_json::from_str(r#"{"kind":"endpoint","id":"x"}"#).unwrap();
        assert_eq!(a, DeviceSelection::SystemDefault);
        assert_eq!(b, DeviceSelection::Endpoint { id: "x".into() });
        assert!(serde_json::from_str::<DeviceSelection>(r#"{"kind":"other"}"#).is_err());
    }

    #[test]
    fn communications_default_is_checked_independently_of_the_console_default() {
        // Console and communications defaults are different endpoints.
        assert_eq!(
            check_selection(&sample(), &DeviceSelection::CommunicationsDefault),
            SelectionStatus::CommunicationsDefaultAvailable
        );
        // Same endpoint for both roles.
        let same = map_devices(vec![raw("a", "Speakers")], Some("a"), Some("a"));
        assert_eq!(
            check_selection(&same, &DeviceSelection::CommunicationsDefault),
            SelectionStatus::CommunicationsDefaultAvailable
        );
        assert_eq!(same.default_id, same.communications_id);
        // A console default but no communications default must not be substituted.
        let no_comms = map_devices(vec![raw("a", "Speakers")], Some("a"), None);
        assert_eq!(
            check_selection(&no_comms, &DeviceSelection::CommunicationsDefault),
            SelectionStatus::CommunicationsDefaultUnavailable
        );
        assert_eq!(
            check_selection(&no_comms, &DeviceSelection::SystemDefault),
            SelectionStatus::SystemDefaultAvailable
        );
    }

    #[test]
    fn communications_selection_round_trips_through_the_contract() {
        let sel: DeviceSelection =
            serde_json::from_str(r#"{"kind":"communicationsDefault"}"#).unwrap();
        assert_eq!(sel, DeviceSelection::CommunicationsDefault);
        let status =
            serde_json::to_string(&SelectionStatus::CommunicationsDefaultUnavailable).unwrap();
        assert_eq!(status, r#""communicationsDefaultUnavailable""#);
    }

    #[test]
    fn list_serializes_with_camel_case_keys() {
        let json = serde_json::to_value(sample()).unwrap();
        assert_eq!(json["defaultId"], "a");
        assert_eq!(json["communicationsId"], "b");
        assert_eq!(json["devices"][0]["isDefault"], true);
    }

    /// Real Windows call. Needs no audio hardware to run, but the result depends on
    /// the machine, so it is ignored by default: `cargo test -- --ignored`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn real_enumeration_returns_a_consistent_list() {
        let list = list_output_devices().expect("enumeration should not fail");
        if let Some(id) = &list.default_id {
            assert!(list.devices.iter().any(|d| &d.id == id && d.is_default));
        }
        assert!(list.devices.iter().filter(|d| d.is_default).count() <= 1);
    }

    // ---- output-only contract at the native boundary ----

    #[test]
    fn malformed_endpoint_ids_are_rejected_before_any_native_call() {
        for bad in [
            "",
            "   ",
            "\t",
            "{0.0.0.00000000}\0.{x}",
            "line\nbreak",
            &"x".repeat(MAX_ENDPOINT_ID_CHARS + 1),
        ] {
            assert_eq!(
                validate_endpoint_id(bad),
                Err(ResolveError::MalformedId),
                "{bad:?}"
            );
        }
        // A real-looking endpoint ID and a maximum-length one are accepted.
        assert_eq!(
            validate_endpoint_id("{0.0.0.00000000}.{8e9f0f4b-2a5d-4d0e-9b1e-5d9f1f6a7c11}"),
            Ok(())
        );
        assert_eq!(
            validate_endpoint_id(&"x".repeat(MAX_ENDPOINT_ID_CHARS)),
            Ok(())
        );
    }

    #[test]
    fn only_an_active_render_endpoint_passes_the_output_only_check() {
        assert_eq!(check_endpoint(Flow::Render, true), Ok(()));
        assert_eq!(
            check_endpoint(Flow::Render, false),
            Err(ResolveError::EndpointInactive)
        );
        // An input endpoint is rejected as such, active or not: never reported as merely
        // inactive, and never usable.
        for active in [true, false] {
            assert_eq!(
                check_endpoint(Flow::Capture, active),
                Err(ResolveError::NotRenderEndpoint)
            );
            assert_eq!(
                check_endpoint(Flow::Other, active),
                Err(ResolveError::NotRenderEndpoint)
            );
        }
    }

    #[test]
    fn resolve_errors_have_distinct_developer_messages() {
        let msgs: Vec<String> = [
            ResolveError::NoDefault,
            ResolveError::MalformedId,
            ResolveError::EndpointNotFound,
            ResolveError::EndpointInactive,
            ResolveError::NotRenderEndpoint,
        ]
        .iter()
        .map(ToString::to_string)
        .collect();
        let mut unique = msgs.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), msgs.len());
        assert!(
            !msgs.iter().any(|m| m.contains('{')),
            "no device IDs in messages"
        );
    }

    /// Real Windows: an input (microphone) endpoint is rejected by the resolver. The test only
    /// *enumerates* capture endpoint IDs (a property read) and resolves one; the resolver stops
    /// at the data-flow check, so no audio client is activated and no microphone sample is read.
    /// Ignored by default because it depends on the machine: `cargo test -- --ignored`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn real_input_endpoint_is_rejected_without_activating_anything() {
        use windows::Win32::Media::Audio::{
            DEVICE_STATE_ACTIVE, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture,
        };
        use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
        let _com = native::ComGuard::init().expect("COM");
        // SAFETY: COM is initialized; only enumeration and ID reads are performed.
        let (enumerator, id) = unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).expect("enumerator");
            let collection = enumerator
                .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
                .expect("capture endpoints");
            if collection.GetCount().expect("count") == 0 {
                eprintln!("no active input endpoint on this machine: nothing to reject");
                return;
            }
            let device = collection.Item(0).expect("item");
            let raw = device.GetId().expect("id");
            let id = raw.to_string().expect("utf16");
            CoTaskMemFree(Some(raw.0.cast()));
            (enumerator, id)
        };
        let err = native::resolve_device(&enumerator, &DeviceSelection::Endpoint { id })
            .expect_err("an input endpoint must never resolve");
        assert_eq!(err, ResolveError::NotRenderEndpoint);
        // A malformed ID never reaches Windows either.
        let err =
            native::resolve_device(&enumerator, &DeviceSelection::Endpoint { id: "\0".into() })
                .expect_err("malformed");
        assert_eq!(err, ResolveError::MalformedId);
    }
}
