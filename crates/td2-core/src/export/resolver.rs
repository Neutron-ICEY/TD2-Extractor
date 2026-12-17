//! A material batch shares a sorted view of the immutable index. Declared
//! DDS paths are checked separately from independently verified file copies.
use super::{
    ExportSettings, Failure,
    material::{Dependency, MaskEvidence, MatchKind},
    paths,
};
use crate::{
    Catalog, Entry, Error, Result, Task,
    catalog::{GAPS, Row, normalize},
    evidence::{Budget, ContentCheck, EvidenceLevel, PathEvidence, ReferenceHit},
    query::id,
};
use std::collections::HashMap;

struct TextureMask {
    row: Row,
    pattern: String,
    left: Option<Row>,
    right: Option<Row>,
    evidence: MaskEvidence,
}

impl TextureMask {
    fn new(overlay: &PathEvidence<'_>, row: Row, left: Option<Row>, entry: Entry) -> Option<Self> {
        let support = overlay.texture_prefix(&entry)?;
        let path = normalize(&entry.path);
        if !path.is_ascii()
            || !support.prefix.is_ascii()
            || !path.contains('/')
            || path
                .match_indices('?')
                .map(|(i, _)| i)
                .ne(entry.path_gaps.iter().map(|&n| n as usize))
        {
            return None;
        }
        // Retain the literal DDS suffix even when the extension dot is a gap.
        // Never treat a sparse filename or a bare extension as sufficient.
        let name = path.rsplit('/').next()?;
        let stem = name
            .strip_suffix(".dds")
            .or_else(|| name.strip_suffix("?dds"))?;
        if stem.bytes().filter(u8::is_ascii_alphanumeric).count() < 4
            || path.bytes().filter(u8::is_ascii_alphanumeric).count() < 12
            || entry.path_gaps.len() * 3 > path.len()
        {
            return None;
        }
        Some(Self {
            row,
            pattern: normalize(&support.prefix) + &path,
            left,
            right: None,
            evidence: MaskEvidence {
                prefix: support.prefix.clone(),
                anchors: support.anchors,
                content_matches: support.content_matches,
                dds_validated: false,
            },
        })
    }

    fn fits(&self, key: &str) -> bool {
        key.len() == self.pattern.len()
            && key.is_ascii()
            && key.ends_with(".dds")
            && self
                .pattern
                .bytes()
                .zip(key.bytes())
                .all(|(expected, actual)| {
                    if expected == b'?' {
                        actual != b'/'
                    } else {
                        actual == expected
                    }
                })
    }
}

pub(super) struct Index<'a> {
    catalog: &'a Catalog,
    names: Vec<(&'a str, Row)>,
    evidence: Option<PathEvidence<'a>>,
    prefixes: Vec<String>,
    masked: HashMap<String, Vec<Row>>,
    texture_masks: Vec<TextureMask>,
    checks: HashMap<u32, ReferenceHit>,
    budget: Budget,
    pub evidence_error: Option<Failure>,
}

impl<'a> Index<'a> {
    pub fn build(catalog: &'a Catalog, settings: &ExportSettings, task: &Task<'_>) -> Result<Self> {
        let mut evidence_error = None;
        let evidence =
            if catalog.stats().total.incomplete_paths == 0 && settings.reference_tocs.is_empty() {
                None
            } else {
                match catalog.path_evidence(&settings.reference_tocs, task) {
                    Ok(e) => Some(e),
                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                    Err(error) => {
                        evidence_error = Some(error.into());
                        None
                    }
                }
            };
        let mut prefixes = vec![String::new()];
        if let Some(e) = &evidence {
            prefixes.extend(e.prefixes().map(normalize));
            prefixes.sort_unstable();
            prefixes.dedup();
        }
        let mut names = Vec::new();
        names
            .try_reserve_exact(catalog.rows.len())
            .map_err(|_| Error::Material("cannot allocate dependency index"))?;
        let mut masked: HashMap<String, Vec<Row>> = HashMap::new();
        let mut texture_masks: Vec<TextureMask> = Vec::new();
        let mut left = None;
        let mut open = 0;
        let total = catalog.rows.len() as u64;
        for (i, &row) in catalog.rows.iter().enumerate() {
            if i % 32768 == 0 {
                task.emit("material_index", i as u64, Some(total), "entries")?;
            }
            let record = catalog.record(row)?;
            if record.flags & GAPS == 0 {
                names.push((record.key, row));
                for mask in &mut texture_masks[open..] {
                    mask.right = Some(row);
                }
                open = texture_masks.len();
                left = Some(row);
            } else if let Some(path) = evidence.as_ref().and_then(|e| e.masked_path(row.id)) {
                masked.entry(normalize(path)).or_default().push(row);
            } else if record.key.ends_with("dds")
                && let Some(overlay) = &evidence
                && let Some(mask) = TextureMask::new(overlay, row, left, catalog.entry(row)?)
            {
                texture_masks.push(mask);
            }
        }
        texture_masks.sort_unstable_by_key(|m| (m.pattern.len(), m.row.id));
        names.sort_unstable_by_key(|&(name, row)| (name, row.id));
        task.emit("material_index", total, Some(total), "entries")?;
        Ok(Self {
            catalog,
            names,
            evidence,
            prefixes,
            masked,
            texture_masks,
            evidence_error,
            checks: HashMap::new(),
            budget: Budget::new(),
        })
    }

    // An evidence prefix may end in the middle of a component. Stripping it
    // only narrows the search. Verify the complete proposal on the actual row.
    fn matches(&self, key: &str, task: &Task<'_>) -> Result<Vec<(Row, MatchKind)>> {
        let mut hits = Vec::new();
        for prefix in &self.prefixes {
            let Some(suffix) = key.strip_prefix(prefix) else {
                continue;
            };
            let start = self.names.partition_point(|(name, _)| *name < suffix);
            for &(_, row) in self.names[start..]
                .iter()
                .take_while(|(name, _)| *name == suffix)
            {
                task.cancel.check()?;
                let entry = self.catalog.entry(row)?;
                if let Some((candidate, level)) =
                    self.evidence.as_ref().and_then(|e| e.candidate(&entry))
                {
                    if normalize(&candidate) == key {
                        hits.push((
                            row,
                            match level {
                                EvidenceLevel::Direct => MatchKind::Direct,
                                EvidenceLevel::Subtree => MatchKind::Subtree,
                                EvidenceLevel::Masked => MatchKind::Masked,
                            },
                        ));
                    }
                } else if prefix.is_empty() {
                    hits.push((
                        row,
                        if entry.path_complete {
                            MatchKind::Indexed
                        } else {
                            MatchKind::KnownSuffix
                        },
                    ));
                }
            }
        }
        if let Some(rows) = self.masked.get(key) {
            for &row in rows {
                task.cancel.check()?;
                let entry = self.catalog.entry(row)?;
                if self
                    .evidence
                    .as_ref()
                    .and_then(|e| e.candidate(&entry))
                    .is_some()
                {
                    hits.push((row, MatchKind::Masked));
                }
            }
        }
        Ok(hits)
    }

    pub fn resolve(
        &mut self,
        dep: &mut Dependency,
        declarations: &[String],
        task: &Task<'_>,
    ) -> Result<Entry> {
        task.cancel.check()?;
        paths::checked_relative(&dep.path)?;
        let key = normalize(&dep.path);
        let mut hits = self.matches(&key, task)?;
        if hits.is_empty()
            && !declarations.is_empty()
            && key.ends_with(".dds")
            && let Some(overlay) = &self.evidence
        {
            // All indexed masks must participate in the ambiguity check,
            // including entries whose damaged extension obscures the category.
            let start = self
                .texture_masks
                .partition_point(|m| m.pattern.len() < key.len());
            let mut candidate = None;
            for mask in self.texture_masks[start..]
                .iter()
                .take_while(|m| m.pattern.len() == key.len())
            {
                task.cancel.check()?;
                if mask.fits(&key) {
                    hits.push((mask.row, MatchKind::MaterialMask));
                    candidate = Some(mask);
                }
            }
            if hits.len() == 1
                && let Some(mask) = candidate
            {
                dep.candidate_count = 1;
                if declarations
                    .iter()
                    .any(|name| name != &key && mask.fits(name))
                {
                    dep.candidate_ids.push(id(mask.row.id));
                    return Err(Error::AmbiguousBinding(dep.path.clone()));
                }
                if !overlay.valid_order(&key, mask.left, mask.right)? {
                    return Err(Error::Material(
                        "texture declaration contradicts indexed path order",
                    ));
                }
                dep.candidate_path = Some(dep.path.clone());
                dep.mask_evidence = Some(mask.evidence.clone());
            }
        }
        let (row, kind) = match hits.as_slice() {
            [] => return Err(Error::NotFound(dep.path.clone())),
            [one] => *one,
            _ => {
                dep.candidate_count = hits.len();
                dep.candidate_ids = hits.iter().take(16).map(|(row, _)| id(row.id)).collect();
                return Err(Error::Ambiguous(dep.path.clone()));
            }
        };
        dep.candidate_count = 1;
        let entry = self.catalog.entry(row)?;
        dep.resolution = Some(kind);
        dep.target = Some(crate::Item::from_entry(
            &entry,
            self.catalog.archive.has_parameters(),
        ));
        if let Some(evidence) = &self.evidence
            && let Some((candidate, _)) = evidence.candidate(&entry)
        {
            dep.candidate_path = Some(candidate);
            if matches!(kind, MatchKind::Direct | MatchKind::Masked) {
                if let std::collections::hash_map::Entry::Vacant(slot) = self.checks.entry(row.id)
                    && let Some(reference) =
                        evidence.checked_reference(&entry, &mut self.budget, task)?
                {
                    slot.insert(reference);
                }
                dep.reference = self.checks.get(&row.id).cloned();
                if dep
                    .reference
                    .as_ref()
                    .is_some_and(|r| r.content == ContentCheck::Different)
                {
                    return Err(Error::Material("reference contents disagree"));
                }
            }
        }
        Ok(entry)
    }
}
