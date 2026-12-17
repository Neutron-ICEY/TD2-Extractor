//! Generated inputs only. No live installation, local configuration or process
//! environment is needed.
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
use td2_archive::{
    V37Parameters,
    synthesis::{write_fixture, write_v37_fixture},
};
use td2_core::{
    Availability, Cancellation, Catalog, CatalogCoverage, Error, Export, ExportFormat, Filter,
    IndexAction, Page, ReadFormat, Selection, Session, Source, Surface, Task, build_index,
    diagnose, discover, read_manifest, setup,
};
use tempfile::{TempDir, tempdir};

const FIRST: u8 = 0xab;
const SECOND: u8 = 0xcd;
const TARGET: &str = "sample/a.bin";

fn fields(a: u8, b: u8) -> String {
    format!(
        r#"{{"key":"{}","iv":"{}"}}"#,
        format!("{a:02X}").repeat(24),
        format!("{b:02x}").repeat(16)
    )
}

fn document(a: u8, b: u8) -> String {
    format!(r#"{{"aes_ofb_v37":{}}}"#, fields(a, b))
}

fn session(seed: u8) -> Session {
    Session::from_json(document(seed, seed.wrapping_add(1)).as_bytes()).unwrap()
}

fn synthetic(seed: u8) -> V37Parameters {
    V37Parameters::new(&[seed; 24], &[seed.wrapping_add(1); 16])
}

fn fixture(encrypted: bool, page_seed: u8) -> (TempDir, Source) {
    let dir = tempdir().unwrap();
    let parameters = synthetic(FIRST);
    let toc = write_v37_fixture(
        &dir.path().join("game"),
        encrypted.then_some(&parameters),
        &synthetic(page_seed),
    )
    .unwrap();
    let source = Source {
        toc: Some(toc),
        index_dir: Some(dir.path().join("index")),
        ..Source::default()
    };
    (dir, source)
}

fn export(dir: &Path) -> Export {
    Export {
        selection: Selection::All,
        out: dir.join("out"),
        format: ExportFormat::Raw,
        surface: Surface::default(),
    }
}

fn count(catalog: &Catalog, availability: Availability) -> usize {
    let task = Task::default();
    let filter = Filter {
        availability: Some(availability),
        ..Filter::default()
    };
    let page = catalog.search(&filter, Page::default(), &task).unwrap();
    let stats = catalog.filtered_stats(&filter, &task).unwrap();
    assert_eq!(page.total as u64, stats.total.entries);
    assert_eq!(stats.keyfile_loaded, catalog.stats().keyfile_loaded);
    page.total
}

fn rejected<T>(result: td2_core::Result<T>, code: &str) -> Error {
    let error = result.err().expect("expected failure");
    assert_eq!(error.code(), code);
    error
}

#[test]
fn setup_refreshes_changed_inventory_and_same_version_directory_only() {
    let (_tmp, src) = fixture(false, FIRST);
    let task = Task::default();
    let initial = setup(&src, &task).unwrap();
    assert_eq!(initial.index_action, IndexAction::Built);
    let archive = initial.report.archive;
    let location = initial.report.source;
    let package = location.toc.with_file_name("sdf-A-0000.sdfdata");
    let data = fs::read(&package).unwrap();
    fs::write(&package, b"short").unwrap();
    let stale = diagnose(&src, &task).unwrap();
    assert_eq!(stale.index_status, "index_stale");
    assert_eq!(
        stale.capabilities.catalog_coverage,
        CatalogCoverage::Unknown
    );
    assert!(stale.capabilities.scan.is_none() && stale.capabilities.total.is_none());
    let missing = setup(&src, &task).unwrap();
    assert_eq!(missing.index_action, IndexAction::Rebuilt);
    assert_eq!(missing.previous_index_status, "index_stale");
    assert_eq!(missing.report.archive.toc_sha256, archive.toc_sha256);
    assert_eq!(missing.report.archive.missing_packages, 1);
    let counts = missing.report.capabilities.total.unwrap();
    assert_eq!(counts.missing_marked_entries, 1);
    assert_eq!(counts.installed_marked_entries, 0);

    fs::write(&package, &data).unwrap();
    assert_eq!(
        setup(&src, &task).unwrap().index_action,
        IndexAction::Rebuilt
    );
    // The inventory checks length, never file contents.
    fs::write(&package, vec![0; data.len()]).unwrap();
    assert_eq!(
        setup(&src, &task).unwrap().index_action,
        IndexAction::Reused
    );
    let dir = location.toc.parent().unwrap();
    write_fixture(dir, &[("one.bin", b"abc")]).unwrap();
    let first = setup(&src, &task).unwrap().report.archive;
    write_fixture(dir, &[("two.bin", b"abc")]).unwrap();
    let next = setup(&src, &task).unwrap();
    assert_eq!(first.version, next.report.archive.version);
    assert_ne!(first.toc_sha256, next.report.archive.toc_sha256);
    assert_eq!(next.index_action, IndexAction::Rebuilt);
    let catalog = Catalog::open(&location, &task).unwrap();
    assert!(catalog.lookup("two.bin", &task).is_ok());
    rejected(catalog.lookup("one.bin", &task), "not_found");
}

#[test]
fn setup_validates_configured_toc_but_never_claims_page_validation() {
    let (_tmp, src) = fixture(true, SECOND);
    let task = Task::default();
    let configured = session(FIRST);
    for action in [IndexAction::Built, IndexAction::Reused] {
        let result = configured.setup(&src, &task).unwrap();
        assert_eq!(result.index_action, action);
        let status = result.report;
        assert!(status.toc_parameters_verified && !status.capabilities.package_data_checked);
        assert_eq!(status.verified_marked_pages, 0);
        assert_eq!(status.capabilities.total.unwrap().available_entries, 1);
        let catalog = configured.open(&status.source, &task).unwrap();
        rejected(
            catalog.read(TARGET, 0, None, ReadFormat::Sha256, &task),
            "parameter_mismatch",
        );
        rejected(session(SECOND).setup(&src, &task), "parameter_mismatch");
        assert!(!discover(&src).unwrap().index_path.exists());
    }
}

#[test]
fn cached_encoding_hint_cannot_claim_parameter_verification() {
    let (_tmp, src) = fixture(false, FIRST);
    let task = Task::default();
    let configured = session(FIRST);
    let path = configured
        .setup(&src, &task)
        .unwrap()
        .report
        .source
        .index_path;
    let mut bytes = fs::read(&path).unwrap();
    let hint = br#""encoded":false"#;
    let pos = bytes.windows(hint.len()).position(|w| w == hint).unwrap();
    bytes[pos..pos + hint.len()].copy_from_slice(br#""encoded":true "#);
    let end = bytes.len() - 32;
    let checksum = Sha256::digest(&bytes[..end]);
    bytes[end..].copy_from_slice(&checksum);
    fs::write(&path, &bytes).unwrap();
    let reused = configured.setup(&src, &task).unwrap();
    assert_eq!(reused.index_action, IndexAction::Reused);
    assert!(!reused.report.archive.encoded && !reused.report.toc_parameters_verified);
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn setup_preserves_unknown_corrupt_or_structurally_invalid_indexes() {
    let (_tmp, src) = fixture(false, FIRST);
    let task = Task::default();
    let location = discover(&src).unwrap();
    build_index(&location, &task).unwrap();
    let original = fs::read(&location.index_path).unwrap();
    assert_eq!(
        setup(&src, &task).unwrap().index_action,
        IndexAction::Reused
    );
    write_fixture(location.toc.parent().unwrap(), &[("new", b"x")]).unwrap();
    let mut broken = original.clone();
    broken[13] ^= 1;
    let mut bounds = original.clone();
    bounds[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    let end = bounds.len() - 32;
    let checksum = Sha256::digest(&bounds[..end]);
    bounds[end..].copy_from_slice(&checksum);
    for bytes in [b"unrelated".to_vec(), broken, bounds] {
        fs::write(&location.index_path, &bytes).unwrap();
        rejected(setup(&src, &task), "index_invalid");
        let status = diagnose(&src, &task).unwrap();
        assert_eq!(status.index_status, "index_invalid");
        assert_eq!(
            status.capabilities.catalog_coverage,
            CatalogCoverage::Unknown
        );
        assert_eq!(fs::read(&location.index_path).unwrap(), bytes);
    }
}

#[test]
fn setup_cancellation_and_concurrent_target_changes_preserve_existing_files() {
    let (_tmp, src) = fixture(false, FIRST);
    let location = discover(&src).unwrap();
    let path = &location.index_path;
    let replace = Task {
        progress: &|p| {
            if p.stage == "verify_source" {
                fs::write(path, b"another writer").unwrap();
            }
        },
        ..Task::default()
    };
    rejected(setup(&src, &replace), "io");
    assert_eq!(fs::read(path).unwrap(), b"another writer");
    build_index(&location, &Task::default()).unwrap();
    let original = fs::read(path).unwrap();
    write_fixture(location.toc.parent().unwrap(), &[("changed", b"x")]).unwrap();
    for stage in ["discover", "verify_index", "index", "verify_source"] {
        let cancel = Cancellation::default();
        let task = Task {
            cancel: cancel.clone(),
            progress: &|p| {
                if p.stage == stage {
                    cancel.cancel()
                }
            },
        };
        rejected(setup(&src, &task), "cancelled");
        assert_eq!(fs::read(path).unwrap(), original);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }
    rejected(setup(&src, &replace), "index_invalid");
    assert_eq!(fs::read(path).unwrap(), b"another writer");
}

#[cfg(unix)]
#[test]
fn setup_refuses_links_at_or_above_an_existing_cache() {
    let (tmp, mut src) = fixture(false, FIRST);
    let original = setup(&src, &Task::default())
        .unwrap()
        .report
        .source
        .index_path;
    let alias = tmp.path().join("alias");
    std::os::unix::fs::symlink(tmp.path(), &alias).unwrap();
    src.index_dir = Some(alias.join("index"));
    rejected(setup(&src, &Task::default()), "unsafe_path");
    let other = tmp.path().join("other");
    fs::create_dir(&other).unwrap();
    std::os::unix::fs::symlink(original, other.join("catalog.td2idx")).unwrap();
    src.index_dir = Some(other);
    rejected(setup(&src, &Task::default()), "unsafe_path");
}

#[test]
fn strict_schema_accepts_only_the_v37_object() {
    let row = fields(FIRST, SECOND);
    for s in [
        document(FIRST, SECOND),
        document(FIRST, 0),
        document(0, SECOND),
        format!("\u{feff}{}\n", document(FIRST, SECOND)),
    ] {
        assert!(Session::from_json(s.as_bytes()).unwrap().keyfile_loaded());
    }
    assert!(!Session::default().keyfile_loaded());
    let mut limit = document(FIRST, SECOND).into_bytes();
    limit.resize(64 * 1024, b' ');
    assert!(Session::from_json(&limit).is_ok());
    limit.push(b' ');
    rejected(Session::from_json(&limit), "keyfile_invalid");
    let a = format!("{FIRST:02X}").repeat(24);
    let b = format!("{SECOND:02x}").repeat(16);
    for s in [
        "".to_owned(),
        "{}".into(),
        document(0, 0),
        format!("[{row}]"),
        format!(r#"{{"aes_ofb_v37":["{a}","{b}"]}}"#),
        format!(r#"{{"aes_ofb_v37":{row},"aes_ofb_v37":{row}}}"#),
        format!(r#"{{"aes_ofb_v37":{row},"unexpected-sensitive-name":1}}"#),
        format!(r#"{{"aes_ofb_v37":{{"key":"{a}","key":"{a}","iv":"{b}"}}}}"#),
        format!(r#"{{"aes_ofb_v37":{{"key":"{a}","iv":"{b}","iv":"{b}"}}}}"#),
        format!(r#"{{"aes_ofb_v37":{{"key":"{a}","iv":"{b}","unexpected-sensitive-name":1}}}}"#),
        format!(r#"{{"aes_ofb_v37":{{"key":"{a}","iv":"{b}0"}}}}"#),
        format!(r#"{{"aes_ofb_v37":{{"key":"{a}00","iv":"{b}"}}}}"#),
        format!(r#"{{"aes_ofb_v37":{{"key":false,"iv":"{b}"}}}}"#),
        format!(r#"{{"aes_ofb_v37":{{"iv":"{b}"}}}}"#),
        format!(
            r#"{{"aes_ofb_v37":{{"key":"{}","iv":"{b}"}}}}"#,
            "z".repeat(48)
        ),
        format!("{}{{}}", document(FIRST, SECOND)),
    ] {
        let error = rejected(Session::from_json(s.as_bytes()), "keyfile_invalid");
        let message = format!("{error:?} {error}");
        for needle in [&a[..], &b[..], "unexpected-sensitive-name"] {
            assert!(!message.contains(needle));
        }
    }
    rejected(Session::from_json(&[0xff]), "keyfile_invalid");
    let mut invalid_utf8 = document(FIRST, SECOND).into_bytes();
    let at = invalid_utf8.iter().position(|&c| c == b'A').unwrap();
    invalid_utf8[at] = 0xff;
    rejected(Session::from_json(&invalid_utf8), "keyfile_invalid");
}

#[test]
fn extra_top_level_sections_are_rejected_without_disclosing_them() {
    let row = fields(FIRST, SECOND);
    for name in [
        "xtea",
        "aes_ofb_v38",
        "des_pcbc_v38_alt",
        "des_pcbc_v41",
        "des_pcbc_v42",
    ] {
        let json = format!(r#"{{"aes_ofb_v37":{row},"{name}":"private-value"}}"#);
        let error = rejected(Session::from_json(json.as_bytes()), "keyfile_invalid");
        let message = format!("{error:?} {error}");
        assert!(!message.contains(name));
        assert!(!message.contains("private-value"));
    }
}

#[test]
fn file_failures_and_manifest_misuse_never_echo_a_path_or_json() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("sensitive-input-name.json");
    let err = rejected(Session::from_key_file(&path), "keyfile_io");
    assert!(!format!("{err:?} {err}").contains("sensitive-input-name"));
    rejected(Session::from_key_file(tmp.path()), "keyfile_io");
    fs::write(&path, vec![b' '; 65537]).unwrap();
    rejected(Session::from_key_file(&path), "keyfile_invalid");
    for name in ["catalog-v37.td2idx", "catalog.td2idx"] {
        let collision = tmp.path().join(name);
        fs::write(&collision, document(FIRST, SECOND)).unwrap();
        rejected(Session::from_key_file(&collision), "keyfile_invalid");
    }
    for contents in [
        document(FIRST, SECOND),
        format!(
            "\u{feff} \n{{\n\"aes_ofb_v37\":{}\n}}\n",
            fields(FIRST, SECOND)
        ),
        format!(" \t\u{feff}\n{}", document(FIRST, SECOND)),
        r#"{"sensitive-input-name":"value""#.to_string(),
        r#"[{"sensitive-input-name":"value"}]"#.to_string(),
    ] {
        fs::write(&path, contents).unwrap();
        let err = rejected(read_manifest(&path), "invalid_argument");
        let display = format!("{err} {err:?}");
        assert!(!display.contains("sensitive-input-name"));
        assert!(!display.contains(&format!("{FIRST:02X}").repeat(24)));
    }
    for (contents, expected) in [
        ("a\nb", vec!["a", "b"]),
        (r#"["one","two"]"#, vec!["one", "two"]),
    ] {
        fs::write(&path, contents).unwrap();
        assert_eq!(read_manifest(&path).unwrap(), expected);
    }
}

#[cfg(windows)]
#[test]
fn explicitly_nonlocal_and_device_paths_fail_before_file_io() {
    for raw in [
        r"\\invalid.example\share\file",
        r"\\?\UNC\invalid.example\share\file",
        r"\\.\pipe\unavailable",
    ] {
        rejected(Session::from_key_file(Path::new(raw)), "keyfile_invalid");
    }
}

#[test]
fn configured_catalog_distinguishes_attemptable_and_verified_pages() {
    for encoded in [false, true] {
        let (tmp, source) = fixture(encoded, FIRST);
        let input = tmp.path().join("sensitive-input-name.json");
        let json = document(FIRST, FIRST + 1);
        fs::write(&input, &json).unwrap();
        let cfg = Session::from_key_file(&input).unwrap();
        // Loading is explicit and the session outlives its original input.
        fs::write(&input, "{}").unwrap();
        let task = Task::default();
        let install = cfg.discover(&source).unwrap();
        assert_eq!(
            install.index_path.file_name().unwrap(),
            "catalog-v37.td2idx"
        );
        let doctor = cfg.diagnose(&source, &task).unwrap();
        assert_eq!(doctor.index_status, "index_missing");
        assert!(doctor.keyfile_loaded);
        assert_eq!(doctor.toc_parameters_verified, encoded);
        assert_eq!(doctor.verified_marked_pages, 0);
        assert!(!install.index_path.parent().unwrap().exists());
        let built = cfg.build_index(&install, &task).unwrap();
        assert!(built.keyfile_loaded);
        assert_eq!(built.toc_parameters_verified, encoded);
        assert!(built.scan.complete && !built.scan.recovered);
        assert_eq!(
            (built.total.marked_pages, built.total.available_entries),
            (1, 1)
        );
        let catalog = cfg.clone().open(&install, &task).unwrap();
        let doctor = cfg.diagnose(&source, &task).unwrap();
        assert_eq!(doctor.index_status, "ready");
        assert_eq!(doctor.verified_marked_pages, 0);
        let stats = catalog.stats();
        assert!(stats.keyfile_loaded);
        assert_eq!(stats.toc_parameters_verified, encoded);
        for group in [
            &stats.total,
            &stats.by_extension["bin"],
            &stats.by_category["other"],
        ] {
            assert_eq!(
                (group.entries, group.marked_entries, group.marked_pages),
                (1, 1, 1)
            );
            assert_eq!(
                (group.installed_marked_entries, group.missing_marked_entries),
                (1, 0)
            );
            assert_eq!((group.unsupported_entries, group.unsupported_pages), (0, 0));
            assert_eq!((group.available_entries, group.installed_entries), (1, 1));
        }
        for status in [
            Availability::Available,
            Availability::Installed,
            Availability::Marked,
            Availability::InstalledMarked,
        ] {
            assert_eq!(count(&catalog, status), 1);
        }
        for status in [
            Availability::Missing,
            Availability::MissingMarked,
            Availability::Unsupported,
            Availability::InstalledUnsupported,
            Availability::MissingUnsupported,
        ] {
            assert_eq!(count(&catalog, status), 0);
        }
        let inspection = catalog.inspect(TARGET, &task).unwrap();
        assert!(inspection.item.available && !inspection.item.unsupported);
        assert_eq!(inspection.item.marked_pages, 1);
        assert_eq!(inspection.item.unsupported_pages, 0);
        assert_eq!(inspection.marked_chunks.len(), 1);
        assert_eq!(inspection.marked_chunks[0].page_indices, [1]);
        assert!(inspection.unsupported_chunks.is_empty());
        let read = catalog
            .read(&inspection.item.id, 0, Some(1), ReadFormat::Utf8, &task)
            .unwrap();
        assert_eq!((&*read.data, read.verified_marked_pages), ("X", 1));
        let mut expected = vec![b'X'];
        expected.extend_from_slice(&[0; 65536]);
        expected.extend_from_slice(&[b'A'; 65536]);
        let raw = catalog
            .read(TARGET, 0, None, ReadFormat::Sha256, &task)
            .unwrap();
        assert_eq!(raw.data, format!("{:x}", Sha256::digest(&expected)));
        let exported = catalog.extract(&export(tmp.path()), &task).unwrap();
        assert_eq!((exported.failed, exported.written), (0, 1));
        assert_eq!(exported.items[0].verified_marked_pages, 1);
        assert_eq!(exported.items[0].marked_pages, Some(1));
        assert_eq!(
            fs::read(tmp.path().join("out").join(TARGET)).unwrap(),
            expected
        );
        let reports =
            serde_json::to_vec(&(&doctor, &built, stats, &inspection, &read, &exported)).unwrap();
        let debug = format!("{doctor:?} {built:?} {stats:?} {inspection:?} {read:?} {exported:?}");
        let cache = fs::read(&install.index_path).unwrap();
        let raw_key = vec![FIRST; 24];
        let raw_iv = vec![FIRST + 1; 16];
        let digest = format!("{:x}", Sha256::digest(&raw_key));
        for haystack in [&reports[..], &cache[..], debug.as_bytes()] {
            for needle in [
                b"sensitive-input-name".as_slice(),
                b"aes_ofb_v37",
                &raw_key,
                &raw_iv,
                format!("{FIRST:02X}").repeat(24).as_bytes(),
                format!("{:02x}", FIRST + 1).repeat(16).as_bytes(),
                digest.as_bytes(),
            ] {
                assert!(!haystack.windows(needle.len()).any(|w| w == needle));
            }
        }
    }
}

#[test]
fn cache_modes_cannot_be_interchanged_even_for_an_identical_plaintext_toc() {
    let (_tmp, source) = fixture(false, FIRST);
    let cfg = session(FIRST);
    let task = Task::default();
    let plain = discover(&source).unwrap();
    let configured = cfg.discover(&source).unwrap();
    assert_eq!(configured.index_path.parent(), plain.index_path.parent());
    assert_ne!(configured.index_path, plain.index_path);
    build_index(&plain, &task).unwrap();
    let old = fs::read(&plain.index_path).unwrap();
    assert!(old.starts_with(b"TD2IDX\0\x05"));
    assert!(!old.windows(12).any(|w| w == b"marked_pages"));
    let base = Catalog::open(&plain, &task).unwrap();
    assert_eq!(count(&base, Availability::InstalledUnsupported), 1);
    assert_eq!(count(&base, Availability::InstalledMarked), 1);
    assert_eq!(count(&base, Availability::Available), 0);
    assert_eq!(base.stats().total.unsupported_pages, 1);
    assert_eq!(base.stats().total.marked_pages, 1);
    assert!(!base.stats().keyfile_loaded);
    assert!(!base.stats().toc_parameters_verified);
    assert_eq!(
        cfg.diagnose(&source, &task).unwrap().index_status,
        "index_missing"
    );
    let report = cfg.build_index(&plain, &task).unwrap();
    assert_eq!(report.path, configured.index_path);
    assert_eq!(fs::read(&plain.index_path).unwrap(), old);
    let current = fs::read(&configured.index_path).unwrap();
    assert_ne!(&current[..8], &old[..8]);
    let other = session(SECOND);
    other.build_index(&configured, &task).unwrap();
    assert_eq!(fs::read(&configured.index_path).unwrap(), current);
    fs::write(&configured.index_path, &old).unwrap();
    rejected(cfg.open(&configured, &task), "index_invalid");
    assert_eq!(
        cfg.diagnose(&source, &task).unwrap().index_status,
        "index_invalid"
    );
    fs::write(&plain.index_path, &current).unwrap();
    rejected(Catalog::open(&plain, &task), "index_invalid");
    assert_eq!(
        td2_core::diagnose(&source, &task).unwrap().index_status,
        "index_invalid"
    );
    build_index(&plain, &task).unwrap();
    assert_eq!(fs::read(&plain.index_path).unwrap(), old);
}

#[test]
fn wrong_inputs_corruption_and_cancellation_do_not_replace_a_verified_index() {
    let (_tmp, source) = fixture(true, FIRST);
    let task = Task::default();
    let cfg = session(FIRST);
    let wrong = session(SECOND);
    let install = cfg.discover(&source).unwrap();
    cfg.build_index(&install, &task).unwrap();
    let bytes = fs::read(&install.index_path).unwrap();
    rejected(wrong.open(&install, &task), "parameter_mismatch");
    rejected(wrong.diagnose(&source, &task), "parameter_mismatch");
    rejected(wrong.build_index(&install, &task), "parameter_mismatch");
    assert_eq!(fs::read(&install.index_path).unwrap(), bytes);
    for stage in ["verify_source", "verify_toc", "verify_index"] {
        let stop = Cancellation::default();
        let cancellable = Task {
            cancel: stop.clone(),
            progress: &|p| {
                if p.stage == stage {
                    stop.cancel()
                }
            },
        };
        if stage == "verify_source" {
            rejected(cfg.build_index(&install, &cancellable), "cancelled");
        } else {
            rejected(cfg.open(&install, &cancellable), "cancelled");
        }
        assert_eq!(fs::read(&install.index_path).unwrap(), bytes);
    }
    let mut corrupt = fs::read(&install.toc).unwrap();
    let last = corrupt.len() - 49;
    corrupt[last] ^= 1;
    fs::write(&install.toc, corrupt).unwrap();
    rejected(cfg.open(&install, &task), "parameter_mismatch");
    rejected(cfg.build_index(&install, &task), "parameter_mismatch");
    assert_eq!(fs::read(&install.index_path).unwrap(), bytes);
    assert_eq!(
        fs::read_dir(install.index_path.parent().unwrap())
            .unwrap()
            .count(),
        1
    );
}

#[test]
fn page_mismatch_is_not_a_toc_error_and_cannot_publish_a_partial_file() {
    for encrypted in [true, false] {
        let (tmp, source) = fixture(encrypted, SECOND);
        let cfg = session(FIRST);
        let task = Task::default();
        let install = cfg.discover(&source).unwrap();
        cfg.build_index(&install, &task).unwrap();
        let catalog = cfg.open(&install, &task).unwrap();
        let doctor = cfg.diagnose(&source, &task).unwrap();
        assert_eq!(doctor.index_status, "ready");
        assert_eq!(doctor.toc_parameters_verified, encrypted);
        assert_eq!(doctor.verified_marked_pages, 0);
        rejected(
            catalog.read(TARGET, 0, Some(1), ReadFormat::Hex, &task),
            "parameter_mismatch",
        );
        rejected(catalog.texture_info(TARGET, &task), "parameter_mismatch");
        let options = export(tmp.path());
        let result = catalog.extract(&options, &task).unwrap();
        assert_eq!((result.written, result.failed, result.bytes), (0, 1, 0));
        assert_eq!(result.items[0].verified_marked_pages, 0);
        assert_eq!(
            result.items[0].error.as_ref().unwrap().code,
            "parameter_mismatch"
        );
        assert!(!options.out.join(TARGET).exists());
        assert_eq!(fs::read_dir(options.out.join("sample")).unwrap().count(), 0);
        if !encrypted {
            let alternate = session(SECOND).open(&install, &task).unwrap();
            let data = alternate
                .read(TARGET, 0, Some(1), ReadFormat::Hex, &task)
                .unwrap();
            assert_eq!(data.verified_marked_pages, 1);
        }
    }
}

#[test]
fn missing_packages_stay_missing_with_or_without_configuration() {
    let (_tmp, source) = fixture(false, FIRST);
    let dir = source.toc.as_ref().unwrap().parent().unwrap();
    fs::rename(dir.join("sdf-A-0000.sdfdata"), dir.join("absent")).unwrap();
    let task = Task::default();
    for cfg in [Session::default(), session(FIRST)] {
        let install = cfg.discover(&source).unwrap();
        cfg.build_index(&install, &task).unwrap();
        let catalog = cfg.open(&install, &task).unwrap();
        assert_eq!(count(&catalog, Availability::MissingMarked), 1);
        assert_eq!(
            count(&catalog, Availability::MissingUnsupported),
            usize::from(!cfg.keyfile_loaded())
        );
        assert_eq!(count(&catalog, Availability::Available), 0);
        assert_eq!(catalog.stats().total.missing_marked_entries, 1);
        assert_eq!(catalog.stats().total.installed_marked_entries, 0);
        assert_eq!(catalog.stats().referenced_missing_packages, 1);
    }
}

#[test]
fn reference_tocs_use_the_active_configuration_and_still_require_a_complete_tree() {
    let (tmp, reference) = fixture(true, FIRST);
    let refs = [reference.toc.unwrap()];
    let main = Source {
        toc: Some(
            write_fixture(&tmp.path().join("other"), &[("ordinary/text", b"value")]).unwrap(),
        ),
        index_dir: Some(tmp.path().join("other-index")),
        ..Source::default()
    };
    let task = Task::default();
    for (cfg, error) in [
        (Session::default(), Some("invalid_argument")),
        (session(SECOND), Some("parameter_mismatch")),
        (session(FIRST), None),
    ] {
        let install = cfg.discover(&main).unwrap();
        cfg.build_index(&install, &task).unwrap();
        let catalog = cfg.open(&install, &task).unwrap();
        let comparison = catalog.path_evidence(&refs, &task);
        if let Some(code) = error {
            rejected(comparison, code);
        } else {
            let report = comparison
                .unwrap()
                .search(&Default::default(), &task)
                .unwrap();
            assert_eq!(report.references.len(), 1);
            assert_eq!(report.references[0].entries, 1);
            assert_eq!(report.total, 0);
        }
    }
}

#[test]
fn cross_mode_installations_follow_the_calling_session() {
    let (_tmp, source) = fixture(false, FIRST);
    let task = Task::default();
    let cfg = session(FIRST);
    let plain = discover(&source).unwrap();
    let configured = cfg.discover(&source).unwrap();

    let report = build_index(&configured, &task).unwrap();
    assert_eq!(report.path, plain.index_path);
    assert!(!configured.index_path.exists());
    let base = Catalog::open(&configured, &task).unwrap();
    assert!(!base.stats().keyfile_loaded);
    assert_eq!(count(&base, Availability::InstalledUnsupported), 1);
    rejected(cfg.open(&plain, &task), "index_missing");

    let report = cfg.build_index(&plain, &task).unwrap();
    assert_eq!(report.path, configured.index_path);
    for installation in [&plain, &configured] {
        let base = Catalog::open(installation, &task).unwrap();
        assert!(!base.stats().keyfile_loaded);
        assert_eq!(count(&base, Availability::Available), 0);
        let current = cfg.open(installation, &task).unwrap();
        assert!(current.stats().keyfile_loaded);
        assert_eq!(count(&current, Availability::Available), 1);
    }
}

#[test]
fn failed_conversion_preserves_only_fully_decoded_marked_page_counts() {
    for page_seed in [FIRST, SECOND] {
        let (tmp, source) = fixture(true, page_seed);
        let task = Task::default();
        let cfg = session(FIRST);
        let installation = cfg.discover(&source).unwrap();
        cfg.build_index(&installation, &task).unwrap();
        let catalog = cfg.open(&installation, &task).unwrap();
        for format in [
            ExportFormat::Image(td2_core::OutputFormat::Png),
            ExportFormat::Stack(td2_core::OutputFormat::Png),
            ExportFormat::Decompile,
            ExportFormat::Bv2Json,
            ExportFormat::Material(td2_core::OutputFormat::Png),
            ExportFormat::Sound(td2_core::SoundFormat::Wav),
            ExportFormat::Sound(td2_core::SoundFormat::Flac),
        ] {
            let mut options = export(tmp.path());
            options.format = format;
            let mut observed = Vec::new();
            let report = catalog
                .extract_with(&options, &task, |item| {
                    observed.push(item.verified_marked_pages)
                })
                .unwrap();
            assert_eq!((report.failed, report.written, report.bytes), (1, 0, 0));
            let item = &report.items[0];
            assert_eq!(item.marked_pages, Some(1));
            let expected = u64::from(page_seed == FIRST);
            assert_eq!(item.verified_marked_pages, expected);
            assert_eq!(observed, [expected]);
            let error = item.error.as_ref().unwrap();
            assert_eq!(error.code == "parameter_mismatch", page_seed != FIRST);
            assert!(item.output.is_none());
            assert_eq!(fs::read_dir(options.out.join("sample")).unwrap().count(), 0);
        }
    }
}
