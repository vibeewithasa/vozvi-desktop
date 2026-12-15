use crate::Capture;
use crate::audio_devices::DeviceSelection;
use crate::chatgpt::{self, Action, Binding, ChatGpt};
use crate::conversation::{Conversation, Draft, Exchange, Slot};
use crate::documents::{Change, DocumentView, Library, NewDocument};
use crate::floating::{self, Geometry};
use crate::local_provider;
use crate::local_settings::{self, Accelerator, Provider, Settings, Stored};
use crate::local_speech::{self, Model, Speech, TranscriptSnapshot};
use crate::loopback::{CaptureError, ErrorCode};
use crate::prompt_builder::{ContextReport, History, Message, Prompt, Variation};
use crate::session::{SessionController, SessionState, SessionStatus};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, async_runtime};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Capture(u64, u32),
    Test,
}

impl Scope {
    fn session(self) -> Option<u64> {
        match self {
            Self::Capture(id, _) => Some(id),
            Self::Test => None,
        }
    }

    fn allowed(self, life: SessionState, session: Option<(u64, u32)>) -> bool {
        match self {
            Self::Capture(id, segment) => {
                life == SessionState::Capturing && session == Some((id, segment))
            }
            Self::Test => life == SessionState::Idle && session.is_none(),
        }
    }
}

#[derive(Clone)]
struct Prepared {
    scope: Scope,
    id: String,
    question: String,
    prompt: Prompt,
    provider: AnswerProvider,
}

#[derive(Clone)]
enum AnswerProvider {
    Api(Arc<Stored>),
    ChatGpt(Arc<ChatGpt>, Binding),
}

impl AnswerProvider {
    /// Who answers, for the conversation record. Never a credential.
    fn label(&self) -> (&'static str, String) {
        match self {
            Self::Api(stored) => ("api", stored.settings.model.clone()),
            Self::ChatGpt(_, binding) => ("chatgpt", binding.model().to_owned()),
        }
    }

    async fn complete(
        &self,
        messages: &[Message],
        receive: impl FnMut(&str) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        match self {
            Self::Api(stored) => {
                local_provider::complete(&local_provider::client()?, stored, messages, receive)
                    .await
            }
            Self::ChatGpt(manager, binding) => {
                let mut receive = receive;
                manager
                    .complete(binding, messages, |delta| {
                        receive(delta).map_err(chatgpt::Failure)
                    })
                    .await
                    .map_err(|error| error.0)
            }
        }
    }
}

/// Prompts of the newest exchanges are kept so that they can be revised; older ones can not.
const KEPT_PROMPTS: usize = 12;

struct Running {
    slot: Slot,
    number: u64,
}

/// What was heard for a question, kept with the exchange for review.
#[derive(Default)]
struct Heard {
    text: Option<String>,
    original: Option<String>,
}

/// One request at a time. A new question stops the running one (which keeps what it had
/// written) and is appended after it; revisions wait until nothing is running.
#[derive(Default)]
struct Generation {
    requests: u64,
    conversation: Conversation,
    prepared: HashMap<u64, Prepared>,
    running: Option<Running>,
    task: Option<async_runtime::JoinHandle<()>>,
    history: History,
}

impl Generation {
    fn cancel(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Some(running) = self.running.take() {
            self.conversation.stop(running.slot, running.number);
        }
    }

    /// Drops everything derived from earlier context: the running request, the reusable prompts
    /// behind revisions and the conversation memory. Answers already shown stay on screen.
    fn forget(&mut self) {
        self.cancel();
        self.history.forget();
        self.prepared.clear();
        self.conversation.forbid_revisions();
    }

    fn begin(&mut self, session: u64) {
        self.cancel();
        self.history.reset(Some(session));
        self.prepared.clear();
        self.conversation.begin(session);
    }

    fn finish_session(&mut self, session: u64) {
        // A newer session may already have started; its request and prompts are not ours to drop.
        if !self.conversation.is_session(session) {
            return;
        }
        self.cancel();
        self.history.end(session);
        self.prepared.clear();
        self.conversation.end(Some(session));
    }

    fn discard(&mut self) {
        self.cancel();
        self.history.forget();
        self.prepared.clear();
        self.conversation.discard();
    }

    fn submit(
        &mut self,
        updates: Arc<Mutex<Self>>,
        capture: Capture,
        prepared: Prepared,
        variation: Variation,
        heard: Heard,
    ) -> Result<u64, &'static str> {
        if let Some(session) = prepared.scope.session()
            && let Some(same) =
                self.conversation
                    .in_flight(session, &prepared.id, &prepared.question)
        {
            // The same question sent twice, for instance by a double click, is one request.
            return Ok(same.request_id);
        }
        let number = self.requests + 1;
        let (provider, model) = prepared.provider.label();
        let slot = self.conversation.open(Draft {
            session_id: prepared.scope.session(),
            question_id: prepared.id.clone(),
            question: prepared.question.clone(),
            heard: heard.text,
            original: heard.original,
            provider,
            model,
            request_id: number,
        })?;
        self.requests = number;
        // The previous request, if any, stops here and keeps what it wrote.
        self.cancel();
        if let Slot::Exchange(id) = slot {
            self.prepared.insert(id, prepared.clone());
            self.limit_prompts();
        }
        self.spawn(updates, capture, prepared, variation, slot, number);
        Ok(number)
    }

    fn revise(
        &mut self,
        updates: Arc<Mutex<Self>>,
        capture: Capture,
        exchange: u64,
        seen: u64,
        scope: Scope,
        variation: Variation,
    ) -> Result<u64, &'static str> {
        if self.running.is_some() {
            return Err("generationBusy");
        }
        let mut prepared = self.prepared.get(&exchange).cloned().ok_or("staleAnswer")?;
        prepared.scope = scope;
        let number = self.requests + 1;
        self.conversation
            .restart(exchange, number, seen, variation.name())?;
        self.requests = number;
        self.prepared.insert(exchange, prepared.clone());
        self.spawn(
            updates,
            capture,
            prepared,
            variation,
            Slot::Exchange(exchange),
            number,
        );
        Ok(number)
    }

    fn limit_prompts(&mut self) {
        while self.prepared.len() > KEPT_PROMPTS {
            let Some(oldest) = self.prepared.keys().min().copied() else {
                break;
            };
            self.prepared.remove(&oldest);
            self.conversation.forbid(oldest);
        }
    }

    fn spawn(
        &mut self,
        updates: Arc<Mutex<Self>>,
        capture: Capture,
        prepared: Prepared,
        variation: Variation,
        slot: Slot,
        number: u64,
    ) {
        let began = Instant::now();
        let scope = prepared.scope;
        self.running = Some(Running { slot, number });
        self.task = Some(async_runtime::spawn(async move {
            let messages = prepared.prompt.messages(variation);
            let result = async {
                capture.with_assistance_state(|life, session| {
                    if scope.allowed(life, session)
                        && updates
                            .lock()
                            .unwrap()
                            .conversation
                            .is_running(slot, number)
                    {
                        Ok(())
                    } else {
                        Err("cancelled")
                    }
                })?;
                prepared
                    .provider
                    .complete(&messages, |delta| {
                        capture.with_assistance_state(|life, session| {
                            let mut generation = updates.lock().unwrap();
                            let elapsed = began.elapsed().as_millis();
                            if scope.allowed(life, session)
                                && generation.conversation.append(slot, number, delta, elapsed)
                            {
                                Ok(())
                            } else {
                                Err("cancelled")
                            }
                        })
                    })
                    .await
            }
            .await;
            capture.with_assistance_state(|life, session| {
                let mut generation = updates.lock().unwrap();
                if !generation.conversation.is_running(slot, number) {
                    return;
                }
                if !scope.allowed(life, session) {
                    generation.cancel();
                    return;
                }
                let elapsed = began.elapsed().as_millis();
                let completed = generation
                    .conversation
                    .finish(slot, number, result.err(), elapsed);
                if let (Some(done), Some(id)) = (completed, scope.session()) {
                    if done.revised {
                        generation.history.revise(
                            id,
                            &done.question_id,
                            &done.question,
                            &done.text,
                        );
                    } else {
                        generation.history.remember(
                            id,
                            &done.question_id,
                            &done.question,
                            &done.text,
                        );
                    }
                }
                generation.running = None;
                generation.task = None;
            });
        }));
    }
}

#[derive(Default)]
pub struct Local {
    pub speech: Speech,
    pub chatgpt: Arc<ChatGpt>,
    start_intent: AtomicU64,
    generation: Arc<Mutex<Generation>>,
    settings_cache: Mutex<Option<Arc<Stored>>>,
    // Lock order: library edit, capture state, generation, library.
    library_cache: Mutex<Option<Arc<Library>>>,
    /// Serializes library changes so the slow encrypted save can run outside the generation lock.
    library_edit: Mutex<()>,
    window_lock: Mutex<()>,
    /// Where the floating window was last seen, and when that was written to disk.
    floating: Mutex<(Option<Geometry>, Option<Instant>)>,
}

impl Local {
    pub fn new_intent(&self) -> u64 {
        self.start_intent.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn check_start_intent(&self, id: u64) -> Result<(), CaptureError> {
        if self.start_intent.load(Ordering::SeqCst) != id || self.chatgpt.editing() {
            return Err(CaptureError::new(
                ErrorCode::InvalidState,
                "start superseded",
            ));
        }
        Ok(())
    }

    pub fn read(&self, app: &tauri::AppHandle) -> Result<Arc<Stored>, &'static str> {
        let mut cache = self.settings_cache.lock().unwrap();
        if let Some(stored) = &*cache {
            return Ok(stored.clone());
        }
        let stored = Arc::new(local_settings::load(&settings_file(app)?)?);
        *cache = Some(stored.clone());
        Ok(stored)
    }

    fn library(&self, app: &tauri::AppHandle) -> Result<Arc<Library>, &'static str> {
        let mut cache = self.library_cache.lock().unwrap();
        if let Some(library) = &*cache {
            return Ok(library.clone());
        }
        let library = Arc::new(Library::load(&library_file(app)?)?);
        *cache = Some(library.clone());
        Ok(library)
    }

    /// Persists a library change. With `revoke`, nothing built from the previous contents can be
    /// sent again: the new copy is swapped in, and anything running cancelled, under one hold of
    /// the generation lock, which also builds every request. The save itself (about 0.3 s for the
    /// largest library) stays outside it so polling and streaming are not stalled.
    fn change_library(
        &self,
        app: &tauri::AppHandle,
        revoke: bool,
        change: impl FnOnce(&mut Library) -> Result<(), &'static str>,
    ) -> Result<Vec<DocumentView>, &'static str> {
        let _edit = self.library_edit.lock().unwrap();
        let mut library = Library::clone(&*self.library(app)?);
        change(&mut library)?;
        let file = library_file(app)?;
        library.save(&file, revoke)?;
        let views = library.views();
        let mut generation = self.generation.lock().unwrap();
        *self.library_cache.lock().unwrap() = Some(Arc::new(library));
        if revoke {
            generation.forget();
        }
        Ok(views)
    }

    fn configured(&self) -> Result<Arc<Stored>, &'static str> {
        self.settings_cache
            .lock()
            .unwrap()
            .clone()
            .ok_or("settings")
    }

    /// Loads speech recognition for a new session with the current vocabulary and timing.
    pub fn speech_model(
        &self,
        app: &tauri::AppHandle,
        settings: &Settings,
    ) -> Result<Model, &'static str> {
        // A damaged library costs only its vocabulary hints.
        let library = if settings.context_vocabulary {
            self.library(app).unwrap_or_default()
        } else {
            Arc::default()
        };
        let mut model = Model::load(
            &settings.model_path,
            settings.speech_language,
            &local_speech::vocabulary(settings, &library.documents),
            settings.accelerator == Accelerator::Auto,
        )?;
        model.endpointing = settings.endpointing;
        model.sensitivity = settings.sensitivity;
        model.intent = settings.intent_mode;
        model.use_voice_model(settings.voice_model);
        Ok(model)
    }

    /// Starts a capture session. The conversation of the previous session is replaced only once the
    /// capture is really running: a missing device, a refused stream or a superseded start leaves it
    /// untouched (the user authorized the replacement, not the loss on failure).
    pub fn start_capture(
        &self,
        capture: &SessionController,
        selection: DeviceSelection,
        model: Option<Model>,
        intent: u64,
    ) -> Result<SessionStatus, CaptureError> {
        let mut armed = None;
        let result = capture.start_with(
            selection,
            |id| {
                self.check_start_intent(intent)?;
                self.speech.set_session(id, model);
                armed = Some(id);
                Ok(())
            },
            |id| self.generation.lock().unwrap().begin(id),
        );
        if result.is_err() && armed.is_some() {
            self.end(armed);
        }
        result
    }

    pub fn cancel(&self) {
        self.generation.lock().unwrap().cancel();
    }

    fn clear_test(&self) {
        let mut generation = self.generation.lock().unwrap();
        if generation.conversation.test().is_some() {
            if generation
                .running
                .as_ref()
                .is_some_and(|running| running.slot == Slot::Test)
            {
                generation.cancel();
            }
            generation.conversation.discard_test();
        }
    }

    /// Remembers where the floating window is so that it can reopen there. Called for every
    /// move and resize; the file is written at most every 300 ms and when the window closes.
    pub fn remember_floating(&self, app: &tauri::AppHandle, window: &tauri::Window) {
        let mut memo = self.floating.lock().unwrap();
        let closing = memo.0.is_some() && window.outer_position().is_err();
        if !closing {
            let (Ok(position), Ok(size)) = (window.outer_position(), window.inner_size()) else {
                return;
            };
            // A minimized window reports a position far off screen and an empty size.
            if window.is_minimized().unwrap_or(true) || size.width == 0 || position.x < -30_000 {
                return;
            }
            memo.0 = Some(Geometry {
                x: position.x,
                y: position.y,
                width: size.width,
                height: size.height,
            });
            if memo
                .1
                .is_some_and(|wrote| wrote.elapsed().as_millis() < 300)
            {
                return;
            }
        }
        if let (Some(geometry), Ok(file)) = (memo.0, floating_file(app)) {
            floating::save(&file, geometry);
            memo.1 = Some(Instant::now());
        }
    }

    pub fn end(&self, session: Option<u64>) {
        self.speech.clear(session);
        if let Some(id) = session {
            self.generation.lock().unwrap().finish_session(id);
        }
    }
}

type LocalState<'a> = State<'a, Arc<Local>>;

fn settings_file(app: &tauri::AppHandle) -> Result<PathBuf, &'static str> {
    let directory = if let Some(path) = std::env::var_os("VOZVI_SETTINGS_DIR") {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err("settings");
        }
        path
    } else {
        app.path().app_local_data_dir().map_err(|_| "settings")?
    };
    Ok(directory.join("personal-settings.bin"))
}

/// Keeps the CPU and Vulkan builds from writing independent caches to the same profile.
pub fn lock_profile(app: &tauri::AppHandle) -> std::io::Result<std::fs::File> {
    let file = settings_file(app)
        .map_err(std::io::Error::other)?
        .with_file_name("profile.lock");
    std::fs::create_dir_all(file.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(file)?;
    lock.try_lock()?;
    Ok(lock)
}

fn floating_file(app: &tauri::AppHandle) -> Result<PathBuf, &'static str> {
    Ok(settings_file(app)?.with_file_name("floating-window.json"))
}

fn library_file(app: &tauri::AppHandle) -> Result<PathBuf, &'static str> {
    Ok(settings_file(app)?.with_file_name("documents.bin"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    settings: Settings,
    credential_configured: bool,
}

impl From<&Stored> for SettingsView {
    fn from(stored: &Stored) -> Self {
        Self {
            settings: stored.settings.clone(),
            credential_configured: !stored.credential.is_empty(),
        }
    }
}

fn main_window(window: &WebviewWindow) -> Result<(), &'static str> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("window")
    }
}

fn response_window(window: &WebviewWindow) -> Result<(), &'static str> {
    if matches!(window.label(), "main" | "assistant") {
        Ok(())
    } else {
        Err("window")
    }
}

#[tauri::command]
pub async fn local_settings(
    window: WebviewWindow,
    local: LocalState<'_>,
) -> Result<SettingsView, &'static str> {
    main_window(&window)?;
    let local = local.inner().clone();
    async_runtime::spawn_blocking(move || {
        let stored = local.read(window.app_handle())?;
        Ok(SettingsView::from(stored.as_ref()))
    })
    .await
    .map_err(|_| "settings")?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledModel {
    name: String,
    path: String,
    bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechEngine {
    /// Whisper models found next to the program or next to the configured model.
    models: Vec<InstalledModel>,
    voice_model: bool,
    /// The graphics backend compiled into this build, if any.
    accelerated_build: Option<&'static str>,
    /// What the current session loaded; absent until listening has started.
    active: Option<local_speech::Engine>,
}

/// Lists installed speech models and what is running. Reads file names and sizes only.
#[tauri::command]
pub fn speech_engine(
    window: WebviewWindow,
    local: LocalState<'_>,
) -> Result<SpeechEngine, &'static str> {
    main_window(&window)?;
    let configured = local
        .settings_cache
        .lock()
        .unwrap()
        .as_ref()
        .map(|stored| std::path::PathBuf::from(&stored.settings.model_path))
        .filter(|path| !path.as_os_str().is_empty());
    let mut models: Vec<InstalledModel> = crate::models::installed(configured.as_deref())
        .into_iter()
        .map(|(path, bytes)| InstalledModel {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_string_lossy().into_owned(),
            bytes,
        })
        .collect();
    models.sort_by_key(|model| model.bytes);
    Ok(SpeechEngine {
        models,
        voice_model: crate::models::find(crate::vad::MODEL_FILE, configured.as_deref()).is_some(),
        accelerated_build: local_speech::ACCELERATED_BUILD,
        active: local.speech.engine(),
    })
}

#[tauri::command]
pub async fn save_local_settings(
    window: WebviewWindow,
    local: LocalState<'_>,
    capture: State<'_, Capture>,
    settings: Settings,
    credential: Option<String>,
    forget: bool,
) -> Result<SettingsView, &'static str> {
    main_window(&window)?;
    let local = local.inner().clone();
    let capture = capture.inner().clone();
    async_runtime::spawn_blocking(move || {
        let _edit = capture.with_assistance_state(|life, session| {
            if !Scope::Test.allowed(life, session) {
                return Err("staleAnswer");
            }
            local.chatgpt.edit().map_err(|error| error.0)
        })?;
        local.clear_test();
        let file = settings_file(window.app_handle())?;
        let mut cache = local.settings_cache.lock().unwrap();
        let stored = local_settings::save(&file, settings, credential, forget)?;
        let view = SettingsView::from(&stored);
        *cache = Some(Arc::new(stored));
        Ok(view)
    })
    .await
    .map_err(|_| "settings")?
}

#[tauri::command]
pub async fn chatgpt_account(
    window: WebviewWindow,
    local: LocalState<'_>,
    capture: State<'_, Capture>,
    action: Action,
) -> Result<chatgpt::View, &'static str> {
    let file = chatgpt_file(&window)?;
    let _edit = if matches!(action, Action::View | Action::Cancel | Action::ManageUsage) {
        None
    } else {
        let edit = capture.with_assistance_state(|life, session| {
            if !Scope::Test.allowed(life, session) {
                return Err("staleAnswer");
            }
            local.chatgpt.edit().map_err(|error| error.0)
        })?;
        local.clear_test();
        Some(edit)
    };
    local
        .chatgpt
        .action(&file, action)
        .await
        .map_err(|error| error.0)
}

/// The account vault, for the application's own page in the main window only.
fn chatgpt_file(window: &WebviewWindow) -> Result<PathBuf, &'static str> {
    main_window(window)?;
    let url = window.url().map_err(|_| "window")?;
    let packaged = matches!(
        (url.scheme(), url.host_str()),
        ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
    );
    let development = cfg!(debug_assertions)
        && (url.scheme(), url.host_str(), url.port()) == ("http", Some("localhost"), Some(1420));
    if !(packaged || development) {
        return Err("window");
    }
    Ok(settings_file(window.app_handle())?.with_file_name("chatgpt-accounts.bin"))
}

#[tauri::command]
pub async fn chatgpt_check(
    window: WebviewWindow,
    local: LocalState<'_>,
    capture: State<'_, Capture>,
) -> Result<chatgpt::View, &'static str> {
    let file = chatgpt_file(&window)?;
    capture.with_assistance_state(|life, session| {
        if Scope::Test.allowed(life, session) {
            Ok(())
        } else {
            Err("staleAnswer")
        }
    })?;
    local.chatgpt.check(&file).await.map_err(|error| error.0)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    capture: SessionState,
    segment: Option<u32>,
    transcript: TranscriptSnapshot,
    conversation: crate::conversation::View,
    test_answer: Option<Exchange>,
    memory_count: usize,
}

/// The state both windows draw. `epoch` and `since` are the reader's last view of the
/// conversation: only exchanges that changed after it are returned.
#[tauri::command]
pub fn assistant_snapshot(
    window: WebviewWindow,
    local: LocalState<'_>,
    capture: State<'_, Capture>,
    epoch: Option<u64>,
    since: Option<u64>,
) -> Snapshot {
    capture.with_assistance_state(|life, session| {
        let mut generation = local.generation.lock().unwrap();
        let stale = generation
            .running
            .as_ref()
            .is_some_and(|running| match running.slot {
                Slot::Test => !Scope::Test.allowed(life, session),
                Slot::Exchange(_) => life != SessionState::Capturing,
            });
        if stale {
            generation.cancel();
        }
        let session_id = session.map(|(id, _)| id);
        let test_answer = generation
            .conversation
            .test()
            .filter(|_| window.label() == "main" && Scope::Test.allowed(life, session))
            .cloned();
        Snapshot {
            capture: life,
            segment: session.map(|(_, segment)| segment),
            transcript: local.speech.snapshot(session_id),
            conversation: generation.conversation.view(epoch, since),
            test_answer,
            memory_count: session_id.map_or(0, |id| generation.history.count(id)),
        }
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    session_id: Option<u64>,
    segment: Option<u32>,
    id: String,
    text: String,
    #[serde(default)]
    expand: bool,
    #[serde(default)]
    include_context: bool,
    /// The intervention as cleaned up and as recognized, kept with the answer for review.
    heard: Option<String>,
    original: Option<String>,
}

impl Question {
    fn settings<'a>(&self, saved: &'a Settings, scope: Scope) -> std::borrow::Cow<'a, Settings> {
        if scope == Scope::Test && !self.include_context {
            let mut settings = saved.clone();
            settings.share_profile = false;
            settings.share_job = false;
            settings.custom.enabled = false;
            return std::borrow::Cow::Owned(settings);
        }
        std::borrow::Cow::Borrowed(saved)
    }

    fn scope(&self, allow_empty: bool) -> Result<Scope, &'static str> {
        if (!allow_empty && self.text.trim().is_empty())
            || self.text.len() > 8000
            || self.id.is_empty()
            || self.id.len() > 100
        {
            return Err("question");
        }
        match (self.session_id, self.segment) {
            (Some(id), Some(segment)) => Ok(Scope::Capture(id, segment)),
            (None, None) => Ok(Scope::Test),
            _ => Err("question"),
        }
    }
}

#[derive(Serialize)]
pub struct Preview {
    messages: [Message; 2],
    context: ContextReport,
}

/// Callers hold the generation lock, so the library cannot change under the request.
fn prompt_for(
    local: &Local,
    app: &tauri::AppHandle,
    question: &Question,
    stored: &Stored,
    scope: Scope,
    history: &History,
) -> Result<Prompt, &'static str> {
    let settings = question.settings(&stored.settings, scope);
    // A damaged library must not block requests that share no context.
    let library = if settings.share_profile || settings.share_job {
        local.library(app)?
    } else {
        Arc::default()
    };
    Ok(Prompt::new(
        &settings,
        &library.documents,
        history,
        scope.session(),
        &question.id,
        &question.text,
    ))
}

#[tauri::command]
pub fn preview_prompt(
    window: WebviewWindow,
    local: LocalState<'_>,
    capture: State<'_, Capture>,
    question: Question,
) -> Result<Preview, &'static str> {
    main_window(&window)?;
    let scope = question.scope(true)?;
    let stored = local.configured()?;
    capture.with_assistance_state(|life, session| {
        if !scope.allowed(life, session) {
            return Err("staleAnswer");
        }
        let state = local.generation.lock().unwrap();
        let prompt = prompt_for(
            &local,
            window.app_handle(),
            &question,
            &stored,
            scope,
            &state.history,
        )?;
        Ok(Preview {
            messages: prompt.messages(Variation::Original),
            context: prompt.report().clone(),
        })
    })
}

#[tauri::command]
pub fn generate_answer(
    window: WebviewWindow,
    local: LocalState<'_>,
    capture: State<'_, Capture>,
    question: Question,
) -> Result<u64, &'static str> {
    main_window(&window)?;
    let scope = question.scope(false)?;
    let variation = if question.expand {
        Variation::Expand
    } else {
        Variation::Original
    };
    capture.with_assistance_state(|life, session| {
        if !scope.allowed(life, session) {
            return Err("staleAnswer");
        }
        if local.chatgpt.editing() {
            return Err("chatgptBusy");
        }
        // Settings writes establish their edit guard under this same capture lock.
        let stored = local.configured()?;
        let provider = match stored.settings.provider {
            Provider::Api => AnswerProvider::Api(stored.clone()),
            Provider::Chatgpt => AnswerProvider::ChatGpt(
                local.chatgpt.clone(),
                local.chatgpt.bind().map_err(|error| error.0)?,
            ),
        };
        let updates = local.generation.clone();
        let mut generation = updates.lock().unwrap();
        let prompt = prompt_for(
            &local,
            window.app_handle(),
            &question,
            &stored,
            scope,
            &generation.history,
        )?;
        let heard = Heard {
            text: question.heard,
            original: question.original,
        };
        let prepared = Prepared {
            scope,
            id: question.id,
            question: question.text,
            prompt,
            provider,
        };
        generation.submit(
            updates.clone(),
            capture.inner().clone(),
            prepared,
            variation,
            heard,
        )
    })
}

/// Makes another version of one answer. Only that exchange changes; questions asked after it
/// stay where they are and the generative memory keeps the latest successful version.
#[tauri::command]
pub fn revise_answer(
    window: WebviewWindow,
    local: LocalState<'_>,
    capture: State<'_, Capture>,
    exchange_id: u64,
    request_id: u64,
    variation: Variation,
) -> Result<u64, &'static str> {
    response_window(&window)?;
    capture.with_assistance_state(|life, session| {
        let (id, segment) = session
            .filter(|_| life == SessionState::Capturing)
            .ok_or("staleAnswer")?;
        let updates = local.generation.clone();
        let mut generation = updates.lock().unwrap();
        if generation
            .conversation
            .exchange(exchange_id)
            .is_none_or(|exchange| exchange.session_id != Some(id))
        {
            return Err("staleAnswer");
        }
        generation.revise(
            updates.clone(),
            capture.inner().clone(),
            exchange_id,
            request_id,
            Scope::Capture(id, segment),
            variation,
        )
    })
}

#[tauri::command]
pub fn clear_conversation(
    window: WebviewWindow,
    local: LocalState<'_>,
    capture: State<'_, Capture>,
    session_id: u64,
) -> Result<(), &'static str> {
    main_window(&window)?;
    capture.with_assistance_state(|_, session| {
        if !session.is_some_and(|(id, _)| id == session_id) {
            return Err("staleAnswer");
        }
        local.generation.lock().unwrap().forget();
        Ok(())
    })
}

#[tauri::command]
pub fn cancel_answer(
    window: WebviewWindow,
    local: LocalState<'_>,
    request_id: Option<u64>,
) -> Result<(), &'static str> {
    response_window(&window)?;
    let mut generation = local.generation.lock().unwrap();
    let main = window.label() == "main";
    if !generation.running.as_ref().is_some_and(|running| {
        (request_id == Some(running.number) || (request_id.is_none() && main))
            && (main || running.slot != Slot::Test)
    }) {
        return Err("staleAnswer");
    }
    generation.cancel();
    Ok(())
}

/// Empties the conversation on screen. The reader names the conversation it saw, so a newer
/// one is never discarded by mistake.
#[tauri::command]
pub fn discard_conversation(
    window: WebviewWindow,
    local: LocalState<'_>,
    epoch: u64,
) -> Result<(), &'static str> {
    main_window(&window)?;
    let mut generation = local.generation.lock().unwrap();
    if generation.conversation.epoch() != epoch {
        return Err("staleAnswer");
    }
    generation.discard();
    Ok(())
}

/// Which encrypted file a recovery is about.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Store {
    Settings,
    Documents,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Recovery {
    /// Bring back the last readable copy.
    Restore,
    /// Start this file from scratch; the unreadable one is kept beside it.
    Reset,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreHealth {
    damaged: bool,
    backup: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageHealth {
    settings: StoreHealth,
    documents: StoreHealth,
}

fn store_health<T: Default + serde::de::DeserializeOwned>(file: &std::path::Path) -> StoreHealth {
    StoreHealth {
        damaged: local_settings::damaged::<T>(file),
        backup: local_settings::has_backup::<T>(file),
    }
}

/// Whether the saved settings and documents can be read. Reports only yes or no; never contents.
#[tauri::command]
pub async fn storage_health(window: WebviewWindow) -> Result<StorageHealth, &'static str> {
    main_window(&window)?;
    async_runtime::spawn_blocking(move || {
        let app = window.app_handle();
        Ok(StorageHealth {
            settings: store_health::<Stored>(&settings_file(app)?),
            documents: store_health::<Library>(&library_file(app)?),
        })
    })
    .await
    .map_err(|_| "settings")?
}

/// Repairs one unreadable store at the user's explicit request. It acts only on a store that really
/// is unreadable, only while no session runs, and never touches the other store, the ChatGPT
/// connection or any model.
#[tauri::command]
pub async fn storage_recover(
    window: WebviewWindow,
    local: LocalState<'_>,
    capture: State<'_, Capture>,
    store: Store,
    action: Recovery,
) -> Result<StorageHealth, &'static str> {
    main_window(&window)?;
    let local = local.inner().clone();
    let capture = capture.inner().clone();
    async_runtime::spawn_blocking(move || {
        let _edit = capture.with_assistance_state(|life, session| {
            if !Scope::Test.allowed(life, session) {
                return Err("staleAnswer");
            }
            local.chatgpt.edit().map_err(|error| error.0)
        })?;
        let app = window.app_handle();
        match store {
            Store::Settings => {
                let file = settings_file(app)?;
                if !local_settings::damaged::<Stored>(&file) {
                    return Err("settings");
                }
                local.clear_test();
                let mut cache = local.settings_cache.lock().unwrap();
                match action {
                    Recovery::Restore => local_settings::restore::<Stored>(&file)?,
                    Recovery::Reset => local_settings::reset(&file)?,
                }
                *cache = None;
            }
            Store::Documents => {
                let file = library_file(app)?;
                let _edit = local.library_edit.lock().unwrap();
                if !local_settings::damaged::<Library>(&file) {
                    return Err("documents");
                }
                match action {
                    Recovery::Restore => local_settings::restore::<Library>(&file),
                    Recovery::Reset => local_settings::reset(&file),
                }
                .map_err(|_| "documents")?;
                let mut generation = local.generation.lock().unwrap();
                *local.library_cache.lock().unwrap() = None;
                generation.forget();
            }
        }
        Ok(StorageHealth {
            settings: store_health::<Stored>(&settings_file(app)?),
            documents: store_health::<Library>(&library_file(app)?),
        })
    })
    .await
    .map_err(|_| "settings")?
}

#[tauri::command]
pub async fn documents_list(
    window: WebviewWindow,
    local: LocalState<'_>,
) -> Result<Vec<DocumentView>, &'static str> {
    main_window(&window)?;
    let local = local.inner().clone();
    async_runtime::spawn_blocking(move || Ok(local.library(window.app_handle())?.views()))
        .await
        .map_err(|_| "documents")?
}

#[tauri::command]
pub async fn document_text(
    window: WebviewWindow,
    local: LocalState<'_>,
    id: uuid::Uuid,
) -> Result<String, &'static str> {
    main_window(&window)?;
    let local = local.inner().clone();
    async_runtime::spawn_blocking(move || {
        local
            .library(window.app_handle())?
            .documents
            .iter()
            .find(|document| document.id == id)
            .map(|document| document.text.clone())
            .ok_or("documentMissing")
    })
    .await
    .map_err(|_| "documents")?
}

async fn edit_library(
    window: WebviewWindow,
    local: Arc<Local>,
    revoke: bool,
    change: impl FnOnce(&mut Library) -> Result<(), &'static str> + Send + 'static,
) -> Result<Vec<DocumentView>, &'static str> {
    main_window(&window)?;
    async_runtime::spawn_blocking(move || local.change_library(window.app_handle(), revoke, change))
        .await
        .map_err(|_| "documents")?
}

#[tauri::command]
pub async fn document_add(
    window: WebviewWindow,
    local: LocalState<'_>,
    document: NewDocument,
) -> Result<Vec<DocumentView>, &'static str> {
    let local = local.inner().clone();
    edit_library(window, local, false, |library| library.add(document)).await
}

#[tauri::command]
pub async fn document_update(
    window: WebviewWindow,
    local: LocalState<'_>,
    id: uuid::Uuid,
    change: Change,
) -> Result<Vec<DocumentView>, &'static str> {
    let local = local.inner().clone();
    edit_library(window, local, true, move |library| {
        library.change(id, change)
    })
    .await
}

#[tauri::command]
pub async fn document_delete(
    window: WebviewWindow,
    local: LocalState<'_>,
    id: uuid::Uuid,
) -> Result<Vec<DocumentView>, &'static str> {
    let local = local.inner().clone();
    edit_library(window, local, true, move |library| library.remove(id)).await
}

/// Opens (or shows) the floating window where it was left, if that place still exists.
#[tauri::command]
pub async fn open_assistant(
    window: WebviewWindow,
    local: LocalState<'_>,
    always_on_top: bool,
) -> Result<(), &'static str> {
    main_window(&window)?;
    let local = local.inner().clone();
    async_runtime::spawn_blocking(move || {
        let _guard = local.window_lock.lock().unwrap();
        let app = window.app_handle();
        if let Some(assistant) = app.get_webview_window("assistant") {
            assistant
                .set_always_on_top(always_on_top)
                .map_err(|_| "window")?;
            assistant.unminimize().map_err(|_| "window")?;
            assistant.show().map_err(|_| "window")?;
            assistant.set_focus().map_err(|_| "window")?;
        } else {
            let assistant = WebviewWindowBuilder::new(
                app,
                "assistant",
                WebviewUrl::App("index.html?assistant".into()),
            )
            .title("Vozvi")
            .inner_size(480.0, 560.0)
            .min_inner_size(
                f64::from(floating::MIN_WIDTH),
                f64::from(floating::MIN_HEIGHT),
            )
            .resizable(true)
            // The page draws the title bar and its own material (solid or translucent).
            .decorations(false)
            .transparent(true)
            .always_on_top(always_on_top)
            .visible(false)
            .build()
            .map_err(|_| "window")?;
            let screens: Vec<Geometry> = app
                .available_monitors()
                .unwrap_or_default()
                .iter()
                .map(|monitor| Geometry {
                    x: monitor.position().x,
                    y: monitor.position().y,
                    width: monitor.size().width,
                    height: monitor.size().height,
                })
                .collect();
            if let Some(place) = floating_file(app)
                .ok()
                .and_then(|file| floating::load(&file))
                .and_then(|saved| floating::usable(saved, &screens))
            {
                let _ = assistant.set_size(tauri::PhysicalSize::new(place.width, place.height));
                let _ = assistant.set_position(tauri::PhysicalPosition::new(place.x, place.y));
            }
            assistant.show().map_err(|_| "window")?;
        }
        Ok(())
    })
    .await
    .map_err(|_| "window")?
}

/// A screen the floating window can be sent to.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorChoice {
    index: usize,
    name: String,
    width: u32,
    height: u32,
    /// The floating window is on it now.
    current: bool,
}

fn screens_of(app: &tauri::AppHandle) -> Vec<(Geometry, String)> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|monitor| {
            (
                Geometry {
                    x: monitor.position().x,
                    y: monitor.position().y,
                    width: monitor.size().width,
                    height: monitor.size().height,
                },
                monitor.name().cloned().unwrap_or_default(),
            )
        })
        .collect()
}

/// The screens, so that the user can keep the floating window off the one that is shared.
#[tauri::command]
pub fn floating_monitors(window: WebviewWindow) -> Result<Vec<MonitorChoice>, &'static str> {
    main_window(&window)?;
    let app = window.app_handle();
    let at = app
        .get_webview_window("assistant")
        .and_then(|assistant| assistant.outer_position().ok());
    Ok(screens_of(app)
        .into_iter()
        .enumerate()
        .map(|(index, (screen, name))| MonitorChoice {
            index,
            name,
            width: screen.width,
            height: screen.height,
            current: at.is_some_and(|at| {
                at.x >= screen.x
                    && at.y >= screen.y
                    && i64::from(at.x) < i64::from(screen.x) + i64::from(screen.width)
                    && i64::from(at.y) < i64::from(screen.y) + i64::from(screen.height)
            }),
        })
        .collect())
}

/// Centres the floating window on a screen; if it is closed, the next opening uses that place.
#[tauri::command]
pub fn floating_move(window: WebviewWindow, monitor: usize) -> Result<(), &'static str> {
    main_window(&window)?;
    let app = window.app_handle();
    let (screen, _) = screens_of(app).into_iter().nth(monitor).ok_or("window")?;
    let assistant = app.get_webview_window("assistant");
    let size = assistant
        .as_ref()
        .and_then(|assistant| assistant.inner_size().ok())
        .map_or((480, 560), |size| (size.width, size.height));
    let place = floating::centered_on(screen, size.0, size.1);
    match assistant {
        Some(assistant) => {
            assistant.unminimize().map_err(|_| "window")?;
            assistant
                .set_size(tauri::PhysicalSize::new(place.width, place.height))
                .map_err(|_| "window")?;
            assistant
                .set_position(tauri::PhysicalPosition::new(place.x, place.y))
                .map_err(|_| "window")
        }
        None => {
            floating::save(&floating_file(app)?, place);
            Ok(())
        }
    }
}

/// The floating window's always-on-top state: sets it when `pinned` is given, and reports it.
#[tauri::command]
pub fn floating_pin(window: WebviewWindow, pinned: Option<bool>) -> Result<bool, &'static str> {
    response_window(&window)?;
    let assistant = window
        .app_handle()
        .get_webview_window("assistant")
        .ok_or("window")?;
    if let Some(pinned) = pinned {
        assistant.set_always_on_top(pinned).map_err(|_| "window")?;
    }
    assistant.is_always_on_top().map_err(|_| "window")
}

/// Solid or translucent window material. Returns whether a translucent backdrop is showing:
/// false means the page must draw a solid surface (older Windows, or the request was solid).
#[tauri::command]
pub fn floating_material(
    window: WebviewWindow,
    translucent: bool,
    dark: bool,
) -> Result<bool, &'static str> {
    if window.label() != "assistant" {
        return Err("window");
    }
    Ok(crate::material::apply(&window, translucent, dark))
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn a_request_is_valid_only_for_its_own_live_segment() {
        let scope = Scope::Capture(7, 2);
        assert!(scope.allowed(SessionState::Capturing, Some((7, 2))));
        // Pause and resume keep the session but start a new segment: older requests are stale.
        assert!(!scope.allowed(SessionState::Capturing, Some((7, 3))));
        assert!(!scope.allowed(SessionState::Capturing, Some((8, 2))));
        assert!(!scope.allowed(SessionState::Paused, Some((7, 2))));
        assert!(!scope.allowed(SessionState::Capturing, None));
        // The practice scope needs an idle application with no session.
        assert!(Scope::Test.allowed(SessionState::Idle, None));
        assert!(!Scope::Test.allowed(SessionState::Capturing, Some((7, 2))));
        assert!(!Scope::Test.allowed(SessionState::Idle, Some((7, 2))));
    }
}

#[cfg(test)]
mod start_tests {
    use super::*;
    use crate::loopback::tests::{Behavior, Fake, wait_until};
    use crate::loopback::{CaptureController, CaptureSource};
    use crate::session::SessionController;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    fn controller(behavior: Behavior) -> SessionController {
        let (live, max_live) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let factory = Arc::new(move |_: DeviceSelection| {
            Box::new(Fake {
                behavior: behavior.clone(),
                live: live.clone(),
                max_live: max_live.clone(),
            }) as Box<dyn CaptureSource>
        });
        SessionController::new(CaptureController::with_timeouts(
            factory,
            Duration::from_secs(5),
            Duration::from_secs(5),
        ))
    }

    /// A finished earlier session with one answered question, as the user left it.
    fn local_with_previous_conversation() -> Local {
        let local = Local::default();
        {
            let mut generation = local.generation.lock().unwrap();
            generation.conversation.begin(99);
            generation
                .conversation
                .open(Draft {
                    session_id: Some(99),
                    question_id: "q1".into(),
                    question: "What is a lease?".into(),
                    heard: None,
                    original: None,
                    provider: "test",
                    model: "m".into(),
                    request_id: 1,
                })
                .unwrap();
            generation.conversation.end(Some(99));
        }
        local
    }

    fn previous_is_kept(local: &Local) -> bool {
        let generation = local.generation.lock().unwrap();
        generation.conversation.is_session(99) && generation.conversation.len() == 1
    }

    #[test]
    fn a_connection_check_does_not_share_context_for_either_provider() {
        let question: Question = serde_json::from_value(serde_json::json!({
            "id": "test",
            "text": "What is a lease?",
            "includeContext": false,
        }))
        .unwrap();
        for provider in [Provider::Api, Provider::Chatgpt] {
            let settings: Settings = serde_json::from_value(serde_json::json!({
                "provider": provider,
                "shareProfile": true,
                "shareJob": true,
                "custom": { "enabled": true, "text": "Synthetic instructions" },
            }))
            .unwrap();
            let checked = question.settings(&settings, Scope::Test);
            assert!(!checked.share_profile && !checked.share_job && !checked.custom.enabled);
            let capture = question.settings(&settings, Scope::Capture(1, 1));
            assert!(capture.share_profile && capture.share_job && capture.custom.enabled);
        }
    }

    #[test]
    fn a_missing_device_keeps_the_previous_conversation() {
        let local = local_with_previous_conversation();
        let capture = controller(Behavior::FailToStart(ErrorCode::NoDefaultDevice));
        let intent = local.new_intent();
        let error = local
            .start_capture(&capture, DeviceSelection::SystemDefault, None, intent)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::NoDefaultDevice);
        assert!(previous_is_kept(&local));
    }

    #[test]
    fn a_refused_stream_keeps_the_previous_conversation() {
        let local = local_with_previous_conversation();
        let capture = controller(Behavior::FailToStart(ErrorCode::StartFailed));
        let intent = local.new_intent();
        assert!(
            local
                .start_capture(&capture, DeviceSelection::SystemDefault, None, intent)
                .is_err()
        );
        assert!(previous_is_kept(&local));
        // The failed attempt left nothing behind: the user can try again.
        assert_eq!(capture.status().state, SessionState::Idle);
    }

    #[test]
    fn a_superseded_start_keeps_the_previous_conversation() {
        let local = local_with_previous_conversation();
        let capture = controller(Behavior::Tick);
        let stale = local.new_intent();
        let _newer = local.new_intent();
        let error = local
            .start_capture(&capture, DeviceSelection::SystemDefault, None, stale)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidState);
        assert!(previous_is_kept(&local));
        assert_eq!(capture.status().state, SessionState::Idle);
    }

    #[test]
    fn a_successful_start_replaces_the_conversation_with_an_empty_one() {
        let local = local_with_previous_conversation();
        let capture = controller(Behavior::Tick);
        let intent = local.new_intent();
        let status = local
            .start_capture(&capture, DeviceSelection::SystemDefault, None, intent)
            .unwrap();
        let id = status.session.as_ref().expect("a session exists").id;
        {
            let generation = local.generation.lock().unwrap();
            assert!(generation.conversation.is_session(id));
            assert_eq!(generation.conversation.len(), 0);
        }
        assert!(wait_until(
            || capture.status().state == SessionState::Capturing
        ));
        capture.stop();
    }
}
