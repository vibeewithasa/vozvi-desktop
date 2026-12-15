use serde::Serialize;

mod audio_devices;
mod chatgpt;
#[cfg(test)]
mod context_audit;
mod conversation;
mod device_events;
mod documents;
mod floating;
mod intent;
mod local;
mod local_provider;
mod local_settings;
mod local_speech;
mod loopback;
mod material;
mod models;
mod normalize;
mod pipeline;
mod prompt_builder;
mod session;
mod turns;
mod vad;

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
    local: tauri::State<'_, std::sync::Arc<local::Local>>,
    app: tauri::AppHandle,
    selection: audio_devices::DeviceSelection,
    assist: Option<bool>,
) -> Result<session::SessionStatus, loopback::CaptureError> {
    use loopback::{CaptureError, ErrorCode};
    let capture = Capture::clone(&capture);
    let local = local.inner().clone();
    let intent = local.new_intent();
    blocking(move || {
        local.check_start_intent(intent)?;
        let model = if assist.unwrap_or(false) {
            let loaded = local
                .read(&app)
                .and_then(|stored| local.speech_model(&app, &stored.settings));
            local.check_start_intent(intent)?;
            Some(loaded.map_err(|error| CaptureError::new(ErrorCode::SpeechModel, error))?)
        } else {
            None
        };
        local.start_capture(&capture, selection, model, intent)
    })
    .await?
}

/// Pauses the session: releases the native capture and discards queued audio.
#[tauri::command]
async fn pause_capture(
    capture: tauri::State<'_, Capture>,
    local: tauri::State<'_, std::sync::Arc<local::Local>>,
) -> Result<session::SessionStatus, loopback::CaptureError> {
    let capture = Capture::clone(&capture);
    local.cancel();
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
    local: tauri::State<'_, std::sync::Arc<local::Local>>,
) -> Result<session::SessionStatus, loopback::CaptureError> {
    let capture = Capture::clone(&capture);
    let local = local.inner().clone();
    local.new_intent();
    local.cancel();
    blocking(move || {
        let (status, session) = capture.stop_with_session();
        local.end(session);
        status
    })
    .await
}

/// Session state, bounded counters and a coarse level; never audio.
#[tauri::command]
fn capture_status(capture: tauri::State<'_, Capture>) -> session::SessionStatus {
    capture.status()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let local = std::sync::Arc::new(local::Local::default());
    let capture: Capture = session::system_controller(local.speech.factory());
    let for_monitor = Capture::clone(&capture);
    let app = tauri::Builder::default()
        .manage(capture)
        .manage(local)
        .on_window_event(|window, event| {
            use tauri::Manager;
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                window.app_handle().exit(0);
            }
            if window.label() == "assistant"
                && matches!(
                    event,
                    tauri::WindowEvent::Moved(_)
                        | tauri::WindowEvent::Resized(_)
                        | tauri::WindowEvent::Destroyed
                )
            {
                let local = window.app_handle().state::<std::sync::Arc<local::Local>>();
                local.remember_floating(window.app_handle(), window);
            }
        })
        .setup(move |app| {
            use tauri::Emitter;
            // Output-device change notifications. The monitor thread (not the Core Audio
            // callback) tells the session controller and the frontend that something changed;
            // it never starts or stops audio by itself.
            let handle = app.handle().clone();
            // Weak: the controller owns the monitor, so a strong reference here would be a cycle.
            let controller = Capture::downgrade(&for_monitor);
            let monitor = device_events::DeviceMonitor::start(std::sync::Arc::new(move || {
                if let Some(controller) = controller.upgrade() {
                    controller.notify_device_change();
                }
                let _ = handle.emit("devices-changed", ());
            }));
            for_monitor.attach_monitor(monitor);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_info,
            list_output_devices,
            validate_device_selection,
            start_capture,
            pause_capture,
            resume_capture,
            stop_capture,
            capture_status,
            local::local_settings,
            local::save_local_settings,
            local::speech_engine,
            local::chatgpt_account,
            local::chatgpt_check,
            local::assistant_snapshot,
            local::generate_answer,
            local::preview_prompt,
            local::revise_answer,
            local::clear_conversation,
            local::discard_conversation,
            local::cancel_answer,
            local::open_assistant,
            local::floating_material,
            local::floating_pin,
            local::floating_monitors,
            local::floating_move,
            local::documents_list,
            local::storage_health,
            local::storage_recover,
            local::document_text,
            local::document_add,
            local::document_update,
            local::document_delete,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");
    let _profile_lock = match local::lock_profile(app.handle()) {
        Ok(lock) => lock,
        Err(error) => {
            eprintln!("vozvi: cannot open the local profile ({:?})", error.kind());
            #[cfg(windows)]
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
                use windows::core::w;
                let _ = MessageBoxW(
                    None,
                    w!(
                        "Close any other Vozvi window and try again. If the problem persists, check access to the local profile.\n\nCierra cualquier otra ventana de Vozvi y vuelve a intentarlo. Si el problema continúa, comprueba el acceso al perfil local."
                    ),
                    w!("Vozvi"),
                    MB_OK | MB_ICONERROR,
                );
            }
            std::process::exit(1);
        }
    };
    app.run(|app, event| {
            // Never leave a capture worker behind when the app closes. Recovery is disabled
            // as soon as exit is requested; the bounded cleanup runs at exit.
            use tauri::Manager;
            match event {
                tauri::RunEvent::ExitRequested { .. } => {
                    app.state::<std::sync::Arc<local::Local>>().cancel();
                    app.state::<Capture>().begin_shutdown();
                }
                tauri::RunEvent::Exit => {
                    let report = app.state::<Capture>().shutdown();
                    if !report.is_confirmed() {
                        eprintln!(
                            "vozvi: shutdown not fully confirmed (audio cleanup {:?}, monitor {:?}, supervisor {:?})",
                            report.session.cleanup, report.monitor, report.supervisor
                        );
                    }
                }
                _ => {}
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
