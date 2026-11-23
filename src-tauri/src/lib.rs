use serde::Serialize;

mod audio_devices;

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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            app_info,
            list_output_devices,
            validate_device_selection
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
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
