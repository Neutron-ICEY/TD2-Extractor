use super::{Archive, Chunk, Entry, Error, Result, ScanReport, inflate::Inflated, pages::PAGE};

mod proof;
#[cfg(test)]
mod tests;
use proof::{Node, Proof, slot};
use std::collections::BTreeSet;

const MAX_DEPTH: usize = 1024;
const MAX_PATH: usize = 4096;
const ANCHOR_LEAVES: u64 = 1024;
const PROBE_WORK: usize = 32 * 1024 * 1024;

#[derive(Default)]
struct Descriptor {
    missing: bool,
    unknown_layout: bool,
    partial: bool,
    inferred: bool,
}

struct Cursor<'a, 'work> {
    data: &'a [u8],
    at: usize,
    erased: &'a [u16],
    remaining: &'work mut usize,
    proof: &'work mut Proof,
    fields: Descriptor,
}

impl<'a, 'work> Cursor<'a, 'work> {
    fn new(
        src: &'a Inflated,
        at: usize,
        remaining: &'work mut usize,
        proof: &'work mut Proof,
    ) -> Self {
        Self {
            data: &src.bytes,
            at,
            erased: &src.erased,
            remaining,
            proof,
            fields: Descriptor::default(),
        }
    }

    fn bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        if len > *self.remaining {
            *self.remaining = 0;
            return Err(Error::Corrupt("trie traversal limit exceeded".into()));
        }
        *self.remaining -= len;
        let end = self.at.saturating_add(len);
        let bytes = self
            .data
            .get(self.at..end)
            .ok_or_else(|| Error::Corrupt(format!("truncated TOC at {}", self.at)))?;
        self.at = end;
        Ok(bytes)
    }

    fn original(&self, start: usize, end: usize) -> bool {
        self.erased
            .get(start..end.min(self.erased.len()))
            .is_none_or(|s| s.iter().all(|&v| v == 0))
    }

    fn known(&self, start: usize, end: usize) -> bool {
        self.erased
            .get(start..end.min(self.erased.len()))
            .is_none_or(|s| s.iter().all(|&v| v == 0 || self.proof.value(v).is_some()))
    }

    fn byte(&mut self) -> Result<u8> {
        let origin = slot(self.erased, self.at);
        let byte = self.bytes(1)?[0];
        if origin == 0 {
            return Ok(byte);
        }
        self.fields.inferred = true;
        self.proof.value(origin).ok_or_else(|| {
            self.fields.unknown_layout = true;
            Error::Corrupt(format!("unknown structural byte at {}", self.at - 1))
        })
    }

    fn number(&mut self, width: usize) -> Result<u64> {
        let start = self.at;
        let mut bytes = [0; 8];
        bytes[..width].copy_from_slice(self.bytes(width)?);
        if !self.original(start, self.at) {
            for (i, byte) in bytes[..width].iter_mut().enumerate() {
                let origin = slot(self.erased, start + i);
                if origin != 0 {
                    if let Some(value) = self.proof.value(origin) {
                        self.fields.inferred = true;
                        *byte = value;
                    } else {
                        self.fields.missing = true;
                    }
                }
            }
        }
        Ok(u64::from_le_bytes(bytes))
    }

    // The known low bytes form a residue class. A bounded child can have
    // only one matching offset even when its higher bytes are all missing.
    fn constrain_pointer(&mut self, field: usize, limit: usize) -> Result<()> {
        let mut low = 0usize;
        for i in 0..4 {
            let s = slot(self.erased, field + i);
            let value = if s == 0 {
                self.data[field + i]
            } else if let Some(v) = self.proof.value(s) {
                v
            } else {
                let step = 1usize << (8 * i);
                let start = field + 5;
                let first = start + low.wrapping_sub(start) % (step);
                if first >= limit {
                    return Err(Error::Corrupt("branch cannot fit its parent".into()));
                }
                let last = first + ((limit - 1 - first) / step) * step;
                for k in i..4 {
                    let origin = slot(self.erased, field + k);
                    if origin != 0 && first >> (8 * k) == last >> (8 * k) {
                        self.proof.assign(origin, (first >> (8 * k)) as u8)?;
                    }
                }
                break;
            };
            low |= usize::from(value) << (8 * i);
        }
        Ok(())
    }

    fn opaque(&mut self) -> Result<()> {
        self.fields.partial |= !self.original(self.at, self.at + 4);
        self.bytes(4)?;
        Ok(())
    }

    fn chunk(&mut self) -> Result<Chunk> {
        let flags = self.byte()?;
        let width = usize::from(flags & 3) + 1;
        let offset_width = usize::from((flags >> 2) & 7);
        if flags & 0x20 != 0 && width > 2 && !self.known(self.at, self.at + width) {
            self.fields.unknown_layout = true;
            return Err(Error::Corrupt("unknown page-table extent".into()));
        }
        let decoded_size = self.number(width)? as u32;
        let stored_size = if flags & 0x20 != 0 {
            self.number(width)? as u32
        } else {
            decoded_size
        };
        let offset = if offset_width == 0 {
            8
        } else {
            self.number(offset_width)?
        };
        let package_id = self.number(2)? as u16;
        let compressed = stored_size != decoded_size;
        let mut pages = Vec::new();
        if flags & 0x20 != 0 && decoded_size > PAGE {
            let count = decoded_size.div_ceil(PAGE) as usize;
            if self.original(self.at, self.at + count * 2) {
                let lengths = self.bytes(count * 2)?;
                if compressed {
                    pages = lengths
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .map(u16::from_le_bytes)
                        .collect();
                }
            } else {
                for _ in 0..count {
                    let size = self.number(2)? as u16;
                    if compressed {
                        pages.push(size);
                    }
                }
            }
        }
        self.opaque()?;
        Ok(Chunk {
            package_id,
            offset,
            stored_size,
            decoded_size,
            compressed,
            encrypted: flags & 0x40 != 0,
            pages,
        })
    }

    // An unreadable field cannot excuse contradictory bytes elsewhere in
    // the descriptor. Missing digits contribute zero to numerical lower bounds.
    fn check_partial(&self, archive: &Archive, start: usize, c: &Chunk) -> Result<()> {
        let flags = self
            .proof
            .value(slot(self.erased, start))
            .unwrap_or(self.data[start]);
        let width = usize::from(flags & 3) + 1;
        let size = start + 1;
        let stored = size + usize::from(flags & 32 != 0) * width;
        let offset = stored + width;
        let package = offset + usize::from((flags >> 2) & 7);
        if self.known(size, size + width) && c.stored_size > c.decoded_size
            || self.known(stored, stored + width) && c.stored_size == 0 && c.decoded_size > 0
            || self.known(offset, package) && c.offset < 8 && !(c.offset == 0 && c.stored_size == 0)
            || usize::from(c.package_id) >= archive.slots.len()
            || self.known(package, package + 2)
                && c.offset + u64::from(c.stored_size) > archive.package(c.package_id)?.size
        {
            return Err(Error::Corrupt("inconsistent partial chunk".into()));
        }
        Ok(())
    }

    fn descriptor(
        &mut self,
        archive: &Archive,
        tag: u8,
        width: u8,
    ) -> Result<(Option<u32>, Vec<Chunk>, bool)> {
        let header_index = if width > 0 {
            Some(self.number(usize::from(width))? as u32)
        } else {
            None
        };
        archive.header(header_index)?;
        let count = (tag - 1) & 15;
        let mut chunks = Vec::with_capacity(count as usize);
        let mut available = true;
        for _ in 0..count {
            let earlier = self.fields.missing;
            self.fields.missing = false;
            let start = self.at;
            let chunk = self.chunk()?;
            if self.fields.missing {
                self.check_partial(archive, start, &chunk)?;
            } else {
                available &= chunk.check(archive)?;
            }
            self.fields.missing |= earlier;
            chunks.push(chunk);
        }
        Ok((header_index, chunks, available))
    }

    fn leaf(
        &mut self,
        archive: &Archive,
        tag: u8,
        path: &PathState,
        subtree: usize,
        rooted: bool,
    ) -> Result<Option<Entry>> {
        let locator = (self.at - 1) as u32;
        self.fields = Descriptor {
            inferred: slot(self.erased, self.at - 1) != 0,
            ..Descriptor::default()
        };
        let mut width = 0;
        if (tag - 1) & 15 != 0 {
            self.opaque()?;
            if archive.header_selector {
                let origin = slot(self.erased, self.at);
                if origin != 0 && self.proof.value(origin).is_none() {
                    self.bytes(1)?;
                    width = self.proof.width(origin).ok_or_else(|| {
                        self.fields.unknown_layout = true;
                        Error::Corrupt("unknown embedded-header selector".into())
                    })?;
                    self.fields.inferred = true;
                    self.fields.partial = true;
                } else {
                    width = self.byte()? & 3;
                }
            }
        }
        let (header_index, chunks, available) = self.descriptor(archive, tag, width)?;
        if self.fields.missing {
            return Ok(None);
        }
        let header = archive.header(header_index)?;
        let header_format = match header.get(..4) {
            Some(b"DDS ") => Some("DDS".to_owned()),
            Some(b"STF\x02") => Some("STF".to_owned()),
            _ => None,
        };
        let stored_size = chunks.iter().map(|c| u64::from(c.stored_size)).sum();
        let decoded_size = header.len() as u64
            + chunks
                .iter()
                .map(|c| u64::from(c.decoded_size))
                .sum::<u64>();
        let name = if path.bytes.is_ascii() {
            String::from_utf8_lossy(&path.bytes).into_owned()
        } else {
            path.bytes.iter().copied().map(char::from).collect()
        };
        Ok(Some(Entry {
            locator,
            path: name,
            path_complete: rooted,
            path_gaps: path.gaps.clone(),
            path_inferred: path.inferred.clone(),
            descriptor_partial: self.fields.partial,
            descriptor_inferred: self.fields.inferred,
            subtree: subtree as u32,
            header_index,
            header_format,
            header_size: header.len() as u32,
            chunks,
            stored_size,
            decoded_size,
            available,
        }))
    }
}

#[derive(Default)]
struct PathState {
    bytes: Vec<u8>,
    gaps: Vec<u16>,
    inferred: Vec<u16>,
}

struct Branch {
    field: usize,
    right: Option<usize>,
    prefix: usize,
    gaps: usize,
    inferred: usize,
    skips: u64,
    rejected: u64,
}

impl Branch {
    fn restore(&self, path: &mut PathState) {
        path.bytes.truncate(self.prefix);
        path.gaps.truncate(self.gaps);
        path.inferred.truncate(self.inferred);
    }

    // The low offset byte must be original; the remaining digits must
    // already be fixed by enclosing bounds or independently resolved slots.
    // If the first symbol is unavailable, require a second enclosing bound.
    // An unseen symbol can veto a split but cannot establish another value.
    fn bounds_unknown(&self, cursor: &Cursor, right: usize, enclosed: bool) -> Option<(u16, u8)> {
        if right + 1 >= cursor.data.len()
            || !cursor.original(self.field, self.field + 1)
            || !cursor.known(self.field - 1, self.field + 4)
        {
            return None;
        }
        let key = cursor
            .proof
            .value(slot(cursor.erased, self.field - 1))
            .unwrap_or(cursor.data[self.field - 1]);
        let mut child = right;
        for _ in 0..MAX_DEPTH {
            if child + 1 >= cursor.data.len() || !cursor.original(child, child + 1) {
                return None;
            }
            let tag = cursor.data[child];
            if (1..=31).contains(&tag) {
                let s = slot(cursor.erased, child + 1);
                if s == 0 {
                    return (cursor.data[child + 1] == key).then_some((0, key));
                }
                return ((enclosed || cursor.proof.value(s).is_some())
                    && cursor.proof.compatible_key(s, key))
                .then_some((s, key));
            }
            if !proof::split(tag) || child + 5 >= cursor.data.len() {
                return None;
            }
            child += 5;
        }
        None
    }
}

#[derive(Default)]
struct Walk {
    entries: u64,
    first_closed: bool,
    branches: u64,
    finished: bool,
    rejected: u64,
    partial: u64,
    inferred: u64,
    skips: u64,
    skipped: u64,
}

fn walk(
    archive: &Archive,
    src: &Inflated,
    start: usize,
    remaining: &mut usize,
    proof: &mut Proof,
    mut visit: impl FnMut(Entry) -> bool,
) -> Result<Walk> {
    let data = &src.bytes;
    let rooted = src.start == 0;
    let mut cursor = Cursor::new(src, start, remaining, proof);
    let mut status = Walk::default();
    let mut stack = Vec::<Branch>::new();
    let mut path = PathState::default();
    loop {
        let subtree = cursor.at;
        path.bytes.clear();
        path.gaps.clear();
        path.inferred.clear();
        loop {
            let at = cursor.at;
            if at == cursor.proof.prefix_end && at != 0 {
                cursor.proof.joined = true;
                // A split can span the original recovery anchor. Each pending
                // left child must then finish at the end of the corresponding
                // independently verified suffix tree, from innermost to outermost.
                for (n, parent) in stack.iter().rev().enumerate() {
                    let end = *cursor
                        .proof
                        .roots
                        .get(n)
                        .ok_or_else(|| Error::Corrupt("missing suffix boundary".into()))?;
                    if parent.right.is_some_and(|v| v != end) {
                        return Err(Error::Corrupt("mismatched suffix tree boundary".into()));
                    }
                    for (j, b) in (end as u32).to_le_bytes().into_iter().enumerate() {
                        let pos = parent.field + j;
                        let origin = slot(&src.erased, pos);
                        let known = if origin == 0 {
                            Some(data[pos])
                        } else {
                            cursor.proof.value(origin)
                        };
                        if known.is_some_and(|v| v != b) {
                            return Err(Error::Corrupt("inconsistent suffix pointer".into()));
                        }
                    }
                    if parent.field == start + 1 && parent.right == Some(end) {
                        status.first_closed = true;
                    }
                    cursor.proof.record(parent.field - 1, 257, end);
                }
            }
            cursor.proof.furthest = at;
            let bound = stack.last().and_then(|b| b.right);
            let origin = slot(&src.erased, at);
            if origin != 0 && at < cursor.proof.prefix_end {
                cursor.proof.witness(at, origin, bound)?;
            }
            let tag = if origin != 0 && cursor.proof.value(origin).is_none() {
                let node = if let Some(right) = bound {
                    cursor
                        .proof
                        .node(archive, src, at, right, cursor.remaining)?
                } else if let Some(parent) = stack.last() {
                    let limit = stack
                        .iter()
                        .rev()
                        .find_map(|b| b.right)
                        .unwrap_or(data.len());
                    cursor.proof.bounded_node(
                        archive,
                        src,
                        at,
                        parent.field,
                        limit,
                        cursor.remaining,
                    )?
                } else {
                    Node::Ambiguous
                };
                match node {
                    Node::Segment(n) => {
                        cursor.bytes(1)?;
                        Some(n)
                    }
                    Node::Split => {
                        cursor.bytes(1)?;
                        None
                    }
                    Node::Ambiguous => {
                        // Every pending split also has an unvisited right child.
                        // If the nearest boundary is unavailable, a verified
                        // ancestor can delimit all remaining descendants at once.
                        let (index, (s, key)) = stack
                            .iter()
                            .enumerate()
                            .rev()
                            .find_map(|(index, parent)| {
                                let end = parent.right?;
                                if end <= at || end >= cursor.proof.prefix_end {
                                    return None;
                                }
                                let enclosing =
                                    index > 0 && stack[index - 1].right.is_some_and(|r| r > end);
                                parent
                                    .bounds_unknown(&cursor, end, enclosing)
                                    .map(|pair| (index, pair))
                            })
                            .ok_or_else(|| Error::Corrupt("unverified subtree boundary".into()))?;
                        if s != 0 {
                            cursor.proof.restrict(s, key)?;
                        }
                        let parent = &stack[index];
                        let end = parent.right.expect("verified right boundary");
                        cursor.bytes(end - at)?;
                        cursor.proof.first_gap.get_or_insert(at);
                        status.skips += (stack.len() - index) as u64;
                        status.skipped += (end - at) as u64;
                        parent.restore(&mut path);
                        stack.truncate(index);
                        continue;
                    }
                }
            } else {
                Some(cursor.byte()?)
            };
            if at < cursor.proof.prefix_end {
                let role = match tag {
                    Some(n @ 1..=31) | Some(n @ b'A'..=b'Z') => u16::from(n),
                    _ => 256,
                };
                cursor.proof.record(at, role, 0);
            }
            match tag {
                Some(0) => return Err(Error::Corrupt(format!("empty trie node at {at}"))),
                Some(n @ 1..=31) => {
                    let field = cursor.at;
                    let segment = cursor.bytes(usize::from(n))?;
                    if path.bytes.len() + segment.len() > MAX_PATH {
                        return Err(Error::Corrupt("trie path too long".into()));
                    }
                    for (i, &b) in segment.iter().enumerate() {
                        let origin = slot(&src.erased, field + i);
                        if origin != 0 && cursor.proof.collect {
                            cursor.proof.characters.insert(origin);
                        }
                        let symbol = if origin == 0 {
                            b
                        } else if let Some(v) = cursor.proof.value(origin) {
                            path.inferred.push(path.bytes.len() as u16);
                            v
                        } else {
                            path.gaps.push(path.bytes.len() as u16);
                            b'?'
                        };
                        if symbol.is_ascii_control() {
                            return Err(Error::Corrupt(format!(
                                "invalid path segment at {}",
                                field + i
                            )));
                        }
                        path.bytes.push(symbol);
                    }
                }
                Some(t @ b'A'..=b'Z') => {
                    if path.bytes.is_empty() {
                        return Err(Error::Corrupt("unnamed file".into()));
                    }
                    let leaf = cursor.leaf(archive, t, &path, subtree, rooted);
                    let item = match leaf {
                        Ok(entry) => entry,
                        // A known parent split fixes the exact end even when a
                        // missing size flag prevents interpreting the record.
                        Err(e)
                            if at < cursor.proof.prefix_end
                                && bound.is_some_and(|r| r > cursor.at)
                                && cursor.fields.unknown_layout
                                && *cursor.remaining != 0 =>
                        {
                            let end = bound.expect("bounded branch");
                            if !proof::plausible_leaf(archive, src, at, end, t, cursor.remaining) {
                                return Err(e);
                            }
                            cursor.bytes(end - cursor.at)?;
                            None
                        }
                        Err(e) => return Err(e),
                    };
                    if let Some(entry) = item {
                        status.entries += 1;
                        status.partial += u64::from(entry.descriptor_partial);
                        status.inferred += u64::from(entry.descriptor_inferred);
                        if !visit(entry) {
                            return Ok(status);
                        }
                    } else {
                        status.rejected += 1;
                    }
                    let Some(branch) = stack.pop() else {
                        break;
                    };
                    let trusted =
                        status.skips == branch.skips && status.rejected == branch.rejected;
                    if let Some(right) = branch.right {
                        if cursor.at != right {
                            return Err(Error::Corrupt(format!(
                                "trie branch ends at {}, expected {}",
                                cursor.at, right
                            )));
                        }
                        if cursor.original(branch.field, branch.field + 4) {
                            status.branches += 1;
                            if branch.field == start + 1 {
                                status.first_closed = true;
                            }
                        }
                    } else {
                        let actual = (cursor.at as u32).to_le_bytes();
                        for (i, b) in actual.into_iter().enumerate() {
                            let pos = branch.field + i;
                            let origin = slot(&src.erased, pos);
                            let surviving = if origin == 0 {
                                Some(data[pos])
                            } else {
                                cursor.proof.value(origin)
                            };
                            if surviving.is_some_and(|known| known != b) {
                                return Err(Error::Corrupt(
                                    "inconsistent partial branch pointer".into(),
                                ));
                            }
                            if origin != 0 && cursor.proof.collect && trusted {
                                cursor.proof.assign(origin, b)?;
                            }
                        }
                    }
                    if cursor.proof.collect && cursor.proof.prefix_end == 0
                        || branch.field - 1 < cursor.proof.prefix_end
                    {
                        cursor.proof.record(branch.field - 1, 257, cursor.at);
                        let index = branch.prefix;
                        let left = path
                            .bytes
                            .get(index)
                            .copied()
                            .filter(|_| !path.gaps.contains(&(index as u16)));
                        cursor.proof.branch(
                            src,
                            branch.field - 1,
                            cursor.at,
                            left,
                            trusted && cursor.proof.collect,
                        )?;
                    }
                    branch.restore(&mut path);
                }
                _ => {
                    let field = cursor.at;
                    let limit = bound.unwrap_or(data.len());
                    if stack.len() >= MAX_DEPTH
                        || field + 4 > data.len()
                        || (field..field + 4).all(|i| slot(&src.erased, i) != 0)
                    {
                        return Err(Error::Corrupt(format!("invalid branch at {at}")));
                    }
                    if at < cursor.proof.prefix_end && !cursor.original(field, field + 4) {
                        cursor.constrain_pointer(field, limit)?;
                    }
                    let value = cursor.number(4)? as usize;
                    let right = cursor.known(field, cursor.at).then_some(value);
                    if right.is_some_and(|r| r <= cursor.at || r >= limit) {
                        return Err(Error::Corrupt(format!("invalid branch at {at}")));
                    }
                    stack.push(Branch {
                        field,
                        right,
                        prefix: path.bytes.len(),
                        gaps: path.gaps.len(),
                        inferred: path.inferred.len(),
                        skips: status.skips,
                        rejected: status.rejected,
                    });
                }
            }
        }
        if cursor.proof.collect
            && cursor.proof.prefix_end == 0
            && cursor.proof.roots.len() < MAX_DEPTH
        {
            cursor.proof.roots.push(cursor.at);
        }
        if data[cursor.at..].is_empty() || data[cursor.at..] == [0] {
            break;
        }
        if rooted {
            return Err(Error::Corrupt("trailing bytes after trie".into()));
        }
    }
    status.finished = true;
    Ok(status)
}

// An unattached path segment, leaf or opaque record tail can precede a
// perfectly valid tree. Only a split supplies its own absolute cross-check.
fn candidate(src: &Inflated, at: usize) -> bool {
    let Some(raw) = src.bytes.get(at..at + 5) else {
        return false;
    };
    if !proof::split(raw[0]) || (at..at + 5).any(|i| slot(&src.erased, i) != 0) {
        return false;
    }
    let right = u32::from_le_bytes(raw[1..].try_into().expect("pointer width")) as usize;
    right > at + 5 && right < src.bytes.len()
}

fn anchor(archive: &Archive, data: &Inflated, from: usize) -> Option<usize> {
    let end = data.bytes.len().min(from + 16 * PAGE as usize);
    let mut remaining = PROBE_WORK;
    for i in from..end {
        if remaining == 0 {
            break;
        }
        if !candidate(data, i) {
            continue;
        }
        let mut left = ANCHOR_LEAVES;
        let test = walk(
            archive,
            data,
            i,
            &mut remaining,
            &mut Proof::default(),
            |_| {
                left -= 1;
                left != 0
            },
        );
        if let Ok(probe) = test
            && probe.entries == ANCHOR_LEAVES
            && probe.rejected == 0
            && probe.partial == 0
            && probe.branches >= ANCHOR_LEAVES / 2
        {
            return Some(i);
        }
    }
    None
}

fn extend(archive: &Archive, src: &Inflated, base: usize, proof: &mut Proof) -> usize {
    if proof.model_failed
        || proof.comparable < ANCHOR_LEAVES / 2
        || src.erased.is_empty()
        || base <= src.start
        || base - src.start > 16 * PAGE as usize
    {
        return base;
    }
    let mut seed = proof.clone();
    seed.prepare(archive, src, base);
    let mut remaining = PROBE_WORK;
    let mut best = base;
    let mut best_count = 0;
    let mut starts = Vec::new();
    for _ in 0..4 {
        let mut i = src.start;
        let previous = best;
        let mut selected = None;
        while i < previous && remaining != 0 {
            if !candidate(src, i) {
                i += 1;
                continue;
            }
            remaining = remaining.saturating_sub(seed.clone_cost());
            if remaining == 0 {
                break;
            }
            let mut trial = seed.clone();
            let result = probe_prefix(archive, src, i, base, &mut remaining, &mut trial);
            if let Ok(count) = result {
                // A shorter prefix can retain more files if an earlier
                // ambiguous node would swallow a readable nested subtree.
                let next = trial.first_gap.map_or(previous, |at| at + 1);
                if count > best_count {
                    best_count = count;
                    best = i;
                    selected = Some(trial);
                }
                i = next;
                continue;
            }
            let next = if trial.joined {
                trial.first_gap.unwrap_or(i + 1)
            } else {
                trial.furthest.saturating_sub(4)
            };
            i = (i + 1).max(next);
        }
        let Some(candidate) = selected else {
            break;
        };
        starts.push(best);
        seed = candidate;
    }
    // Reconstruct proposed candidate chains from the original independent
    // suffix. Only the list of starting offsets survives the search above.
    while let Some(&start) = starts.last() {
        if let Some(fresh) = replay(archive, src, base, proof, &starts) {
            *proof = fresh;
            return start;
        }
        starts.pop();
    }
    base
}

fn probe_prefix(
    archive: &Archive,
    src: &Inflated,
    start: usize,
    base: usize,
    remaining: &mut usize,
    trial: &mut Proof,
) -> Result<usize> {
    for _ in 0..3 {
        trial.restart();
        let joint = trial.joint_count();
        let mut count = 0;
        let status = walk(archive, src, start, remaining, trial, |e| {
            if e.locator as usize >= base {
                return false;
            }
            count += 1;
            true
        })?;
        if joint != trial.joint_count() {
            continue;
        }
        if status.first_closed
            && count >= ANCHOR_LEAVES as usize
            && status.branches >= ANCHOR_LEAVES / 2
            && trial.certified()
        {
            return Ok(count);
        }
        break;
    }
    Err(Error::Corrupt("unconfirmed prefix boundary".into()))
}

fn replay(
    archive: &Archive,
    src: &Inflated,
    base: usize,
    original: &Proof,
    starts: &[usize],
) -> Option<Proof> {
    let mut fresh = original.clone();
    fresh.prepare(archive, src, base);
    let mut evidence = BTreeSet::new();
    let last = *starts.last()?;
    let mut remaining = PROBE_WORK;
    for (round, &from) in starts
        .iter()
        .chain(std::iter::repeat_n(&last, 6))
        .enumerate()
    {
        fresh.restart();
        fresh.trace = Some(BTreeSet::new());
        let before = fresh.population();
        probe_prefix(archive, src, from, base, &mut remaining, &mut fresh).ok()?;
        let pass = fresh.trace.take()?;
        if round >= starts.len() && before == fresh.population() {
            // Every earlier source of an inference must still be a recognized
            // node, path segment or exact closure in the selected traversal.
            if !evidence.is_subset(&pass) {
                return None;
            }
            return Some(fresh);
        }
        evidence.extend(pass);
    }
    None
}

pub(super) fn scan(
    archive: &Archive,
    data: &Inflated,
    visit: impl FnMut(Entry) -> bool,
) -> Result<ScanReport> {
    let recovered = data.start != 0;
    let mut proof = Proof::default();
    proof.collect = recovered;
    let start = if recovered {
        let first = anchor(archive, data, data.start);
        let base = if let Some(i) = first
            && walk(archive, data, i, &mut data.bytes.len(), &mut proof, |_| {
                true
            })
            .is_ok_and(|w| w.first_closed)
        {
            i
        } else {
            let clean = data.erased.len().max(data.start);
            let i = anchor(archive, data, clean).ok_or_else(|| {
                Error::UnsupportedEncoding("no independently verified trie boundary".into())
            })?;
            proof = Proof::default();
            proof.collect = true;
            let clean = walk(archive, data, i, &mut data.bytes.len(), &mut proof, |_| {
                true
            })?;
            if !clean.first_closed {
                return Err(Error::Corrupt("unclosed first recovered split".into()));
            }
            i
        };
        extend(archive, data, base, &mut proof)
    } else {
        0
    };
    proof.collect = false;
    if recovered {
        // Validate the final immutable interpretation before any callback.
        walk(
            archive,
            data,
            start,
            &mut (data.bytes.len() + PROBE_WORK),
            &mut proof,
            |_| true,
        )?;
    }
    let result = walk(
        archive,
        data,
        start,
        &mut (data.bytes.len() + PROBE_WORK),
        &mut proof,
        visit,
    )?;
    Ok(ScanReport {
        entries: result.entries,
        complete: !recovered && result.finished,
        recovered,
        skipped_bytes: start as u32,
        rejected_entries: result.rejected,
        partial_descriptors: result.partial,
        inferred_descriptors: result.inferred,
        skipped_subtrees: result.skips,
        skipped_subtree_bytes: result.skipped,
    })
}
