use super::{
    Anchor, ContentCheck, PathEvidence, PrefixSupport, SubtreeEvidence, SubtreeStatus,
    references::{Names, Reference, Source},
};
use crate::{Catalog, Entry, Error, Result, Task, catalog::Row, query::id};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use td2_archive::Archive;

// Count both copies. Independent budgets apply to construction and each result page.
pub(crate) struct Budget {
    bytes: u64,
    pairs: u32,
}
impl Budget {
    pub(crate) fn new() -> Self {
        Self {
            bytes: 64 << 20,
            pairs: 128,
        }
    }
}
const MAX_SAMPLE: u64 = 4 << 20;
const MAX_COMPARISONS: usize = 64 << 20;

pub(super) fn eligible(entry: &Entry) -> bool {
    !entry.path_complete && entry.path_gaps.is_empty() && entry.path_inferred.is_empty()
}

#[derive(Clone, Copy)]
pub(super) struct Target {
    row: Row,
    tree: u32,
    suffix_len: usize,
    size: u64,
}

pub(super) struct Direct {
    pub data: Reference,
    pub check: ContentCheck,
}

pub(super) fn check_all(
    main: (&Archive, &Entry),
    sources: &[Source],
    reference: &Reference,
    budget: &mut Budget,
    task: &Task<'_>,
) -> Result<(ContentCheck, Option<String>)> {
    let mut value = check_bytes(
        main,
        (&sources[reference.origin.source].archive, &reference.entry),
        budget,
        task,
    )?;
    for (source, copy) in &reference.copies {
        if value.0 != ContentCheck::Equal {
            break;
        }
        value = check_bytes(main, (&sources[*source].archive, copy), budget, task)?;
    }
    Ok(value)
}

fn check_bytes(
    main: (&Archive, &Entry),
    other: (&Archive, &Entry),
    budget: &mut Budget,
    task: &Task<'_>,
) -> Result<(ContentCheck, Option<String>)> {
    task.cancel.check()?;
    if main.1.decoded_size != other.1.decoded_size {
        return Ok((ContentCheck::Different, None));
    }
    let bytes = main.1.decoded_size;
    if bytes == 0
        || [main, other]
            .iter()
            .any(|(archive, e)| !e.available || (e.unsupported() && !archive.has_parameters()))
    {
        return Ok((ContentCheck::Unavailable, None));
    }
    if bytes > MAX_SAMPLE || budget.bytes < 2 * bytes || budget.pairs == 0 {
        return Ok((ContentCheck::Budget, None));
    }
    budget.bytes -= 2 * bytes;
    budget.pairs -= 1;
    let mut one = Vec::new();
    let mut two = Vec::new();
    for ((archive, entry), out) in [(main, &mut one), (other, &mut two)] {
        if archive
            .write_to(entry, out, &|| task.cancel.is_cancelled())
            .is_err()
        {
            task.cancel.check()?;
            return Ok((ContentCheck::ReadError, None));
        }
    }
    Ok(if one == two {
        (
            ContentCheck::Equal,
            Some(format!("{:x}", Sha256::digest(one))),
        )
    } else {
        (ContentCheck::Different, None)
    })
}

#[derive(Default)]
struct Tree {
    eligible: usize,
    first: String,
    last: String,
    unsorted: bool,
    ambiguous: usize,
    size_mismatches: usize,
    groups: BTreeMap<String, PrefixSupport>,
}

fn stem(path: &str) -> &str {
    let (before, ext) = path.rsplit_once('.').unwrap_or((path, ""));
    if ext.contains('/') { path } else { before }
}

fn classify(t: &Tree) -> SubtreeStatus {
    match t.groups.len() {
        0 => SubtreeStatus::NoAnchors,
        1 => {
            let group = t.groups.values().next().expect("single group");
            if t.unsorted {
                SubtreeStatus::InconsistentOrder
            } else if group
                .examples
                .iter()
                .any(|a| a.reference.content == ContentCheck::Different)
            {
                SubtreeStatus::ContentConflict
            } else if group.examples.len() < 2 {
                SubtreeStatus::Insufficient
            } else {
                SubtreeStatus::Candidate
            }
        }
        _ => SubtreeStatus::ConflictingPrefixes,
    }
}

fn summarize(trees: BTreeMap<u32, Tree>) -> BTreeMap<u32, SubtreeEvidence> {
    let mut summaries = BTreeMap::new();
    let mut earlier = Vec::<(u32, String, String)>::new();
    for (subtree, t) in trees {
        let mut status = classify(&t);
        if status == SubtreeStatus::Candidate {
            let prefix = t.groups.keys().next().expect("single group");
            // A later subtree is the unvisited right sibling of an ancestor.
            // Its hidden prefix can only be unchanged or shortened by backtracking.
            let first = format!("{prefix}{}", t.first);
            for (prev, prev_prefix, last) in &earlier {
                if !prev_prefix.starts_with(prefix) || last >= &first {
                    let prior: &mut SubtreeEvidence =
                        summaries.get_mut(prev).expect("previous subtree");
                    prior.status = SubtreeStatus::InconsistentOrder;
                    status = SubtreeStatus::InconsistentOrder;
                }
            }
            earlier.push((subtree, prefix.clone(), format!("{prefix}{}", t.last)));
        }
        summaries.insert(
            subtree,
            SubtreeEvidence {
                subtree,
                status,
                eligible: t.eligible,
                ambiguous: t.ambiguous,
                size_mismatches: t.size_mismatches,
                prefixes: t.groups.into_values().collect(),
            },
        );
    }
    summaries
}

pub(super) fn compare<'a>(
    catalog: &'a Catalog,
    sources: Vec<Source>,
    mut names: Names,
    task: &Task<'_>,
) -> Result<PathEvidence<'a>> {
    let mut trees = BTreeMap::<u32, Tree>::new();
    let mut ambiguous = HashMap::new();
    let mut comparisons = 0;
    let total = catalog.rows.len() as u64;
    for (i, &row) in catalog.rows.iter().enumerate() {
        if i % 32768 == 0 {
            task.emit("compare_paths", i as u64, Some(total), "entries")?
        }
        let entry = catalog.entry(row)?;
        if !eligible(&entry) {
            continue;
        }
        let tree = trees.entry(entry.subtree).or_default();
        if tree.eligible == 0 {
            tree.first = entry.path.clone()
        }
        tree.eligible += 1;
        tree.unsorted |= tree.last >= entry.path;
        tree.last.clone_from(&entry.path);
        let Some((_, base)) = entry.path.rsplit_once('/') else {
            continue;
        };
        let Some(list) = names.get_mut(base) else {
            continue;
        };
        comparisons += list.len();
        if comparisons > MAX_COMPARISONS {
            return Err(Error::Invalid(
                "Reference comparison budget exceeded".into(),
            ));
        }
        let mut matched = false;
        for r in list
            .iter_mut()
            .filter(|r| r.entry.path.ends_with(&entry.path))
        {
            if matched || r.duplicate {
                ambiguous.insert(row.id, entry.subtree);
            }
            matched = true;
            if let Some(old) = r.target {
                ambiguous.insert(row.id, entry.subtree);
                ambiguous.insert(old.row.id, old.tree);
            } else {
                r.target = Some(Target {
                    row,
                    tree: entry.subtree,
                    suffix_len: entry.path.len(),
                    size: entry.decoded_size,
                });
            }
        }
    }
    task.emit("compare_paths", total, Some(total), "entries")?;
    let mut excluded = HashSet::new();
    for (id, tree) in ambiguous {
        trees.get_mut(&tree).expect("observed tree").ambiguous += 1;
        excluded.insert(id);
    }
    let mut pairs = Vec::new();
    let mut free = Vec::new();
    let mut reserved = Vec::new();
    for r in names.into_values().flatten() {
        match r.target {
            Some(t) if !excluded.contains(&t.row.id) => pairs.push((t, r)),
            None if !r.duplicate => free.push(r),
            _ => reserved.push(r.entry.path),
        }
    }
    pairs.sort_unstable_by_key(|(t, _)| t.row.id);
    let total = pairs.len() as u64;
    let mut direct = HashMap::new();
    let mut budget = Budget::new();
    for (i, (t, r)) in pairs.into_iter().enumerate() {
        if i % 8192 == 0 {
            task.emit("check_anchors", i as u64, Some(total), "entries")?
        }
        let tree = trees.get_mut(&t.tree).expect("observed tree");
        if r.mixed_sizes || r.entry.decoded_size != t.size {
            tree.size_mismatches += 1;
            reserved.push(r.entry.path);
            excluded.insert(t.row.id);
            continue;
        }
        let prefix = &r.entry.path[..r.entry.path.len() - t.suffix_len];
        let group = tree
            .groups
            .entry(prefix.to_owned())
            .or_insert_with(|| PrefixSupport {
                prefix: prefix.to_owned(),
                anchors: 0,
                content_matches: 0,
                examples: Vec::new(),
            });
        group.anchors += 1;
        let mut check = ContentCheck::NotChecked;
        if group.examples.len() < 2
            && group.examples.iter().all(|a| {
                a.reference.content == ContentCheck::Equal && stem(&a.path) != stem(&r.entry.path)
            })
        {
            let main = catalog.entry(t.row)?;
            let digest;
            (check, digest) =
                check_all((&catalog.archive, &main), &sources, &r, &mut budget, task)?;
            group.content_matches += usize::from(check == ContentCheck::Equal);
            if check == ContentCheck::Different
                || (check == ContentCheck::Equal
                    && group.examples.iter().all(|a| a.content_sha256 != digest))
            {
                group.examples.push(Anchor {
                    content_sha256: digest,
                    id: id(t.row.id),
                    path: r.entry.path.clone(),
                    reference: r.origin.hit(&sources, check),
                });
            }
        }
        direct.insert(t.row.id, Direct { data: r, check });
    }
    task.emit("check_anchors", total, Some(total), "entries")?;
    let mut overlay = PathEvidence {
        masked: Default::default(),
        catalog,
        references: sources,
        subtrees: summarize(trees),
        direct,
        excluded,
    };
    super::masked::extend(&mut overlay, free, reserved, &mut budget, task)?;
    Ok(overlay)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::ReferenceHit;
    use td2_archive::synthesis::{write_fixture, write_marked_fixture};

    fn tree(prefix: &str, first: &str, last: &str) -> Tree {
        let examples = (0..2)
            .map(|n| Anchor {
                id: n.to_string(),
                path: format!("{prefix}{n}"),
                content_sha256: Some(n.to_string()),
                reference: ReferenceHit {
                    toc_sha256: "sample".into(),
                    id: n.to_string(),
                    occurrences: 1,
                    content: ContentCheck::Equal,
                },
            })
            .collect();
        let group = PrefixSupport {
            prefix: prefix.into(),
            anchors: 2,
            content_matches: 2,
            examples,
        };
        Tree {
            first: first.into(),
            last: last.into(),
            eligible: 2,
            groups: BTreeMap::from([(prefix.to_owned(), group)]),
            ..Tree::default()
        }
    }

    #[test]
    fn forest_requires_nested_ancestors_and_strict_order_including_mid_component_splits() {
        let result = summarize(BTreeMap::from([
            (1, tree("pack/spr", "ay", "ing")),
            (3, tree("pack/", "text/a", "text/c")),
            (4, tree("", "z/data", "z/end")),
        ]));
        assert!(
            result
                .values()
                .all(|t| t.status == SubtreeStatus::Candidate)
        );
        for second in [
            tree("other/", "data/a", "data/z"),
            tree("pack/", "a/data", "a/more"),
        ] {
            let result = summarize(BTreeMap::from([
                (1, tree("pack/spr", "ay", "ing")),
                (2, second),
            ]));
            assert!(
                result
                    .values()
                    .all(|t| t.status == SubtreeStatus::InconsistentOrder)
            );
        }
    }

    #[test]
    fn marked_comparison_requires_successful_decoding_on_both_sides() {
        use td2_archive::{V37Parameters, synthesis::write_v37_fixture};
        let dir = tempfile::tempdir().unwrap();
        let good = V37Parameters::new(&[4; 24], &[8; 16]);
        let bad = V37Parameters::new(&[5; 24], &[7; 16]);
        let mut pairs = Vec::new();
        for (i, input) in [&good, &bad].into_iter().enumerate() {
            let toc = write_v37_fixture(&dir.path().join(i.to_string()), None, input).unwrap();
            let archive = Archive::open_with_parameters(&toc, &good).unwrap();
            let mut entry = None;
            archive
                .scan(|e| {
                    entry = Some(e);
                    true
                })
                .unwrap();
            pairs.push((archive, entry.unwrap()));
        }
        let sample = |i: usize| (&pairs[i].0, &pairs[i].1);
        for (a, b, expected) in [
            (0, 0, ContentCheck::Equal),
            (0, 1, ContentCheck::ReadError),
            (1, 0, ContentCheck::ReadError),
        ] {
            let (status, digest) =
                check_bytes(sample(a), sample(b), &mut Budget::new(), &Task::default()).unwrap();
            assert_eq!(status, expected);
            assert_eq!(digest.is_some(), status == ContentCheck::Equal);
        }
    }

    #[test]
    fn byte_check_never_bypasses_missing_packages_unsupported_codecs_or_budgets() {
        let dir = tempfile::tempdir().unwrap();
        let regular = write_fixture(&dir.path().join("one"), &[("a.bin", b"tiny")]).unwrap();
        let marked = write_marked_fixture(&dir.path().join("two")).unwrap();
        for (p, expect) in [
            (regular, ContentCheck::Equal),
            (marked, ContentCheck::Unavailable),
        ] {
            let archive = Archive::open(&p).unwrap();
            let mut first = None;
            archive
                .scan(|e| {
                    first = Some(e);
                    false
                })
                .unwrap();
            let mut e = first.unwrap();
            let check = |e: &Entry, budget: &mut Budget| {
                check_bytes((&archive, e), (&archive, e), budget, &Task::default())
                    .unwrap()
                    .0
            };
            assert_eq!(check(&e, &mut Budget::new()), expect);
            if expect == ContentCheck::Equal {
                assert_eq!(
                    check(&e, &mut Budget { bytes: 7, pairs: 1 }),
                    ContentCheck::Budget
                );
                assert_eq!(
                    check(
                        &e,
                        &mut Budget {
                            bytes: 100,
                            pairs: 0
                        }
                    ),
                    ContentCheck::Budget
                );
                e.decoded_size = MAX_SAMPLE + 1;
                assert_eq!(check(&e, &mut Budget::new()), ContentCheck::Budget);
                e.available = false;
                assert_eq!(check(&e, &mut Budget::new()), ContentCheck::Unavailable);
            }
        }
    }
}
