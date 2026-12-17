mod material;
mod paths;
mod resolver;
mod scenes;

pub use material::{
    Dependency, MaskEvidence, MatchKind, MaterialReport, MaterialSlot, MaterialSource,
};

use crate::{
    Catalog, Entry, Error, Filter, OutputFormat, Result, Surface, Task, catalog::Row, query::id,
};
pub(crate) use paths::{check_cache_target, prepare_directory};
use serde::Serialize;
use std::{
    collections::HashSet,
    fs,
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
};

const MAX_MANIFEST: u64 = 16 * 1024 * 1024;
const MAX_REPORT_ITEMS: usize = 10000;

#[derive(Debug, Clone)]
pub enum Selection {
    Targets(Vec<String>),
    Manifest(PathBuf),
    Filter(Filter),
    All,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "format", rename_all = "snake_case")]
pub enum ExportFormat {
    #[default]
    Raw,
    Decompile,
    Bv2Json,
    Material(OutputFormat),
    Sound(crate::SoundFormat),
    Model(crate::SceneFormat),
    Animation(crate::SceneFormat),
    Image(OutputFormat),
    Stack(OutputFormat),
}

#[derive(Debug, Clone)]
pub struct Export {
    pub selection: Selection,
    pub out: PathBuf,
    pub format: ExportFormat,
    pub surface: Surface,
}

#[derive(Debug, Default, Clone)]
pub struct ExportSettings {
    /// Request a separate raw outcome even when the conversion fails.
    pub keep_raw: bool,
    /// Empty uses local streaming catalogs if the material index is incomplete.
    pub reference_tocs: Vec<PathBuf>,
    pub scene: crate::SceneOptions,
}

#[derive(Debug, Clone, Serialize)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self {
            code: error.code(),
            message: error.to_string(),
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub struct ExportItem {
    #[serde(flatten)]
    pub format: ExportFormat,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<crate::AudioInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material: Option<MaterialReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<Box<crate::SceneReport>>,
    pub id: Option<String>,
    pub path: String,
    pub path_complete: Option<bool>,
    pub path_gaps: Vec<u16>,
    pub path_inferred: Vec<u16>,
    pub descriptor_partial: Option<bool>,
    pub descriptor_inferred: Option<bool>,
    pub marked_pages: Option<u64>,
    /// Count after the complete archive entry has decoded. Later conversion or
    /// publishing failures retain this count. An incomplete read counts zero.
    pub verified_marked_pages: u64,
    pub unsupported_pages: Option<u64>,
    pub subtree: Option<u32>,
    pub installed: Option<bool>,
    pub available: Option<bool>,
    pub unsupported: Option<bool>,
    pub output: Option<PathBuf>,
    pub bytes: u64,
    pub redirected: bool,
    pub error: Option<Failure>,
}

impl ExportItem {
    fn new(entry: &Entry, configured: bool, format: ExportFormat) -> Self {
        let marked = entry.unsupported_page_count();
        let unsupported = if configured { 0 } else { marked };
        Self {
            format,
            id: Some(id(entry.locator)),
            path: entry.path.clone(),
            path_complete: Some(entry.path_complete),
            installed: Some(entry.available),
            available: Some(entry.available && unsupported == 0),
            unsupported: Some(unsupported != 0),
            unsupported_pages: Some(unsupported),
            marked_pages: Some(marked),
            descriptor_partial: Some(entry.descriptor_partial),
            descriptor_inferred: Some(entry.descriptor_inferred),
            path_inferred: entry.path_inferred.clone(),
            path_gaps: entry.path_gaps.clone(),
            subtree: Some(entry.subtree),
            ..Self::default()
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub struct ExportReport {
    pub written: u64,
    pub failed: u64,
    pub duplicates: u64,
    pub redirected: u64,
    pub incomplete_paths: u64,
    pub bytes: u64,
    pub items: Vec<ExportItem>,
    pub omitted: u64,
}

impl ExportReport {
    fn record(&mut self, item: ExportItem, sink: &mut impl FnMut(&ExportItem)) {
        if item.error.is_some() {
            self.failed += 1;
        } else {
            self.written += 1;
        }
        self.bytes += item.bytes;
        self.redirected += u64::from(item.redirected);
        self.incomplete_paths += u64::from(item.path_complete == Some(false));
        sink(&item);
        if self.items.len() < MAX_REPORT_ITEMS {
            self.items.push(item);
        } else {
            self.omitted += 1;
        }
    }
}

/// UTF-8 text, one target per line, or a JSON string array. No globs or paths
/// relative to the manifest directory are interpreted.
pub fn read_manifest(path: &Path) -> Result<Vec<String>> {
    let mut text = zeroize::Zeroizing::new(String::new());
    fs::File::open(path)?
        .take(MAX_MANIFEST + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > MAX_MANIFEST {
        return Err(Error::Invalid("Manifest exceeds 16 MiB".into()));
    }
    let text = text.trim_start_matches('\u{feff}');
    // A configuration document is not a line-oriented target list. Reject
    // it before any individual line is retained or echoed in the report.
    if text
        .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .starts_with('{')
    {
        return Err(Error::Invalid(
            "Expected manifest lines or a JSON string array".into(),
        ));
    }
    let targets: Vec<String> = if text.trim_start().starts_with('[') {
        serde_json::from_str(text).map_err(|_| Error::Invalid("Invalid manifest array".into()))?
    } else {
        text.lines()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .collect()
    };
    if targets.is_empty() || targets.iter().any(|s| s.trim().is_empty()) {
        return Err(Error::Invalid(
            "Manifest requires at least one target and no blank JSON items".into(),
        ));
    }
    Ok(targets)
}

fn write_json(out: &mut impl Write, data: &impl Serialize) -> Result<()> {
    serde_json::to_writer_pretty(&mut *out, data).map_err(std::io::Error::other)?;
    writeln!(out)?;
    Ok(())
}

impl Catalog {
    fn select(
        &self,
        options: &Export,
        task: &Task<'_>,
        report: &mut ExportReport,
        sink: &mut impl FnMut(&ExportItem),
    ) -> Result<Vec<Row>> {
        let selection = &options.selection;
        let mut rows = Vec::new();
        match selection {
            Selection::All => rows.clone_from(&self.rows),
            Selection::Filter(filter) => {
                if filter.is_empty() {
                    return Err(Error::Invalid(
                        "Provide targets, --manifest, a filter, or explicit --all".into(),
                    ));
                }
                self.matching(filter, task, |row| {
                    rows.push(row);
                    Ok(())
                })?;
            }
            Selection::Targets(_) | Selection::Manifest(_) => {
                let from_file;
                let targets = match selection {
                    Selection::Targets(targets) => targets,
                    Selection::Manifest(path) => {
                        from_file = read_manifest(path)?;
                        &from_file
                    }
                    _ => unreachable!(),
                };
                if targets.is_empty() {
                    return Err(Error::Invalid("No extraction targets".into()));
                }
                let mut seen = HashSet::new();
                for (target, result) in targets.iter().zip(self.resolve(targets, task)?) {
                    match result {
                        Ok(row) if seen.insert(row.id) => rows.push(row),
                        Ok(_) => report.duplicates += 1,
                        Err(error) => report.record(
                            ExportItem {
                                path: target.clone(),
                                format: options.format,
                                error: Some(error.into()),
                                ..ExportItem::default()
                            },
                            sink,
                        ),
                    }
                }
            }
        }
        Ok(rows)
    }

    fn save(
        &self,
        root: &Path,
        relative: &Path,
        locator: u32,
        task: &Task<'_>,
        write: impl FnOnce(&mut fs::File) -> Result<()>,
    ) -> Result<(PathBuf, bool, u64)> {
        task.cancel.check()?;
        let parent = paths::output_parent(root, relative, &self.source.game_dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        write(temp.as_file_mut())?;
        temp.flush()?;
        let bytes = temp.as_file().metadata()?.len();
        task.cancel.check()?;
        let (path, redirected) = paths::publish(temp, &root.join(relative), locator)?;
        Ok((path, redirected, bytes))
    }

    fn export_file(
        &self,
        entry: &Entry,
        root: &Path,
        surface: Surface,
        task: &Task<'_>,
        item: &mut ExportItem,
    ) -> Result<()> {
        let relative = paths::destination(entry, item.format)?;
        let marked = entry.unsupported_page_count();
        let (output, redirected, bytes) =
            self.save(root, &relative, entry.locator, task, |file| {
                match item.format {
                    ExportFormat::Raw => {
                        self.write_entry(entry, file, task)?;
                        item.verified_marked_pages = marked;
                    }
                    ExportFormat::Image(format) | ExportFormat::Stack(format) => {
                        let input = self.image_bytes(entry, task)?;
                        item.verified_marked_pages = marked;
                        let output = if matches!(item.format, ExportFormat::Stack(_)) {
                            td2_image::encode_strip(&input, format, surface.mip)?
                        } else {
                            td2_image::encode(&input, format, surface)?
                        };
                        task.cancel.check()?;
                        file.write_all(&output)?;
                    }
                    ExportFormat::Decompile | ExportFormat::Bv2Json => {
                        let input = self.document_bytes(entry, task)?;
                        item.verified_marked_pages = marked;
                        let doc = td2_bv2::parse(&input)?;
                        let mut out = BufWriter::new(file);
                        if item.format == ExportFormat::Decompile {
                            doc.write_text(&mut out)?;
                        } else {
                            write_json(&mut out, &doc)?;
                        }
                        out.flush()?;
                    }
                    ExportFormat::Sound(format) => {
                        let input = self.sound_bytes(entry, task)?;
                        item.verified_marked_pages = marked;
                        item.audio = Some(td2_audio::probe(&input)?);
                        let output = td2_audio::encode_with_cancel(&input, format, &|| {
                            task.cancel.is_cancelled()
                        })?;
                        for bytes in output.chunks(1024 * 1024) {
                            task.cancel.check()?;
                            file.write_all(bytes)?;
                        }
                    }
                    ExportFormat::Material(_)
                    | ExportFormat::Model(_)
                    | ExportFormat::Animation(_) => unreachable!("dependency-aware export"),
                }
                Ok(())
            })?;
        item.output = Some(output);
        item.bytes = bytes;
        item.redirected = redirected;
        Ok(())
    }

    pub fn extract(&self, options: &Export, task: &Task<'_>) -> Result<ExportReport> {
        self.extract_with(options, task, |_| {})
    }

    /// The sink receives every outcome, even beyond the bounded report. Earlier
    /// completed files remain available if a later item fails or is cancelled.
    pub fn extract_with(
        &self,
        options: &Export,
        task: &Task<'_>,
        sink: impl FnMut(&ExportItem),
    ) -> Result<ExportReport> {
        self.extract_with_settings(options, &ExportSettings::default(), task, sink)
    }

    /// Each requested conversion and optional raw file has a separate outcome.
    /// Material reports include the full list of texture and parent outcomes.
    pub fn extract_with_settings(
        &self,
        options: &Export,
        settings: &ExportSettings,
        task: &Task<'_>,
        mut sink: impl FnMut(&ExportItem),
    ) -> Result<ExportReport> {
        task.cancel.check()?;
        if !settings.reference_tocs.is_empty()
            && !matches!(
                options.format,
                ExportFormat::Material(_) | ExportFormat::Model(_) | ExportFormat::Animation(_)
            )
        {
            return Err(Error::Invalid(
                "Reference catalogs require --material or a model scene".into(),
            ));
        }
        settings
            .scene
            .validate(options.format, !settings.reference_tocs.is_empty())?;
        if matches!(options.format, ExportFormat::Stack(OutputFormat::Dds))
            || (matches!(options.format, ExportFormat::Stack(_))
                && (options.surface.layer != 0 || options.surface.depth != 0))
        {
            return Err(Error::Invalid(
                "Stacking requires PNG, TIFF or TGA without a layer or depth selection".into(),
            ));
        }
        if options.surface != Surface::default()
            && !matches!(
                options.format,
                ExportFormat::Image(f) | ExportFormat::Stack(f) | ExportFormat::Material(f) if f != OutputFormat::Dds
            )
        {
            return Err(Error::Invalid(
                "Surface selection requires PNG, TIFF or TGA".into(),
            ));
        }
        let mut report = ExportReport::default();
        let rows = self.select(options, task, &mut report, &mut sink)?;
        if rows.is_empty() {
            return Ok(report);
        }
        let total = rows.len() as u64;
        task.emit("extract", 0, Some(total), "entries")?;
        let root = prepare_directory(&options.out, &self.source.game_dir)?;
        let mut materials = material::Batch::new(self, &root, settings, options.surface);
        let mut scenes = scenes::Batch::new(self, &root, settings);
        let extra_raw =
            (settings.keep_raw && options.format != ExportFormat::Raw).then_some(ExportFormat::Raw);
        for (i, row) in rows.into_iter().enumerate() {
            task.cancel.check()?;
            let entry = self.entry(row)?;
            for format in std::iter::once(options.format).chain(extra_raw) {
                let mut item = ExportItem::new(&entry, self.archive.has_parameters(), format);
                let result = match format {
                    ExportFormat::Material(image) => {
                        materials.export(&entry, image, task, &mut item)
                    }
                    ExportFormat::Model(format) | ExportFormat::Animation(format) => {
                        scenes.export(&entry, format, task, &mut item)
                    }
                    _ => self.export_file(&entry, &root, options.surface, task, &mut item),
                };
                match result {
                    Ok(()) => {}
                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                    Err(error) => item.error = Some(error.into()),
                }
                report.record(item, &mut sink);
            }
            task.emit("extract", i as u64 + 1, Some(total), "entries")?;
        }
        Ok(report)
    }
}
