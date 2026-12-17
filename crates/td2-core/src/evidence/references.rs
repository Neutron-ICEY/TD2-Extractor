use super::{Origin, ReferenceSource};
use crate::{Catalog, Entry, Error, Result, Task};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
use td2_archive::Archive;

// The comparison is intentionally bounded even for untrusted catalogs.
const MAX_TOCS: usize = 256;
const MAX_ENTRIES: usize = 1 << 20;
const MAX_NAMES: usize = 256 << 20;
const MAX_DIRECTORY_BYTES: u64 = 512 << 20;
const MAX_BUCKET: usize = 1024;

pub(super) struct Source {
    pub summary: ReferenceSource,
    pub archive: Archive,
}

pub(super) struct Reference {
    pub origin: Origin,
    pub entry: Entry,
    pub copies: Vec<(usize, Entry)>,
    pub mixed_sizes: bool,
    pub duplicate: bool,
    last_source: usize,
    pub target: Option<super::join::Target>,
}

pub(super) type Names = HashMap<String, Vec<Reference>>;

fn discover(dir: &Path, depth: u8, paths: &mut Vec<PathBuf>, task: &Task<'_>) -> Result<()> {
    task.cancel.check()?;
    if depth == 0 || paths.len() > MAX_TOCS {
        return Err(Error::Invalid("Streaming directory limit exceeded".into()));
    }
    for child in fs::read_dir(dir)? {
        task.cancel.check()?;
        let child = child?;
        let kind = child.file_type()?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            // Directory junctions can report as directories on Windows.
            if child.metadata()?.file_attributes() & 0x400 != 0 {
                continue;
            }
        }
        if kind.is_dir() {
            discover(&child.path(), depth - 1, paths, task)?;
        } else if kind.is_file() && child.file_name().eq_ignore_ascii_case("sdf.sdftoc") {
            paths.push(child.path());
        }
    }
    Ok(())
}

fn insert(names: &mut Names, mut entry: Entry, source: usize) -> Result<()> {
    let Some((_, base)) = entry.path.rsplit_once('/') else {
        return Ok(());
    };
    let list = names.entry(base.to_owned()).or_default();
    if let Some(same) = list.iter_mut().find(|r| r.entry.path == entry.path) {
        same.mixed_sizes |= same.entry.decoded_size != entry.decoded_size;
        same.origin.occurrences += 1;
        same.duplicate |= same.last_source == source;
        same.last_source = source;
        entry.path = String::new();
        same.copies.push((source, entry));
    } else {
        if list.len() >= MAX_BUCKET {
            return Err(Error::Invalid(
                "Too many reference paths sharing a filename".into(),
            ));
        }
        let origin = Origin {
            source,
            locator: entry.locator,
            occurrences: 1,
        };
        list.push(Reference {
            origin,
            entry,
            copies: Vec::new(),
            mixed_sizes: false,
            duplicate: false,
            last_source: source,
            target: None,
        });
    }
    Ok(())
}

pub(super) fn load(
    catalog: &Catalog,
    tocs: &[PathBuf],
    task: &Task<'_>,
) -> Result<(Vec<Source>, Names)> {
    task.cancel.check()?;
    let mut paths = tocs.to_vec();
    if paths.is_empty() {
        let base = catalog.source.game_dir.join("hunter/sdf_streaming/pc");
        if !base.is_dir() || !base.canonicalize()?.starts_with(&catalog.source.game_dir) {
            return Err(Error::Source(
                "No local streaming directory. Supply --reference-toc.".into(),
            ));
        }
        discover(&base, 8, &mut paths, task)?;
    }
    if paths.is_empty() || paths.len() > MAX_TOCS {
        return Err(Error::Invalid(format!(
            "Supply 1 to {MAX_TOCS} complete reference TOCs"
        )));
    }
    paths.sort();
    let mut names = Names::new();
    let mut sources = Vec::new();
    let mut seen = HashSet::new();
    let mut bytes = 0;
    let mut entries = 0;
    let mut directory_bytes = 0u64;
    let total = paths.len() as u64;
    for (i, path) in paths.into_iter().enumerate() {
        task.emit("reference_tocs", i as u64, Some(total), "files")?;
        if !seen.insert(path.canonicalize()?) {
            continue;
        }
        let archive = catalog
            .archive
            .open_related(&path)
            .map_err(|error| match error {
                td2_archive::Error::UnsupportedEncoding(_) => {
                    Error::Invalid("A reference TOC must have a complete root and checksum".into())
                }
                other => Error::from(other),
            })?;
        let summary = archive.summary();
        directory_bytes = directory_bytes
            .saturating_add(summary.toc_size)
            .saturating_add(u64::from(summary.decoded_size));
        if directory_bytes > MAX_DIRECTORY_BYTES {
            return Err(Error::Invalid(
                "Reference directory byte budget exceeded".into(),
            ));
        }
        let toc_sha256 = summary.toc_sha256.clone();
        if toc_sha256 == catalog.stats().archive.toc_sha256 {
            return Err(Error::Invalid(
                "The indexed TOC cannot be its own reference".into(),
            ));
        }
        let mut result = Ok(());
        let scan = archive.scan(|entry| {
            entries += 1;
            bytes += entry.path.len();
            result = if entries > MAX_ENTRIES || bytes > MAX_NAMES {
                Err(Error::Invalid("Reference catalog budget exceeded".into()))
            } else if !entry.path_complete
                || !entry.path_gaps.is_empty()
                || !entry.path_inferred.is_empty()
            {
                Err(Error::Invalid(
                    "A reference path must be complete and original".into(),
                ))
            } else {
                task.cancel
                    .check()
                    .and_then(|_| insert(&mut names, entry, sources.len()))
            };
            result.is_ok()
        })?;
        result?;
        if !scan.complete || scan.recovered || scan.rejected_entries != 0 {
            return Err(Error::Invalid("Incomplete reference TOC".into()));
        }
        sources.push(Source {
            summary: ReferenceSource {
                toc_sha256,
                entries: scan.entries,
            },
            archive,
        });
    }
    task.emit("reference_tocs", total, Some(total), "files")?;
    Ok((sources, names))
}
