use super::{Archive, Error, Package, Result, Summary};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

pub(super) const START: usize = 0x62;
pub(super) const END: usize = 48;
pub(super) const RECORD: usize = 152;
// WEST uses 32-bit lengths. A corrupt prefix must not request several GiB.
const MAX_TOC: u32 = 512 * 1024 * 1024;
const MAX_HEADERS: u32 = 0x40000;
const MAX_SLOTS: u32 = 26000;

fn word(src: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(src[at..at + 4].try_into().expect("fixed-size header"))
}

fn parse_locales(bytes: &[u8]) -> Result<Vec<String>> {
    bytes
        .as_chunks::<6>()
        .0
        .iter()
        .map(|row| {
            let len = row.iter().position(|&b| b == 0).unwrap_or(row.len());
            if row[..len]
                .iter()
                .any(|&b| !b.is_ascii_alphanumeric() && b != b'-')
            {
                return Err(Error::Corrupt("invalid locale tag".into()));
            }
            Ok(String::from_utf8_lossy(&row[..len]).into_owned())
        })
        .collect()
}

fn inventory(
    dir: &Path,
    locales: &[String],
    sizes: &[u8],
) -> Result<(Vec<Package>, Vec<Option<usize>>)> {
    let mut packages = Vec::new();
    let mut slots = vec![None; sizes.len() / 4];
    for (id, slot) in slots.iter_mut().enumerate() {
        let size = word(sizes, id * 4);
        if size == 0 {
            continue;
        }
        let layer = (b'A' + (id / 1000) as u8) as char;
        let plain = format!("sdf-{layer}-{id:04}.sdfdata");
        let locale = layer == 'C';
        let tag = locales
            .get((id % 1000) / 100)
            .filter(|s| locale && !s.is_empty());
        let name = match tag {
            Some(tag) if !dir.join(&plain).try_exists()? => {
                format!("sdf-{layer}-{id:04}-{tag}.sdfdata")
            }
            _ => plain,
        };
        let present = match dir.join(&name).symlink_metadata() {
            Ok(m) => m.is_file() && m.len() == u64::from(size),
            Err(err) if err.kind() == io::ErrorKind::NotFound => false,
            Err(err) => return Err(err.into()),
        };
        *slot = Some(packages.len());
        packages.push(Package {
            id: id as u16,
            name,
            present,
            locale,
            size: u64::from(size),
        });
    }
    Ok((packages, slots))
}

pub(super) fn digest(file: &mut File) -> Result<String> {
    file.rewind()?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0; 128 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub(super) fn open(toc: &Path) -> Result<Archive> {
    let toc = toc.canonicalize()?;
    let dir = toc
        .parent()
        .ok_or_else(|| Error::Corrupt("no TOC directory".into()))?;
    let mut file = File::open(&toc)?;
    let toc_size = file.metadata()?.len();
    if toc_size < (START + END) as u64 {
        return Err(Error::Corrupt("truncated WEST header".into()));
    }
    let mut head = [0; START];
    file.read_exact(&mut head)?;
    if &head[..4] != b"WEST" {
        return Err(Error::Corrupt("missing WEST signature".into()));
    }
    let version = word(&head, 4);
    if version != 37 {
        return Err(Error::UnsupportedVersion(version));
    }
    let decoded_size = word(&head, 8);
    let compressed_size = word(&head, 12);
    let package_slots = word(&head, 20);
    let header_count = word(&head, 24);
    let extra = word(&head, 28);
    if !(1..=MAX_TOC).contains(&decoded_size)
        || !(6..=MAX_TOC).contains(&compressed_size)
        || package_slots > MAX_SLOTS
        || header_count > MAX_HEADERS
    {
        return Err(Error::Corrupt("unsupported TOC dimensions".into()));
    }
    let locale_start = START as u64 + 320 * u64::from(head[96] != 0) + u64::from(extra) * 8;
    // Some signed streaming TOCs leave 60 opaque bytes in the locale slot
    // with the locale flag clear. Section lengths distinguish the two layouts.
    let fixed_size = locale_start
        + 60 * u64::from(package_slots)
        + RECORD as u64 * u64::from(header_count)
        + u64::from(compressed_size)
        + END as u64;
    let locale_space = match (head[97] != 0, toc_size.checked_sub(fixed_size)) {
        (false, Some(0)) => 0,
        (true, Some(60)) => 60,
        (false, Some(60)) if head[96] != 0 && package_slots == 1 && header_count == 0 => 60,
        _ => {
            return Err(Error::Corrupt(
                "WEST sections do not match file length".into(),
            ));
        }
    };
    let slot_start = locale_start + locale_space;
    let header_start = slot_start + 60 * u64::from(package_slots);
    let payload = header_start + RECORD as u64 * u64::from(header_count);
    file.seek(SeekFrom::End(-(END as i64)))?;
    let mut tail = [0; END];
    file.read_exact(&mut tail)?;
    if tail != head[48..96] {
        return Err(Error::Corrupt("mismatched WEST footer".into()));
    }

    file.seek(SeekFrom::Start(locale_start))?;
    let locales = if head[97] != 0 {
        let mut tags = [0; 60];
        file.read_exact(&mut tags)?;
        parse_locales(&tags)?
    } else {
        Vec::new()
    };
    // The three metadata columns are laid out consecutively. The first u32
    // column is the per-package file size; the other two are not interpreted.
    file.seek(SeekFrom::Start(slot_start))?;
    let mut sizes = vec![0; package_slots as usize * 4];
    file.read_exact(&mut sizes)?;
    let (packages, slots) = inventory(dir, &locales, &sizes)?;

    file.seek(SeekFrom::Start(header_start))?;
    let mut headers = Vec::with_capacity(header_count as usize);
    let mut record = [0; RECORD];
    for _ in 0..header_count {
        file.read_exact(&mut record)?;
        let len = word(&record, 0) as usize;
        if len > RECORD - 4 {
            return Err(Error::Corrupt("embedded header overrun".into()));
        }
        // Record padding can contain non-zero bytes.
        headers.push(record[4..4 + len].to_vec());
    }
    let mut start = [0; 2];
    file.read_exact(&mut start)?;
    let encoded = start[0] & 15 != 8 || start[0] >> 4 > 7 || u16::from_be_bytes(start) % 31 != 0;
    let installed_packages = packages.iter().filter(|p| p.present).count() as u32;
    let summary = Summary {
        version,
        toc_size,
        compressed_size,
        decoded_size,
        package_slots,
        installed_packages,
        missing_packages: packages.len() as u32 - installed_packages,
        missing_locale_packages: packages.iter().filter(|p| p.locale && !p.present).count() as u32,
        header_count,
        locales,
        encoded,
        toc_sha256: digest(&mut file)?,
    };
    let header_selector = header_count > 0 || locale_space == 60;
    Ok(Archive {
        toc,
        summary,
        packages,
        slots,
        headers,
        payload,
        header_selector,
        parameters: None,
    })
}
