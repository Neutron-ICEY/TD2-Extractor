use super::*;
use crate::{Export, ExportFormat, Filter, Page, Selection, Source, Surface, discover};
use std::io::Seek;

#[test]
fn index_preserves_independent_recovery_flags_and_character_positions() {
    let dir = tempfile::tempdir().unwrap();
    let toc = td2_archive::synthesis::write_fixture(
        &dir.path().join("game/data"),
        &[("sample.bin", b"test")],
    )
    .unwrap();
    let source = discover(&Source {
        toc: Some(toc),
        index_dir: Some(dir.path().join("index")),
        ..Source::default()
    })
    .unwrap();
    let archive = Archive::open(&source.toc).unwrap();
    let mut file = tempfile::tempfile().unwrap();
    let task = Task::default();
    let mut writer = IndexWriter {
        file: BufWriter::new(&mut file),
        hash: Sha256::new(),
        bytes: 0,
        last: None,
        counter: stats::Counter::new(&archive),
    };
    let mut scan = archive
        .scan(|mut entry| {
            entry.path_complete = false;
            entry.path = "sa?ple.bin".into();
            entry.path_gaps = vec![2];
            entry.path_inferred = vec![0, 5];
            entry.descriptor_partial = true;
            entry.descriptor_inferred = true;
            writer.visit(entry, &task).unwrap();
            true
        })
        .unwrap();
    scan.complete = false;
    scan.recovered = true;
    scan.partial_descriptors = 1;
    scan.inferred_descriptors = 1;
    let id = writer.last.unwrap();
    let stats = writer.counter.finish(archive.summary().clone(), scan);
    let file = writer.file.into_inner().unwrap();
    file.rewind().unwrap();
    let mut data = Vec::new();
    file.read_to_end(&mut data).unwrap();
    let catalog = Catalog {
        source,
        archive,
        rows: vec![Row { id, start: 0 }],
        data,
        stats,
    };
    let filter = Filter {
        path_has_gaps: Some(true),
        path_has_inference: Some(true),
        descriptor_partial: Some(true),
        descriptor_inferred: Some(true),
        ..Filter::default()
    };
    let selected = catalog.search(&filter, Page::default(), &task).unwrap();
    assert_eq!(selected.total, 1);
    let hit = &selected.items[0];
    assert!(hit.descriptor_partial && hit.descriptor_inferred);
    assert_eq!(hit.path_gaps, [2]);
    assert_eq!(hit.path_inferred, [0, 5]);
    assert!(!hit.path_complete);
    assert_eq!(hit.extension, "bin");
    let ext_filter = Filter {
        extensions: vec!["bin".into()],
        path_has_gaps: Some(true),
        ..Filter::default()
    };
    assert_eq!(
        catalog
            .filtered_stats(&ext_filter, &task)
            .unwrap()
            .by_extension["bin"]
            .entries,
        1
    );
    let group = catalog.filtered_stats(&filter, &task).unwrap().total;
    assert_eq!(group.paths_with_inference, 1);
    assert_eq!(group.paths_with_gaps, 1);
    assert_eq!(group.inferred_descriptors, 1);
    assert_eq!(group.partial_descriptors, 1);
    for excluded in [
        Filter {
            descriptor_partial: Some(false),
            ..Filter::default()
        },
        Filter {
            descriptor_inferred: Some(false),
            ..Filter::default()
        },
        Filter {
            path_has_inference: Some(false),
            ..Filter::default()
        },
        Filter {
            extensions: vec!["txt".into()],
            ..Filter::default()
        },
    ] {
        assert_eq!(
            catalog
                .search(&excluded, Page::default(), &task)
                .unwrap()
                .total,
            0
        );
    }
    assert!(catalog.lookup(&hit.path, &task).is_err());
    let report = catalog
        .extract(
            &Export {
                selection: Selection::Targets(vec![hit.id.clone()]),
                format: ExportFormat::Raw,
                surface: Surface::default(),
                out: dir.path().join("out"),
            },
            &task,
        )
        .unwrap();
    let saved = &report.items[0];
    assert_eq!(saved.descriptor_partial, Some(true));
    assert_eq!(saved.descriptor_inferred, Some(true));
    assert_eq!(saved.path_inferred, [0, 5]);
    assert_eq!(saved.path_gaps, [2]);
    let path = saved.output.as_ref().unwrap();
    assert_eq!(path.file_stem().unwrap().to_str().unwrap(), hit.id);
    assert_eq!(std::fs::read(path).unwrap(), b"test");
}

#[test]
fn only_unambiguous_extensions_survive_gaps() {
    let cases: &[(&str, &[u16], &str)] = &[
        ("?/file.DDS", &[0], "dds"),
        (r"?\file.DDS", &[0], "dds"),
        ("?/file.a.b", &[0], "b"),
        ("f?le.mitem", &[1], "mitem"),
        ("file?.mitem", &[4], ""),
        ("?/.hidden", &[0], ""),
        ("?.hidden", &[0], ""),
        (".config.txt", &[], "txt"),
        ("a/.", &[], ""),
        ("file.", &[], ""),
        ("dir.suffix/file", &[], ""),
        ("x?/file?", &[1, 7], ""),
        ("f.mite?", &[6], ""),
        ("?.prefix/real.?", &[0, 14], ""),
        ("?/real.?x", &[0], "?x"),
        ("İ?.txt", &[1], ""),
        ("İ?b.TXT", &[1], "txt"),
    ];
    for &(path, gaps, expected) in cases {
        let key = normalize(path);
        let ext = extension(&key, extension_obscured(path, gaps));
        assert_eq!(ext, expected, "{path}");
        let item = Entry {
            locator: 0,
            path: path.to_string(),
            path_complete: false,
            path_gaps: gaps.to_vec(),
            path_inferred: Vec::new(),
            descriptor_partial: false,
            descriptor_inferred: false,
            subtree: 0,
            header_index: None,
            header_format: None,
            header_size: 0,
            chunks: vec![],
            stored_size: 0,
            decoded_size: 0,
            available: true,
        };
        assert_eq!(extension(&key, flags(&item) & EXTENSION_GAP != 0), expected);
        assert_eq!(crate::Item::from_entry(&item, false).extension, expected);
    }
}
