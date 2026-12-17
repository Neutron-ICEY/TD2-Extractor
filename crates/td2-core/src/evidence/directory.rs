//! Independent, opt-in directory strings. Nothing here supplies a file name.
use super::{PathEvidence, SubtreeStatus, id};
use crate::{
    Entry, Result, Task,
    catalog::{GAPS, Row},
};
use serde::Serialize;
use std::collections::BTreeMap;

const MAX_SOURCES: usize = 32;
const MAX_BYTES: u64 = 16 << 20;
const MAX_FILE: u64 = 2 << 20;
const MAX_COMPARISONS: usize = 8 << 20;

#[derive(Debug, Default, Serialize)]
pub struct DirectoryHints {
    pub sources: usize,
    pub files_read: usize,
    pub decoded_bytes: u64,
    pub unavailable: usize,
    pub oversized: usize,
    pub read_errors: usize,
    pub ambiguous_sources: usize,
    pub ambiguous_targets: usize,
    pub order_conflicts: usize,
    pub budget_exceeded: bool,
    pub matched_entries: u64,
    pub groups: Vec<DirectoryHint>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DirectoryHint {
    pub source_id: String,
    /// Byte offset in the logical file, including any embedded header.
    pub source_offset: usize,
    pub source_directory: String,
    pub target_subtree: u32,
    /// Original indexed directory mask with its missing symbols intact.
    pub target_mask: String,
    pub first_id: String,
    pub last_id: String,
    pub entries: u64,
    pub case_differences: u64,
    /// Number of gaps beyond the matched directory -> number of entries.
    pub remaining_gaps: BTreeMap<usize, u64>,
}

// Limit this comparison to single-byte symbols. Reject literal question marks
// instead of treating them as gaps. Ordinary path matching has its own rules.
fn mask_ok(e: &Entry) -> bool {
    e.path.is_ascii()
        && !e.path_complete
        && !e.path_gaps.is_empty()
        && e.path
            .bytes()
            .enumerate()
            .filter_map(|(i, c)| (c == b'?').then_some(i as u16))
            .eq(e.path_gaps.iter().copied())
}

fn component(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

// Short, shallow records with visible file stems and a shared incomplete
// extension are a bounded place to look for independent directory references.
struct Source {
    locator: u32,
    subtree: u32,
    parent: String,
    stem: String,
    ext: String,
}

impl Source {
    fn parse(e: &Entry) -> Option<Self> {
        if !mask_ok(e) || e.path.len() > 128 {
            return None;
        }
        let (parent, name) = match e.path.split_once('/') {
            Some((parent, name)) if component(parent) => (parent, name),
            Some(_) => return None,
            None => ("", e.path.as_str()),
        };
        let (stem, ext) = name.split_once('.')?;
        let valid = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'?');
        if !stem.bytes().all(valid)
            || !ext.bytes().all(valid)
            || !ext.contains('?')
            || !stem.bytes().any(|c| c.is_ascii_alphanumeric())
            || ext.bytes().filter(u8::is_ascii_alphanumeric).count() < 2
        {
            return None;
        }
        Some(Self {
            locator: e.locator,
            subtree: e.subtree,
            parent: parent.to_owned(),
            stem: stem.to_owned(),
            ext: ext.to_owned(),
        })
    }
    fn sibling(&self, other: &Self) -> bool {
        self.subtree == other.subtree
            && self.parent == other.parent
            && self.ext == other.ext
            && self.locator != other.locator
            && !self.stem.eq_ignore_ascii_case(&other.stem)
    }
}

fn fits(mask: &str, value: &str) -> bool {
    mask.len() == value.len()
        && mask
            .bytes()
            .zip(value.bytes())
            .all(|(a, b)| (a == b'?' && b != b'/') || a.eq_ignore_ascii_case(&b))
}

// A reference must occupy a whole NUL-terminated field. Do not search inside
// absolute paths, URLs or arbitrary printable runs.
fn directories(bytes: &[u8]) -> impl Iterator<Item = (usize, &str)> {
    let mut start = 0;
    std::iter::from_fn(move || {
        while let Some(n) = bytes[start..].iter().position(|&c| c == 0) {
            let offset = start;
            start += n + 1;
            if (16..=512).contains(&n)
                && let Ok(path) = std::str::from_utf8(&bytes[offset..offset + n])
                && path.split('/').count() >= 4
                && path.split('/').all(component)
            {
                return Some((offset, path));
            }
        }
        None
    })
}

fn aligned<'a>(path: &'a str, root: &str, reference: &str) -> Option<(&'a str, bool)> {
    let suffix = reference.strip_prefix(root)?;
    let mask = path.get(..suffix.len())?;
    if path.as_bytes().get(mask.len()) != Some(&b'/')
        || !mask.contains('?')
        || !fits(mask, suffix)
        || mask.split('/').filter(|s| !s.contains('?')).count() < 2
        || mask.bytes().filter(u8::is_ascii_alphanumeric).count() < 12
    {
        return None;
    }
    let fold = mask
        .bytes()
        .zip(suffix.bytes())
        .any(|(a, b)| a != b'?' && a != b);
    Some((mask, fold))
}

struct Witness<'a> {
    source: &'a Source,
    offset: usize,
    raw: String,
}

impl PathEvidence<'_> {
    /// Search the whole catalog for directory references, independently of the
    /// filters and pagination used for file candidates. Does not modify either.
    pub fn directory_hints(&self, task: &Task<'_>) -> Result<DirectoryHints> {
        let mut out = DirectoryHints::default();
        let c = self.catalog;
        task.cancel.check()?;
        if c.stats().total.paths_with_gaps == 0
            || !self
                .subtrees
                .values()
                .any(|t| t.status == SubtreeStatus::Candidate)
        {
            return Ok(out);
        }
        let total = c.rows.len() as u64;
        let mut sources = Vec::new();
        for (i, &row) in c.rows.iter().enumerate() {
            if i % 32768 == 0 {
                task.emit("directory_sources", i as u64, Some(total), "entries")?;
            }
            let r = c.record(row)?;
            if r.flags & GAPS == 0
                || r.key.len() > 128
                || !r.key.contains('.')
                || r.key.matches('/').count() > 1
            {
                continue;
            }
            let e = c.entry(row)?;
            if let Some(source) = Source::parse(&e) {
                out.sources += 1;
                if out.sources > MAX_SOURCES {
                    out.budget_exceeded = true;
                    return Ok(out);
                }
                sources.push((source, row));
            }
        }
        task.emit("directory_sources", total, Some(total), "entries")?;
        self.collect_hints(&sources, task, &mut out)?;
        Ok(out)
    }

    fn collect_hints(
        &self,
        sources: &[(Source, Row)],
        task: &Task<'_>,
        out: &mut DirectoryHints,
    ) -> Result<()> {
        let c = self.catalog;
        let mut witnesses = Vec::new();
        // Charge attempted reads even if decoding fails after some pages.
        let mut reserved = 0;
        for (source, row) in sources {
            task.cancel.check()?;
            if !sources.iter().any(|(s, _)| source.sibling(s)) {
                continue;
            }
            let e = c.entry(*row)?;
            if !e.available || e.chunks.iter().any(|chunk| chunk.encrypted) {
                out.unavailable += 1;
                continue;
            }
            if e.decoded_size > MAX_FILE {
                out.oversized += 1;
                continue;
            }
            reserved += e.decoded_size;
            if reserved > MAX_BYTES {
                out.budget_exceeded = true;
                return Ok(());
            }
            let mut data = Vec::new();
            if c.write_entry(&e, &mut data, task).is_err() {
                task.cancel.check()?;
                out.read_errors += 1;
                continue;
            }
            out.decoded_bytes += e.decoded_size;
            out.files_read += 1;
            let mut found = directories(&data);
            let Some((offset, raw)) = found.next() else {
                continue;
            };
            let leaf = raw.rsplit('/').next().unwrap();
            if found.next().is_some()
                || !fits(&source.stem, leaf)
                || sources.iter().filter(|(s, _)| fits(&s.stem, leaf)).count() != 1
            {
                out.ambiguous_sources += 1;
                continue;
            }
            witnesses.push(Witness {
                source,
                offset,
                raw: raw.to_owned(),
            });
        }
        if witnesses.len() < 2 {
            return Ok(());
        }
        self.match_directories(&witnesses, task, out)
    }

    fn match_directories(
        &self,
        witnesses: &[Witness<'_>],
        task: &Task<'_>,
        out: &mut DirectoryHints,
    ) -> Result<()> {
        let c = self.catalog;
        let total = c.rows.len() as u64;

        let mut comparisons = 0;
        let mut groups = BTreeMap::<usize, DirectoryHint>::new();
        let mut current = None;
        let mut previous = String::new();
        for (i, &row) in c.rows.iter().enumerate() {
            if i % 32768 == 0 {
                task.emit("directory_hints", i as u64, Some(total), "entries")?;
            }
            if c.record(row)?.flags & GAPS == 0 || self.direct.contains_key(&row.id) {
                continue;
            }
            let entry = c.entry(row)?;
            let Some(tree) = self.subtrees.get(&entry.subtree) else {
                continue;
            };
            if tree.status != SubtreeStatus::Candidate || !mask_ok(&entry) {
                continue;
            }
            let root = &tree.prefixes[0].prefix;
            if !root.ends_with('/') || !root.is_ascii() {
                continue;
            }
            comparisons += witnesses.len();
            if comparisons > MAX_COMPARISONS {
                out.budget_exceeded = true;
                return Ok(());
            }
            let mut hits = witnesses
                .iter()
                .enumerate()
                .filter_map(|(j, w)| aligned(&entry.path, root, &w.raw).map(|pair| (j, pair)));
            let Some((j, (mask, fold))) = hits.next() else {
                continue;
            };
            if hits.next().is_some() {
                out.ambiguous_targets += 1;
                return Ok(());
            }
            let w = &witnesses[j];
            if current != Some(j) {
                let normalized = w.raw.to_ascii_lowercase();
                if !previous.is_empty() && previous >= normalized {
                    out.order_conflicts += 1;
                    return Ok(());
                }
                current = Some(j);
                previous = normalized;
            }
            let h = groups.entry(j).or_insert_with(|| DirectoryHint {
                source_id: id(w.source.locator),
                source_offset: w.offset,
                source_directory: w.raw.clone(),
                target_subtree: entry.subtree,
                target_mask: mask.to_owned(),
                first_id: id(row.id),
                last_id: String::new(),
                entries: 0,
                case_differences: 0,
                remaining_gaps: BTreeMap::new(),
            });
            if h.target_subtree != entry.subtree || h.target_mask != mask {
                out.ambiguous_targets += 1;
                return Ok(());
            }
            h.last_id = id(row.id);
            h.entries += 1;
            h.case_differences += u64::from(fold);
            *h.remaining_gaps
                .entry(entry.path_gaps.len() - mask.matches('?').count())
                .or_default() += 1;
        }
        task.emit("directory_hints", total, Some(total), "entries")?;
        // A single directory, or two records pointing to the same directory,
        // cannot establish the parallel structure of the source and target sets.
        groups.retain(|_, g| g.entries >= 2);
        for (&i, g) in &groups {
            if groups.iter().any(|(&j, other)| {
                witnesses[i].source.sibling(witnesses[j].source)
                    && g.target_subtree == other.target_subtree
                    && g.source_directory.rsplit_once('/').map(|m| m.0)
                        == other.source_directory.rsplit_once('/').map(|m| m.0)
                    && g.target_mask.rsplit_once('/').map(|m| m.0)
                        == other.target_mask.rsplit_once('/').map(|m| m.0)
            }) {
                out.matched_entries += g.entries;
                out.groups.push(g.clone());
            }
        }
        out.groups
            .sort_unstable_by(|a, b| a.first_id.cmp(&b.first_id));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_complete_relative_fields_and_whole_components_align() {
        let data = b"bad\0root/a/../../file\0/root/a/b/c/invalid\0absolute:C/a/b/c/invalid\0\
            game/catalog/Group/sibling\0game/catalog/Group/truncated";
        let fields = directories(data).collect::<Vec<_>>();
        assert_eq!(fields.len(), 1);
        let raw = fields[0].1;
        assert_eq!(raw, "game/catalog/Group/sibling");
        assert_eq!(
            aligned("catalog/group/sib?ing/test.bin", "game/", raw),
            Some(("catalog/group/sib?ing", true))
        );
        assert_eq!(
            aligned("catalog/Group/sib?ing/test.bin", "game/", raw),
            Some(("catalog/Group/sib?ing", false))
        );
        for path in [
            "catalog/group/sib?ing_suffix/test.bin",
            "catalog/group/sib?inx/test.bin",
            "catalog?Group/sibling/test.bin",
            "catalog/group/sib?ing",
        ] {
            assert!(aligned(path, "game/", raw).is_none());
        }
        assert!(aligned("catalog/group/sib?ing/test.bin", "other/", raw).is_none());
    }
}
