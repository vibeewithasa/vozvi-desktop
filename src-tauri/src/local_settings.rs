use crate::turns::Endpointing;
use crate::vad::Sensitivity;
use reqwest::Url;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Es,
}

/// Where Whisper runs. `Auto` uses the graphics card when this build supports one and it works.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Accelerator {
    #[default]
    Auto,
    Cpu,
}

pub const MAX_FIELD: usize = 64 * 1024;
pub const MAX_INSTRUCTIONS: usize = 4 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AnswerLanguage {
    #[default]
    Auto,
    En,
    Es,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AnswerStyle {
    #[default]
    Natural,
    Concise,
    KeyPoints,
    Technical,
    Star,
    Custom,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AnswerLength {
    Short,
    #[default]
    Medium,
    Long,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub about: String,
    pub experience: String,
    pub technologies: String,
    pub projects: String,
    pub education: String,
    pub certifications: String,
    pub skills: String,
    pub achievements: String,
    pub resume: String,
    pub additional: String,
    #[serde(skip_serializing)]
    vacancy: String,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Job {
    pub title: String,
    pub company: String,
    pub description: String,
    pub requirements: String,
    pub responsibilities: String,
    pub technologies: String,
    pub company_info: String,
    pub notes: String,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CustomInstructions {
    pub enabled: bool,
    pub text: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub provider: Provider,
    pub speech_language: Language,
    pub model_path: String,
    pub glossary: String,
    pub context_vocabulary: bool,
    pub endpointing: Endpointing,
    /// Use the voice model (when installed) to tell speech from noise.
    pub voice_model: bool,
    pub accelerator: Accelerator,
    pub sensitivity: Sensitivity,
    /// How readily an ambiguous intervention counts as a request.
    pub intent_mode: crate::intent::Mode,
    pub auto_send: bool,
    pub endpoint: String,
    pub model: String,
    pub answer_language: AnswerLanguage,
    pub answer_style: AnswerStyle,
    pub answer_length: AnswerLength,
    #[serde(skip_serializing)]
    detailed: Option<bool>,
    pub share_profile: bool,
    pub profile: Profile,
    pub share_job: bool,
    pub job: Job,
    pub custom: CustomInstructions,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Api,
    Chatgpt,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: Provider::Api,
            speech_language: Language::En,
            model_path: String::new(),
            glossary: String::new(),
            context_vocabulary: true,
            endpointing: Endpointing::default(),
            voice_model: true,
            accelerator: Accelerator::default(),
            sensitivity: Sensitivity::default(),
            intent_mode: crate::intent::Mode::default(),
            auto_send: false,
            endpoint: "https://api.openai.com/v1/chat/completions".into(),
            model: String::new(),
            answer_language: AnswerLanguage::default(),
            answer_style: AnswerStyle::default(),
            answer_length: AnswerLength::default(),
            detailed: None,
            share_profile: false,
            profile: Profile::default(),
            share_job: false,
            job: Job::default(),
            custom: CustomInstructions::default(),
        }
    }
}

impl Settings {
    fn migrate(&mut self) {
        if let Some(detailed) = self.detailed.take() {
            self.answer_length = if detailed {
                AnswerLength::Long
            } else {
                AnswerLength::Short
            };
            if detailed {
                self.answer_style = AnswerStyle::Technical;
            }
        }
        let vacancy = std::mem::take(&mut self.profile.vacancy);
        if !vacancy.is_empty() {
            if self.job.description.is_empty() {
                self.job.description = vacancy;
            } else if self.job.description != vacancy {
                self.job.description.push_str("\n\n");
                self.job.description.push_str(&vacancy);
            }
        }
    }

    fn valid(&self) -> bool {
        self.glossary.len() <= MAX_INSTRUCTIONS
            && self
                .profile
                .fields()
                .iter()
                .chain(self.job.fields().iter())
                .all(|(_, field)| field.len() <= MAX_FIELD)
    }
}

impl Profile {
    pub fn fields(&self) -> [(&'static str, &str); 10] {
        [
            ("about", &self.about),
            ("experience", &self.experience),
            ("technologies", &self.technologies),
            ("projects", &self.projects),
            ("education", &self.education),
            ("certifications", &self.certifications),
            ("skills", &self.skills),
            ("achievements", &self.achievements),
            ("resume", &self.resume),
            ("additional", &self.additional),
        ]
    }
}

impl Job {
    pub fn fields(&self) -> [(&'static str, &str); 8] {
        [
            ("title", &self.title),
            ("company", &self.company),
            ("description", &self.description),
            ("requirements", &self.requirements),
            ("responsibilities", &self.responsibilities),
            ("technologies", &self.technologies),
            ("companyInfo", &self.company_info),
            ("notes", &self.notes),
        ]
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct Stored {
    pub settings: Settings,
    pub credential: String,
}

pub fn endpoint(value: &str) -> Result<Url, &'static str> {
    let url = Url::parse(value).map_err(|_| "endpoint")?;
    let loopback = match url.host() {
        Some(_) => url.host_str().is_some_and(|host| {
            host.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|address| address.is_loopback())
        }),
        None => false,
    };
    if !(url.scheme() == "https" || (url.scheme() == "http" && loopback))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host().is_none()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("endpoint");
    }
    Ok(url)
}

pub fn load(file: &Path) -> Result<Stored, &'static str> {
    let mut stored: Stored = read_encrypted(file)?;
    stored.settings.migrate();
    Ok(stored)
}

pub fn read_encrypted<T: Default + DeserializeOwned>(file: &Path) -> Result<T, &'static str> {
    let bytes = match fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(T::default()),
        Err(_) => return Err("settings"),
    };
    decode_encrypted(&bytes)
}

fn decode_encrypted<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, &'static str> {
    let mut plain = protect(bytes, false)?;
    let value = serde_json::from_slice(&plain).map_err(|_| "settings");
    clear_bytes(&mut plain);
    value
}

pub fn save(
    file: &Path,
    mut settings: Settings,
    mut credential: Option<String>,
    forget: bool,
) -> Result<Stored, &'static str> {
    settings.migrate();
    if settings.custom.text.len() > MAX_INSTRUCTIONS || !settings.valid() {
        return Err("contextLimit");
    }
    settings.endpoint = settings.endpoint.trim().to_owned();
    settings.model = settings.model.trim().to_owned();
    if !settings.endpoint.is_empty() {
        endpoint(&settings.endpoint)?;
    }
    if settings.model.len() > 256
        || settings.model_path.len() > 4096
        || settings.endpoint.len() > 2048
        || credential.as_ref().is_some_and(|value| {
            value.len() > 4096 || value.bytes().any(|byte| !(0x21..=0x7e).contains(&byte))
        })
    {
        return Err("settings");
    }
    let old = load(file)?;
    let old_credential = old.credential.clone();
    if forget || settings.endpoint.is_empty() {
        credential = Some(String::new());
    }
    let stored = Stored {
        credential: credential.unwrap_or_else(|| {
            if old.settings.endpoint == settings.endpoint {
                old.credential
            } else {
                String::new()
            }
        }),
        settings,
    };
    if !forget && stored.credential == old_credential {
        write_encrypted(file, &stored)?;
    } else {
        write_without_backup(file, &stored)?;
    }
    Ok(stored)
}

pub fn write_encrypted<T: Serialize + DeserializeOwned>(
    file: &Path,
    value: &T,
) -> Result<(), &'static str> {
    write_store(file, value, || {
        let previous = match fs::read(file) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        // An unreadable store must never replace the last valid restore point.
        if decode_encrypted::<T>(&previous).is_ok() {
            replace_bytes(&backup_of(file), &previous, || Ok(()))?;
        }
        Ok(())
    })
}

/// Replaces a store without retaining secret or document data that the user removed.
pub fn write_without_backup(file: &Path, value: &impl Serialize) -> Result<(), &'static str> {
    write_store(file, value, || discard_backup(file))
}

pub fn discard_backup(file: &Path) -> std::io::Result<()> {
    match fs::remove_file(backup_of(file)) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn write_store(
    file: &Path,
    value: &impl Serialize,
    prepare: impl FnOnce() -> std::io::Result<()>,
) -> Result<(), &'static str> {
    let mut json = serde_json::to_vec(value).map_err(|_| "settings")?;
    let protected = protect(&json, true);
    clear_bytes(&mut json);
    replace_bytes(file, &protected?, prepare).map_err(|_| "settings")
}

fn replace_bytes(
    file: &Path,
    bytes: &[u8],
    prepare: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    let parent = file.parent().ok_or(ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let temp = file.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut output = fs::File::create_new(&temp)?;
    let staged = output.write_all(bytes).and_then(|()| output.sync_all());
    drop(output);
    let result = staged
        .and_then(|()| prepare())
        .and_then(|()| fs::rename(&temp, file));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

/// The last readable version of a store, written just before it was replaced.
pub fn backup_of(file: &Path) -> PathBuf {
    file.with_extension("bak")
}

/// True when the file exists but cannot be decrypted or understood. A missing file is a fresh
/// install, not damage. Nothing is returned from the contents.
pub fn damaged<T: Default + DeserializeOwned>(file: &Path) -> bool {
    read_encrypted::<T>(file).is_err()
}

pub fn has_backup<T: Default + DeserializeOwned>(file: &Path) -> bool {
    read_backup::<T>(file).is_ok()
}

fn read_backup<T: DeserializeOwned>(file: &Path) -> Result<Vec<u8>, &'static str> {
    let bytes = fs::read(backup_of(file)).map_err(|_| "settings")?;
    decode_encrypted::<T>(&bytes)?;
    Ok(bytes)
}

fn damaged_path(file: &Path) -> std::io::Result<PathBuf> {
    for n in 0..100 {
        let extension = if n == 0 {
            "damaged".into()
        } else {
            format!("damaged{n}")
        };
        let path = file.with_extension(extension);
        if !path.try_exists()? {
            return Ok(path);
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// Starts this store (and only this one) from scratch; the unreadable one is kept beside it.
pub fn reset(file: &Path) -> Result<(), &'static str> {
    let target = damaged_path(file).map_err(|_| "settings")?;
    fs::rename(file, target).map_err(|_| "settings")
}

/// Brings back the last readable copy without first removing the damaged primary.
pub fn restore<T: Default + DeserializeOwned>(file: &Path) -> Result<(), &'static str> {
    let backup = read_backup::<T>(file)?;
    replace_bytes(file, &backup, || {
        let original = fs::read(file)?;
        replace_bytes(&damaged_path(file)?, &original, || Ok(()))
    })
    .map_err(|_| "settings")
}

fn clear_bytes(bytes: &mut [u8]) {
    for byte in bytes {
        // Prevent the compiler from eliding disposal of the temporary plaintext.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
}

#[cfg(windows)]
fn protect(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>, &'static str> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).map_err(|_| "settings")?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // DPAPI reads the input and allocates the output with the Windows local allocator.
    unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                windows::core::PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
        .map_err(|_| "settings")?;
        if output.pbData.is_null() {
            return Err("settings");
        }
        let slice = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = slice.to_vec();
        if !encrypt {
            for byte in slice {
                std::ptr::write_volatile(byte, 0);
            }
        }
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(result)
    }
}

#[cfg(not(windows))]
fn protect(_bytes: &[u8], _encrypt: bool) -> Result<Vec<u8>, &'static str> {
    Err("settings")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_transport_rejects_credentials_and_remote_plaintext() {
        for invalid in [
            "http://example.com/v1",
            "http://localhost.example.com/v1",
            "https://key@example.com/v1",
            "https://example.com/v1?api_key=value",
            "ftp://127.0.0.1/",
        ] {
            assert_eq!(endpoint(invalid), Err("endpoint"));
        }
        assert!(endpoint("https://example.com/v1/chat/completions").is_ok());
        assert!(endpoint("http://127.0.0.1:8080/v1/chat/completions").is_ok());
        assert!(endpoint("http://[::1]:8080/v1/chat/completions").is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn migrates_an_encrypted_legacy_profile_and_preserves_it_after_resaving() {
        let dir =
            std::env::temp_dir().join(format!("vozvi-legacy-settings-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.bin");
        let old = serde_json::json!({
            "settings": {
                "speechLanguage": "es", "answerLanguage": "en",
                "detailed": true, "shareProfile": true,
                "profile": {
                    "experience": "Experiencia con Rust", "technologies": "Tauri",
                    "projects": "Proyecto local", "resume": "CV completo 🧑‍💻", "vacancy": "Oferta anterior"
                }
            },
            "credential": "test-placeholder"
        });
        fs::write(
            &file,
            protect(&serde_json::to_vec(&old).unwrap(), true).unwrap(),
        )
        .unwrap();
        let migrated = load(&file).unwrap();
        assert!(matches!(
            migrated.settings.answer_language,
            AnswerLanguage::En
        ));
        assert!(matches!(
            migrated.settings.answer_style,
            AnswerStyle::Technical
        ));
        assert!(matches!(
            migrated.settings.answer_length,
            AnswerLength::Long
        ));
        assert!(migrated.settings.share_profile);
        assert!(!migrated.settings.share_job);
        assert_eq!(migrated.settings.profile.resume, "CV completo 🧑‍💻");
        assert_eq!(migrated.settings.job.description, "Oferta anterior");
        let mut next = migrated.settings;
        next.job = Job::default();
        next.custom.text = "Mantén el tono natural.".into();
        save(&file, next, None, false).unwrap();
        let reopened = load(&file).unwrap();
        assert_eq!(reopened.settings.profile.experience, "Experiencia con Rust");
        assert_eq!(reopened.settings.profile.resume, "CV completo 🧑‍💻");
        assert!(reopened.settings.job.description.is_empty());
        assert_eq!(reopened.settings.custom.text, "Mantén el tono natural.");
        assert_eq!(reopened.credential, "test-placeholder");
        fs::remove_file(file).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn settings_round_trip_and_remove_key_after_endpoint_change() {
        let dir = std::env::temp_dir().join(format!("vozvi-dpapi-{}", std::process::id()));
        let file = dir.join("settings.bin");
        let settings = Settings::default();
        assert!(
            save(
                &file,
                settings.clone(),
                Some("synthetic-test-key".into()),
                false
            )
            .unwrap()
            .credential
                == "synthetic-test-key"
        );
        assert!(
            !fs::read(&file)
                .unwrap()
                .windows(18)
                .any(|bytes| bytes == b"synthetic-test-key")
        );
        assert_eq!(load(&file).unwrap().credential, "synthetic-test-key");
        let changed = Settings {
            endpoint: "http://127.0.0.1:8091/v1/chat/completions".into(),
            ..settings
        };
        assert!(
            save(&file, changed, None, false)
                .unwrap()
                .credential
                .is_empty()
        );
        assert!(load(&file).unwrap().credential.is_empty());
        fs::remove_file(file).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vozvi-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(windows)]
    fn with_model(file: &Path, model: &str) {
        let settings = Settings {
            model: model.into(),
            ..Settings::default()
        };
        save(file, settings, None, false).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_missing_store_is_a_fresh_install_not_damage() {
        let dir = scratch("fresh");
        assert!(!damaged::<Stored>(&dir.join("settings.bin")));
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_damaged_store_is_found_blocks_saving_and_is_restored_from_the_last_good_copy() {
        let dir = scratch("restore");
        let file = dir.join("settings.bin");
        with_model(&file, "first");
        with_model(&file, "second");
        let garbage = b"not a DPAPI blob \x00\x01 synthetic".to_vec();
        fs::write(&file, &garbage).unwrap();

        assert!(damaged::<Stored>(&file));
        // This is the defect: every save used to fail from here on, silently, forever.
        assert!(save(&file, Settings::default(), None, false).is_err());
        assert!(has_backup::<Stored>(&file));

        restore::<Stored>(&file).unwrap();
        assert!(!damaged::<Stored>(&file));
        // The backup is the version written just before the last save.
        assert_eq!(load(&file).unwrap().settings.model, "first");
        // The unreadable bytes are kept exactly as they were.
        assert_eq!(fs::read(file.with_extension("damaged")).unwrap(), garbage);
        with_model(&file, "third");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_replacement_preserves_the_primary_and_allows_restore_retry() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = scratch("restore-blocked");
        let file = dir.join("settings.bin");
        with_model(&file, "first");
        with_model(&file, "second");
        let unreadable = b"synthetic unreadable settings";
        fs::write(&file, unreadable).unwrap();
        // FILE_SHARE_READ allows recovery to preserve the bytes, but blocks the final replacement.
        let reader = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();

        assert!(restore::<Stored>(&file).is_err());
        assert_eq!(fs::read(&file).unwrap(), unreadable);
        assert!(damaged::<Stored>(&file));
        assert!(has_backup::<Stored>(&file));

        drop(reader);
        restore::<Stored>(&file).unwrap();
        assert_eq!(load(&file).unwrap().settings.model, "first");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_damaged_file_never_replaces_the_backup() {
        let dir = scratch("never");
        let file = dir.join("settings.bin");
        with_model(&file, "first");
        with_model(&file, "second");
        let good_backup = fs::read(backup_of(&file)).unwrap();
        fs::write(&file, b"synthetic garbage").unwrap();
        write_encrypted(&file, &Stored::default()).unwrap();
        assert_eq!(fs::read(backup_of(&file)).unwrap(), good_backup);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn reset_sets_aside_only_the_damaged_store() {
        let dir = scratch("reset");
        let settings = dir.join("settings.bin");
        let documents = dir.join("documents.bin");
        with_model(&settings, "kept");
        write_encrypted(&documents, &Stored::default()).unwrap();
        let before = fs::read(&documents).unwrap();
        fs::write(&settings, b"synthetic garbage").unwrap();

        reset(&settings).unwrap();

        assert!(!damaged::<Stored>(&settings));
        assert!(load(&settings).unwrap().settings.model.is_empty());
        assert_eq!(fs::read(&documents).unwrap(), before);
        assert_eq!(
            fs::read(settings.with_extension("damaged")).unwrap(),
            b"synthetic garbage"
        );
        // A second incident does not overwrite the first one.
        fs::write(&settings, b"another garbage").unwrap();
        reset(&settings).unwrap();
        assert_eq!(
            fs::read(settings.with_extension("damaged1")).unwrap(),
            b"another garbage"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn an_unreadable_backup_is_not_offered_and_nothing_is_touched() {
        let dir = scratch("badbackup");
        let file = dir.join("settings.bin");
        fs::write(&file, b"garbage one").unwrap();
        fs::write(backup_of(&file), b"garbage two").unwrap();
        assert!(!has_backup::<Stored>(&file));
        assert!(restore::<Stored>(&file).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"garbage one");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn removing_the_credential_removes_the_backup_that_still_holds_it() {
        let dir = scratch("forget");
        let file = dir.join("settings.bin");
        save(
            &file,
            Settings::default(),
            Some("synthetic-key".into()),
            false,
        )
        .unwrap();
        with_model(&file, "second");
        assert!(backup_of(&file).exists());
        save(&file, Settings::default(), None, true).unwrap();
        assert!(!backup_of(&file).exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
