use serde::Serialize;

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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![app_info])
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
