use super::{
    ExportFormat, ExportItem, ExportSettings, Failure, paths, resolver::Index, write_json,
};
use crate::{
    Catalog, Entry, Error, Item, OutputFormat, Result, Surface, Task, TextureSlot,
    catalog::normalize, evidence::ReferenceHit, query::id,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

const MAX_PARENTS: usize = 16;
const MAX_SLOTS: usize = 4096;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    Indexed,
    KnownSuffix,
    Direct,
    Subtree,
    Masked,
    /// Unique within this chain against an indexed mask. No independent file copy.
    MaterialMask,
}

#[derive(Debug, Clone, Serialize)]
pub struct MaskEvidence {
    pub prefix: String,
    pub anchors: usize,
    pub content_matches: usize,
    /// Confirms the image format, not the missing path characters.
    pub dds_validated: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct Dependency {
    /// As written in the declaring document. Never used as an output path.
    pub path: String,
    pub target: Option<Item>,
    pub resolution: Option<MatchKind>,
    pub candidate_path: Option<String>,
    pub reference: Option<ReferenceHit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask_evidence: Option<MaskEvidence>,
    pub candidate_count: usize,
    /// The first 16 alternatives for ambiguous references.
    pub candidate_ids: Vec<String>,
    pub verified_marked_pages: u64,
    pub error: Option<Failure>,
}

#[derive(Debug, Serialize)]
pub struct MaterialSource {
    #[serde(flatten)]
    pub dependency: Dependency,
    pub parent: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct MaterialSlot {
    pub declared_by: String,
    pub slot: String,
    #[serde(flatten)]
    pub dependency: Dependency,
    pub empty: bool,
    pub reused: bool,
    pub output: Option<PathBuf>,
    /// Digest of the published texture, also present on slots reusing it.
    pub sha256: Option<String>,
    /// Newly written bytes for this slot. Reuses contribute zero.
    pub bytes: u64,
    pub redirected: bool,
}

#[derive(Debug, Serialize)]
pub struct MaterialReport {
    pub toc_sha256: String,
    pub id: String,
    pub path: String,
    pub image: OutputFormat,
    /// Raster selection. DDS preserves the whole texture.
    pub surface: Option<Surface>,
    pub parent: Option<String>,
    pub parents: Vec<MaterialSource>,
    pub slots: Vec<MaterialSlot>,
    /// Number of local declarations, including explicit empty slots.
    pub local_slots: usize,
    /// The selected material itself declares no nonempty texture paths.
    pub local_empty: bool,
    /// All declarations, including inherited ones, are empty with no failures.
    pub empty: bool,
    pub written: usize,
    pub failed: usize,
    pub evidence_error: Option<Failure>,
}

struct Bindings {
    parent: Option<String>,
    slots: Vec<TextureSlot>,
}

pub(super) struct Batch<'a> {
    catalog: &'a Catalog,
    root: &'a Path,
    settings: &'a ExportSettings,
    surface: Surface,
    index: Option<Index<'a>>,
}

impl<'a> Batch<'a> {
    pub fn new(
        catalog: &'a Catalog,
        root: &'a Path,
        settings: &'a ExportSettings,
        surface: Surface,
    ) -> Self {
        Self {
            catalog,
            root,
            settings,
            surface,
            index: None,
        }
    }

    fn resolve(
        &mut self,
        dependency: &mut Dependency,
        declarations: &[String],
        task: &Task<'_>,
    ) -> Result<Entry> {
        let index = match &mut self.index {
            Some(index) => index,
            None => self
                .index
                .insert(Index::build(self.catalog, self.settings, task)?),
        };
        if !self.settings.reference_tocs.is_empty() && index.evidence_error.is_some() {
            return Err(Error::Material(
                "cannot validate requested reference catalogs",
            ));
        }
        index.resolve(dependency, declarations, task)
    }

    fn read(&self, entry: &Entry, verified: &mut u64, task: &Task<'_>) -> Result<Bindings> {
        let input = self.catalog.document_bytes(entry, task)?;
        *verified = entry.unsupported_page_count();
        let doc = td2_bv2::parse(&input)?;
        if !doc.is_material() {
            return Err(Error::Material("document has no material structure"));
        }
        Ok(Bindings {
            parent: doc.parent_material().map(str::to_owned),
            slots: doc.checked_texture_slots()?,
        })
    }

    fn collect(
        &mut self,
        mut doc: Bindings,
        entry: &Entry,
        report: &mut MaterialReport,
        task: &Task<'_>,
    ) -> Result<()> {
        let mut source = entry.locator;
        let mut visited = HashSet::from([source]);
        loop {
            task.cancel.check()?;
            let slots = doc.slots;
            if report.slots.len() + slots.len() > MAX_SLOTS {
                return Err(Error::Material("more than 4096 texture slots"));
            }
            for slot in slots {
                report.slots.push(MaterialSlot {
                    declared_by: id(source),
                    slot: slot.slot,
                    empty: slot.path.is_empty(),
                    dependency: Dependency {
                        path: slot.path,
                        ..Default::default()
                    },
                    reused: false,
                    output: None,
                    sha256: None,
                    bytes: 0,
                    redirected: false,
                });
            }
            let Some(path) = doc.parent.filter(|s| !s.is_empty()) else {
                break;
            };
            let mut dep = Dependency {
                path,
                ..Default::default()
            };
            let next = (|| {
                if report.parents.len() >= MAX_PARENTS {
                    return Err(Error::Material("parent chain exceeds 16 documents"));
                }
                let parent = self.resolve(&mut dep, &[], task)?;
                source = parent.locator;
                if !visited.insert(source) {
                    return Err(Error::Material("cycle in parent chain"));
                }
                self.read(&parent, &mut dep.verified_marked_pages, task)
            })();
            match next {
                Ok(parent) => {
                    doc = parent;
                    report.parents.push(MaterialSource {
                        dependency: dep,
                        parent: doc.parent.clone(),
                    });
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => {
                    dep.error = Some(error.into());
                    report.failed += 1;
                    report.parents.push(MaterialSource {
                        dependency: dep,
                        parent: None,
                    });
                    break;
                }
            }
        }
        Ok(())
    }

    fn save_slot(
        &mut self,
        slot: &mut MaterialSlot,
        dir: &Path,
        image: OutputFormat,
        saved: &mut HashMap<u32, (PathBuf, String)>,
        declarations: &[String],
        task: &Task<'_>,
    ) -> Result<()> {
        let entry = self.resolve(&mut slot.dependency, declarations, task)?;
        if let Some((path, digest)) = saved.get(&entry.locator) {
            slot.output = Some(path.clone());
            slot.sha256 = Some(digest.clone());
            slot.reused = true;
            if let Some(mask) = &mut slot.dependency.mask_evidence {
                mask.dds_validated = true;
            }
            return Ok(());
        }
        let indexed = paths::destination(&entry, ExportFormat::Image(image))?;
        let name = indexed
            .file_name()
            .ok_or(Error::Material("invalid texture name"))?;
        let mut digest = Sha256::new();
        let (output, redirected, bytes) =
            self.catalog
                .save(self.root, &dir.join(name), entry.locator, task, |file| {
                    let input = self.catalog.image_bytes(&entry, task)?;
                    slot.dependency.verified_marked_pages = entry.unsupported_page_count();
                    if slot.dependency.mask_evidence.is_some() && !input.starts_with(b"DDS ") {
                        return Err(Error::Material("declared texture is not DDS data"));
                    }
                    let encoded = td2_image::encode(&input, image, self.surface)?;
                    if let Some(mask) = &mut slot.dependency.mask_evidence {
                        mask.dds_validated = true;
                    }
                    task.cancel.check()?;
                    for bytes in encoded.chunks(1024 * 1024) {
                        task.cancel.check()?;
                        file.write_all(bytes)?;
                        digest.update(bytes);
                    }
                    Ok(())
                })?;
        let hash = format!("{:x}", digest.finalize());
        saved.insert(entry.locator, (output.clone(), hash.clone()));
        slot.sha256 = Some(hash);
        slot.output = Some(output);
        slot.bytes = bytes;
        slot.redirected = redirected;
        Ok(())
    }

    pub fn export(
        &mut self,
        entry: &Entry,
        image: OutputFormat,
        task: &Task<'_>,
        item: &mut ExportItem,
    ) -> Result<()> {
        let dir = paths::destination(entry, ExportFormat::Material(image))?;
        let document = self.read(entry, &mut item.verified_marked_pages, task)?;
        let mut report = MaterialReport {
            toc_sha256: self.catalog.stats().archive.toc_sha256.clone(),
            id: id(entry.locator),
            path: entry.path.clone(),
            image,
            surface: (image != OutputFormat::Dds).then_some(self.surface),
            parent: document.parent.clone(),
            parents: Vec::new(),
            slots: Vec::new(),
            local_slots: document.slots.len(),
            local_empty: document.slots.iter().all(|s| s.path.is_empty()),
            empty: false,
            written: 0,
            failed: 0,
            evidence_error: None,
        };
        self.collect(document, entry, &mut report, task)?;
        let mut declarations: Vec<_> = report
            .slots
            .iter()
            .filter(|s| !s.empty)
            .map(|s| normalize(&s.dependency.path))
            .collect();
        declarations.sort_unstable();
        declarations.dedup();
        let mut saved = HashMap::new();
        let total = report.slots.len() as u64;
        for (i, slot) in report.slots.iter_mut().enumerate() {
            task.emit("material_slots", i as u64, Some(total), "slots")?;
            if slot.empty {
                continue;
            }
            match self.save_slot(slot, &dir, image, &mut saved, &declarations, task) {
                Ok(()) => {
                    item.bytes += slot.bytes;
                    item.redirected |= slot.redirected;
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => {
                    slot.dependency.error = Some(error.into());
                    report.failed += 1;
                }
            }
        }
        task.emit("material_slots", total, Some(total), "slots")?;
        report.written = saved.len();
        report.empty = report.failed == 0 && report.slots.iter().all(|s| s.empty);
        if !report.empty {
            report.evidence_error = self.index.as_ref().and_then(|i| i.evidence_error.clone());
        }
        let failed = report.failed;
        item.material = Some(report);
        let (path, redirected, bytes) = self.catalog.save(
            self.root,
            &dir.join("material.json"),
            entry.locator,
            task,
            |file| {
                let mut out = BufWriter::new(file);
                write_json(&mut out, &item.material)?;
                out.flush()?;
                Ok(())
            },
        )?;
        item.output = Some(path);
        item.redirected |= redirected;
        item.bytes += bytes;
        if failed > 0 {
            item.error = Some(Failure {
                code: "material_incomplete",
                message: format!(
                    "{failed} unresolved material dependencies. See parents and slots."
                ),
            });
        }
        Ok(())
    }
}
