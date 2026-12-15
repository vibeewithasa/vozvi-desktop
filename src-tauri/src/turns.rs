//! Turns audio chunks into whole interventions. A pause only makes a turn pending; it is
//! complete after a longer silence, and speech resumed before then belongs to the same turn.
//! Every pause re-transcribes all of the turn's audio, so fragments never overlap or lose the
//! words around the pause.

use crate::pipeline::queue::AudioChunk;
use crate::pipeline::{CHUNK_SAMPLES, OUTPUT_RATE};
use crate::vad::Vad;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How long a silence ends an intervention.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Endpointing {
    Fast,
    #[default]
    Balanced,
    Accurate,
}

impl Endpointing {
    pub fn silence(self) -> Duration {
        Duration::from_millis(match self {
            Self::Fast => 1100,
            Self::Balanced => 1800,
            Self::Accurate => 2800,
        })
    }
}

/// Silence after which the audio heard so far is transcribed, ahead of the decision to close.
pub const DECODE_AFTER: Duration = Duration::from_millis(600);
/// Added to the silence window when the sentence is visibly unfinished.
pub const UNFINISHED_EXTRA: Duration = Duration::from_millis(1500);
const MAX_TURN: Duration = Duration::from_secs(60);
/// Whisper reads 30 s at a time; longer turns keep the text so far and start a new buffer.
const MAX_SAMPLES: usize = OUTPUT_RATE as usize * 25;
const MIN_VOICED: usize = OUTPUT_RATE as usize * 240 / 1000;
/// Consecutive voiced audio needed to count as speech, so that a click does not extend a turn.
const MIN_RUN: usize = OUTPUT_RATE as usize * 100 / 1000;
/// Silence kept in the buffer after speech, and audio kept before speech returns.
const TAIL: Duration = Duration::from_millis(1000);
const PREROLL: usize = CHUNK_SAMPLES * 15;
// Without a voice model, energy over an adaptive noise floor stands in for it: music or loud
// changing noise can then keep a turn open until MAX_TURN.
const VOICE_RMS: f32 = 0.003;
/// Speech must stand this far above the quietest recent chunk.
const FLOOR_RATIO: f32 = 2.5;
/// The threshold never rises above this, so loud surroundings cannot deafen the detector.
const MAX_VOICE_RMS: f32 = 0.03;
/// Chunks (3 s) over which the noise floor is measured.
const FLOOR_CHUNKS: usize = 150;

#[derive(Debug, PartialEq)]
pub enum Update {
    /// Text of the turn so far; more speech may follow.
    Partial(String),
    /// The turn ended. Empty when nothing intelligible was said.
    Complete(String),
}

/// Chunks labeled together by the voice model (200 ms): a larger batch is cheaper, a smaller one
/// answers sooner.
const VAD_BATCH: usize = 10;

#[derive(Default)]
pub struct Turn {
    /// Voice model; the loudness test above decides when there is none.
    vad: Option<Vad>,
    /// Chunks waiting for the voice model's label.
    held: Vec<(Instant, Vec<f32>)>,
    /// Loudness of recent chunks, kept across turns to follow the background noise.
    levels: VecDeque<f32>,
    audio: Vec<f32>,
    lead: VecDeque<f32>,
    voiced: usize,
    run: usize,
    /// Text of audio already released from the buffer.
    prefix: String,
    text: String,
    /// The buffer holds speech that has not been transcribed.
    stale: bool,
    started: Option<Instant>,
    last_voice: Option<Instant>,
}

impl Turn {
    pub fn with_vad(vad: Option<Vad>) -> Self {
        Self {
            vad,
            ..Self::default()
        }
    }

    pub fn push(&mut self, chunk: &AudioChunk) {
        let Some(vad) = self.vad.as_mut() else {
            return self.accept(chunk.captured_at, &chunk.samples, None);
        };
        vad.extend(&chunk.samples);
        self.held.push((chunk.captured_at, chunk.samples.clone()));
        if self.held.len() >= VAD_BATCH {
            self.label_held();
        }
    }

    /// Hands the waiting chunks on with the voice model's verdict, or by loudness if it failed.
    fn label_held(&mut self) {
        let held = std::mem::take(&mut self.held);
        let sizes: Vec<usize> = held.iter().map(|(_, samples)| samples.len()).collect();
        let labels = self.vad.as_mut().and_then(|vad| vad.label(&sizes));
        if labels.is_none() {
            self.vad = None;
        }
        for (index, (at, samples)) in held.iter().enumerate() {
            self.accept(*at, samples, labels.as_ref().map(|labels| labels[index]));
        }
    }

    /// Drops audio that was never labeled, when the audio it belonged to is gone.
    pub fn forget_pending(&mut self) {
        self.held.clear();
        if let Some(vad) = self.vad.as_mut() {
            vad.forget();
        }
    }

    /// `voice` is the voice model's verdict for the chunk; without one the loudness decides.
    fn accept(&mut self, at: Instant, samples: &[f32], voice: Option<bool>) {
        let energy: f32 = samples.iter().map(|sample| sample * sample).sum();
        let level = (energy / samples.len().max(1) as f32).sqrt();
        if self.levels.len() == FLOOR_CHUNKS {
            self.levels.pop_front();
        }
        self.levels.push_back(level);
        let floor = self.levels.iter().copied().fold(f32::MAX, f32::min);
        let voiced = voice.unwrap_or(level > (floor * FLOOR_RATIO).clamp(VOICE_RMS, MAX_VOICE_RMS));
        self.run = if voiced { self.run + samples.len() } else { 0 };
        let speech = self.run >= MIN_RUN;
        let recent = self
            .last_voice
            .is_some_and(|time| at.saturating_duration_since(time) <= TAIL);
        if speech {
            if !recent && self.run - samples.len() < MIN_RUN {
                // The start of this run was heard before it counted as speech.
                self.voiced += self.run - samples.len();
            }
            self.started.get_or_insert(at);
            self.last_voice = Some(at);
            self.stale = true;
        }
        if speech || recent {
            self.audio.extend(self.lead.drain(..));
            self.audio.extend_from_slice(samples);
            if voiced {
                self.voiced += samples.len();
            }
        } else {
            self.lead.extend(samples.iter().copied());
            if self.lead.len() > PREROLL {
                self.lead.drain(..self.lead.len() - PREROLL);
            }
        }
    }

    pub fn active(&self) -> bool {
        self.last_voice.is_some()
    }

    /// Time since the last speech of the open turn.
    pub fn quiet_for(&self, now: Instant) -> Option<Duration> {
        self.last_voice
            .map(|time| now.saturating_duration_since(time))
    }

    /// Advances the turn. `decode` returns `None` when transcription failed or was cancelled.
    pub fn tick(
        &mut self,
        now: Instant,
        mode: Endpointing,
        decode: impl FnOnce(&[f32]) -> Option<String>,
    ) -> Option<Update> {
        let quiet = self.quiet_for(now)?;
        let window = if unfinished(&self.text) {
            mode.silence() + UNFINISHED_EXTRA
        } else {
            mode.silence()
        };
        let over = self
            .started
            .is_some_and(|time| now.saturating_duration_since(time) >= MAX_TURN);
        let full = self.audio.len() >= MAX_SAMPLES;
        if self.stale && (quiet >= DECODE_AFTER || full || over) {
            if self.prefix.is_empty() && self.voiced < MIN_VOICED && !full && !over {
                // A noise too short to be a word; forget it once the turn would have ended.
                if quiet >= mode.silence() {
                    self.reset();
                }
                return None;
            }
            self.transcribe(decode);
            if full {
                self.release();
            }
            return Some(if over {
                Update::Complete(self.finish())
            } else {
                Update::Partial(self.text.clone())
            });
        }
        (!self.stale && (quiet >= window || over)).then(|| Update::Complete(self.finish()))
    }

    /// Audio was lost or the source jumped: keep the words heard so far and start a new buffer,
    /// so that the two sides are never transcribed as continuous speech.
    pub fn gap(&mut self, decode: impl FnOnce(&[f32]) -> Option<String>) -> Option<Update> {
        if !self.held.is_empty() {
            self.label_held();
        }
        if let Some(vad) = self.vad.as_mut() {
            vad.forget();
        }
        if !self.active() {
            self.lead.clear();
            return None;
        }
        let changed = self.stale && self.voiced >= MIN_VOICED;
        if changed {
            self.transcribe(decode);
        }
        self.release();
        self.lead.clear();
        changed.then(|| Update::Partial(self.text.clone()))
    }

    pub fn reset(&mut self) {
        *self = Self {
            levels: std::mem::take(&mut self.levels),
            vad: self.vad.take(),
            held: std::mem::take(&mut self.held),
            ..Self::default()
        };
    }

    fn transcribe(&mut self, decode: impl FnOnce(&[f32]) -> Option<String>) {
        self.stale = false;
        if let Some(heard) = decode(&self.audio) {
            self.text = format!("{} {}", self.prefix, heard.trim())
                .trim()
                .to_owned();
        }
    }

    fn release(&mut self) {
        self.prefix.clone_from(&self.text);
        self.audio.clear();
        self.voiced = 0;
        self.stale = false;
    }

    fn finish(&mut self) -> String {
        let text = std::mem::take(&mut self.text);
        self.reset();
        text
    }
}

/// Words after which a Spanish or English sentence cannot end.
const CONNECTORS: &str = "y o u e ni pero que de del con para por en la el los las un una unos unas al a \
como si porque además entonces usando sobre entre sin cuando donde mi tu su and or but the an with to \
of for in on because also then using if like between without when where my your their";

/// True when the text visibly expects more words.
pub fn unfinished(text: &str) -> bool {
    let asked = text.trim_end().ends_with('?');
    let text = text.trim_end_matches(['?', '!', '"', '»', ' ']);
    if text.ends_with("...") || text.ends_with('…') || text.ends_with([',', ':', '-']) {
        return true;
    }
    let last = text
        .trim_end_matches('.')
        .rsplit(|character: char| !character.is_alphanumeric())
        .next()
        .unwrap_or_default()
        .to_lowercase();
    // English questions often end in a preposition: "What are you working on?"
    if asked
        && "on to of for in with about"
            .split(' ')
            .any(|word| word == last)
    {
        return false;
    }
    CONNECTORS
        .split_whitespace()
        .any(|connector| connector == last)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHUNK: Duration = Duration::from_millis(20);

    fn chunk(at: Instant, level: f32) -> AudioChunk {
        AudioChunk {
            session: 1,
            segment: 1,
            seq: 0,
            sample_rate: OUTPUT_RATE,
            start_sample: 0,
            source_frames_end: 0,
            captured_at: at,
            discontinuity: false,
            loss_before: false,
            samples: vec![level; CHUNK_SAMPLES],
        }
    }

    /// Plays `(milliseconds, is_speech)` steps and returns the completed turns with the silence
    /// that closed each one. Each decode reports the next text of `heard`, repeating the last.
    fn play(mode: Endpointing, steps: &[(u64, bool)], heard: &[&str]) -> Vec<(String, u64)> {
        let mut turn = Turn::default();
        let mut now = Instant::now();
        let mut decodes = 0;
        let mut done = Vec::new();
        let tail = [(10_000, false)];
        for &(millis, speech) in steps.iter().chain(&tail) {
            for _ in 0..millis / 20 {
                now += CHUNK;
                turn.push(&chunk(now, if speech { 0.05 } else { 0.0 }));
                let quiet = turn.quiet_for(now);
                if let Some(Update::Complete(text)) = turn.tick(now, mode, |_| {
                    decodes += 1;
                    Some(heard[decodes.min(heard.len()) - 1].to_owned())
                }) {
                    done.push((text, quiet.unwrap().as_millis() as u64));
                }
            }
        }
        done
    }

    #[test]
    fn short_pauses_stay_in_one_turn_and_long_ones_split() {
        for pause in [500, 1000, 1500] {
            let turns = play(
                Endpointing::Balanced,
                &[(1500, true), (pause, false), (1500, true)],
                &["¿Cómo protegerías la API?"],
            );
            assert_eq!(turns.len(), 1, "pause of {pause} ms");
            assert_eq!(turns[0].1, 1800);
        }
        let turns = play(
            Endpointing::Balanced,
            &[(1500, true), (4000, false), (1500, true)],
            &["¿Qué es JWT?", "¿Qué es OAuth?"],
        );
        assert_eq!(
            turns.iter().map(|turn| &turn.0[..]).collect::<Vec<_>>(),
            ["¿Qué es JWT?", "¿Qué es OAuth?"]
        );
    }

    #[test]
    fn each_mode_closes_after_its_own_silence() {
        for (mode, millis) in [
            (Endpointing::Fast, 1100),
            (Endpointing::Balanced, 1800),
            (Endpointing::Accurate, 2800),
        ] {
            let turns = play(mode, &[(1000, true)], &["Explica OAuth."]);
            assert_eq!(turns, [("Explica OAuth.".to_owned(), millis)]);
        }
    }

    #[test]
    fn an_unfinished_sentence_waits_longer_and_keeps_its_start() {
        let turns = play(
            Endpointing::Balanced,
            &[(2000, true), (2500, false), (1000, true)],
            &[
                "¿Cómo protegerías una API y",
                "¿Cómo protegerías una API y renovarías tokens?",
            ],
        );
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].0, "¿Cómo protegerías una API y renovarías tokens?");
        for text in [
            "usando JWT con",
            "una API,",
            "and then...",
            "¿Y la API de...?",
        ] {
            assert!(unfinished(text), "{text}");
        }
        for text in [
            "¿Qué es JWT?",
            "Explain React.",
            "Tell me about your API",
            "What are you working on?",
        ] {
            assert!(!unfinished(text), "{text}");
        }
    }

    #[test]
    fn silence_clicks_and_noise_blips_never_open_a_turn() {
        assert!(play(Endpointing::Fast, &[(3000, false)], &["ghost"]).is_empty());
        assert!(
            play(
                Endpointing::Fast,
                &[(60, true), (800, false), (160, true)],
                &["ghost"]
            )
            .is_empty()
        );
    }

    #[test]
    fn steady_background_noise_neither_opens_nor_prolongs_a_turn() {
        let mut turn = Turn::default();
        let mut now = Instant::now();
        let mut closed = Vec::new();
        for (millis, level) in [(2000, 0.01), (1500, 0.08), (3000, 0.01)] {
            for _ in 0..millis / 20 {
                now += CHUNK;
                turn.push(&chunk(now, level));
                if let Some(Update::Complete(text)) =
                    turn.tick(now, Endpointing::Balanced, |_| Some("una pregunta?".into()))
                {
                    closed.push(text);
                }
            }
            if level < 0.02 && closed.is_empty() {
                assert!(!turn.active());
            }
        }
        assert_eq!(closed, ["una pregunta?"]);
    }

    #[test]
    fn long_speech_and_lost_audio_keep_the_words_already_heard() {
        let turns = play(
            Endpointing::Balanced,
            &[(27_000, true)],
            &["primera parte", "segunda parte"],
        );
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].0, "primera parte segunda parte");

        let mut turn = Turn::default();
        let mut now = Instant::now();
        for _ in 0..50 {
            now += CHUNK;
            turn.push(&chunk(now, 0.05));
        }
        assert_eq!(
            turn.gap(|_| Some("antes del corte".into())),
            Some(Update::Partial("antes del corte".into()))
        );
        for _ in 0..50 {
            now += CHUNK;
            turn.push(&chunk(now, 0.05));
        }
        assert_eq!(
            turn.tick(now + DECODE_AFTER, Endpointing::Fast, |_| Some(
                "y después".into()
            )),
            Some(Update::Partial("antes del corte y después".into()))
        );
    }

    #[test]
    fn a_failed_transcription_is_not_retried_in_a_loop() {
        let mut turn = Turn::default();
        let now = Instant::now();
        for index in 0..30 {
            turn.push(&chunk(now + CHUNK * index, 0.05));
        }
        let later = now + CHUNK * 30 + DECODE_AFTER;
        assert_eq!(
            turn.tick(later, Endpointing::Fast, |_| None),
            Some(Update::Partial(String::new()))
        );
        assert_eq!(
            turn.tick(later, Endpointing::Fast, |_| panic!("retried")),
            None
        );
    }
}
