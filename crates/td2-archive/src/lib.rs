//! Bounded, read-only WEST v37 and BERG archive reader.
//!
//! A locator is an absolute byte offset in the **inflated** TOC. Persist it
//! together with the SHA-256 of its source TOC. An unrooted recovery entry
//! retains its exact suffix and the offset of its independently parsed tree.
#![forbid(unsafe_code)]

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod configured_tests;
mod header;
mod inflate;
mod pages;
mod parameters;
pub use parameters::V37Parameters;
#[cfg(any(test, feature = "synthesis"))]
pub mod synthesis;
#[cfg(test)]
mod tests;
mod tree;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unsupported_encoding: {0}")]
    UnsupportedEncoding(String),
    #[error("v37 parameters or {0} data failed validation")]
    ParameterMismatch(&'static str),
    #[error("missing archive package {0}")]
    MissingPackage(u16),
    #[error("invalid archive: {0}")]
    Corrupt(String),
    #[error("archive operation cancelled")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("unsupported WEST version {0}")]
    UnsupportedVersion(u32),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Summary {
    pub version: u32,
    pub toc_sha256: String,
    pub toc_size: u64,
    pub compressed_size: u32,
    pub decoded_size: u32,
    pub package_slots: u32,
    pub installed_packages: u32,
    /// Counts all absent non-empty slots, including locale packages.
    pub missing_packages: u32,
    pub missing_locale_packages: u32,
    pub header_count: u32,
    pub locales: Vec<String>,
    /// The payload lacks a recognizable zlib header. This is a hint until inflation.
    pub encoded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanReport {
    pub entries: u64,
    pub complete: bool,
    pub recovered: bool,
    pub skipped_bytes: u32,
    /// Parsed leaves discarded because one or more descriptor bytes were unavailable.
    #[serde(default)]
    pub rejected_entries: u64,
    /// Entries missing only unused descriptor bits or opaque metadata.
    #[serde(default)]
    pub partial_descriptors: u64,
    /// Entries whose decoding fields rely on uniquely determined constraints.
    #[serde(default)]
    pub inferred_descriptors: u64,
    /// Subtrees with ambiguous structure omitted at independently visible bounds.
    #[serde(default)]
    pub skipped_subtrees: u64,
    /// Inflated bytes in omitted subtrees, excluding the initial skipped prefix.
    #[serde(default)]
    pub skipped_subtree_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Package {
    pub id: u16,
    pub name: String,
    pub present: bool,
    pub locale: bool,
    /// Expected on-disk length, including the BERG header.
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub locator: u32,
    /// Path inside the verified subtree. Refer to path_gaps for unavailable symbols.
    pub path: String,
    pub path_complete: bool,
    /// Zero-based symbol positions where a question mark replaces unavailable path data.
    pub path_gaps: Vec<u16>,
    /// Zero-based positions established by trie constraints and DEFLATE copies.
    #[serde(default)]
    pub path_inferred: Vec<u16>,
    /// Opaque or unused descriptor bits were not independently readable.
    #[serde(default)]
    pub descriptor_partial: bool,
    /// A decoding field was uniquely determined from archive constraints.
    #[serde(default)]
    pub descriptor_inferred: bool,
    pub subtree: u32,
    pub header_index: Option<u32>,
    pub header_format: Option<String>,
    pub header_size: u32,
    pub chunks: Vec<Chunk>,
    /// Bytes from data packages only.
    pub stored_size: u64,
    /// Reassembled length, including the embedded header.
    pub decoded_size: u64,
    /// All required packages are installed and match their declared lengths.
    /// Also check unsupported() before attempting to read.
    pub available: bool,
}

impl Entry {
    /// True if reading this entry requires parameters. This is intrinsic to
    /// the descriptor and is independent of the currently opened archive.
    pub fn unsupported(&self) -> bool {
        self.chunks.iter().any(|c| c.encrypted && c.compressed)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chunk {
    pub package_id: u16,
    pub offset: u64,
    pub stored_size: u32,
    pub decoded_size: u32,
    pub compressed: bool,
    pub encrypted: bool,
    /// Explicit page table only. Empty for unpaged chunks. A zero denotes a raw page.
    pub pages: Vec<u16>,
}

pub struct Archive {
    toc: PathBuf,
    summary: Summary,
    packages: Vec<Package>,
    slots: Vec<Option<usize>>,
    headers: Vec<Vec<u8>>,
    payload: u64,
    header_selector: bool,
    parameters: Option<V37Parameters>,
}

impl Archive {
    /// Read immutable metadata. No game process, DLL, network service or writable package handle is needed.
    pub fn open(toc: &Path) -> Result<Self> {
        header::open(toc)
    }

    /// As in `open`, no tree is inflated until a scan or an explicit verification.
    /// A configured encoded TOC must validate in full. It never uses suffix recovery.
    pub fn open_with_parameters(toc: &Path, parameters: &V37Parameters) -> Result<Self> {
        let mut archive = Self::open(toc)?;
        archive.parameters = Some(parameters.clone());
        Ok(archive)
    }

    /// Open a reference TOC with the same runtime configuration. Reference
    /// scans require the full tree, so suffix-only recovery is unavailable.
    pub fn open_related(&self, toc: &Path) -> Result<Self> {
        if let Some(parameters) = &self.parameters {
            return Self::open_with_parameters(toc, parameters);
        }
        let related = Self::open(toc)?;
        if related.summary.encoded {
            return Err(Error::UnsupportedEncoding(
                "an encoded reference TOC requires v37 parameters".into(),
            ));
        }
        Ok(related)
    }

    /// This records the presence of inputs, without implying a successful decode.
    pub fn has_parameters(&self) -> bool {
        self.parameters.is_some()
    }

    /// Revalidate a configured encoded TOC before reusing an index for this digest.
    /// Does nothing for plaintext TOCs or when no parameters were supplied.
    pub fn verify_parameters(&self) -> Result<()> {
        self.verify_parameters_with_cancel(&|| false)
    }

    /// Checks the entire compressed stream and checksum without rebuilding the trie.
    /// Page inputs can only be checked when an actual page is read.
    pub fn verify_parameters_with_cancel(&self, cancelled: &dyn Fn() -> bool) -> Result<()> {
        if self.summary.encoded
            && let Some(parameters) = &self.parameters
        {
            inflate::configured(self, parameters, &mut io::sink(), cancelled)?;
        }
        Ok(())
    }

    pub fn summary(&self) -> &Summary {
        &self.summary
    }

    pub fn packages(&self) -> &[Package] {
        &self.packages
    }

    fn package(&self, id: u16) -> Result<&Package> {
        self.slots
            .get(usize::from(id))
            .and_then(|slot| slot.map(|i| &self.packages[i]))
            .ok_or_else(|| Error::Corrupt(format!("unknown package slot {id}")))
    }

    fn header(&self, index: Option<u32>) -> Result<&[u8]> {
        match index {
            None => Ok(&[]),
            Some(i) => self
                .headers
                .get(i as usize)
                .map(Vec::as_slice)
                .ok_or_else(|| Error::Corrupt(format!("embedded header {i} out of range"))),
        }
    }

    /// Stream entries in ascending locator order. Returning false stops traversal.
    pub fn scan<F: FnMut(Entry) -> bool>(&self, visit: F) -> Result<ScanReport> {
        let data = inflate::read(self)?;
        tree::scan(self, &data, visit)
    }

    /// Stream a previously indexed entry. Rechecks package bounds and all page totals.
    /// The caller must discard partial output if this returns an error.
    pub fn write_to(
        &self,
        entry: &Entry,
        out: &mut dyn Write,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<u64> {
        pages::write_to(self, entry, out, cancelled)
    }
}
