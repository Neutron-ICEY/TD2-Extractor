//! Constraints on the unavailable DEFLATE history. A slot represents a byte,
//! never a placeholder value. Alignment probes cannot publish their own facts.
use super::{Archive, Cursor, Error, Inflated, PAGE, Result};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default)]
pub(super) struct Proof {
    pub collect: bool,
    // Only enabled during the independent replay. A node is identified by
    // its offset and role; a completed split also records its exact boundary.
    pub trace: Option<BTreeSet<(usize, u16, usize)>>,
    pub model_failed: bool,
    pub comparable: u64,
    pub roots: Vec<usize>,
    pub prefix_end: usize,
    pub joined: bool,
    pub furthest: usize,
    pub first_gap: Option<usize>,
    pub characters: BTreeSet<u16>,
    // Veto-only consistency checks for missing symbols beside omitted children.
    // They may never serve as sources for a missing value.
    excluded_keys: BTreeMap<u16, u8>,
    domains: BTreeMap<u16, TagDomain>,
    joint: BTreeMap<usize, (u16, usize)>,
    seen_joint: BTreeSet<usize>,
    values: BTreeMap<u16, u8>,
    branches: BTreeSet<u16>,
    widths: BTreeMap<u16, u8>,
    used: BTreeSet<u16>,
    observed: BTreeMap<u16, usize>,
    witnesses: BTreeMap<usize, u16>,
}

#[derive(Clone)]
struct TagDomain {
    allowed: u64,
    sites: Vec<(usize, usize)>,
}

fn mismatch() -> Error {
    Error::Corrupt("inconsistent DEFLATE history constraints".into())
}

pub(super) fn slot(erased: &[u16], at: usize) -> u16 {
    erased.get(at).copied().unwrap_or(0)
}

pub(super) fn split(tag: u8) -> bool {
    tag >= 32 && !tag.is_ascii_uppercase()
}

pub(super) enum Node {
    Segment(u8),
    Split,
    Ambiguous,
}

impl Proof {
    pub fn record(&mut self, at: usize, kind: u16, end: usize) {
        if at < self.prefix_end
            && let Some(trace) = &mut self.trace
        {
            trace.insert((at, kind, end));
        }
    }

    pub fn joint_count(&self) -> usize {
        self.joint.len()
    }

    pub fn witness(&mut self, at: usize, origin: u16, bound: Option<usize>) -> Result<()> {
        if let Some(&(s, end)) = self.joint.get(&at) {
            if s != origin || bound != Some(end) {
                return Err(mismatch());
            }
            self.seen_joint.insert(at);
        }
        Ok(())
    }

    // The same erased length tag can occur at the head of disjoint,
    // independently bracketed subtrees. We intersect conservative masks only
    // at those tag positions. No internal field from an omitted tree is read
    // as a fact. Every supplying site must be parsed on the subsequent pass.
    fn constrain_tag(
        &mut self,
        origin: u16,
        at: usize,
        end: usize,
        mask: u64,
    ) -> Result<Option<u8>> {
        if !self.collect {
            return Ok(None);
        }
        let domain = self.domains.entry(origin).or_insert_with(|| TagDomain {
            allowed: u64::MAX,
            sites: Vec::new(),
        });
        if domain
            .sites
            .last()
            .is_some_and(|&(_, previous)| previous > at)
        {
            return Ok(None);
        }
        domain.allowed &= mask;
        if domain.allowed == 0 {
            return Err(mismatch());
        }
        domain.sites.push((at, end));
        if domain.sites.len() > 1 && domain.allowed.count_ones() == 1 && domain.allowed < BRANCH {
            let n = domain.allowed.trailing_zeros() as u8;
            for &(pos, limit) in &domain.sites {
                self.joint.insert(pos, (origin, limit));
            }
            self.assign(origin, n)?;
            return Ok(Some(n));
        }
        Ok(None)
    }

    pub fn population(&self) -> usize {
        self.values.len() + self.branches.len() + self.characters.len()
    }

    pub fn clone_cost(&self) -> usize {
        self.population()
            + self.roots.len()
            + self.domains.len()
            + self.joint.len()
            + self.witnesses.len()
            + self.widths.len()
            + self.observed.len()
            + self.used.len()
    }

    pub fn value(&self, origin: u16) -> Option<u8> {
        self.values.get(&origin).copied()
    }

    pub fn compatible_key(&self, origin: u16, byte: u8) -> bool {
        !byte.is_ascii_control()
            && self.value(origin).is_none_or(|v| v == byte)
            && self.widths.get(&origin).is_none_or(|&v| v == byte & 3)
            && self.excluded_keys.get(&origin).is_none_or(|&v| v == byte)
    }

    pub fn restrict(&mut self, origin: u16, byte: u8) -> Result<()> {
        if !self.compatible_key(origin, byte) {
            return Err(mismatch());
        }
        self.excluded_keys.insert(origin, byte);
        Ok(())
    }

    pub fn assign(&mut self, origin: u16, byte: u8) -> Result<()> {
        if origin == 0
            || !self.collect && self.value(origin) != Some(byte)
            || self.excluded_keys.get(&origin).is_some_and(|&v| v != byte)
            || self.values.get(&origin).is_some_and(|&prev| prev != byte)
            || self.branches.contains(&origin) && !split(byte)
            || self.characters.contains(&origin) && byte.is_ascii_control()
            || self
                .widths
                .get(&origin)
                .is_some_and(|&width| width != byte & 3)
        {
            return Err(mismatch());
        }
        self.values.insert(origin, byte);
        Ok(())
    }

    pub fn width(&mut self, origin: u16) -> Option<u8> {
        let width = self.widths.get(&origin).copied()?;
        if !self.collect && !self.used.contains(&origin) {
            return None;
        }
        self.used.insert(origin);
        Some(width)
    }

    pub fn certified(&self) -> bool {
        self.joined
            && self.seen_joint.len() == self.joint.len()
            && self
                .used
                .iter()
                .all(|s| self.observed.get(s).copied().unwrap_or(0) >= 2)
    }

    pub fn restart(&mut self) {
        self.observed.clear();
        self.excluded_keys.clear();
        self.domains.clear();
        self.seen_joint.clear();
        self.used.clear();
        self.furthest = 0;
        self.first_gap = None;
        self.joined = false;
    }

    // A fully visible split brackets the complete left child. If that child
    // is a single file, all four header-selector widths can be checked using
    // exactly that interval. No unknown chunk byte participates in the proof.
    // Witnesses are provisional until visited as branches on the final walk.
    pub fn prepare(&mut self, archive: &Archive, src: &Inflated, end: usize) {
        self.prefix_end = end;
        if !archive.header_selector || end.saturating_sub(src.start) > 16 * PAGE as usize {
            return;
        }
        let mut budget = super::PROBE_WORK;
        let mut conflict = BTreeSet::new();
        for pos in src.start..end.saturating_sub(12) {
            if budget == 0 || !split(src.bytes[pos]) || !known(src, pos, pos + 5) {
                continue;
            }
            let right = word(src, pos + 1);
            if right <= pos + 11
                || right + 1 >= end
                || !(1..=31).contains(&src.bytes[right])
                || src.bytes[right + 1] != src.bytes[pos]
            {
                continue;
            }
            let mut at = pos + 5;
            while at < right && (1..=31).contains(&src.bytes[at]) {
                budget = budget.saturating_sub(1);
                if budget == 0 {
                    break;
                }
                at += 1 + usize::from(src.bytes[at]);
            }
            if at + 6 > right
                || !src.bytes[at].is_ascii_uppercase()
                || (src.bytes[at] - 1) & 15 == 0
            {
                continue;
            }
            let origin = slot(&src.erased, at + 5);
            if origin == 0 || right - at > budget {
                continue;
            }
            budget -= right - at;
            if !known(src, at + 6, right) {
                continue;
            }
            let mut viable = 0u8;
            for width in 0..4u8 {
                let mut test = Proof::default();
                let mut cursor = Cursor::new(src, at + 6, &mut budget, &mut test);
                cursor.data = &src.bytes[..right];
                if cursor.descriptor(archive, src.bytes[at], width).is_ok() && cursor.at == right {
                    viable |= 1 << width;
                }
            }
            if budget == 0 {
                break;
            }
            if viable.count_ones() != 1 {
                continue;
            }
            let width = viable.trailing_zeros() as u8;
            if self
                .widths
                .insert(origin, width)
                .is_some_and(|old| old != width)
            {
                conflict.insert(origin);
            }
            self.witnesses.insert(pos, origin);
        }
        for origin in conflict {
            self.widths.remove(&origin);
        }
    }

    // After closing the left child, compare the split key to the minimum
    // right-hand symbol. An unavailable tag is never replaced by a placeholder.
    pub fn branch(
        &mut self,
        src: &Inflated,
        pos: usize,
        mut right: usize,
        left: Option<u8>,
        trusted: bool,
    ) -> Result<()> {
        if self.prefix_end != 0 && pos >= self.prefix_end {
            return Ok(());
        }
        if trusted && let Some(&origin) = self.witnesses.get(&pos) {
            *self.observed.entry(origin).or_default() += 1;
        }
        let byte = |i: usize| {
            let s = slot(&src.erased, i);
            if s == 0 {
                Some(src.bytes[i])
            } else {
                self.value(s)
            }
        };
        let key = byte(pos);
        if left.zip(key).is_some_and(|(l, k)| l >= k) {
            if self.prefix_end == 0 {
                self.model_failed = true;
                return Ok(());
            }
            return Err(mismatch());
        }
        for _ in 0..super::MAX_DEPTH {
            if right + 1 >= src.bytes.len() {
                return Ok(());
            }
            let Some(tag) = byte(right) else {
                return Ok(());
            };
            if !split(tag) {
                break;
            }
            right += 5;
        }
        if right + 1 >= src.bytes.len() || !matches!(byte(right), Some(1..=31)) {
            return Ok(());
        }
        let symbol = byte(right + 1);
        if self.prefix_end == 0 {
            if let (Some(k), Some(v)) = (key, symbol) {
                self.comparable += 1;
                self.model_failed |= k != v;
            }
            return Ok(());
        }
        match (key, symbol) {
            (Some(a), Some(b)) if a != b => return Err(mismatch()),
            (Some(a), None) if trusted => self.assign(slot(&src.erased, right + 1), a)?,
            (None, Some(b)) if trusted => self.assign(slot(&src.erased, pos), b)?,
            _ => {}
        }
        Ok(())
    }

    // A surviving pointer byte can confine the unknown end of a child to
    // a short interval. The tag must be forced for every surviving end.
    pub fn bounded_node(
        &mut self,
        archive: &Archive,
        src: &Inflated,
        at: usize,
        field: usize,
        limit: usize,
        budget: &mut usize,
    ) -> Result<Node> {
        if at >= self.prefix_end || limit <= at + 1 {
            return Ok(Node::Ambiguous);
        }
        let mut probe = Alternatives {
            archive,
            src,
            proof: self,
            work: (*budget).min(16384),
        };
        let before = probe.work;
        let (lo, hi) = probe.number(field, 4);
        let first = lo.max(at as u64 + 1) as usize;
        let last = hi.min(limit as u64 - 1) as usize;
        if first > last || last - first > 255 || last > self.prefix_end {
            return Ok(Node::Ambiguous);
        }
        let mut shape = 0;
        for end in first..=last {
            shape |= probe.shapes(at, end, true, 4);
            if shape.count_ones() > 1 || probe.work == 0 {
                break;
            }
        }
        *budget -= before - probe.work;
        if probe.work == 0 || shape.count_ones() != 1 || shape >= BRANCH || !self.collect {
            return Ok(Node::Ambiguous);
        }
        let length = shape.trailing_zeros() as u8;
        self.assign(slot(&src.erased, at), length)?;
        Ok(Node::Segment(length))
    }

    /// Prove a structural class, retaining a split with unknown key as such.
    pub fn node(
        &mut self,
        archive: &Archive,
        src: &Inflated,
        at: usize,
        end: usize,
        budget: &mut usize,
    ) -> Result<Node> {
        let origin = slot(&src.erased, at);
        if self.branches.contains(&origin) {
            return Ok(Node::Split);
        }
        if at >= self.prefix_end || end > self.prefix_end || end <= at + 1 {
            return Err(mismatch());
        }
        let mut probe = Alternatives {
            archive,
            src,
            proof: self,
            work: (*budget).min(8192),
        };
        let before = probe.work;
        let shape = probe.shapes(at, end, true, 4);
        *budget -= before - probe.work;
        if probe.work == 0 {
            return Ok(Node::Ambiguous);
        }
        if shape == 0 {
            return Err(mismatch());
        }
        if shape.count_ones() != 1 || shape == LEAF {
            return Ok(self
                .constrain_tag(origin, at, end, shape)?
                .map_or(Node::Ambiguous, Node::Segment));
        }
        match shape {
            BRANCH => {
                if !(at + 1..at + 5).any(|i| probe.byte(i).is_some()) {
                    return Ok(Node::Ambiguous);
                }
                if !self.collect {
                    return Err(mismatch());
                }
                self.branches.insert(origin);
                Ok(Node::Split)
            }
            LEAF => Err(mismatch()),
            _ => {
                let n = shape.trailing_zeros() as u8;
                self.assign(origin, n)?;
                Ok(Node::Segment(n))
            }
        }
    }
}

fn known(src: &Inflated, from: usize, to: usize) -> bool {
    src.erased
        .get(from..to.min(src.erased.len()))
        .is_none_or(|s| s.iter().all(|&v| v == 0))
}

fn word(src: &Inflated, at: usize) -> usize {
    u32::from_le_bytes(src.bytes[at..at + 4].try_into().expect("bounded pointer")) as usize
}

// A small lookahead over an over-approximation of the grammar. A depth or
// work limit always preserves alternatives, never turns them into evidence.
const BRANCH: u64 = 1 << 32;
const LEAF: u64 = 1 << 33;
struct Alternatives<'a> {
    archive: &'a Archive,
    src: &'a Inflated,
    proof: &'a Proof,
    work: usize,
}

impl Alternatives<'_> {
    fn byte(&self, pos: usize) -> Option<u8> {
        let source = slot(&self.src.erased, pos);
        if source == 0 {
            Some(self.src.bytes[pos])
        } else {
            self.proof.value(source)
        }
    }

    fn charge(&mut self) -> bool {
        self.work = self.work.saturating_sub(1);
        self.work != 0
    }

    fn shapes(&mut self, at: usize, end: usize, exact: bool, depth: usize) -> u64 {
        if at >= end {
            return 0;
        }
        if depth == 0 || !self.charge() {
            return u64::MAX;
        }
        let value = self.byte(at);
        let b = value.unwrap_or(0);
        let any = value.is_none();
        let mut mask = 0u64;
        if (any || split(b)) && at + 6 < end {
            let range = self.number(at + 1, 4);
            if range.0 == range.1 {
                let right = range.0 as usize;
                if at + 5 < right
                    && right < end
                    && self.shapes(at + 5, right, true, depth - 1) != 0
                    && self.shapes(right, end, exact, depth - 1) != 0
                {
                    mask |= BRANCH;
                }
            } else if range.0 < end as u64
                && range.1 > (at + 5) as u64
                && self.pointer_possible(at + 1, end)
                && self.shapes(at + 5, end, false, depth - 1) != 0
            {
                mask |= BRANCH;
            }
        }
        if mask != 0 && depth < 4 {
            return mask;
        }
        if (any && !self.proof.characters.contains(&slot(&self.src.erased, at)))
            || (1..=31).contains(&b)
        {
            for n in 1..=31 {
                let i = at + n;
                if i + 1 >= end || self.byte(i).is_some_and(|x| x.is_ascii_control()) {
                    break;
                }
                if (any || usize::from(b) == n) && self.shapes(i + 1, end, exact, depth - 1) != 0 {
                    mask |= 1 << n;
                    if depth < 4 {
                        return mask;
                    }
                }
            }
        }
        if (any || b.is_ascii_uppercase())
            && self.leaf(at, end, exact, (!any).then_some(b.wrapping_sub(1) & 15))
        {
            mask |= LEAF;
        }
        mask
    }

    fn pointer_possible(&self, field: usize, end: usize) -> bool {
        let mut low = 0usize;
        for i in 0..4 {
            if let Some(v) = self.byte(field + i) {
                low |= usize::from(v) << (8 * i);
            } else {
                let start = field + 5;
                return start + low.wrapping_sub(start) % (1usize << (8 * i)) < end;
            }
        }
        low > field + 4 && low < end
    }

    fn number(&self, at: usize, n: usize) -> (u64, u64) {
        let mut lo = 0;
        let mut hi = 0;
        for i in 0..n {
            let byte = self.byte(at + i);
            let lower = if self
                .proof
                .characters
                .contains(&slot(&self.src.erased, at + i))
            {
                32
            } else {
                0
            };
            let b = u64::from(byte.unwrap_or(lower));
            lo |= b << (i * 8);
            hi |= u64::from(byte.unwrap_or(255)) << (i * 8);
        }
        (lo, hi)
    }

    // For exclusion purposes any chunk count is permitted. Unknown flags may
    // imply *any* size/offset width, and unknown page extents stay possible.
    fn leaf(&mut self, at: usize, end: usize, exact: bool, required: Option<u8>) -> bool {
        if required == Some(0) {
            return !exact || at + 1 == end;
        }
        if !exact || at + 1 == end && required.is_none() {
            return true;
        }
        if required.is_some_and(|n| at + 5 + usize::from(n) * 8 > end) {
            return false;
        }
        let header = at + 5;
        if header >= end {
            return false;
        }
        let mut offsets = BTreeSet::new();
        if self.archive.header_selector {
            for n in 0..4 {
                if header + 1 + n > end
                    || slot(&self.src.erased, header) == 0
                        && n != usize::from(self.src.bytes[header] & 3)
                {
                    continue;
                }
                if n == 0 || self.number(header + 1, n).0 < self.archive.headers.len() as u64 {
                    offsets.insert(header + 1 + n);
                }
            }
        } else {
            offsets.insert(header);
        }
        for step in 1..=required.unwrap_or(15) {
            let mut next = BTreeSet::new();
            for offset in offsets {
                if offset + 8 > end {
                    continue;
                }
                let flags = self.src.bytes[offset] & 63;
                let variants = if slot(&self.src.erased, offset) == 0 {
                    flags..=flags
                } else {
                    0..=63
                };
                for f in variants {
                    if !self.charge() {
                        return true;
                    }
                    let width = usize::from(f & 3) + 1;
                    let off = usize::from((f >> 2) & 7);
                    let packed = f & 32 != 0;
                    let pos = offset + 1 + width * (1 + usize::from(packed));
                    let mut after = pos + off + 6;
                    if after > end {
                        continue;
                    }
                    let size = self.number(offset + 1, width);
                    let stored = if packed {
                        self.number(offset + 1 + width, width)
                    } else {
                        size
                    };
                    let location = if off == 0 {
                        (8, 8)
                    } else {
                        self.number(pos, off)
                    };
                    let pkg = self.number(pos + off, 2);
                    if stored.0 > size.1
                        || (size.0 != 0 && stored.1 == 0)
                        || location.1 < 8 && (location.0 > 0 || stored.0 > 0)
                        || pkg.0 >= self.archive.slots.len() as u64
                    {
                        continue;
                    }
                    if pkg.0 == pkg.1
                        && !self
                            .archive
                            .package(pkg.0 as u16)
                            .is_ok_and(|p| location.0 + stored.0 <= p.size)
                    {
                        continue;
                    }
                    if packed && size.1 > u64::from(PAGE) {
                        // The original size must be at least the stored size.
                        // An erased size cannot reduce the required page count.
                        let minimum = size.0.max(stored.0);
                        if size.0 != size.1 {
                            if minimum <= u64::from(PAGE) {
                                if after == end && required.is_none_or(|n| step == n) {
                                    return true;
                                }
                                next.insert(after);
                            }
                            let min = minimum.div_ceil(u64::from(PAGE)).max(2) as usize;
                            let max =
                                (size.1.div_ceil(u64::from(PAGE)) as usize).min((end - after) / 2);
                            for count in min..=max {
                                if !self.charge()
                                    || (after + 2 * count == end
                                        && required.is_none_or(|n| step == n))
                                {
                                    return true;
                                }
                                next.insert(after + 2 * count);
                            }
                            continue;
                        }
                        after += 2 * size.0.div_ceil(u64::from(PAGE)) as usize;
                    }
                    if after == end && required.is_none_or(|n| step == n) {
                        return true;
                    }
                    if after < end {
                        next.insert(after);
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            offsets = next;
        }
        false
    }
}

pub(super) fn plausible_leaf(
    archive: &Archive,
    src: &Inflated,
    at: usize,
    end: usize,
    tag: u8,
    budget: &mut usize,
) -> bool {
    let settings = Proof::default();
    let mut probe = Alternatives {
        archive,
        src,
        proof: &settings,
        work: (*budget).min(8192),
    };
    let before = probe.work;
    let possible = probe.leaf(at, end, true, Some((tag - 1) & 15));
    *budget -= before - probe.work;
    possible && probe.work != 0 && (tag - 1) & 15 != 0
}
