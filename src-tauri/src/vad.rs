//! Voice activity detection with the Silero model that whisper.cpp ships. It only says which
//! stretches of audio contain voice; deciding that a question is over stays with `turns`.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use whisper_rs::{WhisperVadContext, WhisperVadContextParams};

/// Silero reads 512-sample frames (32 ms at 16 kHz).
const FRAME: usize = 512;
/// Audio the model sees on each call. It keeps no state between calls, so a call needs a little
/// context before the chunks it labels.
const WINDOW: usize = 16_000;

/// File name of the model (Silero v5.1.2, MIT, from the official ggml-org/whisper-vad release).
pub const MODEL_FILE: &str = "ggml-silero-v5.1.2.bin";

/// How readily quiet or unclear sounds count as voice.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Sensitivity {
    Low,
    #[default]
    Normal,
    High,
}

impl Sensitivity {
    pub fn threshold(self) -> f32 {
        match self {
            Self::Low => 0.65,
            Self::Normal => 0.5,
            Self::High => 0.35,
        }
    }
}

/// The voice model, searched like the speech models (see `models`), starting beside `speech_model`.
pub fn find_model(speech_model: &Path) -> Option<PathBuf> {
    crate::models::find(MODEL_FILE, Some(speech_model))
}

pub struct Vad {
    context: WhisperVadContext,
    history: VecDeque<f32>,
    /// Probability above which a frame counts as voice.
    threshold: f32,
}

impl Vad {
    /// `threshold` is the speech probability that counts as voice; Silero's default is 0.5.
    pub fn load(path: &Path, threshold: f32) -> Option<Self> {
        let mut parameters = WhisperVadContextParams::new();
        parameters.set_n_threads(1);
        parameters.set_use_gpu(false);
        let context = WhisperVadContext::new(path.to_str()?, parameters).ok()?;
        Some(Self {
            context,
            history: VecDeque::new(),
            threshold,
        })
    }

    /// Adds audio that is not labeled yet (or that was labeled and only serves as context).
    pub fn extend(&mut self, samples: &[f32]) {
        self.history.extend(samples.iter().copied());
        if self.history.len() > WINDOW {
            self.history.drain(..self.history.len() - WINDOW);
        }
    }

    pub fn forget(&mut self) {
        self.history.clear();
    }

    /// Whether each of the newest `sizes.len()` chunks (of the given lengths, oldest first)
    /// holds voice. `None` when the model could not run, so the caller can fall back.
    pub fn label(&mut self, sizes: &[usize]) -> Option<Vec<bool>> {
        let window: Vec<f32> = self.history.iter().copied().collect();
        if window.len() < FRAME {
            return Some(vec![false; sizes.len()]);
        }
        self.context.detect_speech(&window).ok()?;
        let probabilities = self.context.probabilities();
        let mut end = window.len();
        let mut labels = Vec::with_capacity(sizes.len());
        for size in sizes.iter().rev() {
            let start = end.saturating_sub(*size);
            // A frame belongs to the chunk it overlaps; the last partial frame is not scored.
            let first = (start / FRAME).min(probabilities.len().saturating_sub(1));
            let last = (end.saturating_sub(1) / FRAME).min(probabilities.len().saturating_sub(1));
            labels.push(
                probabilities
                    .get(first..=last)
                    .is_some_and(|frames| frames.iter().any(|p| *p > self.threshold)),
            );
            end = start;
        }
        labels.reverse();
        Some(labels)
    }
}
