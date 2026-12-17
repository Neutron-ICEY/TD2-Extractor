use std::fs;
use td2_archive::synthesis::write_fixture;
use td2_core::{
    Availability, Cancellation, Catalog, Error, Export, ExportFormat, Filter, Installation, Page,
    ReadFormat, Selection, Source, Surface, Task, build_index, discover,
};
use tempfile::{TempDir, tempdir};

fn source(files: &[(&str, &[u8])]) -> (TempDir, Installation) {
    let tmp = tempdir().unwrap();
    let toc = write_fixture(&tmp.path().join("game/hunter/streaming"), files).unwrap();
    let source = discover(&Source {
        toc: Some(toc),
        game_dir: None,
        index_dir: Some(tmp.path().join("cache")),
    })
    .unwrap();
    (tmp, source)
}

fn export(tmp: &TempDir) -> Export {
    Export {
        selection: Selection::All,
        out: tmp.path().join("out"),
        format: ExportFormat::Raw,
        surface: Surface::default(),
    }
}

#[test]
fn additional_category_filter_applies_before_count_and_page() {
    let (_tmp, src) = source(&[
        ("d/x.mmb", b"1"),
        ("d/x.DDS", b"2"),
        ("d/y.mmb", b"3"),
        ("other.mmb", b"4"),
    ]);
    let task = Task::default();
    build_index(&src, &task).unwrap();
    let catalog = Catalog::open(&src, &task).unwrap();
    let filter = Filter {
        prefix: Some("D/".into()),
        ..Filter::default()
    };
    let page = Page {
        offset: 1,
        limit: 1,
    };
    let first = catalog.search(&filter, page, &task).unwrap();
    assert_eq!((first.total, first.items[0].path.as_str()), (3, "d/x.DDS"));
    let matches = catalog
        .search_by(&filter, page, &task, |group, ext| {
            assert_eq!(group == "image", ext == "dds");
            ext == "mmb"
        })
        .unwrap();
    assert_eq!(
        (matches.total, matches.items[0].path.as_str()),
        (2, "d/y.mmb")
    );
}

#[test]
fn cancellation_and_invalid_input_leave_the_previous_index_intact() {
    let (_tmp, src) = source(&[("one", b"1")]);
    build_index(&src, &Task::default()).unwrap();
    let original = fs::read(&src.index_path).unwrap();
    let cancel = Cancellation::default();
    let task = Task {
        cancel: cancel.clone(),
        progress: &|p| {
            if p.stage == "verify_source" {
                cancel.cancel();
            }
        },
    };
    assert!(matches!(build_index(&src, &task), Err(Error::Cancelled)));
    assert_eq!(fs::read(&src.index_path).unwrap(), original);
    let catalog = Catalog::open(&src, &Task::default()).unwrap();
    assert!(matches!(
        catalog.search(&Filter::default(), Page::default(), &task),
        Err(Error::Cancelled)
    ));
    fs::write(&src.toc, b"bad").unwrap();
    assert!(build_index(&src, &Task::default()).is_err());
    assert_eq!(fs::read(&src.index_path).unwrap(), original);
    assert_eq!(
        fs::read_dir(src.index_path.parent().unwrap())
            .unwrap()
            .count(),
        1
    );
}

#[test]
fn cancelled_batch_preserves_only_completed_files() {
    let (tmp, src) = source(&[("one", b"1"), ("two", b"2")]);
    build_index(&src, &Task::default()).unwrap();
    let catalog = Catalog::open(&src, &Task::default()).unwrap();
    let cancel = Cancellation::default();
    let task = Task {
        cancel: cancel.clone(),
        progress: &|p| {
            if p.stage == "extract" && p.done == 1 {
                cancel.cancel();
            }
        },
    };
    let options = export(&tmp);
    let mut completed = Vec::new();
    let result = catalog.extract_with(&options, &task, |item| completed.push(item.path.clone()));
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(completed, ["one"]);
    assert_eq!(fs::read(options.out.join("one")).unwrap(), b"1");
    assert_eq!(fs::read_dir(&options.out).unwrap().count(), 1);
}

#[test]
fn duplicate_paths_need_explicit_ids_and_are_never_overwritten() {
    let (tmp, src) = source(&[("same.bin", b"first"), ("same.bin", b"other")]);
    let task = Task::default();
    build_index(&src, &task).unwrap();
    let catalog = Catalog::open(&src, &task).unwrap();
    assert!(matches!(
        catalog.lookup("SAME.BIN", &task),
        Err(Error::Ambiguous(_))
    ));
    let filter = Filter {
        availability: Some(Availability::Installed),
        ..Filter::default()
    };
    let result = catalog.search(&filter, Page::default(), &task).unwrap();
    assert_ne!(result.items[0].id, result.items[1].id);
    assert_eq!(
        catalog
            .read(&result.items[1].id, 0, None, ReadFormat::Utf8, &task)
            .unwrap()
            .data,
        "other"
    );
    let report = catalog.extract(&export(&tmp), &task).unwrap();
    assert_eq!((report.written, report.redirected), (2, 1));
    assert_eq!(
        fs::read(report.items[0].output.as_ref().unwrap()).unwrap(),
        b"first"
    );
    assert_eq!(
        fs::read(report.items[1].output.as_ref().unwrap()).unwrap(),
        b"other"
    );
}

#[test]
fn traversal_and_installation_ancestor_are_blocked() {
    let (tmp, src) = source(&[("../escape", b"x"), ("game/intruder", b"y")]);
    let task = Task::default();
    build_index(&src, &task).unwrap();
    let catalog = Catalog::open(&src, &task).unwrap();
    let mut options = export(&tmp);
    options.out = tmp.path().to_owned();
    let report = catalog.extract(&options, &task).unwrap();
    assert_eq!(report.failed, 2);
    for item in report.items {
        assert_eq!(item.error.unwrap().code, "unsafe_path");
    }
    assert!(!tmp.path().join("game/intruder").exists());
    assert!(
        catalog
            .lookup("na?e", &task)
            .unwrap_err()
            .to_string()
            .contains("@id")
    );
}

#[test]
fn archive_and_output_roots_are_relocatable() {
    let (first, original) = source(&[("dir/file", b"payload")]);
    let (second, copy) = source(&[("dir/file", b"payload")]);
    let task = Task::default();
    build_index(&original, &task).unwrap();
    fs::create_dir_all(copy.index_path.parent().unwrap()).unwrap();
    fs::copy(&original.index_path, &copy.index_path).unwrap();
    first.close().unwrap();
    let catalog = Catalog::open(&copy, &task).unwrap();
    let mut data = Vec::new();
    catalog.write_raw("DIR/file", &mut data, &task).unwrap();
    assert_eq!(data, b"payload");
    let out = export(&second);
    catalog.extract(&out, &task).unwrap();
    assert_eq!(fs::read(out.out.join("dir/file")).unwrap(), b"payload");
}

#[test]
fn failed_conversion_and_failed_writes_leave_no_partial_output() {
    let (tmp, src) = source(&[("fake.dds", b"not a texture")]);
    let task = Task::default();
    build_index(&src, &task).unwrap();
    let catalog = Catalog::open(&src, &task).unwrap();
    let mut options = export(&tmp);
    options.format = ExportFormat::Image(td2_core::OutputFormat::Png);
    let report = catalog.extract(&options, &task).unwrap();
    assert_eq!((report.written, report.failed), (0, 1));
    assert_eq!(fs::read_dir(&options.out).unwrap().count(), 0);
    let mut short = [0u8; 2];
    assert!(
        catalog
            .write_raw("fake.dds", &mut short.as_mut_slice(), &task)
            .is_err()
    );
}

#[test]
fn a_literal_question_mark_is_distinct_from_a_recovery_gap() {
    let (_tmp, src) = source(&[("literal?.txt", b"ok")]);
    let task = Task::default();
    build_index(&src, &task).unwrap();
    let catalog = Catalog::open(&src, &task).unwrap();
    let read = catalog
        .read("literal?.txt", 0, None, ReadFormat::Utf8, &task)
        .unwrap();
    assert_eq!(read.data, "ok");
    assert!(read.item.path_gaps.is_empty());
}

#[test]
fn filtered_stats_match_queries_and_keep_the_full_archive_scope() {
    let (_tmp, src) = source(&[
        ("demo/one.txt", b"123"),
        ("DEMO/two.txt", b"4567"),
        ("demo/three.bin", b"8"),
        ("elsewhere/four.txt", b"9"),
    ]);
    let task = Task::default();
    build_index(&src, &task).unwrap();
    let catalog = Catalog::open(&src, &task).unwrap();
    let filter = Filter {
        prefix: Some(r"Demo\".into()),
        extensions: vec![".TXT".into()],
        descriptor_partial: Some(false),
        descriptor_inferred: Some(false),
        ..Filter::default()
    };
    let stats = catalog.filtered_stats(&filter, &task).unwrap();
    assert!(stats.filtered);
    assert_eq!(stats.scan.entries, 4);
    assert_eq!(stats.total.entries, 2);
    assert_eq!(stats.by_extension.len(), 1);
    assert_eq!(stats.by_extension["txt"].stored_bytes, 7);
    assert_eq!(stats.by_category["text"].decoded_bytes, 7);
    assert_eq!(stats.packages[0].entries, 2);
    assert_eq!(
        catalog
            .search(&filter, Page::default(), &task)
            .unwrap()
            .total,
        2
    );
    let unfiltered = catalog.filtered_stats(&Filter::default(), &task).unwrap();
    assert!(!unfiltered.filtered);
    assert_eq!(unfiltered.total.entries, 4);
    let none = Filter {
        path_has_inference: Some(true),
        ..filter
    };
    assert_eq!(
        catalog.filtered_stats(&none, &task).unwrap().total.entries,
        0
    );
    task.cancel.cancel();
    assert!(matches!(
        catalog.filtered_stats(&none, &task),
        Err(Error::Cancelled)
    ));
    assert!(matches!(
        catalog.filtered_stats(&Filter::default(), &task),
        Err(Error::Cancelled)
    ));
}

#[test]
fn marked_pages_are_precise_and_the_entire_file_is_rejected_before_output() {
    let (tmp, src) = source(&[("old", b"old")]);
    td2_archive::synthesis::write_marked_fixture(src.toc.parent().unwrap()).unwrap();
    let task = Task::default();
    build_index(&src, &task).unwrap();
    let catalog = Catalog::open(&src, &task).unwrap();
    let group = &catalog.stats().by_extension["bin"];
    assert_eq!(group.installed_unsupported_entries, 1);
    assert_eq!(group.missing_unsupported_entries, 0);
    assert_eq!(group.unsupported_pages, 1);
    assert_eq!(group.available_entries, 0);
    let i = catalog.inspect("sample/a.bin", &task).unwrap();
    assert_eq!(i.item.unsupported_pages, 1);
    assert_eq!(i.unsupported_chunks.len(), 1);
    assert_eq!(i.unsupported_chunks[0].chunk_index, 1);
    assert_eq!(i.unsupported_chunks[0].page_indices, [1]);
    let mut out = Vec::new();
    let err = catalog.write_raw(&i.item.id, &mut out, &task).unwrap_err();
    assert_eq!(err.code(), "unsupported_encoding");
    assert!(err.to_string().contains("package 0, chunk 1, page 1"));
    assert!(out.is_empty());
    let options = export(&tmp);
    let report = catalog.extract(&options, &task).unwrap();
    assert_eq!((report.failed, report.written), (1, 0));
    assert_eq!(report.items[0].unsupported_pages, Some(1));
    assert_eq!(report.items[0].installed, Some(true));
    assert!(!options.out.join("sample/a.bin").exists());
}

#[test]
fn valid_digest_does_not_make_an_older_index_compatible() {
    use sha2::{Digest, Sha256};
    let (_tmp, src) = source(&[("demo.txt", b"demo")]);
    let task = Task::default();
    build_index(&src, &task).unwrap();
    let mut data = fs::read(&src.index_path).unwrap();
    for version in [3, 4] {
        data[7] = version;
        let body_len = data.len() - 32;
        let (body, checksum) = data.split_at_mut(body_len);
        checksum.copy_from_slice(&Sha256::digest(body));
        fs::write(&src.index_path, &data).unwrap();
        assert!(matches!(
            Catalog::open(&src, &task),
            Err(Error::CorruptIndex(_))
        ));
        assert_eq!(fs::read(&src.index_path).unwrap(), data);
    }
}

#[test]
fn cancelling_filtered_stats_never_returns_an_incomplete_group() {
    let (_tmp, src) = source(&[("archive/demo/icons/one.dds", b"x"), ("other.dds", b"y")]);
    let task = Task::default();
    build_index(&src, &task).unwrap();
    let catalog = Catalog::open(&src, &task).unwrap();
    let stop = Cancellation::default();
    let cancellable = Task {
        cancel: stop.clone(),
        progress: &|p| {
            if p.stage == "search" && p.done > 0 {
                stop.cancel();
            }
        },
    };
    let filter = Filter {
        keywords: vec!["demo/icons/".into()],
        ..Filter::default()
    };
    assert!(matches!(
        catalog.filtered_stats(&filter, &cancellable),
        Err(Error::Cancelled)
    ));
    assert_eq!(
        catalog
            .filtered_stats(&filter, &task)
            .unwrap()
            .total
            .entries,
        1
    );
    let prefix = Filter {
        prefix: Some("demo/icons/".into()),
        ..Filter::default()
    };
    assert_eq!(
        catalog
            .filtered_stats(&prefix, &task)
            .unwrap()
            .total
            .entries,
        0
    );
    assert_eq!(catalog.stats().total.entries, 2);
}
