//! Tiny original WEST/BERG fixtures for downstream tests. Only compiled
//! under the synthesis feature or in the archive crate's own unit tests.
use super::{Error, Result, V37Parameters, header};
use flate2::{Compression, write::ZlibEncoder};
use std::io::Write;
use std::path::{Path, PathBuf};

fn length(n: usize) -> Result<u32> {
    u32::try_from(n).map_err(|_| Error::Corrupt("fixture exceeds 32-bit range".into()))
}

fn tree(
    files: &[(&str, &[u8])],
    toc: &mut Vec<u8>,
    package: &mut Vec<u8>,
    package_id: u16,
) -> Result<()> {
    if files.len() > 1 {
        let (left, right) = files.split_at(files.len() / 2);
        let at = toc.len();
        toc.extend_from_slice(b"_\0\0\0\0");
        tree(left, toc, package, package_id)?;
        let right_at = length(toc.len())?;
        toc[at + 1..at + 5].copy_from_slice(&right_at.to_le_bytes());
        tree(right, toc, package, package_id)?;
    } else {
        let (path, data) = files[0];
        if path.is_empty() || !path.is_ascii() {
            return Err(Error::Corrupt("fixture path must be nonempty ASCII".into()));
        }
        for part in path.as_bytes().chunks(31) {
            toc.push(part.len() as u8);
            toc.extend_from_slice(part);
        }
        toc.extend_from_slice(b"B\0\0\0\0\x13");
        toc.extend_from_slice(&length(data.len())?.to_le_bytes());
        toc.extend_from_slice(&length(package.len())?.to_le_bytes());
        toc.extend_from_slice(&package_id.to_le_bytes());
        toc.extend_from_slice(&[0; 4]);
        package.extend_from_slice(data);
    }
    Ok(())
}

pub(crate) fn wrap(raw: &[u8], package_size: u32, embedded: &[&[u8]]) -> Result<Vec<u8>> {
    let mut compressor = ZlibEncoder::new(Vec::new(), Compression::default());
    compressor.write_all(raw)?;
    let packed = compressor.finish()?;
    let mut toc = vec![0; header::START];
    toc[0..4].copy_from_slice(b"WEST");
    toc[4..8].copy_from_slice(&37u32.to_le_bytes());
    toc[8..12].copy_from_slice(&length(raw.len())?.to_le_bytes());
    toc[12..16].copy_from_slice(&length(packed.len())?.to_le_bytes());
    toc[20..24].copy_from_slice(&1u32.to_le_bytes());
    toc[24..28].copy_from_slice(&length(embedded.len())?.to_le_bytes());
    toc[48..55].copy_from_slice(b"fixture");
    toc.extend_from_slice(&package_size.to_le_bytes());
    toc.extend_from_slice(&[0; 56]);
    for blob in embedded {
        let mut record = [0xab; header::RECORD];
        if blob.len() > record.len() - 4 {
            return Err(Error::Corrupt("fixture header too long".into()));
        }
        record[..4].copy_from_slice(&length(blob.len())?.to_le_bytes());
        record[4..4 + blob.len()].copy_from_slice(blob);
        toc.extend_from_slice(&record);
    }
    toc.extend_from_slice(&packed);
    toc.extend_from_within(48..96);
    Ok(toc)
}

/// Writes a single synthetic package containing the given bytes verbatim.
pub fn write_fixture(dir: &Path, files: &[(&str, &[u8])]) -> Result<PathBuf> {
    if files.is_empty() {
        return Err(Error::Corrupt("fixture requires at least one file".into()));
    }
    let mut package = b"BERG\x25\0\0\0".to_vec();
    let mut trie = Vec::new();
    tree(files, &mut trie, &mut package, 0)?;
    trie.push(0);
    let toc = wrap(&trie, length(package.len())?, &[])?;
    std::fs::create_dir_all(dir)?;
    let destination = dir.join("sdf.sdftoc");
    std::fs::write(dir.join("sdf-A-0000.sdfdata"), package)?;
    std::fs::write(&destination, toc)?;
    Ok(destination)
}

/// A complete synthetic TOC whose second package is deliberately absent.
pub fn write_mixed_fixture(
    dir: &Path,
    installed: &[(&str, &[u8])],
    absent: &[(&str, &[u8])],
) -> Result<PathBuf> {
    if installed.is_empty() || absent.is_empty() {
        return Err(Error::Corrupt("expected two nonempty packages".into()));
    }
    let mut present = b"BERG\x25\0\0\0".to_vec();
    let mut missing = present.clone();
    let mut trie = b"_\0\0\0\0".to_vec();
    tree(installed, &mut trie, &mut present, 0)?;
    let right = length(trie.len())?;
    trie[1..5].copy_from_slice(&right.to_le_bytes());
    tree(absent, &mut trie, &mut missing, 1)?;
    trie.push(0);
    let mut toc = wrap(&trie, length(present.len())?, &[])?;
    toc[20..24].copy_from_slice(&2u32.to_le_bytes());
    // The size column comes first, followed by two unused columns.
    toc.splice(header::START + 4..header::START + 4, [0; 60]);
    toc[header::START + 4..header::START + 8]
        .copy_from_slice(&length(missing.len())?.to_le_bytes());
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("sdf-A-0000.sdfdata"), present)?;
    let target = dir.join("sdf.sdftoc");
    std::fs::write(&target, toc)?;
    Ok(target)
}

/// One file with a verbatim first chunk, followed by a marked two-page
/// chunk. Only its last page is compressed. No protected data is needed.
pub fn write_marked_fixture(dir: &Path) -> Result<PathBuf> {
    marked(dir, None, None)
}

/// One synthetic `sample/a.bin`: X, 64 KiB of zeroes, 64 KiB of A.
/// The TOC may be plaintext. Using separate test inputs for the TOC and
/// page lets callers exercise one failure at a time.
pub fn write_v37_fixture(
    dir: &Path,
    toc_parameters: Option<&V37Parameters>,
    page_parameters: &V37Parameters,
) -> Result<PathBuf> {
    marked(dir, toc_parameters, Some(page_parameters))
}

fn marked(
    dir: &Path,
    toc_parameters: Option<&V37Parameters>,
    page_parameters: Option<&V37Parameters>,
) -> Result<PathBuf> {
    let mut package = b"BERG\x25\0\0\0X".to_vec();
    package.extend_from_slice(&[0; 65536]);
    let mut page = [0; 6];
    if let Some(parameters) = page_parameters {
        page = [0x8c, 0x0a, 0x07, 0xff, 0xff, b'A'];
        parameters.transform(&mut page);
    }
    package.extend_from_slice(&page);
    let mut trie = b"\x0csample/a.binC\0\0\0\0".to_vec();
    trie.extend_from_slice(&[0x40, 1, 0, 0, 0, 0, 0, 0]);
    trie.extend_from_slice(&[0x66, 0, 0, 2, 6, 0, 1, 9, 0, 0, 0, 0, 6, 0, 0, 0, 0, 0]);
    trie.push(0);
    let mut toc = wrap(&trie, length(package.len())?, &[])?;
    if let Some(parameters) = toc_parameters {
        let end = toc.len() - header::END;
        parameters.transform(&mut toc[header::START + 60..end]);
    }
    std::fs::create_dir_all(dir)?;
    let destination = dir.join("sdf.sdftoc");
    std::fs::write(dir.join("sdf-A-0000.sdfdata"), package)?;
    std::fs::write(&destination, toc)?;
    Ok(destination)
}

/// A detached split whose left child begins with "set/". Generated names
/// provide enough independent leaves to exercise real recovery budgets.
/// A path containing MASKING can refer to the omitted dictionary.
pub fn write_recovered_fixture(dir: &Path, files: &[(&str, &[u8])]) -> Result<PathBuf> {
    write_recovered_fixture_with_dictionary(dir, files, b"MASKING")
}

/// Choose the omitted symbols to exercise specific gap locations in tests.
pub fn write_recovered_fixture_with_dictionary(
    dir: &Path,
    files: &[(&str, &[u8])],
    history: &[u8],
) -> Result<PathBuf> {
    use flate2::{Compress, FlushCompress, Status};
    use sha2::{Digest, Sha256};
    let filler: Vec<_> = (0_u32..3000)
        .map(|n| format!("zz/{n:04x}-{:x}.bin", Sha256::digest(n.to_le_bytes())))
        .collect();
    let (right_name, filler) = filler.split_last().expect("nonempty filler");
    let mut rows = files.to_vec();
    rows.extend(filler.iter().map(|s| (s.as_str(), b"x".as_slice())));
    rows.sort_unstable_by_key(|(p, _)| *p);
    let mut package = b"BERG\x25\0\0\0".to_vec();
    // Branch pointers still count the omitted bytes.
    let mut raw = history.to_vec();
    // The first recovered node must prove its own boundary. Keep the
    // shared segment inside its left child and an independent "zz/" leaf
    // at the absolute right offset.
    let split = raw.len();
    raw.extend_from_slice(b"z\0\0\0\0\x04set/");
    tree(&rows, &mut raw, &mut package, 0)?;
    let right = length(raw.len())?;
    raw[split + 1..split + 5].copy_from_slice(&right.to_le_bytes());
    tree(&[(right_name.as_str(), b"x")], &mut raw, &mut package, 0)?;
    raw.push(0);
    let mut stream = Compress::new(Compression::default(), false);
    stream
        .set_dictionary(history)
        .map_err(std::io::Error::other)?;
    let mut packed = vec![0; 256];
    packed.reserve(raw.len() * 2);
    let done = stream
        .compress_vec(&raw[history.len()..], &mut packed, FlushCompress::Finish)
        .map_err(std::io::Error::other)?;
    if done != Status::StreamEnd {
        return Err(Error::Corrupt("synthetic stream overrun".into()));
    }
    packed.extend_from_slice(&[0; 4]);
    let mut toc = wrap(&[], length(package.len())?, &[])?;
    toc[8..12].copy_from_slice(&length(raw.len())?.to_le_bytes());
    toc[12..16].copy_from_slice(&length(packed.len())?.to_le_bytes());
    toc.splice(header::START + 60..toc.len() - header::END, packed);
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("sdf-A-0000.sdfdata"), package)?;
    let path = dir.join("sdf.sdftoc");
    std::fs::write(&path, toc)?;
    Ok(path)
}
