use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use td2_core::{
    Availability, Error, Export, ExportFormat, ExportSettings, Filter, OutputFormat, ReadFormat,
    Result, SceneFormat, SceneOptions, Selection, Session, SoundFormat, Source, Surface,
};

#[derive(Parser)]
#[command(
    name = "td2-extract",
    version,
    about = "Offline TD2 resource catalog and extractor",
    after_help = "Start with setup. Use doctor for read-only checks. Targets are exact indexed paths or @xxxxxxxx IDs from search."
)]
pub struct Cli {
    /// Installation root containing hunter/sdf/pc/data/sdf.sdftoc
    #[arg(long, global = true, conflicts_with = "toc")]
    game_dir: Option<PathBuf>,
    /// Select one explicit TOC in place of installation discovery
    #[arg(long, global = true)]
    toc: Option<PathBuf>,
    /// Override the per-installation cache directory
    #[arg(long, global = true)]
    index_dir: Option<PathBuf>,
    /// Read optional v37 parameters from a local JSON file (overrides TD2_KEYFILE). Pass a path only.
    #[arg(long, global = true, value_name = "PATH")]
    keyfile: Option<PathBuf>,
    /// Write one JSON object on stdout and progress events as JSONL on stderr
    #[arg(long, global = true)]
    pub json: bool,
    /// Suppress progress events
    #[arg(long, global = true)]
    pub quiet: bool,
    #[command(subcommand)]
    pub action: Action,
}

impl Cli {
    pub fn session(&self) -> Result<Session> {
        let path = self
            .keyfile
            .clone()
            .or_else(|| std::env::var_os("TD2_KEYFILE").map(PathBuf::from));
        let Some(path) = path else {
            return Ok(Session::default());
        };
        let session = Session::from_key_file(&path)?;
        // Keep the private input out of paths reported by readers and exporters.
        let file = path.canonicalize().map_err(|_| Error::KeyFileIo)?;
        let same = |p: &PathBuf| p == &path || p.canonicalize().is_ok_and(|p| p == file);
        let game_env = if self.game_dir.is_none() && self.toc.is_none() {
            std::env::var_os("TD2_GAME_DIR").map(PathBuf::from)
        } else {
            None
        };
        let conflict = self
            .game_dir
            .as_ref()
            .or(game_env.as_ref())
            .is_some_and(same)
            || self.toc.as_ref().is_some_and(same)
            || self.index_dir.as_ref().is_some_and(same)
            || match &self.action {
                Action::Extract(options) => {
                    same(&options.out)
                        || options.manifest.as_ref().is_some_and(same)
                        || options.references.iter().any(same)
                }
                Action::PathEvidence(options) => options.references.iter().any(same),
                _ => false,
            };
        if conflict {
            return Err(Error::Invalid(
                "Use the configuration file only as --keyfile or TD2_KEYFILE.".into(),
            ));
        }
        Ok(session)
    }

    pub fn source(&self) -> Source {
        Source {
            game_dir: self.game_dir.clone(),
            toc: self.toc.clone(),
            index_dir: self.index_dir.clone(),
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum Action {
    /// Discover the installation and create, reuse or refresh a validated local index
    Setup,
    /// Check installation, TOC, configured parameters and cache without reading package pages
    Doctor,
    /// Build or replace the separate catalog for the active configuration mode
    Index,
    /// Summarize indexed files, optionally restricted to a matching subset
    Stats {
        /// Omit individual packages but keep counts, groups and the scan report
        #[arg(long)]
        summary: bool,
        #[command(flatten)]
        filters: Filters,
    },
    /// Compare known suffixes with complete TOCs and show unverified path candidates
    PathEvidence(crate::evidence::EvidenceArgs),
    /// Search the catalog; keywords must all occur in the known path
    Search {
        #[arg(value_name = "WORD")]
        words: Vec<String>,
        #[command(flatten)]
        filters: Filters,
        /// Zero-based result offset
        #[arg(long, default_value_t = 0)]
        offset: usize,
        /// Number of hits to return (0 to count only, maximum 10000)
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Show the stored path, chunk table, package inventory and logical sizes
    Inspect {
        target: String,
        /// Also read the entry and inspect the WEM or BNK container
        #[arg(long)]
        sound: bool,
        /// Decode an MMB and list geometry, skinning and LOD counts
        #[arg(long, conflicts_with = "sound")]
        model: bool,
        /// Inspect the clip, sample rate and track counts
        #[arg(long, conflicts_with_all = ["sound", "model"])]
        animation: bool,
    },
    /// Read an exact entry or a byte range without exporting it
    Read {
        target: String,
        #[arg(long, default_value_t = 0)]
        offset: u64,
        /// Requested byte count (default 256, or all remaining bytes for SHA-256)
        #[arg(long)]
        length: Option<u64>,
        #[arg(long, value_enum, default_value_t = Format::Hex)]
        format: Format,
    },
    /// Export original files, documents, textures, materials, audio or scenes without overwriting
    Extract(ExtractArgs),
}

impl Action {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::Doctor => "doctor",
            Self::Index => "index",
            Self::Stats { .. } => "stats",
            Self::Search { .. } => "search",
            Self::PathEvidence(_) => "path-evidence",
            Self::Inspect { .. } => "inspect",
            Self::Read { .. } => "read",
            Self::Extract(_) => "extract",
        }
    }
}

#[derive(Debug, Args)]
pub struct Filters {
    /// Match one exact path (case-insensitive)
    #[arg(long)]
    path: Option<String>,
    /// Require a path prefix
    #[arg(long)]
    prefix: Option<String>,
    /// Extension, repeatable or comma-separated
    #[arg(long = "ext", value_delimiter = ',')]
    extensions: Vec<String>,
    /// Require this substring, repeatable
    #[arg(long = "keyword", alias = "contains", short = 'k')]
    keywords: Vec<String>,
    /// Exclude paths containing this substring, repeatable
    #[arg(long)]
    exclude: Vec<String>,
    /// Inferred group, such as image or audio
    #[arg(long)]
    category: Option<String>,
    /// Filter by package and encoding support
    #[arg(long, value_enum)]
    availability: Option<Status>,
    /// Select by root, unknown characters or structurally inferred characters
    #[arg(long, value_enum)]
    path_state: Option<PathState>,
    /// Select descriptors by the evidence for their metadata
    #[arg(long, value_enum)]
    descriptor: Option<Descriptor>,
}

impl Filters {
    pub fn filter(self) -> Filter {
        Filter {
            path: self.path,
            prefix: self.prefix,
            extensions: self.extensions,
            keywords: self.keywords,
            exclude: self.exclude,
            category: self.category,
            availability: self.availability.map(|a| match a {
                Status::Available => Availability::Available,
                Status::Installed => Availability::Installed,
                Status::Missing => Availability::Missing,
                Status::Unsupported => Availability::Unsupported,
                Status::InstalledUnsupported => Availability::InstalledUnsupported,
                Status::MissingUnsupported => Availability::MissingUnsupported,
                Status::Marked => Availability::Marked,
                Status::InstalledMarked => Availability::InstalledMarked,
                Status::MissingMarked => Availability::MissingMarked,
            }),
            path_complete: match self.path_state {
                Some(PathState::Complete) => Some(true),
                Some(PathState::Partial) => Some(false),
                _ => None,
            },
            path_has_inference: matches!(self.path_state, Some(PathState::Inferred))
                .then_some(true),
            descriptor_partial: match self.descriptor {
                Some(Descriptor::Partial) => Some(true),
                Some(Descriptor::Direct) => Some(false),
                _ => None,
            },
            descriptor_inferred: match self.descriptor {
                Some(Descriptor::Inferred) => Some(true),
                Some(Descriptor::Direct) => Some(false),
                _ => None,
            },
            path_has_gaps: match self.path_state {
                Some(PathState::Gaps) => Some(true),
                Some(PathState::Known) => Some(false),
                _ => None,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Status {
    /// All packages are present and decoding can be attempted
    Available,
    Installed,
    Missing,
    Unsupported,
    InstalledUnsupported,
    MissingUnsupported,
    /// Contains a marked compressed page regardless of the active configuration
    Marked,
    /// All packages are present and the entry has a marked compressed page
    InstalledMarked,
    /// A required package is missing and the entry has a marked compressed page
    MissingMarked,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PathState {
    Complete,
    Partial,
    Known,
    Gaps,
    Inferred,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Descriptor {
    /// All descriptor bytes were available
    Direct,
    /// Unused or opaque bits are unavailable
    Partial,
    /// A decoding field was uniquely determined from structure
    Inferred,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Format {
    Hex,
    Utf8,
    Sha256,
}
impl From<Format> for ReadFormat {
    fn from(format: Format) -> Self {
        match format {
            Format::Hex => Self::Hex,
            Format::Utf8 => Self::Utf8,
            Format::Sha256 => Self::Sha256,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Image {
    Png,
    Dds,
    Tiff,
    Tga,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Sound {
    Wav,
    Flac,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Scene {
    Glb,
    Gltf,
}

impl From<Scene> for SceneFormat {
    fn from(value: Scene) -> Self {
        match value {
            Scene::Glb => Self::Glb,
            Scene::Gltf => Self::Gltf,
        }
    }
}

#[derive(Debug, Args)]
#[command(group(clap::ArgGroup::new("conversion").args(["image", "decompile", "bv2_json", "sound", "model", "animation"])))]
pub struct ExtractArgs {
    /// Exact paths or @xxxxxxxx IDs
    #[arg(value_name = "TARGET")]
    targets: Vec<String>,
    /// UTF-8, one target per line or a JSON array of strings
    #[arg(long)]
    manifest: Option<PathBuf>,
    /// Explicitly select every indexed entry
    #[arg(long)]
    all: bool,
    #[command(flatten)]
    filters: Filters,
    /// Output directory outside the game installation
    #[arg(long, short = 'o')]
    out: PathBuf,
    /// Save original bytes (default), even if a requested conversion fails
    #[arg(long)]
    raw: bool,
    /// Write a readable UTF-8 representation of the document
    #[arg(long)]
    decompile: bool,
    /// Export a structured document as a JSON file
    #[arg(long)]
    bv2_json: bool,
    /// Convert all resolved material textures into one folder per material
    #[arg(long, requires = "image", conflicts_with = "stack")]
    material: bool,
    /// Complete reference TOC for material or model paths, repeatable (default local streaming TOCs)
    #[arg(long = "reference-toc")]
    references: Vec<PathBuf>,
    /// Export a model and its skeleton as a self-contained scene
    #[arg(long, value_enum)]
    model: Option<Scene>,
    /// Export an animation and its hierarchy, optionally on a model
    #[arg(long, value_enum)]
    animation: Option<Scene>,
    /// Clip to bind to each selected model (indexed path or @id)
    #[arg(long, requires = "model", value_name = "TARGET")]
    with_animation: Option<String>,
    /// MMB to bind to each selected animation (indexed path or @id)
    #[arg(long, requires = "animation", value_name = "TARGET")]
    skeleton: Option<String>,
    /// Select one model LOD (default 0)
    #[arg(long)]
    lod: Option<u32>,
    /// Explicit graph object for model materials (indexed path or @id)
    #[arg(long, value_name = "TARGET")]
    graph: Option<String>,
    /// Embed resolved Color textures as PNG for a model
    #[arg(long)]
    textures: bool,
    /// Decode supported audio. Add --raw to preserve the original too
    #[arg(long, value_enum)]
    sound: Option<Sound>,
    /// Convert to DDS or a single raster surface
    #[arg(long, value_enum)]
    image: Option<Image>,
    /// Stack all layers, faces or slices vertically at the chosen mip
    #[arg(long, alias = "all-layers", requires = "image", conflicts_with_all = ["layer", "depth"])]
    stack: bool,
    /// Array layer or cube face
    #[arg(long, default_value_t = 0)]
    layer: u32,
    /// Mipmap index
    #[arg(long, default_value_t = 0)]
    mip: u8,
    /// Volume slice
    #[arg(long, default_value_t = 0)]
    depth: u32,
}

impl ExtractArgs {
    pub fn options(self) -> Result<(Export, ExportSettings)> {
        let filters = self.filters.filter();
        let selection = match (
            self.targets.is_empty(),
            self.manifest,
            self.all,
            filters.is_empty(),
        ) {
            (true, None, true, true) => Selection::All,
            (false, None, false, true) => Selection::Targets(self.targets),
            (true, Some(path), false, true) => Selection::Manifest(path),
            (true, None, false, false) => Selection::Filter(filters),
            _ => {
                return Err(Error::Invalid(
                    "Choose exactly one of targets, --manifest, search filters or --all".into(),
                ));
            }
        };
        let format = match self.image {
            None if self.decompile => ExportFormat::Decompile,
            None if self.bv2_json => ExportFormat::Bv2Json,
            None if self.model.is_some() => ExportFormat::Model(self.model.unwrap().into()),
            None if self.animation.is_some() => {
                ExportFormat::Animation(self.animation.unwrap().into())
            }
            None => match self.sound {
                Some(Sound::Wav) => ExportFormat::Sound(SoundFormat::Wav),
                Some(Sound::Flac) => ExportFormat::Sound(SoundFormat::Flac),
                None => ExportFormat::Raw,
            },
            Some(image) => ExportFormat::Image(match image {
                Image::Png => OutputFormat::Png,
                Image::Dds => OutputFormat::Dds,
                Image::Tiff => OutputFormat::Tiff,
                Image::Tga => OutputFormat::Tga,
            }),
        };
        let format = match (self.stack, format) {
            (true, ExportFormat::Image(f)) => ExportFormat::Stack(f),
            (_, ExportFormat::Image(f)) if self.material => ExportFormat::Material(f),
            _ => format,
        };
        let settings = ExportSettings {
            keep_raw: self.raw,
            reference_tocs: self.references,
            scene: SceneOptions {
                lod: self.lod,
                graph: self.graph,
                textures: self.textures,
                with_animation: self.with_animation,
                skeleton: self.skeleton,
            },
        };
        Ok((
            Export {
                selection,
                format,
                out: self.out,
                surface: Surface {
                    layer: self.layer,
                    mip: self.mip,
                    depth: self.depth,
                },
            },
            settings,
        ))
    }
}
