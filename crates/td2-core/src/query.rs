mod read;

use crate::{
    Catalog, Chunk, Entry, Error, Result, Task,
    catalog::{
        COMPLETE, DESCRIPTOR_INFERRED, DESCRIPTOR_PARTIAL, EXTENSION_GAP, HEADER, PATH_INFERRED,
        PRESENT, Record, Row, UNSUPPORTED, category, extension, extension_obscured, normalize,
    },
};
pub use read::{ReadFormat, ReadResult};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Available,
    Installed,
    Missing,
    Unsupported,
    InstalledUnsupported,
    MissingUnsupported,
    Marked,
    InstalledMarked,
    MissingMarked,
}

/// All populated conditions must match. Extensions form an OR group.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub path: Option<String>,
    pub prefix: Option<String>,
    pub extensions: Vec<String>,
    pub keywords: Vec<String>,
    pub exclude: Vec<String>,
    pub category: Option<String>,
    pub availability: Option<Availability>,
    pub path_complete: Option<bool>,
    pub path_has_gaps: Option<bool>,
    pub path_has_inference: Option<bool>,
    pub descriptor_partial: Option<bool>,
    pub descriptor_inferred: Option<bool>,
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        self.path.is_none()
            && self.prefix.is_none()
            && self.extensions.is_empty()
            && self.keywords.is_empty()
            && self.exclude.is_empty()
            && self.category.is_none()
            && self.availability.is_none()
            && self.path_complete.is_none()
            && self.path_has_gaps.is_none()
            && self.path_has_inference.is_none()
            && self.descriptor_partial.is_none()
            && self.descriptor_inferred.is_none()
    }

    fn prepared(&self) -> Result<Self> {
        let term = |s: &String| {
            if s.trim().is_empty() {
                Err(Error::Invalid("Empty search term".into()))
            } else {
                Ok(normalize(s))
            }
        };
        let extensions = self
            .extensions
            .iter()
            .map(|s| {
                let ext = s.trim_start_matches('.');
                if ext.is_empty() || ext.contains(['/', '\\', '.']) {
                    return Err(Error::Invalid(format!("Invalid extension {s:?}")));
                }
                Ok(ext.to_lowercase())
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            path: self.path.as_ref().map(term).transpose()?,
            prefix: self.prefix.as_ref().map(term).transpose()?,
            extensions,
            keywords: self.keywords.iter().map(term).collect::<Result<_>>()?,
            exclude: self.exclude.iter().map(term).collect::<Result<_>>()?,
            category: self.category.as_ref().map(term).transpose()?,
            availability: self.availability,
            path_complete: self.path_complete,
            path_has_gaps: self.path_has_gaps,
            path_has_inference: self.path_has_inference,
            descriptor_partial: self.descriptor_partial,
            descriptor_inferred: self.descriptor_inferred,
        })
    }

    fn matches(&self, record: &Record<'_>, configured: bool) -> bool {
        let key = record.key;
        let present = record.flags & PRESENT != 0;
        let marked = record.flags & UNSUPPORTED != 0;
        let unsupported = marked && !configured;
        if !match self.availability {
            None => true,
            Some(Availability::Available) => present && !unsupported,
            Some(Availability::Installed) => present,
            Some(Availability::Missing) => !present,
            Some(Availability::Unsupported) => unsupported,
            Some(Availability::InstalledUnsupported) => present && unsupported,
            Some(Availability::MissingUnsupported) => !present && unsupported,
            Some(Availability::Marked) => marked,
            Some(Availability::InstalledMarked) => present && marked,
            Some(Availability::MissingMarked) => !present && marked,
        } {
            return false;
        }
        if self
            .path_complete
            .is_some_and(|v| v != (record.flags & COMPLETE != 0))
        {
            return false;
        }
        if self
            .path_has_gaps
            .is_some_and(|v| v != (record.flags & crate::catalog::GAPS != 0))
        {
            return false;
        }
        if self
            .path_has_inference
            .is_some_and(|v| v != (record.flags & PATH_INFERRED != 0))
            || self
                .descriptor_partial
                .is_some_and(|v| v != (record.flags & DESCRIPTOR_PARTIAL != 0))
            || self
                .descriptor_inferred
                .is_some_and(|v| v != (record.flags & DESCRIPTOR_INFERRED != 0))
        {
            return false;
        }
        if self.path.as_ref().is_some_and(|path| path != key)
            || self
                .prefix
                .as_ref()
                .is_some_and(|prefix| !key.starts_with(prefix))
        {
            return false;
        }
        if !self.extensions.is_empty() || self.category.is_some() {
            let ext = extension(key, record.flags & EXTENSION_GAP != 0);
            if !self.extensions.is_empty() && !self.extensions.iter().any(|s| s == ext) {
                return false;
            }
            if self
                .category
                .as_ref()
                .is_some_and(|c| c != category(ext, record.flags & HEADER != 0))
            {
                return false;
            }
        }
        self.keywords.iter().all(|k| key.contains(k))
            && !self.exclude.iter().any(|k| key.contains(k))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Page {
    pub offset: usize,
    pub limit: usize,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            offset: 0,
            limit: 50,
        }
    }
}

pub(crate) fn id(locator: u32) -> String {
    format!("@{locator:08x}")
}

fn parse_id(target: &str) -> Option<u32> {
    let digits = target.strip_prefix('@')?;
    if digits.len() != 8 || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub id: String,
    pub path: String,
    pub path_complete: bool,
    pub path_gaps: Vec<u16>,
    pub path_inferred: Vec<u16>,
    pub descriptor_partial: bool,
    pub descriptor_inferred: bool,
    pub subtree: u32,
    pub category: &'static str,
    pub extension: String,
    pub stored_size: u64,
    pub decoded_size: u64,
    pub installed: bool,
    /// This session can attempt the read. Data pages are checked only on use.
    pub available: bool,
    pub unsupported: bool,
    pub marked_pages: u64,
    pub unsupported_pages: u64,
}

impl Item {
    pub(crate) fn from_entry(entry: &Entry, configured: bool) -> Self {
        let marked_pages = entry.unsupported_page_count();
        let unsupported_pages = if configured { 0 } else { marked_pages };
        let key = normalize(&entry.path);
        let ext = extension(&key, extension_obscured(&entry.path, &entry.path_gaps));
        Self {
            id: id(entry.locator),
            path: entry.path.clone(),
            path_complete: entry.path_complete,
            path_gaps: entry.path_gaps.clone(),
            path_inferred: entry.path_inferred.clone(),
            descriptor_partial: entry.descriptor_partial,
            descriptor_inferred: entry.descriptor_inferred,
            subtree: entry.subtree,
            category: category(ext, entry.header_format.is_some()),
            extension: ext.to_owned(),
            stored_size: entry.stored_size,
            decoded_size: entry.decoded_size,
            installed: entry.available,
            available: entry.available && unsupported_pages == 0,
            unsupported: unsupported_pages != 0,
            marked_pages,
            unsupported_pages,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub items: Vec<Item>,
}

/// Position of the marked compressed pages within one chunk.
#[derive(Debug, Clone, Serialize)]
pub struct UnsupportedChunk {
    pub chunk_index: usize,
    pub package_id: u16,
    pub page_indices: Vec<u32>,
}

#[derive(Debug, Serialize)]
pub struct Inspection {
    #[serde(flatten)]
    pub item: Item,
    pub locator: u32,
    pub header_format: Option<String>,
    pub header_index: Option<u32>,
    pub header_size: u32,
    pub chunks: Vec<Chunk>,
    pub marked_chunks: Vec<UnsupportedChunk>,
    pub unsupported_chunks: Vec<UnsupportedChunk>,
    pub packages: Vec<td2_archive::Package>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<crate::AudioInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<crate::ModelInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub animation: Option<crate::AnimationInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified_marked_pages: Option<u64>,
}

impl Catalog {
    pub(crate) fn matching(
        &self,
        filter: &Filter,
        task: &Task<'_>,
        mut visit: impl FnMut(Row) -> Result<()>,
    ) -> Result<()> {
        self.matching_records(filter, task, |row, _| visit(row))
    }

    fn matching_records(
        &self,
        filter: &Filter,
        task: &Task<'_>,
        mut visit: impl FnMut(Row, &Record<'_>) -> Result<()>,
    ) -> Result<()> {
        let filter = filter.prepared()?;
        let total = self.rows.len() as u64;
        for (i, &row) in self.rows.iter().enumerate() {
            if i % 32768 == 0 {
                task.emit("search", i as u64, Some(total), "entries")?;
            }
            let record = self.record(row)?;
            if filter.matches(&record, self.archive.has_parameters()) {
                visit(row, &record)?;
            }
        }
        task.emit("search", total, Some(total), "entries")
    }

    pub fn search(&self, filter: &Filter, page: Page, task: &Task<'_>) -> Result<SearchResult> {
        self.search_by(filter, page, task, |_, _| true)
    }

    /// Apply an additional predicate to the inferred category and normalized
    /// extension before counting or paging. Only page hits decode descriptors.
    pub fn search_by(
        &self,
        filter: &Filter,
        page: Page,
        task: &Task<'_>,
        mut include: impl FnMut(&str, &str) -> bool,
    ) -> Result<SearchResult> {
        if page.limit > 10000 {
            return Err(Error::Invalid("Page limit exceeds 10000".into()));
        }
        let mut result = SearchResult {
            total: 0,
            offset: page.offset,
            limit: page.limit,
            items: Vec::new(),
        };
        self.matching_records(filter, task, |row, record| {
            let ext = extension(record.key, record.flags & EXTENSION_GAP != 0);
            if !include(category(ext, record.flags & HEADER != 0), ext) {
                return Ok(());
            }
            if result.total >= page.offset && result.items.len() < page.limit {
                result.items.push(Item::from_entry(
                    &self.entry(row)?,
                    self.archive.has_parameters(),
                ));
            }
            result.total += 1;
            Ok(())
        })?;
        Ok(result)
    }

    /// A manifest performs one sequential path scan, independent of its length.
    /// ID-only selections use logarithmic lookups without scanning paths.
    pub(crate) fn resolve(&self, targets: &[String], task: &Task<'_>) -> Result<Vec<Result<Row>>> {
        task.cancel.check()?;
        let mut paths = HashMap::<String, Option<Row>>::new();
        let mut ambiguous = std::collections::HashSet::new();
        let mut gapped = std::collections::HashSet::new();
        for target in targets {
            if parse_id(target).is_none() {
                paths.insert(normalize(target), None);
            }
        }
        if !paths.is_empty() {
            let total = self.rows.len() as u64;
            for (i, &row) in self.rows.iter().enumerate() {
                if i % 32768 == 0 {
                    task.emit("resolve", i as u64, Some(total), "entries")?;
                }
                let record = self.record(row)?;
                if record.flags & crate::catalog::GAPS != 0 {
                    if paths.contains_key(record.key) {
                        gapped.insert(record.key);
                    }
                    continue;
                }
                let key = record.key;
                if let Some(found) = paths.get_mut(key)
                    && found.replace(row).is_some()
                {
                    ambiguous.insert(key);
                }
            }
            task.emit("resolve", total, Some(total), "entries")?;
        }
        Ok(targets
            .iter()
            .map(|target| {
                let row = if let Some(locator) = parse_id(target) {
                    self.rows
                        .binary_search_by_key(&locator, |r| r.id)
                        .ok()
                        .map(|i| self.rows[i])
                } else {
                    let key = normalize(target);
                    if gapped.contains(key.as_str()) {
                        return Err(Error::Invalid("This path contains unknown symbols. Select the @id shown by search.".into()));
                    }
                    if ambiguous.contains(key.as_str()) {
                        return Err(Error::Ambiguous(target.clone()));
                    }
                    paths.get(&key).copied().flatten()
                };
                row.ok_or_else(|| {
                    if target.contains('?') {
                        Error::Invalid("No exact match. If ? denotes an unknown symbol, use the @id shown by search.".into())
                    } else { Error::NotFound(target.clone()) }
                })
            })
            .collect())
    }

    /// Raw archive descriptor. Its legacy unsupported flags describe marked
    /// pages independent of this session. Use [Self::inspect] for capability.
    pub fn lookup(&self, target: &str, task: &Task<'_>) -> Result<Entry> {
        let row = self
            .resolve(&[target.to_owned()], task)?
            .pop()
            .expect("one requested target")?;
        self.entry(row)
    }

    pub fn inspect(&self, target: &str, task: &Task<'_>) -> Result<Inspection> {
        self.inspect_entry(self.lookup(target, task)?, false)
    }

    /// Explicitly opt in to reading the logical audio file during inspection.
    pub fn inspect_sound(&self, target: &str, task: &Task<'_>) -> Result<Inspection> {
        let entry = self.lookup(target, task)?;
        let bytes = self.sound_bytes(&entry, task)?;
        let mut info = self.inspect_entry(entry, true)?;
        info.audio = Some(td2_audio::probe(&bytes)?);
        Ok(info)
    }

    pub fn inspect_model(&self, target: &str, task: &Task<'_>) -> Result<Inspection> {
        let entry = self.lookup(target, task)?;
        let model = self.decode_model(&entry, &mut 0, task)?;
        let mut info = self.inspect_entry(entry, true)?;
        info.model = Some(crate::ModelInfo::from(&model));
        Ok(info)
    }

    pub fn inspect_animation(&self, target: &str, task: &Task<'_>) -> Result<Inspection> {
        let entry = self.lookup(target, task)?;
        let animation = self.decode_animation(&entry, &mut 0, task)?;
        let mut info = self.inspect_entry(entry, true)?;
        info.animation = Some(crate::AnimationInfo::from(&animation));
        Ok(info)
    }

    fn inspect_entry(&self, entry: Entry, verified: bool) -> Result<Inspection> {
        let packages = self
            .archive
            .packages()
            .iter()
            .filter(|p| entry.chunks.iter().any(|c| c.package_id == p.id))
            .cloned()
            .collect();
        let marked_chunks: Vec<_> = entry
            .chunks
            .iter()
            .enumerate()
            .filter_map(|(chunk_index, chunk)| {
                let page_indices: Vec<_> = chunk.unsupported_page_indices().collect();
                (!page_indices.is_empty()).then_some(UnsupportedChunk {
                    chunk_index,
                    package_id: chunk.package_id,
                    page_indices,
                })
            })
            .collect();
        Ok(Inspection {
            verified_marked_pages: verified.then(|| entry.unsupported_page_count()),
            audio: None,
            model: None,
            animation: None,
            unsupported_chunks: if self.archive.has_parameters() {
                Vec::new()
            } else {
                marked_chunks.clone()
            },
            marked_chunks,
            item: Item::from_entry(&entry, self.archive.has_parameters()),
            locator: entry.locator,
            header_index: entry.header_index,
            header_format: entry.header_format,
            header_size: entry.header_size,
            chunks: entry.chunks,
            packages,
        })
    }
}
