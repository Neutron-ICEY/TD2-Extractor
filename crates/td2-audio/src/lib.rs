#![forbid(unsafe_code)]

use serde::Serialize;
use thiserror::Error;

pub const MAX_INPUT_BYTES: usize = 512 * 1024 * 1024;
pub const MAX_PCM_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    Wav,
    Flac,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Container {
    Wem,
    Bnk,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AudioInfo {
    pub container: Container,
    pub codec: String,
    pub format_tag: Option<u16>,
    pub channels: Option<u16>,
    pub sample_rate: Option<u32>,
    pub bits_per_sample: Option<u16>,
    pub sample_count: Option<u64>,
    pub duration_ms: Option<u64>,
    pub can_decode: bool,
    pub media_count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pcm {
    pub channels: u16,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("unsupported audio codec: {0}")]
    UnsupportedCodec(String),
    #[error("invalid audio: {0}")]
    Invalid(&'static str),
    #[error("truncated audio: {0}")]
    Truncated(&'static str),
    #[error("audio exceeds limit: {0}")]
    Limit(&'static str),
    #[error("audio conversion cancelled")]
    Cancelled,
}

impl AudioError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedCodec(_) => "unsupported_audio_codec",
            Self::Invalid(_) => "audio_invalid",
            Self::Truncated(_) => "audio_truncated",
            Self::Limit(_) => "audio_limit",
            Self::Cancelled => "cancelled",
        }
    }
}

mod container;
mod flac;
mod setup;
mod vorbis;

fn check(cancelled: &dyn Fn() -> bool) -> Result<(), AudioError> {
    if cancelled() {
        Err(AudioError::Cancelled)
    } else {
        Ok(())
    }
}

/// Validate container structure and indexed media metadata without synthesizing PCM.
pub fn probe(input: &[u8]) -> Result<AudioInfo, AudioError> {
    Ok(container::parse(input, &|| false)?.info)
}

/// Decode one WEM to interleaved little-endian PCM in file channel order.
/// As in WAVE, 8-bit samples are unsigned. Wider samples are signed.
pub fn decode(input: &[u8]) -> Result<Pcm, AudioError> {
    container::parse(input, &|| false)?.decode(&|| false)
}

/// Convert one WEM to a self-contained WAVE or FLAC file.
pub fn encode(input: &[u8], format: OutputFormat) -> Result<Vec<u8>, AudioError> {
    encode_with_cancel(input, format, &|| false)
}

/// Poll cancellation between chunks, Vorbis packets and FLAC blocks.
/// A cancelled conversion returns no partial output.
pub fn encode_with_cancel(
    input: &[u8],
    format: OutputFormat,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<u8>, AudioError> {
    let media = container::parse(input, cancelled)?;
    let mask = media.mask;
    let pcm = media.decode(cancelled)?;
    check(cancelled)?;
    match format {
        OutputFormat::Wav => Ok(container::wav(pcm, mask)),
        OutputFormat::Flac => flac::encode(pcm, mask, cancelled),
    }
}
