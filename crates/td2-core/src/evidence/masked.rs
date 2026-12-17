use super::{
    ContentCheck, MaskedReview, PathEvidence, SubtreeStatus,
    join::{Budget, Direct, check_all},
    references::Reference,
};
use crate::{
    Entry, Result, Task,
    catalog::{GAPS, Row},
};
use std::collections::HashMap;

const MAX_COMPARISONS: usize = 8 << 20;

#[derive(Clone, Copy)]
enum Claim {
    Unique(Row),
    Ambiguous,
}

// Compare archive symbols, not UTF-8 byte offsets. A literal '?' is known
// unless its exact position is recorded in path_gaps.
fn fits(entry: &Entry, suffix: &str) -> bool {
    let mut gaps = entry.path_gaps.iter().copied().peekable();
    let mut symbols = suffix.chars();
    for (i, c) in entry.path.chars().enumerate() {
        let Some(actual) = symbols.next() else {
            return false;
        };
        if gaps.next_if_eq(&(i as u16)).is_some() {
            if c != '?' {
                return false;
            }
        } else if c != actual {
            return false;
        }
    }
    symbols.next().is_none() && gaps.next().is_none()
}

type Name<'a> = (usize, &'a str, Option<usize>);

/// Every name participates in the ambiguity check. Only a name that has
/// no known target may be assigned to a gapped entry.
fn claim(
    names: &[Name<'_>],
    claims: &mut HashMap<usize, Claim>,
    entry: &Entry,
    row: Row,
    prefix: &str,
    remaining: &mut usize,
) -> Option<bool> {
    let mut start = prefix.to_owned();
    start.extend(entry.path.chars().take(entry.path_gaps[0] as usize));
    let n = prefix.chars().count() + entry.path.chars().count();
    let lo = names.partition_point(|(len, path, _)| (*len, *path) < (n, start.as_str()));
    let mut first = None;
    let mut seen = false;
    for &(len, path, idx) in &names[lo..] {
        if len != n || !path.starts_with(&start) {
            break;
        }
        if *remaining == 0 {
            return None;
        }
        *remaining -= 1;
        if !fits(entry, &path[prefix.len()..]) {
            continue;
        }
        if let Some(prev) = first.take() {
            claims.insert(prev, Claim::Ambiguous);
        }
        if let Some(k) = idx {
            let mark = if seen {
                Claim::Ambiguous
            } else {
                Claim::Unique(row)
            };
            claims
                .entry(k)
                .and_modify(|s| *s = Claim::Ambiguous)
                .or_insert(mark);
            if !seen {
                first = Some(k)
            }
        }
        seen = true;
    }
    Some(seen)
}

// Check both sides of a gap run. Keep only row handles during matching,
// and decode boundary entries only for the small number of byte-verified pairs.
pub(super) fn ordered(
    overlay: &PathEvidence<'_>,
    path: &str,
    left: Option<Row>,
    right: Option<Row>,
) -> Result<bool> {
    for (side, earlier) in [(left, true), (right, false)] {
        if let Some(other) = side {
            let e = overlay.catalog.entry(other)?;
            if let Some(tree) = overlay.subtrees.get(&e.subtree)
                && tree.status == SubtreeStatus::Candidate
            {
                let boundary = format!("{}{}", tree.prefixes[0].prefix, e.path);
                if (earlier && boundary.as_str() >= path) || (!earlier && boundary.as_str() <= path)
                {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

pub(super) fn extend(
    overlay: &mut PathEvidence<'_>,
    mut free: Vec<Reference>,
    reserved: Vec<String>,
    budget: &mut Budget,
    task: &Task<'_>,
) -> Result<()> {
    // Reserved and duplicate reference names can still veto a material mask.
    if free.is_empty() && reserved.is_empty() && overlay.direct.is_empty() {
        return Ok(());
    }
    let mut names = Vec::new();
    for (i, r) in free.iter().enumerate() {
        names.push((r.entry.path.chars().count(), r.entry.path.as_str(), Some(i)));
    }
    for path in reserved
        .iter()
        .chain(overlay.direct.values().map(|d| &d.data.entry.path))
    {
        names.push((path.chars().count(), path.as_str(), None))
    }
    names.sort_unstable();
    let mut review = MaskedReview::default();
    let mut claims = HashMap::new();
    let mut remaining = MAX_COMPARISONS;
    let total = overlay.catalog.rows.len() as u64;
    for (i, &row) in overlay.catalog.rows.iter().enumerate() {
        if i % 32768 == 0 {
            task.emit("match_gaps", i as u64, Some(total), "entries")?;
        }
        if overlay.catalog.record(row)?.flags & GAPS == 0 {
            continue;
        }
        let e = overlay.catalog.entry(row)?;
        let Some(tree) = overlay.subtrees.get(&e.subtree) else {
            continue;
        };
        if tree.status != SubtreeStatus::Candidate || e.path_complete {
            continue;
        }
        review.examined += 1;
        let Some(seen) = claim(
            &names,
            &mut claims,
            &e,
            row,
            &tree.prefixes[0].prefix,
            &mut remaining,
        ) else {
            // A partial pass could hide a second claimant.
            review.comparison_limit = true;
            overlay.masked = review;
            return Ok(());
        };
        if seen {
            // Only an independent byte match can clear this exclusion. A
            // material declaration cannot override rejected reference evidence.
            overlay.excluded.insert(row.id);
        }
    }
    task.emit("match_gaps", total, Some(total), "entries")?;
    drop(names);
    let mut pairs = Vec::new();
    for (index, r) in free.drain(..).enumerate() {
        match claims.remove(&index) {
            None => (),
            Some(Claim::Ambiguous) => review.ambiguous_references += 1,
            Some(Claim::Unique(row)) => pairs.push((row, r)),
        }
    }
    pairs.sort_unstable_by_key(|(row, _)| row.id);
    let mut verified = Vec::new();
    for (row, r) in pairs {
        task.cancel.check()?;
        let entry = overlay.catalog.entry(row)?;
        if entry.decoded_size != r.entry.decoded_size || r.mixed_sizes {
            review.size_mismatches += 1;
            continue;
        }
        let (check, _) = check_all(
            (&overlay.catalog.archive, &entry),
            &overlay.references,
            &r,
            budget,
            task,
        )?;
        match check {
            ContentCheck::Equal => {
                verified.push((row, Direct { data: r, check }));
            }
            ContentCheck::Different => review.content_conflicts += 1,
            ContentCheck::Budget => review.budget_skipped += 1,
            _ => review.unavailable += 1,
        }
    }
    // The byte budget bounds this list. A conflict with a different
    // masked candidate invalidates both, irrespective of traversal order.
    let mut reject = vec![false; verified.len()];
    let rows = &overlay.catalog.rows;
    let mut range = None::<(Option<Row>, Option<Row>)>;
    let mut lo = 0;
    let mut hi = 0;
    for (i, (row, d)) in verified.iter().enumerate() {
        let at = rows
            .binary_search_by_key(&row.id, |r| r.id)
            .expect("catalog row");
        if range.is_none() || at < lo || at >= hi {
            lo = at;
            hi = at + 1;
            while lo > 0 && overlay.catalog.record(rows[lo - 1])?.flags & GAPS != 0 {
                if lo % 32768 == 0 {
                    task.cancel.check()?;
                }
                lo -= 1;
            }
            while hi < rows.len() && overlay.catalog.record(rows[hi])?.flags & GAPS != 0 {
                if hi % 32768 == 0 {
                    task.cancel.check()?;
                }
                hi += 1;
            }
            range = Some((lo.checked_sub(1).map(|p| rows[p]), rows.get(hi).copied()));
        }
        let (left, right) = range.expect("known gap run");
        let path = d.data.entry.path.as_str();
        reject[i] = !ordered(overlay, path, left, right)?;
        for (j, (_, prev)) in verified[..i].iter().enumerate() {
            if prev.data.entry.path.as_str() >= path {
                reject[i] = true;
                reject[j] = true;
            }
        }
    }
    for ((row, d), conflict) in verified.into_iter().zip(reject) {
        if conflict {
            review.order_conflicts += 1
        } else {
            review.verified += 1;
            overlay.excluded.remove(&row.id);
            overlay.direct.insert(row.id, d);
        }
    }
    overlay.masked = review;
    Ok(())
}
