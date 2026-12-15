use crate::documents::Document;
use crate::intent::{self, Tracker};
use crate::local_settings::{Language, Settings};
use crate::loopback::ConsumerFactory;
use crate::normalize::Normalizer;
#[cfg(test)]
use crate::pipeline::OUTPUT_RATE;
use crate::pipeline::consumer::{CancelToken, ChunkConsumer, DiscardConsumer};
use crate::pipeline::queue::AudioChunk;
use crate::turns::{DECODE_AFTER, Endpointing, Turn, Update};
use crate::vad::{self, Sensitivity, Vad};
use serde::Serialize;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use std::time::Instant;
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

const MAX_TRANSCRIPTS: usize = 80;
/// Whisper keeps only about 224 prompt tokens, taking them from the end.
const MAX_VOCABULARY: usize = 700;

/// The graphics backend this build was compiled with, if any.
pub const ACCELERATED_BUILD: Option<&str> = if cfg!(feature = "cuda") {
    Some("cuda")
} else if cfg!(feature = "vulkan") {
    Some("vulkan")
} else {
    None
};

pub struct Model {
    context: WhisperContext,
    params: FullParams<'static, 'static>,
    normalizer: Normalizer,
    /// Where inference really runs, as the engine reported it ("cpu" unless proven otherwise).
    pub backend: &'static str,
    /// File name of the speech model.
    name: String,
    /// A state that has already decoded once, for the first capture: the first decode on a
    /// graphics card compiles shaders and can take seconds.
    warm: Mutex<Option<WhisperState>>,
    /// Where the voice model is, when installed; each capture loads its own copy.
    voice_model: Option<PathBuf>,
    pub sensitivity: Sensitivity,
    pub endpointing: Endpointing,
    /// How readily an ambiguous intervention counts as a request.
    pub intent: intent::Mode,
}

impl Model {
    /// `vocabulary` is a hint of words the speaker may use. It biases recognition; the text is never
    /// rewritten afterwards, but a hinted word can be heard where another was said.
    pub fn load(
        path: &str,
        language: Language,
        vocabulary: &str,
        accelerate: bool,
    ) -> Result<Self, &'static str> {
        if !path.trim().is_empty() {
            return Self::open(
                &PathBuf::from(path.trim()),
                language,
                vocabulary,
                accelerate,
            );
        }
        // No model chosen: the most accurate installed one (see `models`) that this build can run
        // quickly. A large model that ended up on the CPU is too slow, so the next one is tried.
        let graphics = accelerate && ACCELERATED_BUILD.is_some();
        let candidates: &[&str] = if graphics {
            &[
                "ggml-large-v3-q5_0.bin",
                "ggml-large-v3-turbo-q5_0.bin",
                "ggml-base.bin",
            ]
        } else {
            &["ggml-base.bin"]
        };
        let mut failure = "speechModel";
        for name in candidates {
            let Some(candidate) = crate::models::find(name, None) else {
                continue;
            };
            match Self::open(&candidate, language, vocabulary, accelerate) {
                Ok(model) if model.backend != "cpu" || *name == "ggml-base.bin" => {
                    return Ok(model);
                }
                Ok(_) => {}
                Err(error) => failure = error,
            }
        }
        Err(failure)
    }

    fn open(
        path: &std::path::Path,
        language: Language,
        vocabulary: &str,
        accelerate: bool,
    ) -> Result<Self, &'static str> {
        if !path.is_absolute() || !path.is_file() {
            return Err("speechModel");
        }
        // One load at a time, so the engine's log belongs to the model being loaded.
        static LOADING: Mutex<()> = Mutex::new(());
        let _loading = LOADING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        static LOGS: Once = Once::new();
        LOGS.call_once(|| unsafe {
            whisper_rs_sys::whisper_log_set(Some(keep_log), std::ptr::null_mut())
        });
        let graphics = accelerate && ACCELERATED_BUILD.is_some();
        let attempts: &[bool] = if graphics { &[true, false] } else { &[false] };
        let context = attempts
            .iter()
            .find_map(|&use_gpu| {
                // If the card cannot be used the model still loads, on the CPU.
                ENGINE_LOG.lock().unwrap().clear();
                let mut parameters = WhisperContextParameters::default();
                parameters.use_gpu(use_gpu);
                WhisperContext::new_with_params(path, parameters).ok()
            })
            .ok_or("speechModel")?;
        if !context.is_multilingual() {
            return Err("speechModel");
        }
        let backend = backend_in(&ENGINE_LOG.lock().unwrap());
        let path = path.to_path_buf();
        let mut model = Self {
            warm: Mutex::new(None),
            context,
            params: decode_parameters(language, vocabulary),
            normalizer: Normalizer::new(vocabulary),
            backend,
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            voice_model: vad::find_model(&path),
            sensitivity: Sensitivity::default(),
            endpointing: Endpointing::default(),
            intent: intent::Mode::default(),
        };
        if model.backend != "cpu"
            && let Ok(mut state) = model.context.create_state()
        {
            let silence = vec![0.0; 16_000];
            if model
                .decode(&mut state, &silence, &CancelToken::default())
                .is_ok()
            {
                *model.warm.get_mut().unwrap() = Some(state);
            }
        }
        Ok(model)
    }

    /// The warmed state the first time, a new one afterwards.
    fn state(&self) -> Result<WhisperState, whisper_rs::WhisperError> {
        match self.warm.lock().unwrap().take() {
            Some(state) => Ok(state),
            None => self.context.create_state(),
        }
    }

    pub fn engine(&self) -> Engine {
        Engine {
            model: self.name.clone(),
            backend: self.backend,
            voice_model: self.voice_model.is_some(),
        }
    }

    pub fn use_voice_model(&mut self, wanted: bool) {
        if !wanted {
            self.voice_model = None;
        }
    }

    fn voice_detector(&self) -> Option<Vad> {
        Vad::load(self.voice_model.as_ref()?, self.sensitivity.threshold())
    }

    /// Spelling of known terms and spacing; the words heard are never changed.
    fn clean(&self, text: &str) -> String {
        self.normalizer.apply(text)
    }

    fn decode(
        &self,
        state: &mut WhisperState,
        samples: &[f32],
        cancel: &CancelToken,
    ) -> Result<String, whisper_rs::WhisperError> {
        let mut params = self.params.clone();
        // The callback borrows the runner's token only during the synchronous full call.
        unsafe {
            params.set_abort_callback(Some(abort));
            params.set_abort_callback_user_data(std::ptr::from_ref(cancel).cast_mut().cast());
        }
        state.full(params, samples)?;
        let mut text = String::new();
        for segment in state.as_iter() {
            if segment.no_speech_probability() > 0.72 {
                continue;
            }
            let value = segment.to_str_lossy()?;
            let value = value.trim();
            if value.is_empty()
                || (value.starts_with('[') && value.ends_with(']'))
                || (value.starts_with('(') && value.ends_with(')'))
            {
                continue;
            }
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(value);
        }
        // Whisper sometimes closes a question twice ("?.").
        if text.trim_end_matches('.').ends_with('?') {
            text.truncate(text.trim_end_matches('.').len());
        }
        Ok(text)
    }
}

/// Built once per session: whisper-rs never frees the C strings behind the language and prompt.
fn decode_parameters(language: Language, vocabulary: &str) -> FullParams<'static, 'static> {
    let mut params = FullParams::new(SamplingStrategy::BeamSearch {
        beam_size: 5,
        patience: -1.0,
    });
    params.set_n_threads(6);
    params.set_language(Some(match language {
        Language::En => "en",
        Language::Es => "es",
    }));
    let vocabulary = vocabulary.replace('\0', " ");
    if !vocabulary.trim().is_empty() {
        params.set_initial_prompt(vocabulary.trim());
    }
    params.set_no_context(true);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_print_special(false);
    params
}

/// The engine's log lines while a model loads; they say which backend took the weights.
static ENGINE_LOG: Mutex<String> = Mutex::new(String::new());

unsafe extern "C" fn keep_log(
    _level: whisper_rs_sys::ggml_log_level,
    text: *const std::os::raw::c_char,
    _data: *mut c_void,
) {
    // Called by the engine with a NUL-terminated line that is valid for this call.
    if let Some(mut log) = (!text.is_null())
        .then(|| ENGINE_LOG.lock())
        .and_then(Result::ok)
        && log.len() < 64 * 1024
    {
        log.push_str(&unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy());
    }
}

/// "cpu" unless the log shows that the model weights were placed on a graphics backend
/// ("whisper_model_load:      Vulkan0 total size = 573.40 MB"). Finding devices is not enough.
fn backend_in(log: &str) -> &'static str {
    for line in log.lines().map(str::to_lowercase) {
        if line.contains("total size") && line.contains("model_load") {
            if line.contains("cuda") {
                return "cuda";
            } else if line.contains("vulkan") {
                return "vulkan";
            }
        }
    }
    "cpu"
}

unsafe extern "C" fn abort(data: *mut c_void) -> bool {
    // Registered by Model::decode with a borrowed token that outlives the native call.
    unsafe { (&*data.cast::<CancelToken>()).is_cancelled() }
}

/// Words the speaker is likely to use, most important last. Built and used only on this
/// computer; it is a recognition hint and never rewrites what was heard.
pub fn vocabulary(settings: &Settings, documents: &[Document]) -> String {
    let list = |text: &str| -> Vec<String> {
        text.split([',', ';', '\n', '•', '|'])
            .map(|item| item.trim().trim_end_matches('.').to_owned())
            .filter(|item| (2..=40).contains(&item.chars().count()))
            .collect()
    };
    let mut terms: Vec<String> = Vec::new();
    if settings.context_vocabulary {
        for document in documents.iter().filter(|document| document.enabled) {
            terms.extend(technical_terms(&document.text));
        }
        let (profile, job) = (&settings.profile, &settings.job);
        for field in [
            &profile.skills,
            &profile.technologies,
            &job.title,
            &job.technologies,
        ] {
            terms.extend(list(field));
        }
    }
    terms.extend(list(&settings.glossary));

    let mut seen = std::collections::HashSet::new();
    let mut kept = Vec::new();
    let mut length = 0;
    for term in terms.iter().rev() {
        length += term.len() + 2;
        if seen.insert(term.to_lowercase()) {
            if length > MAX_VOCABULARY {
                break;
            }
            kept.push(term.as_str());
        }
    }
    kept.reverse();
    kept.join(", ")
}

/// Names and acronyms such as `NestJS`, `JWT`, `Node.js` or `C#`; ordinary words are skipped.
fn technical_terms(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !(c.is_alphanumeric() || ".#+@/:".contains(c)))
        .map(|word| word.trim_matches(['.', ':', '/']))
        .filter(|word| (2..=30).contains(&word.chars().count()) && !word.contains(['@', '/']))
        .filter(|word| {
            let capitals = word.chars().filter(|c| c.is_uppercase()).count();
            let acronym = capitals >= 2 && !word.chars().any(char::is_lowercase);
            let mixed = capitals >= 1 && word.chars().skip(1).any(char::is_uppercase);
            let dotted = word.contains('.')
                && word
                    .split('.')
                    .all(|part| part.chars().next().is_some_and(char::is_alphabetic))
                && word.starts_with(char::is_uppercase);
            word.ends_with(['#', '+'])
                || dotted
                || (acronym && word.chars().count() <= 4)
                || (mixed && !acronym)
        })
        .map(str::to_owned)
}

/// What the current session runs on, as loaded.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Engine {
    model: String,
    backend: &'static str,
    voice_model: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcript {
    id: u64,
    segment: u32,
    /// The transcript after conservative clean-up.
    pub text: String,
    /// Exactly what the recognizer returned.
    original: String,
    latency_ms: u128,
    /// Whether this intervention asks for an answer, and why.
    intent: intent::Verdict,
}

/// The intervention still being heard.
#[derive(Clone, PartialEq, Serialize)]
pub struct Pending {
    text: String,
    /// The speaker is silent and the intervention may be over.
    waiting: bool,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSnapshot {
    session_id: Option<u64>,
    segments: VecDeque<Transcript>,
    pending: Option<Pending>,
    error: Option<&'static str>,
}

#[derive(Default)]
struct Shared {
    model: Option<Arc<Model>>,
    engine: Option<Engine>,
    output: TranscriptSnapshot,
    sequence: u64,
    /// The last interventions of this session, for the intent decision.
    tracker: Tracker,
}

#[derive(Clone, Default)]
pub struct Speech(Arc<Mutex<Shared>>);

impl Speech {
    pub fn set_session(&self, id: u64, model: Option<Model>) {
        let mut shared = self.0.lock().unwrap();
        shared.tracker = Tracker::new(
            model
                .as_ref()
                .map_or_else(intent::Mode::default, |model| model.intent),
        );
        shared.engine = model.as_ref().map(Model::engine);
        shared.model = model.map(Arc::new);
        shared.output = TranscriptSnapshot {
            session_id: Some(id),
            ..Default::default()
        };
        shared.sequence = 0;
    }

    pub fn clear(&self, session: Option<u64>) {
        let mut shared = self.0.lock().unwrap();
        if shared.output.session_id == session {
            *shared = Shared::default();
        }
    }

    pub fn engine(&self) -> Option<Engine> {
        self.0.lock().unwrap().engine.clone()
    }

    pub fn snapshot(&self, session: Option<u64>) -> TranscriptSnapshot {
        let shared = self.0.lock().unwrap();
        if shared.output.session_id == session {
            shared.output.clone()
        } else {
            TranscriptSnapshot::default()
        }
    }

    fn finished(
        &self,
        session: u64,
        segment: u32,
        text: String,
        original: String,
        latency_ms: u128,
    ) {
        let mut shared = self.0.lock().unwrap();
        if shared.output.session_id != Some(session) {
            return;
        }
        shared.output.pending = None;
        if text.is_empty() {
            return;
        }
        shared.sequence += 1;
        let id = shared.sequence;
        let (intent, absorbed) = shared.tracker.observe(id, &text, Instant::now());
        if let Some(earlier) = absorbed
            && let Some(entry) = shared
                .output
                .segments
                .iter_mut()
                .find(|entry| entry.id == earlier)
        {
            entry.intent.superseded_by = Some(id);
        }
        if shared.output.segments.len() >= MAX_TRANSCRIPTS {
            shared.output.segments.pop_front();
        }
        shared.output.segments.push_back(Transcript {
            id,
            segment,
            text,
            original,
            latency_ms,
            intent,
        });
    }

    fn hearing(&self, session: u64, pending: Option<Pending>) {
        let mut shared = self.0.lock().unwrap();
        if shared.output.session_id == Some(session) && shared.output.pending != pending {
            shared.output.pending = pending;
        }
    }

    pub(crate) fn factory(&self) -> Arc<ConsumerFactory> {
        let speech = self.clone();
        Arc::new(move || {
            let (stats_consumer, stats) = DiscardConsumer::new();
            let model = speech.0.lock().unwrap().model.clone();
            let consumer: Box<dyn ChunkConsumer> = match model {
                Some(model) => Box::new(Consumer {
                    diagnostic: stats_consumer,
                    speech: speech.clone(),
                    state: None,
                    turn: Turn::with_vad(model.voice_detector()),
                    model,
                    text: String::new(),
                    segment: None,
                }),
                None => Box::new(stats_consumer),
            };
            (consumer, stats)
        })
    }
}

struct Consumer {
    diagnostic: DiscardConsumer,
    speech: Speech,
    model: Arc<Model>,
    state: Option<WhisperState>,
    turn: Turn,
    /// Latest transcription of the open turn.
    text: String,
    segment: Option<(u64, u32)>,
}

impl Consumer {
    /// Advances the turn up to `now`, after cutting the audio first if some was lost.
    fn advance(&mut self, now: Instant, lost: bool, cancel: &CancelToken) {
        let Some((session, segment)) = self.segment else {
            return;
        };
        let Self {
            speech,
            model,
            state,
            turn,
            ..
        } = self;
        let mut decode = |samples: &[f32]| {
            if cancel.is_cancelled() {
                return None;
            }
            let result = (|| {
                if state.is_none() {
                    *state = Some(model.state()?);
                }
                model.decode(state.as_mut().unwrap(), samples, cancel)
            })();
            let mut shared = speech.0.lock().unwrap();
            if shared.output.session_id == Some(session) && !cancel.is_cancelled() {
                shared.output.error = result.is_err().then_some("speechDecode");
            }
            result.ok()
        };
        let quiet = turn.quiet_for(Instant::now()).unwrap_or_default();
        let began = Instant::now();
        let update = if lost {
            turn.gap(&mut decode)
        } else {
            turn.tick(now, model.endpointing, &mut decode)
        };
        if cancel.is_cancelled() {
            return;
        }
        match update {
            Some(Update::Complete(text)) => {
                self.text.clear();
                let latency = (quiet + began.elapsed()).as_millis();
                let cleaned = self.model.clean(&text);
                self.speech
                    .finished(session, segment, cleaned, text, latency);
            }
            Some(Update::Partial(text)) => self.text = text,
            None => {}
        }
        let pending = self.turn.quiet_for(now).map(|quiet| Pending {
            text: self.model.clean(&self.text),
            waiting: quiet >= DECODE_AFTER,
        });
        if pending.is_none() {
            self.text.clear();
        }
        self.speech.hearing(session, pending);
    }

    /// Capture stopped with a turn open. Its words stay visible but belong to no live segment
    /// (0), so they are never sent automatically.
    fn interrupt(&mut self) {
        if let Some((session, _)) = self.segment {
            let original = std::mem::take(&mut self.text);
            self.speech
                .finished(session, 0, self.model.clean(&original), original, 0);
        }
        self.turn.reset();
        self.turn.forget_pending();
    }
}

impl Drop for Consumer {
    fn drop(&mut self) {
        self.interrupt();
    }
}

impl ChunkConsumer for Consumer {
    fn consume(&mut self, chunk: AudioChunk, cancel: &CancelToken) {
        let owner = Some((chunk.session, chunk.segment));
        if self.segment != owner {
            self.interrupt();
            self.segment = owner;
            self.speech.0.lock().unwrap().tracker.gap();
        }
        if chunk.discontinuity || chunk.loss_before {
            self.advance(chunk.captured_at, true, cancel);
        }
        self.turn.push(&chunk);
        self.advance(chunk.captured_at, false, cancel);
        self.diagnostic.consume(chunk, cancel);
    }

    fn idle(&mut self, cancel: &CancelToken) {
        if self.turn.active() {
            self.advance(Instant::now(), false, cancel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vocabulary_takes_names_and_keeps_the_glossary_when_space_runs_out() {
        let found: Vec<_> = technical_terms(
            "I BUILT APIs with NestJS, Node.js and C# in EDUCATION. Mail me@x.com. JWT, OAuth2.",
        )
        .collect();
        assert_eq!(found, ["APIs", "NestJS", "Node.js", "C#", "JWT", "OAuth2"]);

        let mut settings = Settings::default();
        settings.glossary = "conciliación bancaria, SAP".into();
        settings.profile.skills = "Redis, sap".into();
        assert_eq!(
            vocabulary(&settings, &[]),
            "Redis, conciliación bancaria, SAP"
        );
        settings.context_vocabulary = false;
        assert_eq!(vocabulary(&settings, &[]), "conciliación bancaria, SAP");

        settings.glossary = (0..200)
            .map(|n| format!("term{n}"))
            .collect::<Vec<_>>()
            .join(",");
        let capped = vocabulary(&settings, &[]);
        assert!(capped.len() <= MAX_VOCABULARY && capped.ends_with("term199"));
    }

    #[test]
    fn the_backend_is_cpu_unless_the_engine_says_it_used_a_graphics_backend() {
        assert_eq!(backend_in("whisper_backend_init_gpu: no GPU found"), "cpu");
        let found = "ggml_vulkan: Found 2 Vulkan devices:\n";
        assert_eq!(
            backend_in(&format!(
                "{found}whisper_model_load:      CPU total size =   147.37 MB"
            )),
            "cpu"
        );
        assert_eq!(
            backend_in(&format!(
                "{found}whisper_model_load:      Vulkan0 total size =   573.40 MB"
            )),
            "vulkan"
        );
        assert_eq!(
            backend_in("whisper_model_load:      CUDA0 total size =   573.40 MB"),
            "cuda"
        );
    }

    #[test]
    fn interventions_stay_inside_their_session_and_get_stable_ids() {
        let speech = Speech::default();
        speech.set_session(1, None);
        speech.hearing(
            1,
            Some(Pending {
                text: "¿Cómo".into(),
                waiting: false,
            }),
        );
        speech.finished(1, 1, "¿Cómo estás?".into(), String::new(), 5);
        speech.finished(2, 1, "otra sesión".into(), String::new(), 5);
        speech.finished(1, 1, String::new(), String::new(), 5);
        let snapshot = speech.snapshot(Some(1));
        assert!(snapshot.pending.is_none());
        assert_eq!(snapshot.segments.len(), 1);
        assert_eq!(snapshot.segments[0].id, 1);
        speech.set_session(2, None);
        speech.finished(1, 1, "tarde".into(), String::new(), 5);
        assert!(speech.snapshot(Some(2)).segments.is_empty());
    }

    /// Mono 16 kHz 16-bit WAV, as written by the corpus script.
    fn read_wav(path: &std::path::Path) -> Vec<f32> {
        let bytes = std::fs::read(path).unwrap();
        let data = bytes.windows(4).position(|id| id == b"data").unwrap() + 8;
        bytes[data..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0)
            .collect()
    }

    /// Deterministic white noise, so every configuration hears the same audio.
    fn add_noise(samples: &mut [f32], amplitude: f32) {
        let mut state = 0x2545_f491_u32;
        for sample in samples {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *sample += (state as f32 / u32::MAX as f32 - 0.5) * 2.0 * amplitude;
        }
    }

    fn corpus_audio(directory: &std::path::Path, item: &serde_json::Value) -> Vec<f32> {
        let mut samples = match item["silence"].as_f64() {
            Some(seconds) => vec![0.0; (seconds * f64::from(OUTPUT_RATE)) as usize],
            None => read_wav(&directory.join(format!("{}.wav", item["id"].as_str().unwrap()))),
        };
        if let Some(noise) = item["noise"].as_f64() {
            add_noise(&mut samples, noise as f32);
        }
        let rate = f64::from(OUTPUT_RATE);
        for (index, sample) in samples.iter_mut().enumerate() {
            let t = index as f64 / rate;
            if let Some(level) = item["music"].as_f64() {
                // A sustained chord with a slow swell: loud, tonal and not speech.
                let chord: f64 = [220.0, 277.2, 329.6]
                    .iter()
                    .map(|hz| (std::f64::consts::TAU * hz * t).sin())
                    .sum();
                *sample += (level * chord / 3.0 * (0.7 + 0.3 * (t * 0.8).sin())) as f32;
            }
            if let Some(level) = item["wobble"].as_f64() {
                // Noise whose loudness swings between near silence and `level`.
                let mut hash = (index as u32).wrapping_mul(2_654_435_761) ^ 0x9e37_79b9;
                hash ^= hash >> 15;
                let unit = f64::from(hash % 2001) / 1000.0 - 1.0;
                *sample += (level * unit * (0.5 + 0.5 * (t * 4.4).sin())) as f32;
            }
        }
        samples
    }

    /// Drops the padding around synthesized speech, so that scenario pauses are exact.
    fn trimmed(samples: &[f32]) -> &[f32] {
        let loud = |sample: &f32| sample.abs() > 0.02;
        match (
            samples.iter().position(loud),
            samples.iter().rposition(loud),
        ) {
            (Some(first), Some(last)) => &samples[first..=last],
            _ => samples,
        }
    }

    /// Feeds each corpus scenario through the turn detector and Whisper at audio speed (on a
    /// simulated clock) and reports how many interventions it produced and how late.
    #[test]
    #[ignore = "needs the local corpus and Whisper weights"]
    fn stt_endpointing() {
        use crate::pipeline::CHUNK_SAMPLES;
        use std::time::Duration;
        let setting = |name: &str| std::env::var(name).unwrap_or_default();
        let directory = PathBuf::from(setting("VOZVI_STT_CORPUS"));
        let corpus: serde_json::Value = serde_json::from_str(include_str!(
            "../../scripts/audio-validation/stt-corpus.json"
        ))
        .unwrap();
        let glossary = corpus["glossary"].as_str().unwrap();
        let model = Model::load(
            &setting("VOZVI_STT_MODEL"),
            Language::Es,
            glossary,
            setting("VOZVI_STT_GPU") == "1",
        )
        .unwrap();
        let mut state = model.context.create_state().unwrap();
        let item = |id: &str| {
            corpus["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["id"] == id)
                .cloned()
                .unwrap_or_else(|| serde_json::json!({ "id": id }))
        };
        for mode in [
            Endpointing::Fast,
            Endpointing::Balanced,
            Endpointing::Accurate,
        ] {
            for scenario in corpus["scenarios"].as_array().unwrap() {
                let mut samples = Vec::new();
                for step in scenario["play"].as_array().unwrap() {
                    match step.as_u64() {
                        Some(millis) => samples.extend(vec![0.0; millis as usize * 16]),
                        None => {
                            let clip = item(step.as_str().unwrap());
                            let audio = corpus_audio(&directory, &clip);
                            let quiet = clip["silence"].is_number();
                            samples.extend_from_slice(if quiet { &audio } else { trimmed(&audio) });
                        }
                    }
                }
                samples.extend(vec![0.0; 16 * 8000]);
                let detector = match setting("VOZVI_STT_VAD").as_str() {
                    "" => None,
                    threshold => Vad::load(
                        &PathBuf::from(setting("VOZVI_STT_VAD_MODEL")),
                        threshold.parse().unwrap(),
                    ),
                };
                let mut turn = Turn::with_vad(detector);
                let mut now = Instant::now();
                let mut done = Vec::new();
                let mut decode_ms = 0;
                let mut decodes = 0;
                for (seq, part) in samples.as_chunks::<CHUNK_SAMPLES>().0.iter().enumerate() {
                    now += Duration::from_millis(20);
                    turn.push(&AudioChunk {
                        session: 1,
                        segment: 1,
                        seq: seq as u64,
                        sample_rate: OUTPUT_RATE,
                        start_sample: 0,
                        source_frames_end: 0,
                        captured_at: now,
                        discontinuity: false,
                        loss_before: false,
                        samples: part.to_vec(),
                    });
                    let quiet = turn.quiet_for(now).unwrap_or_default().as_millis();
                    let update = turn.tick(now, mode, |audio| {
                        let began = Instant::now();
                        let text = model.decode(&mut state, audio, &CancelToken::default());
                        decode_ms = began.elapsed().as_millis();
                        decodes += 1;
                        text.ok()
                    });
                    if let Some(Update::Complete(text)) = update
                        && !text.is_empty()
                    {
                        // The decision cannot arrive before the transcription is ready.
                        let latency = quiet.max(DECODE_AFTER.as_millis() + decode_ms);
                        done.push((latency, text));
                    }
                }
                println!(
                    "TURNS\t{mode:?}\t{}\t{}\t{}\t{decodes}\t{}",
                    scenario["name"].as_str().unwrap(),
                    scenario["turns"],
                    done.len(),
                    done.iter()
                        .map(|(latency, text)| format!("[{latency} ms] {text}"))
                        .collect::<Vec<_>>()
                        .join(" || ")
                );
            }
        }
    }

    /// Decode time of one pause-triggered transcription as the open turn grows, since every pause
    /// transcribes the whole buffer. Driven by VOZVI_STT_MODEL and the rendered corpus.
    #[test]
    #[ignore = "needs the local corpus and Whisper weights"]
    fn stt_scaling() {
        let setting = |name: &str| std::env::var(name).unwrap_or_default();
        let directory = PathBuf::from(setting("VOZVI_STT_CORPUS"));
        let corpus: serde_json::Value = serde_json::from_str(include_str!(
            "../../scripts/audio-validation/stt-corpus.json"
        ))
        .unwrap();
        let prompt = corpus["vocabularies"]["list14"].as_str().unwrap();
        let model = Model::load(
            &setting("VOZVI_STT_MODEL"),
            Language::Es,
            prompt,
            setting("VOZVI_STT_GPU") == "1",
        )
        .unwrap();
        let mut state = model.context.create_state().unwrap();
        let clips: Vec<Vec<f32>> = corpus["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["group"] == "reported" && item["lang"] == "es")
            .map(|item| trimmed(&corpus_audio(&directory, item)).to_vec())
            .collect();
        let rate = OUTPUT_RATE as usize;
        model
            .decode(&mut state, &vec![0.0; rate], &CancelToken::default())
            .unwrap();
        for seconds in [5, 10, 15, 20, 25, 30] {
            let mut samples = Vec::new();
            let mut next = 0;
            while samples.len() < seconds * rate {
                samples.extend_from_slice(&clips[next % clips.len()]);
                samples.extend(vec![0.0; rate / 2]);
                next += 1;
            }
            samples.truncate(seconds * rate);
            let mut times = Vec::new();
            for _ in 0..3 {
                let began = Instant::now();
                let text = model
                    .decode(&mut state, &samples, &CancelToken::default())
                    .unwrap();
                times.push((began.elapsed().as_millis(), text.len()));
            }
            println!("SCALE\t{seconds}\t{times:?}");
        }
    }

    /// Prints one transcription per corpus clip. Driven by scripts/audio-validation/stt-bench.py.
    #[test]
    #[ignore = "needs the local corpus and Whisper weights"]
    fn stt_benchmark() {
        let setting = |name: &str| std::env::var(name).unwrap_or_default();
        let directory = PathBuf::from(setting("VOZVI_STT_CORPUS"));
        let corpus: serde_json::Value = serde_json::from_str(include_str!(
            "../../scripts/audio-validation/stt-corpus.json"
        ))
        .unwrap();
        let prompt = corpus["vocabularies"][setting("VOZVI_STT_PROMPT").as_str()]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let beam: i32 = setting("VOZVI_STT_BEAM").parse().unwrap_or(5);
        for (language, code) in [(Language::Es, "es"), (Language::En, "en")] {
            let loading = Instant::now();
            let mut model = Model::load(
                &setting("VOZVI_STT_MODEL"),
                language,
                &prompt,
                setting("VOZVI_STT_GPU") == "1",
            )
            .unwrap();
            if beam != 5 {
                model.params = {
                    let mut params = FullParams::new(SamplingStrategy::BeamSearch {
                        beam_size: beam,
                        patience: -1.0,
                    });
                    params.set_n_threads(6);
                    params.set_language(Some(code));
                    params.set_no_context(true);
                    if !prompt.is_empty() {
                        params.set_initial_prompt(&prompt);
                    }
                    params
                };
            }
            for line in ENGINE_LOG.lock().unwrap().lines() {
                let lower = line.to_lowercase();
                if lower.contains("backend") || lower.contains("gpu") || lower.contains("vulkan") {
                    println!("ENGINE\t{}", line.trim());
                }
            }
            let mut state = model.context.create_state().unwrap();
            println!(
                "LOAD\t{code}\t{}\t{}",
                loading.elapsed().as_millis(),
                model.backend
            );
            // The first decode pays one-time setup costs; it is reported apart.
            let warmup = Instant::now();
            model
                .decode(&mut state, &vec![0.0; 16_000], &CancelToken::default())
                .unwrap();
            println!("WARMUP\t{code}\t{}", warmup.elapsed().as_millis());
            for item in corpus["items"].as_array().unwrap() {
                if item["lang"] != code {
                    continue;
                }
                let samples = corpus_audio(&directory, item);
                let began = Instant::now();
                let text = model
                    .decode(&mut state, &samples, &CancelToken::default())
                    .unwrap();
                println!(
                    "RESULT\t{}\t{}\t{}\t{}\t{}",
                    item["id"].as_str().unwrap(),
                    began.elapsed().as_millis(),
                    samples.len() * 1000 / OUTPUT_RATE as usize,
                    text,
                    model.clean(&text)
                );
            }
        }
    }

    /// What Whisper itself reports on audio with no speech in it, next to real speech, to decide
    /// which signals can separate an invented sentence from a spoken one. Prints a table; asserts
    /// nothing. Needs the corpus (`stt-corpus.ps1`) and a model.
    #[test]
    #[ignore = "needs the local corpus and Whisper weights"]
    fn stt_signals() {
        let setting = |name: &str| std::env::var(name).unwrap_or_default();
        let directory = PathBuf::from(setting("VOZVI_STT_CORPUS"));
        let model = Model::load(
            &setting("VOZVI_STT_MODEL"),
            Language::Es,
            "",
            setting("VOZVI_STT_GPU") == "1",
        )
        .unwrap();
        let mut state = model.context.create_state().unwrap();
        let mut seed = 12345u32;
        let mut noise = |amplitude: f32, seconds: usize| -> Vec<f32> {
            (0..16_000 * seconds)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    ((seed >> 8) as f32 / 8_388_608.0 - 1.0) * amplitude
                })
                .collect()
        };
        let tone = |hz: f32, seconds: usize| -> Vec<f32> {
            (0..16_000 * seconds)
                .map(|n| 0.2 * (2.0 * std::f32::consts::PI * hz * n as f32 / 16_000.0).sin())
                .collect()
        };
        let speech = read_wav(&directory.join("es-full-stack-spoken.wav"));
        let mut cases: Vec<(String, Vec<f32>)> = vec![
            ("silence 5 s".into(), vec![0.0; 80_000]),
            ("noise 0.005".into(), noise(0.005, 5)),
            ("noise 0.05".into(), noise(0.05, 5)),
            ("noise 0.3".into(), noise(0.3, 5)),
            ("tone 440 Hz".into(), tone(440.0, 5)),
            (
                "tone chord".into(),
                tone(220.0, 5)
                    .iter()
                    .zip(tone(330.0, 5))
                    .map(|(a, b)| a + b)
                    .collect(),
            ),
            ("speech first 0.3 s".into(), speech[..4_800].to_vec()),
            ("speech first 0.6 s".into(), speech[..9_600].to_vec()),
        ];
        let mut padded = speech.clone();
        padded.extend(vec![0.0; 48_000]);
        cases.push(("speech + 3 s silence".into(), padded));
        for name in [
            "es-reported-music",
            "es-reported-noisy",
            "es-pause",
            "en-nestjs",
            "es-postgres-spoken",
        ] {
            cases.push((
                name.into(),
                read_wav(&directory.join(format!("{name}.wav"))),
            ));
        }
        eprintln!(
            "{:<24} {:>7} {:>8} {:>8}  text",
            "case", "no_sp", "tok_p", "min_tok"
        );
        for (name, samples) in cases {
            let decoded = state.full(model.params.clone(), &samples);
            if decoded.is_err() {
                eprintln!("{name:<24} decode failed");
                continue;
            }
            let mut any = false;
            for segment in state.as_iter() {
                any = true;
                let tokens: Vec<f32> = (0..segment.n_tokens())
                    .filter_map(|index| segment.get_token(index))
                    .filter(|token| token.token_id() < 50_257 + 1)
                    .map(|token| token.token_probability())
                    .collect();
                let mean = tokens.iter().sum::<f32>() / tokens.len().max(1) as f32;
                let min = tokens.iter().copied().fold(1.0, f32::min);
                eprintln!(
                    "{name:<24} {:>7.3} {:>8.3} {:>8.3}  {}",
                    segment.no_speech_probability(),
                    mean,
                    min,
                    segment.to_str_lossy().unwrap_or_default().trim()
                );
            }
            if !any {
                eprintln!("{name:<24} (no segment)");
            }
        }
    }

    /// Is anything Whisper hears dropped? Runs the real decode path on silence, noise, the outro
    /// caption actually spoken, plain and technical speech, each at several gains, and asserts
    /// that every speech clip yields text. (A phrase filter for outro captions was removed after
    /// this showed it dropped only real speech: see docs/SPEECH_RECOGNITION.md.)
    /// `outro-clips.ps1` and `stt-corpus.ps1` make the clips.
    #[test]
    #[ignore = "needs the local corpus and Whisper weights"]
    fn stt_outro_eval() {
        let setting = |name: &str| std::env::var(name).unwrap_or_default();
        let clips = PathBuf::from(setting("VOZVI_STT_OUTRO"));
        let corpus = PathBuf::from(setting("VOZVI_STT_CORPUS"));
        let model = Model::load(
            &setting("VOZVI_STT_MODEL"),
            Language::Es,
            "",
            setting("VOZVI_STT_GPU") == "1",
        )
        .unwrap();
        let mut state = model.context.create_state().unwrap();
        let cancel = CancelToken::default();
        let mut seed = 777u32;
        let mut noise = |amplitude: f32, seconds: usize| -> Vec<f32> {
            (0..16_000 * seconds)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    ((seed >> 8) as f32 / 8_388_608.0 - 1.0) * amplitude
                })
                .collect()
        };
        let mut cases: Vec<(String, bool, Vec<f32>)> = vec![
            ("silence 5 s".into(), false, vec![0.0; 80_000]),
            ("noise 0.005".into(), false, noise(0.005, 5)),
            ("noise 0.02".into(), false, noise(0.02, 5)),
            ("noise 0.05".into(), false, noise(0.05, 5)),
        ];
        let mut padded = read_wav(&clips.join("es-outro-spoken.wav"));
        padded.extend(vec![0.0; 80_000]);
        cases.push(("es-outro-spoken + 5 s silence".into(), true, padded));
        for (directory, name) in [
            (&clips, "es-outro-spoken"),
            (&clips, "en-outro-spoken"),
            (&clips, "es-chat-plain"),
            (&clips, "en-chat-plain"),
            (&corpus, "en-nestjs"),
            (&corpus, "es-postgres-spoken"),
            (&corpus, "es-reported-music"),
            (&corpus, "es-reported-noisy"),
            (&corpus, "es-reported-wobble"),
        ] {
            let samples = read_wav(&directory.join(format!("{name}.wav")));
            for gain in [1.0f32, 0.1, 0.03, 0.01] {
                cases.push((
                    format!("{name} x{gain}"),
                    true,
                    samples.iter().map(|sample| sample * gain).collect(),
                ));
            }
        }
        eprintln!("{:<34} {:>6} {:<8} text", "case", "rms", "kept");
        let mut lost = Vec::new();
        for (name, speech, samples) in cases {
            let level =
                (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt();
            let kept = model
                .decode(&mut state, &samples, &cancel)
                .unwrap_or_default();
            if speech && kept.is_empty() {
                lost.push(name.clone());
            }
            eprintln!(
                "{name:<34} {level:>6.4} {:<8} {kept}",
                if kept.is_empty() { "nothing" } else { "text" },
            );
        }
        assert!(lost.is_empty(), "speech was dropped: {lost:?}");
    }
}
