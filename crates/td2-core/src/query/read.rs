use super::{Catalog, Entry, Error, Item, Result, Task};
use crate::{Rgba, Surface, TextureInfo};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{self, Write};

const MAX_PREVIEW: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReadFormat {
    Hex,
    Utf8,
    Sha256,
}

#[derive(Debug, Serialize)]
pub struct ReadResult {
    #[serde(flatten)]
    pub item: Item,
    pub offset: u64,
    pub length: u64,
    pub format: ReadFormat,
    pub data: String,
    /// Marked pages decoded during this read, including pages outside the window.
    pub verified_marked_pages: u64,
}

struct Window {
    skip: u64,
    remaining: u64,
    digest: Option<Sha256>,
    data: Vec<u8>,
}

impl Write for Window {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let skip = self.skip.min(bytes.len() as u64);
        self.skip -= skip;
        let n = self.remaining.min(bytes.len() as u64 - skip);
        self.remaining -= n;
        let input = &bytes[skip as usize..(skip + n) as usize];
        if let Some(hash) = self.digest.as_mut() {
            hash.update(input);
        } else {
            self.data.extend_from_slice(input);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Catalog {
    pub(crate) fn write_entry(
        &self,
        entry: &Entry,
        out: &mut dyn Write,
        task: &Task<'_>,
    ) -> Result<u64> {
        task.cancel.check()?;
        let count = self
            .archive
            .write_to(entry, out, &|| task.cancel.is_cancelled())?;
        if count != entry.decoded_size {
            return Err(Error::CorruptIndex("decoded byte count"));
        }
        task.cancel.check()?;
        Ok(count)
    }

    /// Stream the original logical file, including its embedded header.
    pub fn write_raw(&self, target: &str, out: &mut dyn Write, task: &Task<'_>) -> Result<u64> {
        self.write_entry(&self.lookup(target, task)?, out, task)
    }

    /// Hex/UTF-8 default to a 256-byte preview. SHA-256 defaults to the entire
    /// remaining entry and uses bounded memory even for large files.
    pub fn read(
        &self,
        target: &str,
        offset: u64,
        length: Option<u64>,
        format: ReadFormat,
        task: &Task<'_>,
    ) -> Result<ReadResult> {
        let entry = self.lookup(target, task)?;
        let available = entry.decoded_size.checked_sub(offset).ok_or_else(|| {
            Error::Invalid(format!(
                "Offset {offset} exceeds entry size {}",
                entry.decoded_size
            ))
        })?;
        let hash = format == ReadFormat::Sha256;
        let length = length
            .unwrap_or(if hash { available } else { 256 })
            .min(available);
        if !hash && length > MAX_PREVIEW {
            return Err(Error::Invalid(
                "Preview exceeds 8 MiB. Use extract --raw or a smaller range.".into(),
            ));
        }
        let mut window = Window {
            skip: offset,
            remaining: length,
            digest: hash.then(Sha256::new),
            data: Vec::new(),
        };
        task.emit("read", 0, Some(entry.decoded_size), "bytes")?;
        self.write_entry(&entry, &mut window, task)?;
        task.emit(
            "read",
            entry.decoded_size,
            Some(entry.decoded_size),
            "bytes",
        )?;
        let data = match format {
            ReadFormat::Sha256 => {
                format!("{:x}", window.digest.expect("hash requested").finalize())
            }
            ReadFormat::Utf8 => String::from_utf8(window.data).map_err(|_| {
                Error::Invalid(
                    "Range is not valid UTF-8. Adjust the range or use --format hex.".into(),
                )
            })?,
            ReadFormat::Hex => {
                use std::fmt::Write;
                let mut text = String::with_capacity(window.data.len() * 2);
                for b in window.data {
                    let _ = write!(text, "{b:02x}");
                }
                text
            }
        };
        Ok(ReadResult {
            item: Item::from_entry(&entry, self.archive.has_parameters()),
            verified_marked_pages: entry.unsupported_page_count(),
            offset,
            length,
            format,
            data,
        })
    }

    fn limited_bytes(
        &self,
        entry: &Entry,
        limit: usize,
        too_large: impl FnOnce() -> Error,
        task: &Task<'_>,
    ) -> Result<Vec<u8>> {
        task.cancel.check()?;
        let mut bytes = Vec::new();
        if entry.decoded_size > limit as u64
            || bytes
                .try_reserve_exact(entry.decoded_size as usize)
                .is_err()
        {
            return Err(too_large());
        }
        self.write_entry(entry, &mut bytes, task)?;
        Ok(bytes)
    }

    pub(crate) fn image_bytes(&self, entry: &Entry, task: &Task<'_>) -> Result<Vec<u8>> {
        self.limited_bytes(
            entry,
            td2_image::MAX_INPUT_BYTES,
            || td2_image::TextureError::Limit(format!("{} input bytes", entry.decoded_size)).into(),
            task,
        )
    }

    pub(crate) fn document_bytes(&self, entry: &Entry, task: &Task<'_>) -> Result<Vec<u8>> {
        self.limited_bytes(
            entry,
            td2_bv2::MAX_INPUT_BYTES,
            || td2_bv2::BvError::Limit("document input size").into(),
            task,
        )
    }

    pub(crate) fn decode_model(
        &self,
        entry: &Entry,
        verified: &mut u64,
        task: &Task<'_>,
    ) -> Result<crate::Model> {
        task.emit("model_decode", 0, Some(1), "models")?;
        let bytes = self.limited_bytes(
            entry,
            td2_model::MAX_INPUT_BYTES,
            || td2_model::Error::Limit("file size").into(),
            task,
        )?;
        *verified = entry.unsupported_page_count();
        let model = td2_model::parse_with_cancel(&bytes, &|| task.cancel.is_cancelled())?;
        task.emit("model_decode", 1, Some(1), "models")?;
        Ok(model)
    }

    pub(crate) fn decode_animation(
        &self,
        entry: &Entry,
        verified: &mut u64,
        task: &Task<'_>,
    ) -> Result<crate::Animation> {
        task.emit("animation_decode", 0, Some(1), "clips")?;
        let bytes = self.limited_bytes(
            entry,
            td2_animation::MAX_INPUT_BYTES,
            || td2_animation::Error::Limit.into(),
            task,
        )?;
        *verified = entry.unsupported_page_count();
        let clip = td2_animation::parse_with_cancel(&bytes, &|| task.cancel.is_cancelled())?;
        task.emit("animation_decode", 1, Some(1), "clips")?;
        Ok(clip)
    }

    /// Decode a model with all source levels, independent of export options.
    pub fn model(&self, target: &str, task: &Task<'_>) -> Result<crate::Model> {
        self.decode_model(&self.lookup(target, task)?, &mut 0, task)
    }

    /// Decode the clip in source-local space without applying a skeleton.
    pub fn animation(&self, target: &str, task: &Task<'_>) -> Result<crate::Animation> {
        self.decode_animation(&self.lookup(target, task)?, &mut 0, task)
    }

    pub(crate) fn sound_bytes(&self, entry: &Entry, task: &Task<'_>) -> Result<Vec<u8>> {
        self.limited_bytes(
            entry,
            td2_audio::MAX_INPUT_BYTES,
            || td2_audio::AudioError::Limit("audio input size").into(),
            task,
        )
    }

    /// Parse a document directly from its logical archive entry.
    pub fn document(&self, target: &str, task: &Task<'_>) -> Result<crate::Document> {
        let bytes = self.document_bytes(&self.lookup(target, task)?, task)?;
        let doc = td2_bv2::parse(&bytes)?;
        task.cancel.check()?;
        Ok(doc)
    }

    /// Probe audio metadata without converting the stream.
    pub fn audio_info(&self, target: &str, task: &Task<'_>) -> Result<crate::AudioInfo> {
        let bytes = self.sound_bytes(&self.lookup(target, task)?, task)?;
        Ok(td2_audio::probe(&bytes)?)
    }

    pub fn texture_info(&self, target: &str, task: &Task<'_>) -> Result<TextureInfo> {
        let bytes = self.image_bytes(&self.lookup(target, task)?, task)?;
        Ok(td2_image::probe(&bytes)?)
    }

    pub fn preview(&self, target: &str, surface: Surface, task: &Task<'_>) -> Result<Rgba> {
        let bytes = self.image_bytes(&self.lookup(target, task)?, task)?;
        let rgba = td2_image::decode(&bytes, surface)?;
        task.cancel.check()?;
        Ok(rgba)
    }
}
