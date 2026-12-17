use super::{Archive, Chunk, Entry, Error, Result};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

pub(super) const PAGE: u32 = 65536;

impl Entry {
    /// Count marked compressed pages, whether or not their packages are installed.
    pub fn unsupported_page_count(&self) -> u64 {
        self.chunks
            .iter()
            .map(|c| c.unsupported_page_indices().count() as u64)
            .sum()
    }
}

impl Chunk {
    pub(super) fn check(&self, archive: &Archive) -> Result<bool> {
        let package = archive.package(self.package_id)?;
        if (self.offset < 8 && !(self.offset == 0 && self.stored_size == 0))
            || self
                .offset
                .checked_add(u64::from(self.stored_size))
                .is_none_or(|end| end > package.size)
        {
            return Err(Error::Corrupt(format!(
                "chunk outside package {}",
                self.package_id
            )));
        }
        if self.stored_size > self.decoded_size
            || self.compressed != (self.stored_size < self.decoded_size)
            || self.decoded_size != 0 && self.stored_size == 0
        {
            return Err(Error::Corrupt("inconsistent chunk sizes".into()));
        }
        if self.compressed && self.decoded_size > PAGE {
            if self.pages.len() != self.page_count() as usize {
                return Err(Error::Corrupt("invalid page count".into()));
            }
            let mut total = 0u64;
            for (s, d) in self.page_sizes() {
                if s > d {
                    return Err(Error::Corrupt("stored page exceeds decoded size".into()));
                }
                total += u64::from(s);
            }
            if total != u64::from(self.stored_size) {
                return Err(Error::Corrupt(
                    "page sizes do not sum to chunk length".into(),
                ));
            }
        } else if !self.pages.is_empty() {
            return Err(Error::Corrupt("unexpected explicit page table".into()));
        }
        Ok(package.present)
    }

    /// Number of logical pages, including implicit pages and verbatim data.
    pub fn page_count(&self) -> u32 {
        self.decoded_size.div_ceil(PAGE)
    }

    /// Zero-based indices of the marked compressed pages in a scanned chunk.
    /// A stored page in a marked chunk does not itself require decoding.
    pub fn unsupported_page_indices(&self) -> impl Iterator<Item = u32> + '_ {
        let count = if !self.encrypted || !self.compressed {
            0
        } else if self.decoded_size <= PAGE {
            1
        } else {
            self.pages.len()
        };
        self.page_sizes()
            .take(count)
            .enumerate()
            .filter_map(|(i, (s, d))| (s < d).then_some(i as u32))
    }

    fn page_sizes(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        (0..self.page_count()).map(move |i| {
            let decoded = (self.decoded_size - i * PAGE).min(PAGE);
            let stored = if !self.compressed {
                decoded
            } else if self.decoded_size <= PAGE {
                self.stored_size
            } else {
                match self.pages[i as usize] {
                    0 => decoded,
                    n => u32::from(n),
                }
            };
            (stored, decoded)
        })
    }
}

fn open_package(archive: &Archive, id: u16) -> Result<File> {
    let pkg = archive.package(id)?;
    let path = archive.toc.with_file_name(&pkg.name);
    let meta = path.symlink_metadata().map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => Error::MissingPackage(id),
        _ => Error::Io(e),
    })?;
    if !meta.is_file() || meta.len() != pkg.size {
        return Err(Error::Corrupt(format!(
            "invalid package or length for {id}"
        )));
    }
    let mut file = File::open(path)?;
    let mut header = [0; 8];
    file.read_exact(&mut header)?;
    if &header[..4] != b"BERG" || header[4..] != archive.summary.version.to_le_bytes() {
        return Err(Error::Corrupt(format!(
            "invalid BERG header for package {id}"
        )));
    }
    Ok(file)
}

// Only the external codec runs inside this guard. If it unwinds, write_to
// discards the partially decoded buffer before publishing any of this page.
fn guard_page_decode<T>(decode: impl FnOnce() -> T) -> Result<T> {
    catch_unwind(AssertUnwindSafe(decode))
        .map_err(|_| Error::Corrupt("compressed page decoder panicked".into()))
}

pub(super) fn write_to(
    archive: &Archive,
    entry: &Entry,
    out: &mut dyn Write,
    cancelled: &dyn Fn() -> bool,
) -> Result<u64> {
    if cancelled() {
        return Err(Error::Cancelled);
    }
    let header = archive.header(entry.header_index)?;
    if entry.chunks.len() > 15
        || entry.header_size as usize != header.len()
        || entry.decoded_size
            != header.len() as u64
                + entry
                    .chunks
                    .iter()
                    .map(|c| u64::from(c.decoded_size))
                    .sum::<u64>()
        || entry.stored_size
            != entry
                .chunks
                .iter()
                .map(|c| u64::from(c.stored_size))
                .sum::<u64>()
    {
        return Err(Error::Corrupt("invalid entry totals".into()));
    }
    // Even a zero-length chunk depends on its package. Defer a missing
    // package until marker checks finish, preserving unconfigured errors.
    let mut missing = None;
    for (chunk_index, chunk) in entry.chunks.iter().enumerate() {
        if !chunk.check(archive)? {
            missing.get_or_insert(chunk.package_id);
        }
        if !archive.has_parameters()
            && let Some(page) = chunk.unsupported_page_indices().next()
        {
            return Err(Error::UnsupportedEncoding(format!(
                "marked v37 compressed page in package {}, chunk {chunk_index}, page {page}",
                chunk.package_id
            )));
        }
    }

    if let Some(id) = missing {
        return Err(Error::MissingPackage(id));
    }

    let mut packed = zeroize::Zeroizing::new(Vec::new());
    let mut output = Vec::new();
    out.write_all(header)?;
    let mut length = header.len() as u64;
    for (chunk_index, chunk) in entry.chunks.iter().enumerate() {
        if chunk.decoded_size == 0 {
            continue;
        }
        let mut input = open_package(archive, chunk.package_id)?;
        input.seek(SeekFrom::Start(chunk.offset))?;
        for (page, (s, d)) in chunk.page_sizes().enumerate() {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            packed.resize(s as usize, 0);
            input.read_exact(&mut packed)?;
            if s == d {
                out.write_all(&packed)?;
            } else {
                if chunk.encrypted {
                    let parameters = archive.parameters.as_ref().ok_or_else(|| {
                        Error::UnsupportedEncoding("marked v37 compressed page".into())
                    })?;
                    parameters.transform(&mut packed);
                }
                output.resize(d as usize, 0);
                let consumed = guard_page_decode(|| lztans::decode(&packed, &mut output))?
                    .map_err(|err| match err {
                    _ if chunk.encrypted => Error::ParameterMismatch("marked page"),
                    lztans::Error::Unsupported(msg) => Error::UnsupportedEncoding(format!(
                        "unsupported codec in package {}, chunk {chunk_index}, page {page}: {msg}",
                        chunk.package_id
                    )),
                    _ => Error::Corrupt(format!(
                        "page decode failed in package {}, chunk {chunk_index}, page {page}: {err}",
                        chunk.package_id
                    )),
                })?;
                if consumed != packed.len() {
                    if chunk.encrypted {
                        return Err(Error::ParameterMismatch("marked page"));
                    }
                    return Err(Error::Corrupt("trailing compressed page bytes".into()));
                }
                out.write_all(&output)?;
            }
            length += u64::from(d);
        }
    }
    if length != entry.decoded_size {
        return Err(Error::Corrupt("decoded length mismatch".into()));
    }
    Ok(length)
}

#[cfg(test)]
mod tests;
