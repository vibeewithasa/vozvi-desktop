//! Stateful streaming sample-rate conversion of mono f32 audio.
//!
//! Uses the `rubato` FFT resampler (MIT OR Apache-2.0): a synchronous, windowed
//! (Blackman-Harris) FFT resampler with anti-aliasing built in. Input of any packet size is
//! accumulated into the resampler's fixed input chunk, so results do not depend on how
//! Windows slices the stream. When the rates are equal the data passes through untouched.
//!
//! Latency: the output is aligned to the input by discarding the resampler's initial
//! group delay (`output_delay`), so the stream's *algorithmic latency* is the time needed
//! to collect one input chunk plus that delay; see `latency_ms`.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

pub struct StreamResampler {
    inner: Option<Fft<f32>>,
    pending: Vec<f32>,
    scratch: Vec<f32>,
    /// Initial output frames still to discard to align output with input.
    skip: usize,
    delay_frames: usize,
    in_rate: u32,
    out_rate: u32,
    input_total: u64,
    output_total: u64,
}

impl StreamResampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Result<Self, String> {
        if in_rate == 0 || out_rate == 0 {
            return Err("sample rates must be non-zero".into());
        }
        let (inner, scratch, delay) = if in_rate == out_rate {
            (None, Vec::new(), 0)
        } else {
            // About 10 ms of input per processing step keeps the delay low.
            let chunk = (in_rate as usize / 100).max(1);
            let r = Fft::<f32>::new(
                in_rate as usize,
                out_rate as usize,
                chunk,
                1,
                FixedSync::Input,
            )
            .map_err(|e| format!("cannot create the resampler: {e}"))?;
            let delay = r.output_delay();
            let scratch = vec![0.0; r.output_frames_max()];
            (Some(r), scratch, delay)
        };
        let pending_capacity = inner.as_ref().map_or(0, |r| r.input_frames_max() * 2);
        Ok(StreamResampler {
            inner,
            pending: Vec::with_capacity(pending_capacity),
            scratch,
            skip: delay,
            delay_frames: delay,
            in_rate,
            out_rate,
            input_total: 0,
            output_total: 0,
        })
    }

    /// Resampler group delay in output frames (0 for pass-through).
    #[cfg(test)]
    pub fn delay_frames(&self) -> usize {
        self.delay_frames
    }

    /// Algorithmic latency in milliseconds: one input chunk plus the discarded group delay.
    pub fn latency_ms(&self) -> f32 {
        match &self.inner {
            None => 0.0,
            Some(r) => {
                let chunk_ms = r.input_frames_max() as f32 * 1000.0 / self.in_rate as f32;
                chunk_ms + self.delay_frames as f32 * 1000.0 / self.out_rate as f32
            }
        }
    }

    #[cfg(test)]
    pub fn input_frames_total(&self) -> u64 {
        self.input_total
    }

    #[cfg(test)]
    pub fn output_frames_total(&self) -> u64 {
        self.output_total
    }

    /// Feeds `input` (any length) and appends the converted samples that are ready to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.input_total += input.len() as u64;
        let Some(r) = self.inner.as_mut() else {
            out.extend_from_slice(input);
            self.output_total += input.len() as u64;
            return;
        };
        self.pending.extend_from_slice(input);
        loop {
            let need = r.input_frames_next();
            if self.pending.len() < need {
                break;
            }
            let produced_len = r.output_frames_next();
            let (used, produced) = {
                let input_view = InterleavedSlice::new(&self.pending[..need], 1, need)
                    .expect("input view matches its slice");
                let mut output_view =
                    InterleavedSlice::new_mut(&mut self.scratch[..produced_len], 1, produced_len)
                        .expect("output view matches its slice");
                r.process_into_buffer(&input_view, &mut output_view, None)
                    .expect("buffers were sized from the resampler itself")
            };
            self.pending.drain(..used);
            let fresh = &self.scratch[..produced];
            let discard = self.skip.min(fresh.len());
            self.skip -= discard;
            out.extend_from_slice(&fresh[discard..]);
            self.output_total += (fresh.len() - discard) as u64;
        }
    }

    /// Clears all filter and buffer state, for example after a discontinuity.
    pub fn reset(&mut self) {
        if let Some(r) = self.inner.as_mut() {
            r.reset();
        }
        self.pending.clear();
        self.skip = self.delay_frames;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn sine(freq: f32, rate: u32, frames: usize, amp: f32) -> Vec<f32> {
        (0..frames)
            .map(|i| amp * (2.0 * PI * freq * i as f32 / rate as f32).sin())
            .collect()
    }

    fn convert(in_rate: u32, input: &[f32], packet: usize) -> Vec<f32> {
        let mut r = StreamResampler::new(in_rate, 16_000).unwrap();
        let mut out = Vec::new();
        for p in input.chunks(packet) {
            r.process(p, &mut out);
        }
        out
    }

    /// Amplitude of `freq` in `x` (Goertzel), as a fraction of a unit-amplitude sine.
    fn tone_amplitude(x: &[f32], freq: f32, rate: u32) -> f32 {
        let w = 2.0 * PI * freq / rate as f32;
        let (mut c, mut s) = (0.0f64, 0.0f64);
        for (i, v) in x.iter().enumerate() {
            c += f64::from(*v) * f64::from((w * i as f32).cos());
            s += f64::from(*v) * f64::from((w * i as f32).sin());
        }
        (2.0 * (c * c + s * s).sqrt() / x.len() as f64) as f32
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn equal_rates_pass_through_unchanged() {
        let input = sine(440.0, 16_000, 1_000, 0.5);
        let mut r = StreamResampler::new(16_000, 16_000).unwrap();
        let mut out = Vec::new();
        r.process(&input, &mut out);
        assert_eq!(out, input);
        assert_eq!(r.delay_frames(), 0);
        assert_eq!(r.latency_ms(), 0.0);
    }

    #[test]
    fn rejects_zero_rates() {
        assert!(StreamResampler::new(0, 16_000).is_err());
        assert!(StreamResampler::new(48_000, 0).is_err());
    }

    #[test]
    fn a_1khz_tone_keeps_its_frequency_and_level_at_every_source_rate() {
        for rate in [44_100u32, 48_000, 96_000] {
            let input = sine(1_000.0, rate, rate as usize, 0.5); // one second
            let out = convert(rate, &input, 480);
            // Ignore the settling edge at the start.
            let steady = &out[400..out.len() - 400];
            let amp = tone_amplitude(steady, 1_000.0, 16_000);
            assert!((amp - 0.5).abs() < 0.03, "{rate} Hz: amplitude {amp}");
            // A wrong frequency would put the energy elsewhere.
            assert!(
                tone_amplitude(steady, 1_300.0, 16_000) < 0.02,
                "{rate} Hz: leakage"
            );
        }
    }

    #[test]
    fn content_above_the_output_nyquist_is_attenuated_not_aliased() {
        for rate in [44_100u32, 48_000, 96_000] {
            // 12 kHz is above the 8 kHz Nyquist of the 16 kHz output; unfiltered decimation
            // would fold it down to 4 kHz.
            let input = sine(12_000.0, rate, rate as usize, 0.8);
            let out = convert(rate, &input, 480);
            let steady = &out[400..out.len() - 400];
            let ratio = rms(steady) / rms(&input);
            assert!(
                ratio < 0.02,
                "{rate} Hz: residual {ratio} (expected < -34 dB)"
            );
        }
    }

    #[test]
    fn voice_band_tone_just_below_nyquist_is_preserved() {
        let input = sine(6_000.0, 48_000, 48_000, 0.5);
        let out = convert(48_000, &input, 480);
        let amp = tone_amplitude(&out[400..out.len() - 400], 6_000.0, 16_000);
        assert!((amp - 0.5).abs() < 0.06, "6 kHz amplitude {amp}");
    }

    #[test]
    fn output_does_not_depend_on_how_the_input_is_split_into_packets() {
        let input = sine(700.0, 44_100, 22_050, 0.4);
        let reference = convert(44_100, &input, 441);
        for packet in [1usize, 7, 333, 1000, 5000, 22_050] {
            let out = convert(44_100, &input, packet);
            assert_eq!(out.len(), reference.len(), "packet {packet}");
            let worst = out
                .iter()
                .zip(&reference)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < 1e-5, "packet {packet}: worst difference {worst}");
        }
    }

    #[test]
    fn cumulative_output_count_follows_the_rate_ratio() {
        for rate in [44_100u32, 48_000, 96_000] {
            let mut r = StreamResampler::new(rate, 16_000).unwrap();
            let mut out = Vec::new();
            let input = vec![0.0f32; rate as usize / 10]; // 100 ms
            let mut fed = 0u64;
            for _ in 0..50 {
                r.process(&input, &mut out);
                fed += input.len() as u64;
            }
            let expected = fed as f64 * 16_000.0 / f64::from(rate);
            let got = out.len() as f64;
            // Within one input chunk of output, plus the discarded delay.
            let slack = 160.0 + r.delay_frames() as f64;
            assert!(
                got <= expected + 1.0 && got >= expected - slack,
                "{rate}: got {got}, expected ~{expected}"
            );
            assert_eq!(r.input_frames_total(), fed);
            assert_eq!(r.output_frames_total(), out.len() as u64);
        }
    }

    #[test]
    fn silence_in_is_silence_out() {
        let out = convert(48_000, &vec![0.0; 48_000], 480);
        assert!(!out.is_empty());
        assert!(out.iter().all(|s| s.abs() < 1e-9));
    }

    #[test]
    fn reset_clears_state_so_a_gap_does_not_smear_across() {
        let loud = sine(1_000.0, 48_000, 4_800, 0.9);
        let probe = sine(500.0, 48_000, 4_800, 0.3);

        let mut fresh = StreamResampler::new(48_000, 16_000).unwrap();
        let mut expected = Vec::new();
        fresh.process(&probe, &mut expected);

        let mut r = StreamResampler::new(48_000, 16_000).unwrap();
        let mut scratch = Vec::new();
        r.process(&loud, &mut scratch);
        r.reset();
        let mut after = Vec::new();
        r.process(&probe, &mut after);

        assert_eq!(after.len(), expected.len());
        let worst = after
            .iter()
            .zip(&expected)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-6, "state leaked across reset: {worst}");
    }

    #[test]
    fn reported_latency_is_small_and_defined() {
        for rate in [44_100u32, 48_000, 96_000] {
            let r = StreamResampler::new(rate, 16_000).unwrap();
            assert!(
                r.latency_ms() > 0.0 && r.latency_ms() < 60.0,
                "{rate}: {} ms",
                r.latency_ms()
            );
        }
    }
}
