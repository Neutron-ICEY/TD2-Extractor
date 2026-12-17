use super::*;
use std::{cell::Cell, fs, io};

fn inputs(v: u8) -> V37Parameters {
    V37Parameters::new(&[v; 24], &[v.wrapping_add(1); 16])
}

// Only for synthetic layouts with exactly one package and no embedded headers.
fn encode_fixture(toc: &Path, p: &V37Parameters) -> Vec<u8> {
    let mut bytes = fs::read(toc).unwrap();
    let end = bytes.len() - header::END;
    p.transform(&mut bytes[header::START + 60..end]);
    fs::write(toc, &bytes).unwrap();
    bytes
}

fn single_entry(archive: &Archive) -> Entry {
    let mut rows = Vec::new();
    let scan = archive
        .scan(|e| {
            rows.push(e);
            true
        })
        .unwrap();
    assert!(scan.complete && !scan.recovered);
    assert_eq!(
        (scan.entries, scan.skipped_bytes, scan.rejected_entries),
        (1, 0, 0)
    );
    let row = rows.pop().unwrap();
    assert!(row.path_complete && row.path_gaps.is_empty());
    row
}

#[test]
fn plaintext_and_configured_toc_allow_the_same_mixed_entry() {
    let p = inputs(23);
    for encoded in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let toc = synthesis::write_v37_fixture(dir.path(), encoded.then_some(&p), &p).unwrap();
        let original = fs::read(&toc).unwrap();
        let archive = Archive::open_with_parameters(&toc, &p).unwrap();
        assert_eq!(archive.summary().encoded, encoded);
        assert!(archive.has_parameters());
        archive.verify_parameters().unwrap();
        let row = single_entry(&archive);
        assert_eq!(row.path, "sample/a.bin");
        assert!(row.unsupported());
        assert_eq!(row.unsupported_page_count(), 1);
        let mut out = Vec::new();
        assert_eq!(archive.write_to(&row, &mut out, &|| false).unwrap(), 131073);
        assert_eq!(out[0], b'X');
        assert!(out[1..65537].iter().all(|&b| b == 0));
        assert!(out[65537..].iter().all(|&b| b == b'A'));
        let related = archive.open_related(&toc).unwrap();
        assert!(related.has_parameters());
        assert_eq!(single_entry(&related).locator, row.locator);
        let plain = Archive::open(&toc).unwrap();
        assert!(!plain.has_parameters());
        plain.verify_parameters().unwrap();
        if encoded {
            assert!(matches!(
                plain.scan(|_| panic!()),
                Err(Error::UnsupportedEncoding(_))
            ));
            assert!(matches!(
                plain.open_related(&toc),
                Err(Error::UnsupportedEncoding(_))
            ));
        } else {
            assert!(!plain.open_related(&toc).unwrap().has_parameters());
            assert_eq!(single_entry(&plain).locator, row.locator);
        }
        let mut none = Vec::new();
        assert!(matches!(
            plain.write_to(&row, &mut none, &|| false),
            Err(Error::UnsupportedEncoding(_))
        ));
        assert!(none.is_empty());
        assert_eq!(fs::read(&toc).unwrap(), original);
    }
}

#[test]
fn explicit_failure_never_falls_back_to_a_readable_suffix() {
    let dir = tempfile::tempdir().unwrap();
    let toc = synthesis::write_recovered_fixture(dir.path(), &[("item", b"ok")]).unwrap();
    let original = Archive::open(&toc).unwrap().scan(|_| true).unwrap();
    assert!(original.recovered && !original.complete && original.entries > 0);
    let archive = Archive::open_with_parameters(&toc, &inputs(23)).unwrap();
    assert!(matches!(
        archive.verify_parameters(),
        Err(Error::ParameterMismatch("TOC"))
    ));
    assert!(matches!(
        archive.scan(|_| panic!()),
        Err(Error::ParameterMismatch("TOC"))
    ));
}

#[test]
fn toc_and_page_failures_are_distinct_and_redacted() {
    let dir = tempfile::tempdir().unwrap();
    let p = inputs(23);
    let wrong_key = V37Parameters::new(&[42; 24], &[24; 16]);
    let wrong_iv = V37Parameters::new(&[23; 24], &[42; 16]);
    let toc = synthesis::write_v37_fixture(dir.path(), Some(&p), &wrong_key).unwrap();
    for bad in [&wrong_key, &wrong_iv] {
        let wrong = Archive::open_with_parameters(&toc, bad).unwrap();
        assert!(matches!(
            wrong.verify_parameters(),
            Err(Error::ParameterMismatch("TOC"))
        ));
        let err = wrong.scan(|_| panic!()).unwrap_err();
        assert_eq!(format!("{err:?}"), "ParameterMismatch(\"TOC\")");
        assert_eq!(
            err.to_string(),
            "v37 parameters or TOC data failed validation"
        );
    }
    let right = Archive::open_with_parameters(&toc, &p).unwrap();
    right.verify_parameters().unwrap();
    let row = single_entry(&right);
    let mut output = Vec::new();
    let error = right.write_to(&row, &mut output, &|| false).unwrap_err();
    assert!(matches!(error, Error::ParameterMismatch("marked page")));
    // A streaming writer can already have seen the preceding verbatim data.
    assert_eq!(output.len(), 65537);
    assert_eq!(output[0], b'X');
    assert!(output[1..].iter().all(|&b| b == 0));
}

#[test]
fn checks_checksum_length_termination_and_source_identity() {
    let dir = tempfile::tempdir().unwrap();
    let p = inputs(23);
    let toc = synthesis::write_v37_fixture(dir.path(), Some(&p), &p).unwrap();
    let bytes = fs::read(&toc).unwrap();
    let archive = Archive::open_with_parameters(&toc, &p).unwrap();
    let end = bytes.len() - header::END;
    for mutation in 0..5 {
        let mut damaged = bytes.clone();
        match mutation {
            0 => damaged[end - 1] ^= 1,
            1 => damaged[8] += 1,
            2 => damaged[8] -= 1,
            3 => {
                damaged.insert(end, 0);
                damaged[12] += 1;
            }
            _ => {
                damaged.remove(end - 1);
                damaged[12] -= 1;
            }
        }
        fs::write(&toc, damaged).unwrap();
        let changed = Archive::open_with_parameters(&toc, &p).unwrap();
        assert!(matches!(
            changed.verify_parameters(),
            Err(Error::ParameterMismatch("TOC"))
        ));
        assert!(matches!(
            changed.scan(|_| panic!()),
            Err(Error::ParameterMismatch("TOC"))
        ));
    }
    let mut other = bytes;
    other[16] ^= 1;
    fs::write(&toc, other).unwrap();
    assert!(matches!(
        archive.verify_parameters(),
        Err(Error::Corrupt(_))
    ));
    assert!(matches!(archive.scan(|_| panic!()), Err(Error::Corrupt(_))));
}

#[test]
fn a_valid_envelope_does_not_make_a_bad_trie_complete() {
    let dir = tempfile::tempdir().unwrap();
    let toc = dir.path().join("sdf.sdftoc");
    let p = inputs(23);
    for raw in [b"_\x05\0\0\0\x01aA\x01bA".as_slice(), b"\x01aA\x01bA"] {
        fs::write(&toc, synthesis::wrap(raw, 8, &[]).unwrap()).unwrap();
        encode_fixture(&toc, &p);
        let a = Archive::open_with_parameters(&toc, &p).unwrap();
        a.verify_parameters().unwrap();
        assert!(matches!(a.scan(|_| true), Err(Error::Corrupt(_))));
    }
}

#[test]
fn configured_inflate_streams_across_buffers_and_obeys_cancellation() {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let p = inputs(23);
    let names: Vec<_> = (0..4500_u32)
        .map(|i| format!("f/{:x}", Sha256::digest(i.to_le_bytes())))
        .collect();
    let files: Vec<_> = names
        .iter()
        .map(|s| (s.as_str(), b"x".as_slice()))
        .collect();
    let toc = synthesis::write_fixture(dir.path(), &files).unwrap();
    let original = fs::read(&toc).unwrap();
    let encoded = encode_fixture(&toc, &p);
    let rest = header::START + 60 + 256;
    assert_eq!(encoded[rest..], original[rest..]);
    let archive = Archive::open_with_parameters(&toc, &p).unwrap();
    assert!(archive.summary().encoded && archive.summary().compressed_size > 131072);
    let calls = Cell::new(0);
    assert!(matches!(
        archive.verify_parameters_with_cancel(&|| {
            calls.set(calls.get() + 1);
            calls.get() > 4
        }),
        Err(Error::Cancelled)
    ));
    archive.verify_parameters().unwrap();
    assert!(!archive.scan(|_| false).unwrap().complete);
    let mut seen = 0;
    let scan = archive
        .scan(|e| {
            assert_eq!(e.path, names[seen]);
            assert!(e.path_complete);
            seen += 1;
            true
        })
        .unwrap();
    assert_eq!(seen, names.len());
    assert!(scan.complete && !scan.recovered);
    assert_eq!(scan.entries, seen as u64);
}

fn fill(value: u8) -> [u8; 6] {
    [0x8c, 0x0a, 0x07, 0xff, 0xff, value]
}

#[test]
fn resets_marked_pages_and_skips_raw_and_ordinary_data() {
    let dir = tempfile::tempdir().unwrap();
    let p = inputs(23);
    let mut package = b"BERG\x25\0\0\0".to_vec();
    package.extend(std::iter::repeat_n(42, 65536));
    for value in *b"AB" {
        let mut page = fill(value);
        p.transform(&mut page);
        package.extend_from_slice(&page);
    }
    package.extend_from_slice(b"end!");
    package.extend_from_slice(&fill(b'C'));
    // First chunk has a raw full page, two marked pages, a short raw tail.
    // The second is a single unmarked compressed page in the same BERG.
    let mut raw = b"\x01xC\0\0\0\0".to_vec();
    raw.extend_from_slice(&[
        0x62, 4, 0, 3, 16, 0, 1, 0, 0, 0, 0, 6, 0, 6, 0, 4, 0, 0, 0, 0, 0,
    ]);
    raw.extend_from_slice(&[0x2c, 100, 6, 24, 0, 1, 0, 0, 0, 0, 0, 0]);
    let toc = dir.path().join("sdf.sdftoc");
    fs::write(
        &toc,
        synthesis::wrap(&raw, package.len() as u32, &[]).unwrap(),
    )
    .unwrap();
    fs::write(dir.path().join("sdf-A-0000.sdfdata"), package).unwrap();
    let archive = Archive::open_with_parameters(&toc, &p).unwrap();
    let e = single_entry(&archive);
    assert_eq!(
        e.chunks[0].unsupported_page_indices().collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(e.unsupported_page_count(), 2);
    let mut out = Vec::new();
    archive.write_to(&e, &mut out, &|| false).unwrap();
    assert_eq!(out.len(), 3 * 65536 + 104);
    for (page, value) in out.as_chunks::<65536>().0.iter().zip([42, b'A', b'B']) {
        assert!(page.iter().all(|&b| b == value));
    }
    assert_eq!(&out[3 * 65536..3 * 65536 + 4], b"end!");
    assert!(out[3 * 65536 + 4..].iter().all(|&b| b == b'C'));
}

#[test]
fn marked_implicit_page_rejects_clear_damaged_or_extra_data() {
    let dir = tempfile::tempdir().unwrap();
    let p = inputs(23);
    for mutation in 0..5 {
        let mut package = b"BERG\x25\0\0\0".to_vec();
        let mut page = fill(42).to_vec();
        match mutation {
            2 => page.push(0),
            3 => {
                page.pop();
            }
            4 => {
                page = vec![0x8c, 0x86];
            }
            _ => {}
        }
        if mutation != 1 {
            p.transform(&mut page);
        }
        package.extend_from_slice(&page);
        let mut raw = b"\x01xB\0\0\0\0".to_vec();
        raw.extend_from_slice(&[0x60, 100, page.len() as u8, 0, 0, 0, 0, 0, 0]);
        let toc = dir.path().join("sdf.sdftoc");
        fs::write(
            &toc,
            synthesis::wrap(&raw, package.len() as u32, &[]).unwrap(),
        )
        .unwrap();
        fs::write(dir.path().join("sdf-A-0000.sdfdata"), package).unwrap();
        let archive = Archive::open_with_parameters(&toc, &p).unwrap();
        let row = single_entry(&archive);
        let mut out = Vec::new();
        let result = archive.write_to(&row, &mut out, &|| false);
        if mutation == 0 {
            assert_eq!(result.unwrap(), 100);
            assert_eq!(out, vec![42; 100]);
        } else {
            assert!(matches!(
                result,
                Err(Error::ParameterMismatch("marked page"))
            ));
            assert!(out.is_empty());
        }
        assert!(matches!(
            archive.write_to(&row, &mut io::sink(), &|| true),
            Err(Error::Cancelled)
        ));
    }
}
