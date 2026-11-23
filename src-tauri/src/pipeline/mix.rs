//! Deterministic downmix of interleaved f32 frames to mono.
//!
//! Policy (documented in `docs/AUDIO_PIPELINE.md`):
//! - 1 channel: pass-through.
//! - 2 channels: arithmetic mean `(L + R) / 2`.
//! - more channels with a channel mask: weighted mean over the speakers the mask lists,
//!   with the LFE channel excluded, front-center weighted highest (dialogue) and
//!   surround/back channels lowest. Weights are normalized by their sum.
//! - more channels without a mask: plain mean of all channels.
//!
//! Every policy is a convex combination, so the output never exceeds the largest input
//! magnitude. A final clamp to [-1, 1] only matters for float input that is already above 0 dBFS.
//! Limitation: out-of-phase content (for example L = -R) cancels to silence in a mean downmix.

/// Weight of each speaker bit in `dwChannelMask`, in bit order (bit 0 = front left).
const SPEAKER_WEIGHTS: [f32; 18] = [
    std::f32::consts::FRAC_1_SQRT_2, // 0 front left
    std::f32::consts::FRAC_1_SQRT_2, // 1 front right
    1.0,                             // 2 front center
    0.0,                             // 3 low frequency (LFE): excluded
    0.5,                             // 4 back left
    0.5,                             // 5 back right
    std::f32::consts::FRAC_1_SQRT_2, // 6 front left of center
    std::f32::consts::FRAC_1_SQRT_2, // 7 front right of center
    0.5,                             // 8 back center
    0.5,                             // 9 side left
    0.5,                             // 10 side right
    0.5,                             // 11 top center
    0.5,                             // 12 top front left
    0.5,                             // 13 top front center
    0.5,                             // 14 top front right
    0.5,                             // 15 top back left
    0.5,                             // 16 top back center
    0.5,                             // 17 top back right
];

/// Precomputed per-channel weights, so mixing allocates nothing per frame.
#[derive(Debug, Clone)]
pub struct Downmixer {
    weights: Vec<f32>,
}

impl Downmixer {
    /// `channel_mask` is the validated extensible mask (`None` or 0 when not reported).
    pub fn new(channels: usize, channel_mask: Option<u32>) -> Self {
        let weights = match (channels, channel_mask.filter(|m| *m != 0)) {
            (1, _) => vec![1.0],
            (2, _) => vec![0.5, 0.5],
            (n, Some(mask)) => {
                let w: Vec<f32> = (0..32)
                    .filter(|bit| mask & (1 << bit) != 0)
                    .map(|bit| SPEAKER_WEIGHTS.get(bit).copied().unwrap_or(0.5))
                    .collect();
                if w.len() == n && w.iter().sum::<f32>() > 0.0 {
                    let sum: f32 = w.iter().sum();
                    w.iter().map(|x| x / sum).collect()
                } else {
                    vec![1.0 / n as f32; n]
                }
            }
            (n, None) => vec![1.0 / n as f32; n],
        };
        Downmixer { weights }
    }

    #[cfg(test)]
    pub fn channels(&self) -> usize {
        self.weights.len()
    }

    /// Mixes whole interleaved frames from `input` into mono samples appended to `out`.
    /// A trailing partial frame is ignored.
    pub fn mix(&self, input: &[f32], out: &mut Vec<f32>) {
        let n = self.weights.len();
        out.reserve(input.len() / n);
        if n == 1 {
            out.extend(input.iter().map(|s| s.clamp(-1.0, 1.0)));
            return;
        }
        for frame in input.chunks_exact(n) {
            let mixed: f32 = frame.iter().zip(&self.weights).map(|(s, w)| s * w).sum();
            out.push(mixed.clamp(-1.0, 1.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mix(d: &Downmixer, input: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        d.mix(input, &mut out);
        out
    }

    #[test]
    fn mono_passes_through() {
        let d = Downmixer::new(1, None);
        assert_eq!(mix(&d, &[0.25, -0.5, 1.0]), vec![0.25, -0.5, 1.0]);
    }

    #[test]
    fn stereo_is_the_arithmetic_mean() {
        let d = Downmixer::new(2, Some(0b11));
        assert_eq!(
            mix(&d, &[0.5, 0.5, 1.0, 0.0, -1.0, -1.0]),
            vec![0.5, 0.5, -1.0]
        );
    }

    #[test]
    fn identical_channels_keep_their_level() {
        for n in [2usize, 3, 6, 8] {
            let d = Downmixer::new(n, None);
            let frame = vec![0.6_f32; n];
            assert!((mix(&d, &frame)[0] - 0.6).abs() < 1e-6, "{n} channels");
        }
        let d = Downmixer::new(6, Some(0b11_1111)); // 5.1 front/back with LFE position
        assert!((mix(&d, &[0.6; 6])[0] - 0.6).abs() < 1e-5);
    }

    #[test]
    fn full_scale_input_never_exceeds_full_scale() {
        let d = Downmixer::new(2, None);
        assert!(mix(&d, &[1.0, 1.0]).iter().all(|s| s.abs() <= 1.0));
        let wide = Downmixer::new(8, Some(0x63F));
        assert!(mix(&wide, &[1.0; 8]).iter().all(|s| s.abs() <= 1.0));
        // Float input above 0 dBFS is clamped, not allowed to wrap or grow.
        assert_eq!(mix(&Downmixer::new(1, None), &[3.5]), vec![1.0]);
    }

    #[test]
    fn out_of_phase_stereo_cancels_to_silence() {
        // Documented limitation of a mean downmix.
        let d = Downmixer::new(2, None);
        assert_eq!(mix(&d, &[0.8, -0.8]), vec![0.0]);
    }

    #[test]
    fn silence_stays_silence() {
        let d = Downmixer::new(6, Some(0x3F));
        assert!(mix(&d, &[0.0; 12]).iter().all(|s| *s == 0.0));
    }

    #[test]
    fn five_one_with_mask_excludes_lfe_and_favours_center() {
        // FL FR FC LFE BL BR = 0x3F. Only LFE active: result must be silence.
        let d = Downmixer::new(6, Some(0x3F));
        assert_eq!(mix(&d, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0]), vec![0.0]);
        // Center alone is louder in the mix than a single back channel.
        let center = mix(&d, &[0.0, 0.0, 1.0, 0.0, 0.0, 0.0])[0];
        let back = mix(&d, &[0.0, 0.0, 0.0, 0.0, 1.0, 0.0])[0];
        assert!(center > back && back > 0.0);
    }

    #[test]
    fn weights_always_sum_to_one() {
        for (n, mask) in [
            (2, None),
            (3, None),
            (6, Some(0x3F)),
            (8, Some(0x63F)),
            (4, Some(0x33)),
        ] {
            let d = Downmixer::new(n, mask);
            assert_eq!(d.channels(), n);
            let sum: f32 = d.weights.iter().sum();
            assert!((sum - 1.0).abs() < 1e-5, "{n} ch mask {mask:?}: {sum}");
        }
    }

    #[test]
    fn a_trailing_partial_frame_is_ignored() {
        let d = Downmixer::new(2, None);
        assert_eq!(mix(&d, &[1.0, 1.0, 0.5]).len(), 1);
    }
}
