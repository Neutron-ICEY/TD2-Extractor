use super::*;

#[test]
fn nested_entries_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = [
        ("nested/path/one.txt", b"aaa".as_slice()),
        ("two.json", b"{}"),
    ];
    let toc = synthesis::write_fixture(dir.path(), &fixture).unwrap();
    let archive = Archive::open(&toc).unwrap();
    let mut cursor = 0;
    let report = archive
        .scan(|entry| {
            let (name, wanted) = fixture[cursor];
            cursor += 1;
            let mut decoded = Vec::new();
            assert_eq!(entry.path, name);
            assert!(entry.path_complete && !entry.unsupported() && entry.available);
            assert_eq!(
                archive.write_to(&entry, &mut decoded, &|| false).unwrap(),
                wanted.len() as u64
            );
            assert_eq!(decoded, wanted);
            true
        })
        .unwrap();
    assert!(report.complete && !report.recovered);
    assert_eq!(report.entries, fixture.len() as u64);
}
fn single(dir: &Path, raw: &[u8], body: &[u8], headers: &[&[u8]]) -> PathBuf {
    let toc = dir.join("sdf.sdftoc");
    let mut package = b"BERG\x25\0\0\0".to_vec();
    package.extend_from_slice(body);
    std::fs::write(dir.join("sdf-A-0000.sdfdata"), &package).unwrap();
    std::fs::write(
        &toc,
        synthesis::wrap(raw, package.len() as u32, headers).unwrap(),
    )
    .unwrap();
    toc
}

fn read_one(archive: &Archive) -> Entry {
    let mut entries = Vec::new();
    let report = archive
        .scan(|e| {
            entries.push(e);
            true
        })
        .unwrap();
    assert_eq!(report.entries, 1);
    entries.pop().unwrap()
}

#[test]
fn rejects_bad_magic_version_footer_and_limits() {
    let dir = tempfile::tempdir().unwrap();
    let toc = synthesis::write_fixture(dir.path(), &[("abc", b"def")]).unwrap();
    let file = std::fs::read(&toc).unwrap();
    for (pos, b) in [
        (0, 0),
        (4, 0),
        (11, 255),
        (15, 255),
        (23, 255),
        (27, 255),
        (31, 255),
        (file.len() - 1, 255),
    ] {
        let mut bytes = file.clone();
        bytes[pos] = b;
        std::fs::write(&toc, bytes).unwrap();
        assert!(Archive::open(&toc).is_err());
    }
    std::fs::write(&toc, &file[..68]).unwrap();
    assert!(Archive::open(&toc).is_err());
}

#[test]
fn changed_toc_is_rejected_before_scan() {
    let dir = tempfile::tempdir().unwrap();
    let path = synthesis::write_fixture(dir.path(), &[("a", b"a")]).unwrap();
    let archive = Archive::open(&path).unwrap();
    synthesis::write_fixture(dir.path(), &[("a", b"ab")]).unwrap();
    assert!(matches!(archive.scan(|_| panic!()), Err(Error::Corrupt(_))));
}

#[test]
fn checks_zlib_integrity_and_declared_size() {
    let dir = tempfile::tempdir().unwrap();
    let path = synthesis::write_fixture(dir.path(), &[("abc", b"def")]).unwrap();
    let file = std::fs::read(&path).unwrap();
    for pos in [file.len() - 49, 8] {
        let mut damaged = file.clone();
        damaged[pos] ^= 1;
        std::fs::write(&path, damaged).unwrap();
        let a = Archive::open(&path).unwrap();
        assert!(matches!(a.scan(|_| panic!()), Err(Error::Corrupt(_))));
    }
}

#[test]
fn truncated_or_cyclic_branches_never_emit_files() {
    let dir = tempfile::tempdir().unwrap();
    for bad in [
        b"\x02x".as_slice(),
        b"_\0\0\0\0",
        b"_\x05\0\0\0\x01aA\x01bA",
        b"\x01xB\0",
    ] {
        let toc = single(dir.path(), bad, b"", &[]);
        assert!(matches!(
            Archive::open(&toc).unwrap().scan(|_| panic!()),
            Err(Error::Corrupt(_))
        ));
    }
}

#[test]
fn accepts_zero_chunk_and_empty_payload() {
    let dir = tempfile::tempdir().unwrap();
    for raw in [
        b"\x01xA\0".as_slice(),
        b"\x01xB\0\0\0\0\x04\0\0\0\0\0\0\0\0\0",
    ] {
        let a = Archive::open(&single(dir.path(), raw, b"", &[])).unwrap();
        let e = read_one(&a);
        assert_eq!(a.write_to(&e, &mut Vec::new(), &|| false).unwrap(), 0);
    }
}

#[test]
fn cancellation_and_missing_or_damaged_packages() {
    let dir = tempfile::tempdir().unwrap();
    let path = synthesis::write_fixture(dir.path(), &[("a", b"data")]).unwrap();
    let a = Archive::open(&path).unwrap();
    let report = a.scan(|_| false).unwrap();
    assert!(!report.complete);
    let e = read_one(&a);
    assert!(matches!(
        a.write_to(&e, &mut Vec::new(), &|| true),
        Err(Error::Cancelled)
    ));
    let package = dir.path().join("sdf-A-0000.sdfdata");
    std::fs::write(&package, b"BAD!\x25\0\0\0data").unwrap();
    assert!(matches!(
        a.write_to(&e, &mut Vec::new(), &|| false),
        Err(Error::Corrupt(_))
    ));
    std::fs::remove_file(package).unwrap();
    let reopened = Archive::open(&path).unwrap();
    assert_eq!(reopened.summary().missing_packages, 1);
    assert!(!read_one(&reopened).available);
    assert!(matches!(
        reopened.write_to(&e, &mut Vec::new(), &|| false),
        Err(Error::MissingPackage(0))
    ));
}

#[test]
fn unambiguous_streaming_layout_with_opaque_locale_slot() {
    let dir = tempfile::tempdir().unwrap();
    let raw = b"\x01xB\0\0\0\0\0\0\x01\0\0\0\0\0\0\0";
    let path = single(dir.path(), raw, b"a", &[]);
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[96] = 1;
    bytes.splice(header::START..header::START, [0xaa; 320 + 60]);
    std::fs::write(&path, bytes).unwrap();
    let a = Archive::open(&path).unwrap();
    assert!(a.summary().locales.is_empty());
    let e = read_one(&a);
    assert!(e.path_complete && e.path_gaps.is_empty());
    let mut output = Vec::new();
    a.write_to(&e, &mut output, &|| false).unwrap();
    assert_eq!(output, b"a");
}

fn multi_page(dir: &Path, encoded: bool) -> PathBuf {
    // Two 64 KiB pages and a three-byte tail, followed by a second raw chunk.
    // The middle page uses the Mermaid constant-fill quantum.
    let mut body = vec![0x2a; 65536];
    body.extend_from_slice(&[0x8c, 0x0a, 0x07, 0xff, 0xff, 0x7b]);
    body.extend_from_slice(b"end!");
    let mut raw = b"\x01xC\0\0\0\0\x01\x00".to_vec();
    raw.push(0xa2 | if encoded { 0x40 } else { 0 });
    raw.extend_from_slice(&[3, 0, 2, 9, 0, 1, 0, 0, 0, 0, 6, 0, 3, 0, 0, 0, 0, 0]);
    raw.extend_from_slice(&[0x0c, 1, 17, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
    single(dir, &raw, &body, &[b"DDS "])
}

#[test]
fn assembles_embedded_header_raw_pages_compressed_pages_and_multiple_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let a = Archive::open(&multi_page(dir.path(), false)).unwrap();
    let e = read_one(&a);
    assert_eq!(e.header_format.as_deref(), Some("DDS"));
    assert_eq!(e.chunks[0].pages, [0, 6, 3]);
    assert_eq!(e.chunks[0].offset, 8);
    let mut out = Vec::new();
    assert_eq!(a.write_to(&e, &mut out, &|| false).unwrap(), 131080);
    assert_eq!(&out[..4], b"DDS ");
    assert!(out[4..65540].iter().all(|&b| b == 0x2a));
    assert!(out[65540..131076].iter().all(|&b| b == 0x7b));
    assert_eq!(&out[131076..], b"end!");
}

#[test]
fn encoded_pages_are_never_read_or_passed_through() {
    let dir = tempfile::tempdir().unwrap();
    let a = Archive::open(&multi_page(dir.path(), true)).unwrap();
    let e = read_one(&a);
    assert!(e.unsupported() && e.available);
    let mut out = Vec::new();
    assert!(matches!(
        a.write_to(&e, &mut out, &|| false),
        Err(Error::UnsupportedEncoding(_))
    ));
    assert!(out.is_empty());
}

#[test]
fn validates_persisted_descriptors_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let a = Archive::open(&multi_page(dir.path(), false)).unwrap();
    let valid = read_one(&a);
    for i in 0..8 {
        let mut e = valid.clone();
        match i {
            0 => e.chunks[0].pages[1] += 1,
            1 => e.chunks[0].offset = u64::MAX,
            2 => e.chunks[0].pages.clear(),
            3 => e.chunks[1].package_id = 2,
            4 => e.header_index = Some(7),
            5 => e.decoded_size = 0,
            6 => e.chunks[0].offset = 0,
            _ => e.chunks[0].compressed = false,
        }
        let mut out = Vec::new();
        assert!(matches!(
            a.write_to(&e, &mut out, &|| false),
            Err(Error::Corrupt(_))
        ));
        assert!(out.is_empty());
    }
}

#[test]
fn unknown_prefix_without_a_verifiable_suffix_is_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let path = synthesis::write_fixture(dir.path(), &[("a", b"small")]).unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[header::START + 60] = 0;
    std::fs::write(&path, bytes).unwrap();
    let archive = Archive::open(&path).unwrap();
    assert!(archive.summary().encoded);
    assert!(matches!(
        archive.scan(|_| panic!()),
        Err(Error::UnsupportedEncoding(_))
    ));
}

#[test]
fn recovers_a_bit_shifted_independent_deflate_suffix() {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let dir = tempfile::tempdir().unwrap();
    let names: Vec<_> = (0u32..6000)
        .map(|n| format!("examples/{:x}.dat", Sha256::digest(n.to_le_bytes())))
        .collect();
    let files: Vec<_> = names
        .iter()
        .map(|s| (s.as_str(), b"hi".as_slice()))
        .collect();
    let path = synthesis::write_fixture(dir.path(), &files).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let payload = header::START + 60;
    let raw_size = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    let end = bytes.len() - header::END;
    // Offset the absolute pointers in the synthetic tree by reconstructing
    // the binary fixture with its own prefix before compressing the suffix.
    let mut body = vec![0; raw_size as usize];
    flate2::read::ZlibDecoder::new(&bytes[payload..end])
        .read_exact(&mut body)
        .unwrap();
    let omitted = 5;
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&body[omitted..]).unwrap();
    let compressed = z.finish().unwrap();
    let mut encoded = vec![0; 256 + 91 + compressed.len() + 1 + 4];
    for (i, b) in compressed.iter().copied().enumerate() {
        encoded[256 + 91 + i] |= b << 3;
        encoded[256 + 91 + i + 1] = b >> 5;
    }
    let mut changed = bytes[..payload].to_vec();
    changed[12..16].copy_from_slice(&(encoded.len() as u32).to_le_bytes());
    changed.extend_from_slice(&encoded);
    changed.extend_from_slice(&bytes[end..]);
    std::fs::write(&path, &changed).unwrap();
    let archive = Archive::open(&path).unwrap();
    let mut idx = 0;
    let report = archive
        .scan(|e| {
            assert_eq!(e.path, names[idx]);
            assert!(!e.path_complete);
            idx += 1;
            true
        })
        .unwrap();
    assert_eq!(idx, names.len());
    assert!(report.recovered && !report.complete);
    assert!(report.skipped_bytes >= omitted as u32);
    assert_eq!(report.rejected_entries, 0);
}

#[test]
fn marks_erased_path_symbols_and_drops_tainted_descriptors_only() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![("row", b"abc".as_slice()); 2048];
    let path = synthesis::write_fixture(dir.path(), &files).unwrap();
    let archive = Archive::open(&path).unwrap();
    let mut data = inflate::read(&archive).unwrap();
    let mut locs = Vec::new();
    let baseline = tree::scan(&archive, &data, |e| {
        locs.push(e.locator as usize);
        true
    })
    .unwrap();
    assert!(baseline.complete);
    data.start = 5;
    data.erased = vec![0; data.bytes.len()];
    let penultimate = locs[locs.len() - 2];
    let last = locs[locs.len() - 1];
    let split = penultimate - 4 - 5;
    assert_eq!(data.bytes[split], b'_');
    for (n, at) in [split + 1, penultimate - 2, last + 10]
        .into_iter()
        .enumerate()
    {
        data.erased[at] = n as u16 + 1;
        data.bytes[at] = 0;
    }
    let mut tail = None;
    let report = tree::scan(&archive, &data, |e| {
        tail = Some(e);
        true
    })
    .unwrap();
    assert_eq!(report.entries, 2047);
    assert_eq!(report.rejected_entries, 1);
    let tail = tail.unwrap();
    assert_eq!(tail.path, "r?w");
    assert_eq!(tail.path_gaps, [1]);
    assert!(!tail.path_complete);
    // The pointer's other three bytes still constrain the boundary.
    data.bytes[split + 2] ^= 0x10;
    assert!(tree::scan(&archive, &data, |_| panic!("invalid candidate emitted")).is_err());
    data.bytes[split + 2] ^= 0x10;
    data.erased[last + 5] = 4;
    assert!(tree::scan(&archive, &data, |_| panic!("unknown size flags emitted")).is_err());
}

#[test]
fn distinguishes_literal_question_mark_from_missing_symbol() {
    let dir = tempfile::tempdir().unwrap();
    let path = synthesis::write_fixture(dir.path(), &[("file?.txt", b"abc")]).unwrap();
    let entry = read_one(&Archive::open(&path).unwrap());
    assert!(entry.path_complete && entry.path_gaps.is_empty());
    assert_eq!(entry.path, "file?.txt");
}

#[test]
fn page_cancellation_stops_before_the_next_page() {
    use std::cell::Cell;
    let dir = tempfile::tempdir().unwrap();
    let archive = Archive::open(&multi_page(dir.path(), false)).unwrap();
    let entry = read_one(&archive);
    let checks = Cell::new(0);
    let mut output = Vec::new();
    let result = archive.write_to(&entry, &mut output, &|| {
        checks.set(checks.get() + 1);
        checks.get() == 3
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(output.len(), 4 + 65536);
}

#[test]
fn depth_and_path_limits_prevent_unbounded_recursion() {
    let dir = tempfile::tempdir().unwrap();
    let mut chain = [b"\x1f0123456789012345678901234567890".as_slice()]
        .repeat(133)
        .concat();
    chain.push(b'A');
    let archive = Archive::open(&single(dir.path(), &chain, b"", &[])).unwrap();
    assert!(matches!(archive.scan(|_| panic!()), Err(Error::Corrupt(_))));
    let mut graph = Vec::new();
    for n in (0u32..1030).rev() {
        graph.push(b'_');
        graph.extend_from_slice(&(5200 + n).to_le_bytes());
    }
    graph.resize(6400, 0);
    let archive = Archive::open(&single(dir.path(), &graph, b"", &[])).unwrap();
    assert!(matches!(archive.scan(|_| panic!()), Err(Error::Corrupt(_))));
}

#[test]
fn resolves_locale_suffixes_and_excludes_unused_slots() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let mut raw = b"\x01xB\0\0\0\0\0\0\x01".to_vec();
    raw.extend_from_slice(&2000u16.to_le_bytes());
    raw.extend_from_slice(&[0; 5]);
    let mut bytes = synthesis::wrap(&raw, 9, &[]).unwrap();
    let slots = 2101;
    let mut table = vec![0; 60 + slots * 60];
    table[..12].copy_from_slice(b"en-US\0fr-FR\0");
    for idx in [2000, 2100] {
        table[60 + idx * 4..64 + idx * 4].copy_from_slice(&9u32.to_le_bytes());
    }
    bytes[20..24].copy_from_slice(&(slots as u32).to_le_bytes());
    bytes[97] = 1;
    bytes.splice(header::START..header::START + 60, table);
    std::fs::write(data.join("sdf-C-2000-en-US.sdfdata"), b"BERG\x25\0\0\0a").unwrap();
    let path = data.join("sdf.sdftoc");
    std::fs::write(&path, &bytes).unwrap();
    let archive = Archive::open(&path).unwrap();
    assert_eq!(archive.packages().len(), 2);
    assert_eq!(archive.summary().installed_packages, 1);
    assert_eq!(archive.summary().missing_packages, 1);
    assert_eq!(archive.summary().missing_locale_packages, 1);
    let e = read_one(&archive);
    let mut output = Vec::new();
    archive.write_to(&e, &mut output, &|| false).unwrap();
    assert_eq!(output, b"a");
    bytes[header::START + 1] = b'/';
    std::fs::write(&path, bytes).unwrap();
    assert!(matches!(Archive::open(&path), Err(Error::Corrupt(_))));
}

#[test]
fn missing_package_blocks_empty_chunks_even_with_a_prior_entry() {
    let dir = tempfile::tempdir().unwrap();
    let toc = synthesis::write_fixture(dir.path(), &[("empty.bin", b"")]).unwrap();
    let before = Archive::open(&toc).unwrap();
    let installed = read_one(&before);
    assert!(installed.available && installed.chunks.len() == 1);
    assert_eq!(installed.chunks[0].decoded_size, 0);
    assert_eq!(
        before
            .write_to(&installed, &mut Vec::new(), &|| false)
            .unwrap(),
        0
    );
    std::fs::remove_file(dir.path().join("sdf-A-0000.sdfdata")).unwrap();
    let after = Archive::open(&toc).unwrap();
    let missing = read_one(&after);
    assert!(!missing.available);
    for row in [&missing, &installed] {
        let mut out = Vec::new();
        let result = after.write_to(row, &mut out, &|| false);
        assert!(
            matches!(result, Err(Error::MissingPackage(0))),
            "{result:?}"
        );
        assert!(out.is_empty());
    }
}

#[test]
fn missing_package_prevents_embedded_header_but_not_a_chunkless_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut raw = b"\x01xB\0\0\0\0\x01\x00".to_vec();
    raw.extend_from_slice(&[0x04, 0, 0, 0, 0, 0, 0, 0, 0]);
    let toc = single(dir.path(), &raw, b"", &[b"DDS "]);
    std::fs::remove_file(dir.path().join("sdf-A-0000.sdfdata")).unwrap();
    let archive = Archive::open(&toc).unwrap();
    let entry = read_one(&archive);
    assert!(!entry.available);
    assert_eq!(entry.header_size, 4);
    let mut out = Vec::new();
    let result = archive.write_to(&entry, &mut out, &|| false);
    assert!(
        matches!(result, Err(Error::MissingPackage(0))),
        "{result:?}, {out:?}"
    );
    assert!(out.is_empty());

    let toc = single(dir.path(), b"\x01xA\0", b"", &[]);
    std::fs::remove_file(dir.path().join("sdf-A-0000.sdfdata")).unwrap();
    let archive = Archive::open(&toc).unwrap();
    let entry = read_one(&archive);
    assert!(entry.available && entry.chunks.is_empty());
    assert_eq!(archive.write_to(&entry, &mut out, &|| false).unwrap(), 0);
    assert!(out.is_empty());
}

#[test]
fn missing_package_keeps_unconfigured_marker_priority() {
    let dir = tempfile::tempdir().unwrap();
    let p = V37Parameters::new(&[3; 24], &[7; 16]);
    let toc = synthesis::write_v37_fixture(dir.path(), None, &p).unwrap();
    std::fs::remove_file(dir.path().join("sdf-A-0000.sdfdata")).unwrap();
    let plain = Archive::open(&toc).unwrap();
    let entry = read_one(&plain);
    assert!(!entry.available && entry.unsupported());
    let mut out = Vec::new();
    assert!(matches!(
        plain.write_to(&entry, &mut out, &|| false),
        Err(Error::UnsupportedEncoding(_))
    ));
    let configured = Archive::open_with_parameters(&toc, &p).unwrap();
    assert!(matches!(
        configured.write_to(&entry, &mut out, &|| false),
        Err(Error::MissingPackage(0))
    ));
    assert!(out.is_empty());
}
