//! Read-only comparison of recovered suffixes against complete, independent TOCs.
//! These candidates never enter the index, target resolver or export paths.
mod directory;
mod join;
pub(crate) use join::Budget;
mod masked;
mod references;

use crate::{Catalog, Error, Filter, Item, Page, Result, Task, catalog::normalize, query::id};
pub use directory::{DirectoryHint, DirectoryHints};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceLevel {
    Direct,
    Masked,
    Subtree,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SubtreeStatus {
    NoAnchors,
    Insufficient,
    ContentConflict,
    ConflictingPrefixes,
    InconsistentOrder,
    Candidate,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReferenceSource {
    pub toc_sha256: String,
    pub entries: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReferenceHit {
    pub content: ContentCheck,
    pub toc_sha256: String,
    pub id: String,
    pub occurrences: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Anchor {
    pub content_sha256: Option<String>,
    pub id: String,
    pub path: String,
    pub reference: ReferenceHit,
}

#[derive(Debug, Clone, Serialize)]
pub struct PrefixSupport {
    pub prefix: String,
    pub anchors: usize,
    pub content_matches: usize,
    /// At most two examples, from distinct stems.
    pub examples: Vec<Anchor>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubtreeEvidence {
    pub subtree: u32,
    pub status: SubtreeStatus,
    pub eligible: usize,
    pub ambiguous: usize,
    pub size_mismatches: usize,
    pub prefixes: Vec<PrefixSupport>,
}

#[derive(Debug, Serialize)]
pub struct Candidate {
    #[serde(flatten)]
    pub item: Item,
    pub evidence: EvidenceLevel,
    pub candidate_path: Option<String>,
    pub reference: Option<ReferenceHit>,
}

#[derive(Debug, Serialize)]
pub struct EvidenceReport {
    pub masked: MaskedReview,
    pub toc_sha256: String,
    pub references: Vec<ReferenceSource>,
    pub subtrees: Vec<SubtreeEvidence>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub items: Vec<Candidate>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MaskedReview {
    pub examined: usize,
    pub verified: usize,
    pub ambiguous_references: usize,
    pub size_mismatches: usize,
    pub content_conflicts: usize,
    pub order_conflicts: usize,
    pub unavailable: usize,
    pub budget_skipped: usize,
    pub comparison_limit: bool,
}

#[derive(Default)]
pub struct EvidenceQuery {
    /// Matches original indexed fields only.
    pub filter: Filter,
    /// An additional filter on the proposed path.
    pub candidate_prefix: Option<String>,
    pub evidence: Option<EvidenceLevel>,
    pub page: Page,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContentCheck {
    NotChecked,
    Equal,
    Different,
    Unavailable,
    Budget,
    ReadError,
}

#[derive(Debug, Clone, Copy)]
struct Origin {
    source: usize,
    locator: u32,
    occurrences: usize,
}

impl Origin {
    fn hit(&self, sources: &[references::Source], content: ContentCheck) -> ReferenceHit {
        ReferenceHit {
            content,
            toc_sha256: sources[self.source].summary.toc_sha256.clone(),
            id: id(self.locator),
            occurrences: self.occurrences,
        }
    }
}

/// Reusable in-memory comparison bound to a specific open catalog.
pub struct PathEvidence<'a> {
    catalog: &'a Catalog,
    references: Vec<references::Source>,
    subtrees: BTreeMap<u32, SubtreeEvidence>,
    direct: HashMap<u32, join::Direct>,
    excluded: HashSet<u32>,
    masked: MaskedReview,
}

impl Catalog {
    /// Pass explicit reference TOCs, or an empty slice for local streaming catalogs.
    pub fn path_evidence(&self, tocs: &[PathBuf], task: &Task<'_>) -> Result<PathEvidence<'_>> {
        let (sources, names) = references::load(self, tocs, task)?;
        join::compare(self, sources, names, task)
    }
}

impl PathEvidence<'_> {
    /// Visit metadata candidates in locator order without materializing pages.
    /// Only the construction-time samples have been compared byte for byte.
    /// Use search to check direct matches on a bounded page.
    pub fn visit_candidates(
        &self,
        filter: &Filter,
        task: &Task<'_>,
        mut visit: impl FnMut(&crate::Entry, &str, EvidenceLevel) -> Result<()>,
    ) -> Result<()> {
        self.catalog.matching(filter, task, |row| {
            task.cancel.check()?;
            let entry = self.catalog.entry(row)?;
            if let Some((path, level)) = self.candidate(&entry) {
                visit(&entry, &path, level)?;
            }
            Ok(())
        })
    }

    // Material dependencies can ask about one indexed row without rescanning
    // the catalog. Keep the eligibility rules identical to path-evidence.
    pub(crate) fn candidate(&self, entry: &crate::Entry) -> Option<(String, EvidenceLevel)> {
        if self.excluded.contains(&entry.locator) || entry.path_complete {
            return None;
        }
        if !entry.path_gaps.is_empty() {
            return self
                .masked_path(entry.locator)
                .map(|name| (name.to_owned(), EvidenceLevel::Masked));
        }
        let tree = self.subtrees.get(&entry.subtree)?;
        if tree.status != SubtreeStatus::Candidate {
            return None;
        }
        let level = if self.direct.contains_key(&entry.locator) {
            EvidenceLevel::Direct
        } else {
            EvidenceLevel::Subtree
        };
        Some((format!("{}{}", tree.prefixes[0].prefix, entry.path), level))
    }

    pub(crate) fn prefixes(&self) -> impl Iterator<Item = &str> {
        self.subtrees
            .values()
            .filter(|t| t.status == SubtreeStatus::Candidate)
            .map(|t| t.prefixes[0].prefix.as_str())
    }

    /// A material declaration can supply a proposed texture name only when
    /// independent TOCs support its prefix and have no competing file match.
    pub(crate) fn texture_prefix(&self, entry: &crate::Entry) -> Option<&PrefixSupport> {
        if self.masked.comparison_limit
            || entry.path_complete
            || self.excluded.contains(&entry.locator)
            || self.direct.contains_key(&entry.locator)
        {
            return None;
        }
        let tree = self.subtrees.get(&entry.subtree)?;
        (tree.status == SubtreeStatus::Candidate).then(|| &tree.prefixes[0])
    }

    pub(crate) fn valid_order(
        &self,
        path: &str,
        left: Option<crate::catalog::Row>,
        right: Option<crate::catalog::Row>,
    ) -> Result<bool> {
        masked::ordered(self, path, left, right)
    }

    pub(crate) fn masked_path(&self, locator: u32) -> Option<&str> {
        self.direct
            .get(&locator)
            .filter(|d| d.check == ContentCheck::Equal)
            .map(|d| d.data.entry.path.as_str())
    }

    pub(crate) fn checked_reference(
        &self,
        entry: &crate::Entry,
        budget: &mut join::Budget,
        task: &Task<'_>,
    ) -> Result<Option<ReferenceHit>> {
        Ok(if let Some(direct) = self.direct.get(&entry.locator) {
            let check = if matches!(
                direct.check,
                ContentCheck::NotChecked | ContentCheck::Budget
            ) {
                join::check_all(
                    (&self.catalog.archive, entry),
                    &self.references,
                    &direct.data,
                    budget,
                    task,
                )?
                .0
            } else {
                direct.check
            };
            Some(direct.data.origin.hit(&self.references, check))
        } else {
            None
        })
    }

    pub fn search(&self, query: &EvidenceQuery, task: &Task<'_>) -> Result<EvidenceReport> {
        let Page { offset, limit } = query.page;
        if limit > 10000 {
            return Err(Error::Invalid("Page limit exceeds 10000".into()));
        }
        let prefix = query.candidate_prefix.as_deref().map(normalize);
        if prefix.as_ref().is_some_and(|s| s.trim().is_empty()) {
            return Err(Error::Invalid("Empty candidate prefix".into()));
        }
        let mut report = EvidenceReport {
            masked: self.masked.clone(),
            toc_sha256: self.catalog.stats().archive.toc_sha256.clone(),
            references: self.references.iter().map(|s| s.summary.clone()).collect(),
            subtrees: self.subtrees.values().cloned().collect(),
            total: 0,
            offset,
            limit,
            items: Vec::new(),
        };
        let mut budget = join::Budget::new();
        self.visit_candidates(&query.filter, task, |entry, candidate_path, level| {
            if query.evidence.is_some_and(|v| v != level) {
                return Ok(());
            }
            if prefix
                .as_ref()
                .is_some_and(|p| !normalize(candidate_path).starts_with(p))
            {
                return Ok(());
            }
            if report.total >= offset && report.items.len() < limit {
                let reference = self.checked_reference(entry, &mut budget, task)?;
                let conflict = reference
                    .as_ref()
                    .is_some_and(|r| r.content == ContentCheck::Different);
                report.items.push(Candidate {
                    item: Item::from_entry(entry, self.catalog.archive.has_parameters()),
                    evidence: level,
                    candidate_path: (!conflict).then(|| candidate_path.to_owned()),
                    reference,
                });
            }
            report.total += 1;
            Ok(())
        })?;
        Ok(report)
    }
}
