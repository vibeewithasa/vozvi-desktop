//! Where speech models are found: one search order for the speech model, the voice model and the
//! Settings list, so the CPU build, the Vulkan build, the tests and the scripts all see the same
//! files. Nothing here downloads or writes anything.
//!
//! Search order (first folder that has the file wins):
//! 1. the folder of the model chosen in Settings (an explicitly chosen file is never searched for);
//! 2. the folder in `VOZVI_MODELS_DIR`, when it is an absolute path;
//! 3. `models` beside the program (portable install, and the layout of `dist-local`);
//! 4. the user folder `%LOCALAPPDATA%\com.vozvi.desktop\models`;
//! 5. the folder of the program itself (the layout used before the shared folder existed).

use std::path::{Path, PathBuf};

pub const ENV_DIR: &str = "VOZVI_MODELS_DIR";
const USER_FOLDER: &str = "com.vozvi.desktop";
/// Anything smaller is not a Whisper model (the voice model is under 1 MiB and listed apart).
const MIN_SPEECH_MODEL_BYTES: u64 = 10_000_000;

fn folders(
    chosen: Option<&Path>,
    env: Option<PathBuf>,
    program: Option<&Path>,
    local_data: Option<PathBuf>,
) -> Vec<PathBuf> {
    let program = program.and_then(Path::parent);
    let mut folders: Vec<PathBuf> = Vec::new();
    let candidates = [
        chosen.map(Path::to_path_buf),
        env.filter(|path| path.is_absolute()),
        program.map(|dir| dir.join("models")),
        local_data.map(|dir| dir.join(USER_FOLDER).join("models")),
        program.map(Path::to_path_buf),
    ];
    for folder in candidates.into_iter().flatten() {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// `chosen` is the model file picked in Settings, if any; its folder is searched first.
pub fn search_folders(chosen: Option<&Path>) -> Vec<PathBuf> {
    folders(
        chosen.and_then(Path::parent),
        std::env::var_os(ENV_DIR).map(PathBuf::from),
        std::env::current_exe().ok().as_deref(),
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
    )
}

pub fn find(name: &str, chosen: Option<&Path>) -> Option<PathBuf> {
    search_folders(chosen)
        .into_iter()
        .map(|folder| folder.join(name))
        .find(|path| path.is_file())
}

/// Whisper model files in the search folders, each name once (the earlier folder wins).
pub fn installed(chosen: Option<&Path>) -> Vec<(PathBuf, u64)> {
    let mut models: Vec<(PathBuf, u64)> = Vec::new();
    for folder in search_folders(chosen) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let bytes = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            if name.starts_with("ggml-")
                && name.ends_with(".bin")
                && !name.contains("silero")
                && bytes > MIN_SPEECH_MODEL_BYTES
                && !models
                    .iter()
                    .any(|(known, _)| known.file_name() == Some(entry.file_name().as_os_str()))
            {
                models.push((entry.path(), bytes));
            }
        }
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_order_is_chosen_env_portable_user_then_program_folder() {
        let program = PathBuf::from(r"C:\app\vozvi-desktop.exe");
        let found = folders(
            Some(Path::new(r"C:\mine")),
            Some(PathBuf::from(r"C:\shared")),
            Some(&program),
            Some(PathBuf::from(r"C:\Users\u\AppData\Local")),
        );
        let expected: Vec<PathBuf> = [
            r"C:\mine",
            r"C:\shared",
            r"C:\app\models",
            r"C:\Users\u\AppData\Local\com.vozvi.desktop\models",
            r"C:\app",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(found, expected);
    }

    #[test]
    fn a_relative_env_folder_is_ignored_and_repeats_are_dropped() {
        let program = PathBuf::from(r"C:\app\vozvi-desktop.exe");
        let found = folders(None, Some(PathBuf::from(r"models")), Some(&program), None);
        assert_eq!(
            found,
            vec![PathBuf::from(r"C:\app\models"), PathBuf::from(r"C:\app")]
        );
        let repeated = folders(
            Some(Path::new(r"C:\app\models")),
            None,
            Some(&program),
            None,
        );
        assert_eq!(repeated.len(), 2);
    }

    #[test]
    fn a_missing_model_is_not_found() {
        assert!(find("ggml-does-not-exist.bin", None).is_none());
    }
}
