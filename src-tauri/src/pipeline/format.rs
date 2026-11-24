//! Source audio format metadata and sample decoding.
//!
//! The format comes from the Windows mix format (`WAVEFORMATEX` or `WAVEFORMATEXTENSIBLE`).
//! Metadata is validated before any byte is interpreted; unsupported or inconsistent
//! layouts are rejected rather than guessed.

use serde::Serialize;

/// Number type of the samples in the container.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SampleKind {
    /// IEEE 754 floating point (only 32-bit containers are supported).
    Float,
    /// Signed integer PCM in 16, 24 or 32-bit containers.
    Pcm,
}

/// Format of the endpoint mix as delivered by WASAPI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub kind: SampleKind,
    /// Bits of the container each sample occupies (`wBitsPerSample`).
    pub container_bits: u16,
    /// Bits that carry signal (`wValidBitsPerSample`), at most `container_bits`.
    pub valid_bits: u16,
    /// Bytes per frame (`nBlockAlign`).
    pub block_align: u16,
    /// Speaker positions (`dwChannelMask`) when the format is extensible and reports them.
    pub channel_mask: Option<u32>,
}

/// Why a format cannot be used. All variants are safe to show to developers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    Zero(&'static str),
    SampleRateOutOfRange(u32),
    TooManyChannels(u16),
    UnsupportedContainer {
        kind: SampleKind,
        bits: u16,
    },
    ValidBitsOutOfRange {
        valid: u16,
        container: u16,
    },
    /// A float format must carry all 32 bits as IEEE-754 binary32.
    FloatValidBits(u16),
    BlockAlignMismatch {
        expected: usize,
        actual: u16,
    },
    ChannelMaskMismatch {
        mask_channels: u32,
        channels: u16,
    },
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FormatError::Zero(what) => write!(f, "the mix format has a zero {what}"),
            FormatError::SampleRateOutOfRange(r) => {
                write!(
                    f,
                    "the mix format sample rate {r} Hz is outside the supported range"
                )
            }
            FormatError::TooManyChannels(c) => {
                write!(f, "the mix format has too many channels ({c})")
            }
            FormatError::UnsupportedContainer { kind, bits } => {
                write!(
                    f,
                    "unsupported sample layout: {kind:?} in a {bits}-bit container"
                )
            }
            FormatError::ValidBitsOutOfRange { valid, container } => {
                write!(
                    f,
                    "valid bits per sample ({valid}) exceed the container ({container})"
                )
            }
            FormatError::FloatValidBits(v) => {
                write!(f, "a float format must have 32 valid bits, not {v}")
            }
            FormatError::BlockAlignMismatch { expected, actual } => {
                write!(
                    f,
                    "block size {actual} does not match channels and sample size ({expected})"
                )
            }
            FormatError::ChannelMaskMismatch {
                mask_channels,
                channels,
            } => write!(
                f,
                "the channel mask lists {mask_channels} speakers but the format has {channels} channels"
            ),
        }
    }
}

pub const MIN_SAMPLE_RATE: u32 = 8_000;
pub const MAX_SAMPLE_RATE: u32 = 768_000;
pub const MAX_CHANNELS: u16 = 32;

impl SourceFormat {
    /// Checks that the metadata is self-consistent and supported.
    pub fn validate(&self) -> Result<(), FormatError> {
        if self.channels == 0 {
            return Err(FormatError::Zero("channel count"));
        }
        if self.block_align == 0 {
            return Err(FormatError::Zero("block size"));
        }
        if self.sample_rate == 0 {
            return Err(FormatError::Zero("sample rate"));
        }
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&self.sample_rate) {
            return Err(FormatError::SampleRateOutOfRange(self.sample_rate));
        }
        if self.channels > MAX_CHANNELS {
            return Err(FormatError::TooManyChannels(self.channels));
        }
        let supported = match self.kind {
            SampleKind::Float => self.container_bits == 32,
            SampleKind::Pcm => matches!(self.container_bits, 16 | 24 | 32),
        };
        if !supported {
            return Err(FormatError::UnsupportedContainer {
                kind: self.kind,
                bits: self.container_bits,
            });
        }
        if self.valid_bits == 0 || self.valid_bits > self.container_bits {
            return Err(FormatError::ValidBitsOutOfRange {
                valid: self.valid_bits,
                container: self.container_bits,
            });
        }
        // The decoder reads every float as a full IEEE-754 binary32, so metadata claiming fewer
        // valid bits describes something else and is rejected rather than reinterpreted.
        if self.kind == SampleKind::Float && self.valid_bits != 32 {
            return Err(FormatError::FloatValidBits(self.valid_bits));
        }
        let expected = usize::from(self.channels) * usize::from(self.container_bits / 8);
        if usize::from(self.block_align) != expected {
            return Err(FormatError::BlockAlignMismatch {
                expected,
                actual: self.block_align,
            });
        }
        if let Some(mask) = self.channel_mask.filter(|m| *m != 0)
            && mask.count_ones() != u32::from(self.channels)
        {
            return Err(FormatError::ChannelMaskMismatch {
                mask_channels: mask.count_ones(),
                channels: self.channels,
            });
        }
        Ok(())
    }

    /// Short label for diagnostics, for example `float32` or `pcm24/32` (valid/container bits).
    pub fn label(&self) -> String {
        match self.kind {
            SampleKind::Float => format!("float{}", self.container_bits),
            SampleKind::Pcm if self.valid_bits == self.container_bits => {
                format!("pcm{}", self.container_bits)
            }
            SampleKind::Pcm => format!("pcm{}/{}", self.valid_bits, self.container_bits),
        }
    }

    /// Decodes `frames` interleaved frames from `data` into normalized f32 samples
    /// (nominally -1.0..=1.0), appending to `out`. Returns how many samples were not finite
    /// (they are replaced by silence) so the caller can count them.
    ///
    /// The format must have been validated. `data` shorter than `frames` frames decodes only
    /// the whole frames it contains.
    pub fn decode(&self, data: &[u8], frames: usize, out: &mut Vec<f32>) -> usize {
        let channels = usize::from(self.channels);
        let frame_bytes = usize::from(self.block_align);
        let usable = frames.min(data.len() / frame_bytes.max(1));
        let bytes = &data[..usable * frame_bytes];
        let valid = u32::from(self.valid_bits);
        let mut sanitized = 0;
        out.reserve(usable * channels);
        match (self.kind, self.container_bits) {
            (SampleKind::Float, _) => {
                for c in bytes.as_chunks::<4>().0 {
                    let v = f32::from_le_bytes(*c);
                    if v.is_finite() {
                        out.push(v);
                    } else {
                        sanitized += 1;
                        out.push(0.0);
                    }
                }
            }
            (SampleKind::Pcm, 16) => {
                // Left-justified: valid bits occupy the most significant bits of the container.
                let mask = !0i16 << (16 - valid.min(16));
                for c in bytes.as_chunks::<2>().0 {
                    let v = i16::from_le_bytes(*c) & mask;
                    out.push(f32::from(v) / 32_768.0);
                }
            }
            (SampleKind::Pcm, 24) => {
                let mask = !0i32 << (24 - valid.min(24));
                for c in bytes.as_chunks::<3>().0 {
                    // Sign-extend the packed 24-bit little-endian sample.
                    let v = (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) & mask;
                    out.push(v as f32 / 8_388_608.0);
                }
            }
            (SampleKind::Pcm, _) => {
                // 32-bit container: only `valid_bits` carry signal; never assume 32 valid bits.
                let mask = !0i32 << (32 - valid.min(32));
                for c in bytes.as_chunks::<4>().0 {
                    let v = i32::from_le_bytes(*c) & mask;
                    out.push((f64::from(v) / 2_147_483_648.0) as f32);
                }
            }
        }
        sanitized
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn fmt(kind: SampleKind, container: u16, valid: u16, channels: u16) -> SourceFormat {
        SourceFormat {
            sample_rate: 48_000,
            channels,
            kind,
            container_bits: container,
            valid_bits: valid,
            block_align: channels * (container / 8),
            channel_mask: None,
        }
    }

    fn decode(f: &SourceFormat, data: &[u8], frames: usize) -> (Vec<f32>, usize) {
        let mut out = Vec::new();
        let n = f.decode(data, frames, &mut out);
        (out, n)
    }

    #[test]
    fn float32_decodes_exactly_and_replaces_non_finite_samples() {
        let f = fmt(SampleKind::Float, 32, 32, 2);
        let data: Vec<u8> = [0.5_f32, -0.25, f32::NAN, f32::INFINITY]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let (out, bad) = decode(&f, &data, 2);
        assert_eq!(out, vec![0.5, -0.25, 0.0, 0.0]);
        assert_eq!(bad, 2);
    }

    #[test]
    fn pcm16_is_normalized_with_correct_polarity_and_range() {
        let f = fmt(SampleKind::Pcm, 16, 16, 1);
        let data: Vec<u8> = [16384_i16, -16384, i16::MIN, i16::MAX]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let (out, _) = decode(&f, &data, 4);
        assert_eq!(out[0], 0.5);
        assert_eq!(out[1], -0.5);
        assert_eq!(out[2], -1.0);
        assert!(out[3] < 1.0 && out[3] > 0.9999);
    }

    #[test]
    fn packed_pcm24_sign_extends() {
        let f = fmt(SampleKind::Pcm, 24, 24, 1);
        // +0.5 (0x400000), -0.5 (0xC00000), -1.0 (0x800000)
        let data = [0x00, 0x00, 0x40, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x80];
        let (out, _) = decode(&f, &data, 3);
        assert_eq!(out, vec![0.5, -0.5, -1.0]);
    }

    #[test]
    fn pcm32_full_scale_and_valid_bits_are_distinguished() {
        // 32 valid bits in a 32-bit container.
        let full = fmt(SampleKind::Pcm, 32, 32, 1);
        let data = (i32::MAX / 2 + 1).to_le_bytes();
        assert!((decode(&full, &data, 1).0[0] - 0.5).abs() < 1e-6);

        // 24 valid bits in a 32-bit container: signal is left-justified, so the low 8 bits
        // are not signal and must not leak in as noise.
        let packed24 = fmt(SampleKind::Pcm, 32, 24, 1);
        let dirty = (0x4000_0000_i32 | 0xAB).to_le_bytes();
        let clean = 0x4000_0000_i32.to_le_bytes();
        assert_eq!(
            decode(&packed24, &dirty, 1).0,
            decode(&packed24, &clean, 1).0
        );
        assert!((decode(&packed24, &clean, 1).0[0] - 0.5).abs() < 1e-6);
        // The same container read as 32 valid bits keeps the low bits.
        assert_ne!(decode(&full, &dirty, 1).0, decode(&full, &clean, 1).0);
    }

    #[test]
    fn short_data_decodes_only_whole_frames() {
        let f = fmt(SampleKind::Pcm, 16, 16, 2);
        let (out, _) = decode(&f, &[0, 0, 0, 0, 0], 10);
        assert_eq!(out.len(), 2, "one whole stereo frame");
        assert!(decode(&f, &[], 5).0.is_empty());
    }

    #[test]
    fn validation_accepts_supported_layouts() {
        for (k, c, v) in [
            (SampleKind::Float, 32, 32),
            (SampleKind::Pcm, 16, 16),
            (SampleKind::Pcm, 24, 24),
            (SampleKind::Pcm, 32, 32),
            (SampleKind::Pcm, 32, 24),
        ] {
            assert_eq!(fmt(k, c, v, 2).validate(), Ok(()), "{k:?} {c}/{v}");
        }
    }

    #[test]
    fn float32_requires_all_32_valid_bits() {
        assert_eq!(fmt(SampleKind::Float, 32, 32, 2).validate(), Ok(()));
        for valid in [1u16, 16, 24, 31] {
            assert_eq!(
                fmt(SampleKind::Float, 32, valid, 2).validate(),
                Err(FormatError::FloatValidBits(valid)),
                "float with {valid} valid bits"
            );
        }
        // Zero is still rejected (the Windows reader maps "0" to the container size first).
        assert!(fmt(SampleKind::Float, 32, 0, 2).validate().is_err());
        // Extensible float with a channel mask and full valid bits stays accepted.
        let ext = SourceFormat {
            channel_mask: Some(0b11),
            ..fmt(SampleKind::Float, 32, 32, 2)
        };
        assert_eq!(ext.validate(), Ok(()));
        let ext_bad = SourceFormat {
            valid_bits: 24,
            ..ext
        };
        assert_eq!(ext_bad.validate(), Err(FormatError::FloatValidBits(24)));
    }

    #[test]
    fn pcm24_in_a_32_bit_container_is_still_accepted_and_labelled() {
        let f = fmt(SampleKind::Pcm, 32, 24, 2);
        assert_eq!(f.validate(), Ok(()));
        assert_eq!(f.label(), "pcm24/32");
        let ext = SourceFormat {
            channel_mask: Some(0b11),
            ..f
        };
        assert_eq!(ext.validate(), Ok(()));
    }

    #[test]
    fn validation_rejects_malformed_or_inconsistent_metadata() {
        let ok = fmt(SampleKind::Float, 32, 32, 2);
        let cases: Vec<(SourceFormat, &str)> = vec![
            (SourceFormat { channels: 0, ..ok }, "zero channels"),
            (
                SourceFormat {
                    block_align: 0,
                    ..ok
                },
                "zero block",
            ),
            (
                SourceFormat {
                    sample_rate: 0,
                    ..ok
                },
                "zero rate",
            ),
            (
                SourceFormat {
                    sample_rate: 1_000,
                    ..ok
                },
                "rate too low",
            ),
            (
                SourceFormat {
                    sample_rate: 10_000_000,
                    ..ok
                },
                "rate too high",
            ),
            (
                SourceFormat {
                    channels: 64,
                    block_align: 256,
                    ..ok
                },
                "too many channels",
            ),
            (
                SourceFormat {
                    container_bits: 64,
                    valid_bits: 64,
                    block_align: 16,
                    ..ok
                },
                "64-bit float",
            ),
            (fmt(SampleKind::Pcm, 8, 8, 2), "8-bit PCM"),
            (
                SourceFormat {
                    valid_bits: 0,
                    ..ok
                },
                "zero valid bits",
            ),
            (
                SourceFormat {
                    valid_bits: 33,
                    ..ok
                },
                "valid bits above container",
            ),
            (
                SourceFormat {
                    block_align: 6,
                    ..ok
                },
                "block mismatch",
            ),
            (
                SourceFormat {
                    channel_mask: Some(0b1),
                    ..ok
                },
                "mask lists one speaker",
            ),
        ];
        for (f, why) in cases {
            assert!(f.validate().is_err(), "should reject: {why}");
        }
        // A zero mask means "not reported", not an error.
        assert_eq!(
            SourceFormat {
                channel_mask: Some(0),
                ..ok
            }
            .validate(),
            Ok(())
        );
        assert_eq!(
            SourceFormat {
                channel_mask: Some(0b11),
                ..ok
            }
            .validate(),
            Ok(())
        );
    }

    #[test]
    fn labels_show_valid_over_container_bits() {
        assert_eq!(fmt(SampleKind::Float, 32, 32, 2).label(), "float32");
        assert_eq!(fmt(SampleKind::Pcm, 16, 16, 2).label(), "pcm16");
        assert_eq!(fmt(SampleKind::Pcm, 32, 24, 2).label(), "pcm24/32");
    }
}
