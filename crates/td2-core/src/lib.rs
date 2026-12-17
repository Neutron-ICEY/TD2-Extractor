//! Offline archive catalog. No global settings, process handlers, or terminal output.
//!
//! A GUI can keep a [Catalog] open on a worker, receive [Progress] through a
//! channel, and use a cloned [Cancellation] from the UI thread.
#![forbid(unsafe_code)]

mod catalog;
pub mod evidence;
mod export;
mod query;
mod scene;
mod session;
mod source;

pub use catalog::{Catalog, Group, IndexReport, PackageStats, Stats, build_index};
pub use export::{
    Dependency, Export, ExportFormat, ExportItem, ExportReport, ExportSettings, Failure,
    MaskEvidence, MatchKind, MaterialReport, MaterialSlot, MaterialSource, Selection,
    read_manifest,
};
pub use query::{
    Availability, Filter, Inspection, Item, Page, ReadFormat, ReadResult, SearchResult,
    UnsupportedChunk,
};
pub use scene::{
    AnimationInfo, LodInfo, MeshMaterial, ModelInfo, SceneFormat, SceneOptions, SceneReport,
    SceneSlot,
};
pub use session::Session;
pub use source::{
    Capabilities, CatalogCoverage, Doctor, IndexAction, Installation, SetupReport, Source,
    diagnose, discover, setup,
};
pub use td2_animation::{Animation, Part, Track};
pub use td2_archive::{Chunk, Entry, Package, ScanReport, Summary};
pub use td2_audio::{AudioInfo, OutputFormat as SoundFormat};
pub use td2_bv2::{Document, TextureSlot};
pub use td2_image::{OutputFormat, Rgba, Surface, TextureInfo};
pub use td2_model::{Bone, JointBinding, Mesh, Model};

use serde::Serialize;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Source(String),
    #[error("Cannot read the local configuration file.")]
    KeyFileIo,
    #[error("Invalid local configuration: {0}")]
    KeyFileInvalid(&'static str),
    #[error("No index found. Run 'setup' for this installation.")]
    MissingIndex,
    #[error("The TOC or package inventory changed. Run 'setup' again.")]
    StaleIndex,
    #[error(
        "Invalid or incompatible index ({0}). Check the cache path before using 'index' to replace it."
    )]
    CorruptIndex(&'static str),
    #[error("No entry matches {0:?}. Use 'search' to check the indexed paths.")]
    NotFound(String),
    #[error("More than one entry matches {0:?}. Select an @id from 'search'.")]
    Ambiguous(String),
    #[error("More than one material path fits the same incomplete texture name as {0:?}.")]
    AmbiguousBinding(String),
    #[error("Unsafe output path: {0:?}")]
    UnsafePath(String),
    #[error("Operation cancelled")]
    Cancelled,
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Archive(td2_archive::Error),
    #[error("{0}")]
    Image(#[from] td2_image::TextureError),
    #[error("{0}")]
    Bv2(#[from] td2_bv2::BvError),
    #[error("{0}")]
    Audio(td2_audio::AudioError),
    #[error("{0}")]
    Model(td2_model::Error),
    #[error("{0}")]
    Animation(td2_animation::Error),
    #[error("Invalid scene: {0}")]
    Scene(&'static str),
    #[error("Invalid material: {0}")]
    Material(&'static str),
}

impl From<td2_model::Error> for Error {
    fn from(error: td2_model::Error) -> Self {
        match error {
            td2_model::Error::Cancelled => Self::Cancelled,
            other => Self::Model(other),
        }
    }
}

impl From<td2_animation::Error> for Error {
    fn from(error: td2_animation::Error) -> Self {
        match error {
            td2_animation::Error::Cancelled => Self::Cancelled,
            other => Self::Animation(other),
        }
    }
}

impl From<td2_audio::AudioError> for Error {
    fn from(error: td2_audio::AudioError) -> Self {
        match error {
            td2_audio::AudioError::Cancelled => Self::Cancelled,
            other => Self::Audio(other),
        }
    }
}

impl From<td2_archive::Error> for Error {
    fn from(error: td2_archive::Error) -> Self {
        match error {
            td2_archive::Error::Cancelled => Self::Cancelled,
            other => Self::Archive(other),
        }
    }
}

impl Error {
    /// Machine-readable code. Display text can change without notice.
    pub fn code(&self) -> &'static str {
        use td2_archive::Error as A;
        match self {
            Self::Invalid(_) => "invalid_argument",
            Self::Source(_) => "source_unavailable",
            Self::KeyFileIo => "keyfile_io",
            Self::KeyFileInvalid(_) => "keyfile_invalid",
            Self::MissingIndex => "index_missing",
            Self::StaleIndex => "index_stale",
            Self::CorruptIndex(_) => "index_invalid",
            Self::NotFound(_) => "not_found",
            Self::Ambiguous(_) | Self::AmbiguousBinding(_) => "ambiguous_target",
            Self::UnsafePath(_) => "unsafe_path",
            Self::Cancelled | Self::Archive(A::Cancelled) => "cancelled",
            Self::Io(_) | Self::Archive(A::Io(_)) => "io",
            Self::Archive(A::UnsupportedVersion(_)) => "unsupported_version",
            Self::Archive(A::UnsupportedEncoding(_)) => "unsupported_encoding",
            Self::Archive(A::ParameterMismatch(_)) => "parameter_mismatch",
            Self::Archive(A::MissingPackage(_)) => "missing_package",
            Self::Archive(A::Corrupt(_)) => "invalid_archive",
            Self::Image(e) => e.code(),
            Self::Bv2(e) => e.code(),
            Self::Audio(e) => e.code(),
            Self::Model(e) => e.code(),
            Self::Animation(e) => e.code(),
            Self::Scene(_) => "scene_invalid",
            Self::Material(_) => "material_invalid",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub stage: &'static str,
    pub done: u64,
    pub total: Option<u64>,
    pub unit: &'static str,
}

/// Cooperative cancellation and synchronous progress sink. Keep the callback cheap.
#[derive(Clone)]
pub struct Task<'a> {
    pub cancel: Cancellation,
    pub progress: &'a dyn Fn(Progress),
}

impl Default for Task<'_> {
    fn default() -> Self {
        Self {
            cancel: Cancellation::default(),
            progress: &|_| {},
        }
    }
}

impl Task<'_> {
    fn emit(
        &self,
        stage: &'static str,
        done: u64,
        total: Option<u64>,
        unit: &'static str,
    ) -> Result<()> {
        (self.progress)(Progress {
            stage,
            done,
            total,
            unit,
        });
        self.cancel.check()
    }
}
