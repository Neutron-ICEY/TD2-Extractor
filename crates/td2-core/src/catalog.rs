//! Immutable index. Records follow TOC order, so a locator can be binary-searched.
//! The normalized path is adjacent to a compact payload. Filtering never needs
//! to deserialize the millions of unrelated chunk/page tables.
mod stats;
#[cfg(test)]
mod tests;

use crate::{
    Entry, Error, IndexAction, Installation, Result, Task,
    export::{check_cache_target, prepare_directory},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
pub use stats::{Group, PackageStats, Stats};
pub(crate) use stats::{category, extension, extension_obscured};
use std::{
    fs::File,
    io::{self, BufWriter, Read, Write},
    path::PathBuf,
};
use td2_archive::Archive;

const MAGIC: &[u8; 8] = b"TD2IDX\0\x05";
const CONFIGURED_MAGIC: &[u8; 8] = b"TD2V37\0\x01";

fn magic(archive: &Archive) -> &'static [u8; 8] {
    if archive.has_parameters() {
        CONFIGURED_MAGIC
    } else {
        MAGIC
    }
}

/// Check the caller's parameters against the live table before trusting any cache.
pub(crate) fn verify_parameters(archive: &Archive, task: &Task<'_>) -> Result<()> {
    if archive.has_parameters() && archive.summary().encoded {
        task.emit("verify_toc", 0, Some(1), "steps")?;
        archive.verify_parameters_with_cancel(&|| task.cancel.is_cancelled())?;
        task.emit("verify_toc", 1, Some(1), "steps")?;
    }
    Ok(())
}

const RECORD_HEADER: usize = 14;
const TRAILER: usize = 4 + 32;
const MAX_BYTES: u64 = u32::MAX as u64;
const BUFFER: usize = 1024 * 1024;
pub(crate) const PRESENT: u16 = 1;
pub(crate) const UNSUPPORTED: u16 = 2;
pub(crate) const HEADER: u16 = 4;
pub(crate) const COMPLETE: u16 = 8;
pub(crate) const GAPS: u16 = 16;
pub(crate) const PATH_INFERRED: u16 = 32;
pub(crate) const DESCRIPTOR_PARTIAL: u16 = 64;
pub(crate) const DESCRIPTOR_INFERRED: u16 = 128;
pub(crate) const EXTENSION_GAP: u16 = 256;

#[derive(Debug, Serialize)]
pub struct IndexReport {
    pub path: PathBuf,
    pub bytes: u64,
    pub toc_sha256: String,
    pub keyfile_loaded: bool,
    pub toc_parameters_verified: bool,
    pub total: Group,
    pub scan: td2_archive::ScanReport,
}

#[derive(Clone, Copy)]
pub(crate) struct Row {
    pub id: u32,
    start: u32,
}

pub(crate) struct Record<'a> {
    pub key: &'a str,
    pub flags: u16,
    payload: &'a [u8],
}

pub(crate) fn normalize(input: &str) -> String {
    let mut s = input.to_lowercase();
    if s.contains('\\') {
        s = s.replace('\\', "/");
    }
    s
}

fn flags(entry: &Entry) -> u16 {
    (u16::from(entry.available) * PRESENT)
        | (u16::from(entry.unsupported()) * UNSUPPORTED)
        | (u16::from(entry.header_format.is_some()) * HEADER)
        | (u16::from(entry.path_complete) * COMPLETE)
        | (u16::from(!entry.path_gaps.is_empty()) * GAPS)
        | (u16::from(!entry.path_inferred.is_empty()) * PATH_INFERRED)
        | (u16::from(entry.descriptor_partial) * DESCRIPTOR_PARTIAL)
        | (u16::from(entry.descriptor_inferred) * DESCRIPTOR_INFERRED)
        | (u16::from(extension_obscured(&entry.path, &entry.path_gaps)) * EXTENSION_GAP)
}

struct IndexWriter<'a> {
    file: BufWriter<&'a mut File>,
    hash: Sha256,
    bytes: u64,
    last: Option<u32>,
    counter: stats::Counter,
}

impl IndexWriter<'_> {
    fn append(&mut self, bytes: &[u8]) -> Result<()> {
        self.bytes += bytes.len() as u64;
        if self.bytes + 32 > MAX_BYTES {
            return Err(Error::Invalid(
                "Index exceeds the 4 GiB format limit".into(),
            ));
        }
        self.file.write_all(bytes)?;
        self.hash.update(bytes);
        Ok(())
    }

    fn visit(&mut self, mut entry: Entry, task: &Task<'_>) -> Result<()> {
        task.cancel.check()?;
        if self.last.is_some_and(|last| last >= entry.locator) {
            return Err(Error::Archive(td2_archive::Error::Corrupt(
                "Non-increasing TOC locator".into(),
            )));
        }
        self.last = Some(entry.locator);
        let key = normalize(&entry.path);
        self.counter.visit(&entry, &key)?;
        let record_flags = flags(&entry);
        // Preserve the original spelling only if it differs.
        if entry.path == key {
            entry.path.clear();
        }
        let payload = postcard::to_allocvec(&entry)
            .map_err(|_| Error::CorruptIndex("cannot encode entry"))?;
        self.append(&entry.locator.to_le_bytes())?;
        self.append(&(key.len() as u32).to_le_bytes())?;
        self.append(&(payload.len() as u32).to_le_bytes())?;
        self.append(&record_flags.to_le_bytes())?;
        self.append(key.as_bytes())?;
        self.append(&payload)?;
        if self.counter.total.entries.is_multiple_of(8192) {
            task.emit("index", self.counter.total.entries, None, "entries")?;
        }
        Ok(())
    }
}

/// Build in a sibling temporary file. Any failure or cancellation before the
/// final rename leaves the previous catalog usable.
pub fn build_index(source: &Installation, task: &Task<'_>) -> Result<IndexReport> {
    crate::Session::default().build_index(source, task)
}

enum Publication {
    Explicit,
    Create,
    Refresh([u8; 32]),
}

pub(crate) fn prepare_index(
    session: &crate::Session,
    source: &Installation,
    task: &Task<'_>,
) -> Result<(IndexAction, Stats)> {
    task.emit("open", 0, None, "steps")?;
    check_cache_target(&source.index_path, &source.game_dir)?;
    let archive = session.archive(&source.toc)?;
    verify_parameters(&archive, task)?;
    let (action, publication) = match Catalog::load_candidate(source, archive, task) {
        Ok((catalog, _)) if catalog.stats.matches(&catalog.archive) => {
            task.cancel.check()?;
            // Parameter verification describes the live TOC, never the cache footer.
            let mut stats = catalog.stats;
            stats.archive = catalog.archive.summary().clone();
            return Ok((IndexAction::Reused, stats));
        }
        Ok((_, digest)) => (IndexAction::Rebuilt, Publication::Refresh(digest)),
        Err(Error::MissingIndex) => (IndexAction::Built, Publication::Create),
        Err(error) => return Err(error),
    };
    let (stats, _) = write_index(session, source, task, publication)?;
    Ok((action, stats))
}

pub(crate) fn build_in(
    session: &crate::Session,
    source: &Installation,
    task: &Task<'_>,
) -> Result<IndexReport> {
    task.emit("open", 0, None, "steps")?;
    let (stats, bytes) = write_index(session, source, task, Publication::Explicit)?;
    Ok(IndexReport {
        path: source.index_path.clone(),
        bytes,
        toc_sha256: stats.archive.toc_sha256,
        keyfile_loaded: stats.keyfile_loaded,
        toc_parameters_verified: stats.toc_parameters_verified,
        total: stats.total,
        scan: stats.scan,
    })
}

fn write_index(
    session: &crate::Session,
    source: &Installation,
    task: &Task<'_>,
    publication: Publication,
) -> Result<(Stats, u64)> {
    let archive = session.archive(&source.toc)?;
    let dir = source
        .index_path
        .parent()
        .ok_or_else(|| Error::Invalid("Missing index directory".into()))?;
    let dir = prepare_directory(dir, &source.game_dir)?;
    let destination = dir.join(session.index_name());
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    let mut writer = IndexWriter {
        file: BufWriter::with_capacity(BUFFER, temp.as_file_mut()),
        hash: Sha256::new(),
        bytes: 0,
        last: None,
        counter: stats::Counter::new(&archive),
    };
    writer.append(magic(&archive))?;
    task.emit("index", 0, None, "entries")?;
    let mut failure = None;
    let scan = archive.scan(|entry| {
        if let Err(error) = writer.visit(entry, task) {
            failure = Some(error);
            return false;
        }
        true
    });
    if let Some(error) = failure {
        return Err(error);
    }
    let scan = scan?;
    if scan.entries != writer.counter.total.entries {
        return Err(Error::CorruptIndex("inconsistent scan count"));
    }
    task.emit("index", scan.entries, Some(scan.entries), "entries")?;
    let counter = std::mem::replace(&mut writer.counter, stats::Counter::new(&archive));
    if archive.has_parameters() && (!scan.complete || scan.recovered) {
        return Err(Error::Archive(td2_archive::Error::Corrupt(
            "incomplete configured TOC".into(),
        )));
    }
    let mut stats = counter.finish(archive.summary().clone(), scan);
    let stats_bytes = stats.encode_footer()?;
    writer.append(&stats_bytes)?;
    writer.append(&(stats_bytes.len() as u32).to_le_bytes())?;
    let bytes = writer.bytes + 32;
    let digest = writer.hash.finalize_reset();
    writer.file.write_all(&digest)?;
    writer.file.flush()?;
    drop(writer);
    temp.as_file().sync_all()?;
    task.emit("verify_source", 0, None, "steps")?;
    if !stats.matches(&session.archive(&source.toc)?) {
        return Err(Error::StaleIndex);
    }
    if !matches!(publication, Publication::Explicit) {
        check_cache_target(&source.index_path, &source.game_dir)?;
    }
    if let Publication::Refresh(previous) = publication {
        // The old catalog may have been replaced while the new tree was scanned.
        let check = Task {
            cancel: task.cancel.clone(),
            ..Task::default()
        };
        let (_, current) = Catalog::read_index(source, &archive, &check)?;
        if previous != current {
            return Err(Error::CorruptIndex("index changed during setup"));
        }
    }
    task.cancel.check()?;
    match publication {
        Publication::Create => temp.persist_noclobber(&destination),
        _ => temp.persist(&destination),
    }
    .map_err(|error| error.error)?;
    stats.apply_session(&archive);
    Ok((stats, bytes))
}

pub struct Catalog {
    pub(crate) source: Installation,
    pub(crate) archive: Archive,
    pub(crate) rows: Vec<Row>,
    data: Vec<u8>,
    stats: Stats,
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().expect("checked header length"))
}

impl Catalog {
    /// Open the default index in this installation's cache directory.
    /// Use [crate::Session::open] for a configured index.
    pub fn open(source: &Installation, task: &Task<'_>) -> Result<Self> {
        crate::Session::default().open(source, task)
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// Aggregate the matching records in one pass without opening any packages.
    /// The archive inventory and scan report always describe the whole TOC.
    pub fn filtered_stats(&self, filter: &crate::Filter, task: &Task<'_>) -> Result<Stats> {
        task.cancel.check()?;
        if filter.is_empty() {
            return Ok(self.stats.clone());
        }
        let mut counter = stats::Counter::new(&self.archive);
        self.matching(filter, task, |row| {
            counter.visit(&self.entry(row)?, self.record(row)?.key)
        })?;
        let mut stats = counter.finish(self.stats.archive.clone(), self.stats.scan.clone());
        stats.filtered = true;
        stats.apply_session(&self.archive);
        Ok(stats)
    }

    pub(crate) fn load(source: &Installation, archive: Archive, task: &Task<'_>) -> Result<Self> {
        let (catalog, _) = Self::load_candidate(source, archive, task)?;
        if !catalog.stats.matches(&catalog.archive) {
            return Err(Error::StaleIndex);
        }
        Ok(catalog)
    }

    fn read_index(
        source: &Installation,
        archive: &Archive,
        task: &Task<'_>,
    ) -> Result<(Vec<u8>, [u8; 32])> {
        let mut file = File::open(&source.index_path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => Error::MissingIndex,
            _ => Error::Io(e),
        })?;
        let length = file.metadata()?.len();
        if !(MAGIC.len() as u64 + TRAILER as u64..=MAX_BYTES).contains(&length) {
            return Err(Error::CorruptIndex("length"));
        }
        let mut tag = [0; MAGIC.len()];
        file.read_exact(&mut tag)?;
        if &tag != magic(archive) {
            return Err(Error::CorruptIndex("version or mode"));
        }
        let mut data = Vec::new();
        data.try_reserve_exact(length as usize)
            .map_err(|_| Error::CorruptIndex("too large to load"))?;
        let mut digest = Sha256::new();
        digest.update(tag);
        data.extend_from_slice(&tag);
        let body = (length - 32) as usize;
        while data.len() < body {
            let start = data.len();
            data.resize((start + BUFFER).min(body), 0);
            file.read_exact(&mut data[start..])?;
            digest.update(&data[start..]);
            if (start - MAGIC.len()).is_multiple_of(16 * BUFFER) || data.len() == body {
                task.emit(
                    "verify_index",
                    data.len() as u64,
                    Some(body as u64),
                    "bytes",
                )?;
            }
        }
        let mut expected = [0u8; 32];
        file.read_exact(&mut expected)?;
        if digest.finalize()[..] != expected {
            return Err(Error::CorruptIndex("checksum"));
        }
        Ok((data, expected))
    }

    // Validate the entire record table before treating a foreign source digest
    // as a stale catalog that automatic setup is allowed to replace.
    fn load_candidate(
        source: &Installation,
        archive: Archive,
        task: &Task<'_>,
    ) -> Result<(Self, [u8; 32])> {
        let (mut data, digest) = Self::read_index(source, &archive, task)?;
        let end = data.len() - 4;
        let footer = word(&data[end..]) as usize;
        if footer > end - MAGIC.len() {
            return Err(Error::CorruptIndex("footer"));
        }
        let records_end = end - footer;
        let mut stats: Stats = serde_json::from_slice(&data[records_end..end])
            .map_err(|_| Error::CorruptIndex("statistics"))?;
        if stats.keyfile_loaded
            || stats.toc_parameters_verified
            || (archive.has_parameters() && (!stats.scan.complete || stats.scan.recovered))
        {
            return Err(Error::CorruptIndex("catalog mode"));
        }
        if stats.filtered {
            return Err(Error::CorruptIndex("filtered statistics"));
        }
        stats.count_missing();
        stats.apply_session(&archive);
        data.truncate(records_end);
        let mut pos = MAGIC.len();
        let mut rows: Vec<Row> = Vec::new();
        if stats.total.entries > (records_end / RECORD_HEADER) as u64 {
            return Err(Error::CorruptIndex("impossible count"));
        }
        rows.try_reserve_exact(stats.total.entries as usize)
            .map_err(|_| Error::CorruptIndex("row allocation"))?;
        while pos < records_end {
            if rows.len().is_multiple_of(8192) {
                task.cancel.check()?;
            }
            let record = &data[pos..];
            if record.len() < RECORD_HEADER {
                return Err(Error::CorruptIndex("record header"));
            }
            let id = word(record);
            let key = word(&record[4..]) as usize;
            let payload = word(&record[8..]) as usize;
            if rows.last().is_some_and(|last| last.id >= id)
                || key > record.len() - RECORD_HEADER
                || payload > record.len() - RECORD_HEADER - key
            {
                return Err(Error::CorruptIndex("record bounds or order"));
            }
            rows.push(Row {
                id,
                start: pos as u32,
            });
            pos += RECORD_HEADER + key + payload;
        }
        if rows.len() as u64 != stats.total.entries || stats.scan.entries != stats.total.entries {
            return Err(Error::CorruptIndex("count mismatch"));
        }
        Ok((
            Self {
                source: source.clone(),
                archive,
                rows,
                data,
                stats,
            },
            digest,
        ))
    }

    pub(crate) fn record(&self, row: Row) -> Result<Record<'_>> {
        // All bounds were verified when loading the immutable record table.
        let bytes = &self.data[row.start as usize..];
        let key_end = RECORD_HEADER + word(&bytes[4..]) as usize;
        let end = key_end + word(&bytes[8..]) as usize;
        Ok(Record {
            key: std::str::from_utf8(&bytes[RECORD_HEADER..key_end])
                .map_err(|_| Error::CorruptIndex("path"))?,
            flags: u16::from_le_bytes([bytes[12], bytes[13]]),
            payload: &bytes[key_end..end],
        })
    }

    pub(crate) fn entry(&self, row: Row) -> Result<Entry> {
        let record = self.record(row)?;
        let mut entry: Entry =
            postcard::from_bytes(record.payload).map_err(|_| Error::CorruptIndex("entry"))?;
        if entry.path.is_empty() {
            entry.path = record.key.to_owned();
        }
        if entry.locator != row.id
            || flags(&entry) != record.flags
            || normalize(&entry.path) != record.key
        {
            return Err(Error::CorruptIndex("inconsistent entry"));
        }
        Ok(entry)
    }
}
