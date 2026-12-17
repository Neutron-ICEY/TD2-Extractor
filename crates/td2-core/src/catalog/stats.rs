use crate::{Entry, Error, Result, Summary};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use td2_archive::{Archive, Package, ScanReport};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Group {
    pub entries: u64,
    pub stored_bytes: u64,
    pub decoded_bytes: u64,
    pub missing_entries: u64,
    #[serde(default)]
    pub marked_entries: u64,
    #[serde(default)]
    pub installed_marked_entries: u64,
    #[serde(default)]
    pub missing_marked_entries: u64,
    #[serde(default)]
    pub marked_pages: u64,
    pub unsupported_entries: u64,
    pub installed_unsupported_entries: u64,
    pub missing_unsupported_entries: u64,
    /// Compressed pages currently unsupported. Verbatim pages are excluded.
    pub unsupported_pages: u64,
    pub partial_descriptors: u64,
    pub inferred_descriptors: u64,
    pub paths_with_inference: u64,
    pub incomplete_paths: u64,
    pub paths_with_gaps: u64,
    pub installed_entries: u64,
    pub available_entries: u64,
}

impl Group {
    // Disk counters describe the archive alone, independent of the session.
    // Derive capability only when returning a freshly counted or loaded report.
    fn apply_session(&mut self, configured: bool) {
        self.marked_entries = self.unsupported_entries;
        self.installed_marked_entries = self.installed_unsupported_entries;
        self.missing_marked_entries = self.missing_unsupported_entries;
        self.marked_pages = self.unsupported_pages;
        if configured {
            self.unsupported_entries = 0;
            self.installed_unsupported_entries = 0;
            self.missing_unsupported_entries = 0;
            self.unsupported_pages = 0;
            self.available_entries = self.installed_entries;
        }
    }

    fn add(&mut self, item: &Entry, unsupported_pages: u64) {
        let unsupported = unsupported_pages != 0;
        self.entries += 1;
        self.stored_bytes += item.stored_size;
        self.decoded_bytes += item.decoded_size;
        self.missing_entries += u64::from(!item.available);
        self.unsupported_entries += u64::from(unsupported);
        self.installed_unsupported_entries += u64::from(item.available && unsupported);
        self.missing_unsupported_entries += u64::from(!item.available && unsupported);
        self.unsupported_pages += unsupported_pages;
        self.partial_descriptors += u64::from(item.descriptor_partial);
        self.inferred_descriptors += u64::from(item.descriptor_inferred);
        self.paths_with_inference += u64::from(!item.path_inferred.is_empty());
        self.incomplete_paths += u64::from(!item.path_complete);
        self.paths_with_gaps += u64::from(!item.path_gaps.is_empty());
        self.installed_entries += u64::from(item.available);
        self.available_entries += u64::from(item.available && !unsupported);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PackageStats {
    pub package: Package,
    pub entries: u64,
    pub chunks: u64,
    pub stored_bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Stats {
    /// A filter limits the groups and package references, never the scan itself.
    pub filtered: bool,
    #[serde(default)]
    pub keyfile_loaded: bool,
    #[serde(default)]
    pub toc_parameters_verified: bool,
    pub archive: Summary,
    pub scan: ScanReport,
    pub total: Group,
    pub by_extension: BTreeMap<String, Group>,
    pub by_category: BTreeMap<String, Group>,
    pub packages: Vec<PackageStats>,
    #[serde(default)]
    pub referenced_missing_packages: u32,
    #[serde(default)]
    pub unreferenced_missing_packages: u32,
}

// A gap just before the last dot might hide a separator, making the
// suffix a dotfile. Count original symbols before normalizing case.
pub(crate) fn extension_obscured(path: &str, gaps: &[u16]) -> bool {
    if gaps.is_empty() {
        return false;
    }
    let Some((stem, _)) = path.rsplit_once('.') else {
        return false;
    };
    let boundary = stem.chars().count().saturating_sub(1);
    gaps.iter().any(|&pos| usize::from(pos) >= boundary)
}

pub(crate) fn extension(path: &str, obscured: bool) -> &str {
    if obscured {
        return "";
    }
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map_or("", |(_, ext)| ext)
}

/// These broad display categories are inferred, never treated as native file types.
pub(crate) fn category(extension: &str, has_header: bool) -> &'static str {
    if has_header {
        return "image";
    }
    match extension {
        "dds" | "png" | "tga" | "tif" | "tiff" | "jpg" | "jpeg" | "bmp" | "texture" => "image",
        "wem" | "wav" | "bnk" | "ogg" | "mp3" | "pck" => "audio",
        "bk2" | "bik" | "mp4" | "webm" => "video",
        "xml" | "json" | "csv" | "txt" | "lua" | "ini" | "yaml" => "text",
        "mesh" | "model" | "obj" | "fbx" => "model",
        "ttf" | "otf" => "font",
        _ => "other",
    }
}

fn group<'a>(groups: &'a mut BTreeMap<String, Group>, name: &str) -> &'a mut Group {
    if !groups.contains_key(name) {
        groups.insert(name.to_owned(), Group::default());
    }
    groups.get_mut(name).expect("group was inserted")
}

pub(super) struct Counter {
    pub total: Group,
    extensions: BTreeMap<String, Group>,
    categories: BTreeMap<String, Group>,
    packages: Vec<PackageStats>,
    slots: BTreeMap<u16, usize>,
}

impl Counter {
    pub fn new(archive: &Archive) -> Self {
        let packages: Vec<_> = archive
            .packages()
            .iter()
            .map(|p| PackageStats {
                package: p.clone(),
                entries: 0,
                chunks: 0,
                stored_bytes: 0,
            })
            .collect();
        let slots = packages
            .iter()
            .enumerate()
            .map(|(i, p)| (p.package.id, i))
            .collect();
        Self {
            total: Group::default(),
            categories: BTreeMap::new(),
            extensions: BTreeMap::new(),
            packages,
            slots,
        }
    }

    pub fn visit(&mut self, item: &Entry, key: &str) -> Result<()> {
        let unsupported_pages = item.unsupported_page_count();
        self.total.add(item, unsupported_pages);
        let ext = extension(key, extension_obscured(&item.path, &item.path_gaps));
        group(&mut self.extensions, ext).add(item, unsupported_pages);
        group(
            &mut self.categories,
            category(ext, item.header_format.is_some()),
        )
        .add(item, unsupported_pages);
        for (i, chunk) in item.chunks.iter().enumerate() {
            let slot = self.slots.get(&chunk.package_id).ok_or_else(|| {
                Error::Archive(td2_archive::Error::Corrupt(format!(
                    "Unknown package {}",
                    chunk.package_id
                )))
            })?;
            let package = &mut self.packages[*slot];
            if !item.chunks[..i]
                .iter()
                .any(|c| c.package_id == chunk.package_id)
            {
                package.entries += 1;
            }
            package.chunks += 1;
            package.stored_bytes += u64::from(chunk.stored_size);
        }
        Ok(())
    }

    pub fn finish(self, archive: Summary, scan: ScanReport) -> Stats {
        let mut result = Stats {
            filtered: false,
            keyfile_loaded: false,
            toc_parameters_verified: false,
            archive,
            scan,
            total: self.total,
            by_extension: self.extensions,
            by_category: self.categories,
            packages: self.packages,
            referenced_missing_packages: 0,
            unreferenced_missing_packages: 0,
        };
        result.count_missing();
        result
    }
}

// Keep the exact v5 field set and order on disk. In particular, neither
// caller capabilities nor reports of successful reads are persisted.
#[derive(Serialize)]
struct StoredGroup {
    entries: u64,
    stored_bytes: u64,
    decoded_bytes: u64,
    missing_entries: u64,
    unsupported_entries: u64,
    installed_unsupported_entries: u64,
    missing_unsupported_entries: u64,
    unsupported_pages: u64,
    partial_descriptors: u64,
    inferred_descriptors: u64,
    paths_with_inference: u64,
    incomplete_paths: u64,
    paths_with_gaps: u64,
    installed_entries: u64,
    available_entries: u64,
}

impl From<&Group> for StoredGroup {
    fn from(group: &Group) -> Self {
        Self {
            entries: group.entries,
            stored_bytes: group.stored_bytes,
            decoded_bytes: group.decoded_bytes,
            missing_entries: group.missing_entries,
            unsupported_entries: group.unsupported_entries,
            installed_unsupported_entries: group.installed_unsupported_entries,
            missing_unsupported_entries: group.missing_unsupported_entries,
            unsupported_pages: group.unsupported_pages,
            partial_descriptors: group.partial_descriptors,
            inferred_descriptors: group.inferred_descriptors,
            paths_with_inference: group.paths_with_inference,
            incomplete_paths: group.incomplete_paths,
            paths_with_gaps: group.paths_with_gaps,
            installed_entries: group.installed_entries,
            available_entries: group.available_entries,
        }
    }
}

impl Stats {
    pub(super) fn encode_footer(&self) -> Result<Vec<u8>> {
        #[derive(Serialize)]
        struct Footer<'a> {
            filtered: bool,
            archive: &'a Summary,
            scan: &'a ScanReport,
            total: StoredGroup,
            by_extension: BTreeMap<&'a str, StoredGroup>,
            by_category: BTreeMap<&'a str, StoredGroup>,
            packages: &'a [PackageStats],
            referenced_missing_packages: u32,
            unreferenced_missing_packages: u32,
        }
        fn groups(values: &BTreeMap<String, Group>) -> BTreeMap<&str, StoredGroup> {
            values.iter().map(|(k, v)| (k.as_str(), v.into())).collect()
        }
        let footer = Footer {
            filtered: self.filtered,
            archive: &self.archive,
            scan: &self.scan,
            total: (&self.total).into(),
            by_extension: groups(&self.by_extension),
            by_category: groups(&self.by_category),
            packages: &self.packages,
            referenced_missing_packages: self.referenced_missing_packages,
            unreferenced_missing_packages: self.unreferenced_missing_packages,
        };
        Ok(serde_json::to_vec(&footer).map_err(std::io::Error::other)?)
    }

    pub(super) fn apply_session(&mut self, archive: &Archive) {
        self.keyfile_loaded = archive.has_parameters();
        self.toc_parameters_verified = self.keyfile_loaded && archive.summary().encoded;
        self.total.apply_session(self.keyfile_loaded);
        for group in self
            .by_category
            .values_mut()
            .chain(self.by_extension.values_mut())
        {
            group.apply_session(self.keyfile_loaded);
        }
    }

    pub(super) fn count_missing(&mut self) {
        let missing = self.packages.iter().filter(|p| !p.package.present);
        self.referenced_missing_packages =
            missing.clone().filter(|p| p.entries != 0).count() as u32;
        self.unreferenced_missing_packages = missing.filter(|p| p.entries == 0).count() as u32;
    }

    pub(super) fn matches(&self, archive: &Archive) -> bool {
        self.archive.toc_sha256 == archive.summary().toc_sha256
            && self.packages.len() == archive.packages().len()
            && self
                .packages
                .iter()
                .zip(archive.packages())
                .all(|(slot, actual)| {
                    let stored = &slot.package;
                    stored.id == actual.id
                        && stored.name == actual.name
                        && stored.present == actual.present
                        && stored.size == actual.size
                })
    }
}
