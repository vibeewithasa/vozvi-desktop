use serde::Serialize;

mod audio_devices;
mod loopback;
mod pipeline;
mod session;

#[derive(Serialize, Debug, PartialEq)]
pub struct AppInfo {
    name: &'static str,
    version: &'static str,
}

fn info() -> AppInfo {
    AppInfo {
        name: "Vozvi",
        version: env!("CARGO_PKG_VERSION"),
    }
}

#[tauri::command]
fn app_info() -> AppInfo {
    info()
}

/// Lists active playback endpoints. Runs on a worker thread so a slow driver
/// cannot block the UI.
#[tauri::command]
async fn list_output_devices() -> Result<audio_devices::OutputDeviceList, String> {
    tauri::async_runtime::spawn_blocking(audio_devices::list_output_devices)
        .await
        .map_err(|e| format!("device enumeration task failed: {e}"))?
}

/// Validates a selection against a fresh enumeration. It stores nothing.
#[tauri::command]
async fn validate_device_selection(
    selection: audio_devices::DeviceSelection,
) -> Result<audio_devices::SelectionStatus, String> {
    let list = list_output_devices().await?;
    Ok(audio_devices::check_selection(&list, &selection))
}

type Capture = std::sync::Arc<session::SessionController>;

/// Runs a blocking lifecycle operation off the UI thread.
async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<T, loopback::CaptureError> {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .map_err(|e| {
            loopback::CaptureError::new(
                loopback::ErrorCode::StartFailed,
                format!("capture task failed: {e}"),
            )
        })
}

/// Starts a new capture session (first segment). Only an explicit user action calls this.
/// Never falls back to another device; fails unless the session state is idle.
#[tauri::command]
async fn start_capture(
    capture: tauri::State<'_, Capture>,
    selection: audio_devices::DeviceSelection,
) -> Result<session::SessionStatus, loopback::CaptureError> {
    let capture = Capture::clone(&capture);
    blocking(move || capture.start(selection)).await?
}

/// Pauses the session: releases the native capture and discards queued audio.
#[tauri::command]
async fn pause_capture(
    capture: tauri::State<'_, Capture>,
) -> Result<session::SessionStatus, loopback::CaptureError> {
    let capture = Capture::clone(&capture);
    blocking(move || capture.pause()).await?
}

/// Resumes a paused session on the originally selected output (a new capture segment).
#[tauri::command]
async fn resume_capture(
    capture: tauri::State<'_, Capture>,
) -> Result<session::SessionStatus, loopback::CaptureError> {
    let capture = Capture::clone(&capture);
    blocking(move || capture.resume()).await?
}

/// Ends the session and releases native resources. Safe to call at any time.
#[tauri::command]
async fn stop_capture(
    capture: tauri::State<'_, Capture>,
) -> Result<session::SessionStatus, loopback::CaptureError> {
    let capture = Capture::clone(&capture);
    blocking(move || capture.stop()).await
}

/// Session state, bounded counters and a coarse level; never audio.
#[tauri::command]
fn capture_status(capture: tauri::State<'_, Capture>) -> session::SessionStatus {
    capture.status()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let capture: Capture = std::sync::Arc::new(session::system_controller());
    tauri::Builder::default()
        .manage(capture)
        .invoke_handler(tauri::generate_handler![
            app_info,
            list_output_devices,
            validate_device_selection,
            start_capture,
            pause_capture,
            resume_capture,
            stop_capture,
            capture_status
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // Never leave a capture worker behind when the app closes.
            if let tauri::RunEvent::Exit = event {
                use tauri::Manager;
                app.state::<Capture>().stop();
            }
        });
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_info_reports_name_and_version() {
        let i = info();
        assert_eq!(i.name, "Vozvi");
        assert_eq!(i.version, env!("CARGO_PKG_VERSION"));
    }
}
