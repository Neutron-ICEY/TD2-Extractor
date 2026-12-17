//! Synthetic WEST/BERG files only. No installed game or external settings needed.
use super::*;
use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use td2_archive::synthesis::{write_fixture, write_mixed_fixture};
use td2_core::{
    CatalogCoverage, ExportFormat, IndexAction, OutputFormat, Selection, SoundFormat, Surface,
};
use tempfile::{TempDir, tempdir};

fn source(root: &Path, toc: PathBuf) -> Source {
    Source {
        toc: Some(toc),
        index_dir: Some(root.join("cache")),
        ..Default::default()
    }
}

fn settle(backend: &mut Backend) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while backend.job.is_some() {
        assert!(Instant::now() < deadline, "unfinished {:?}", backend.job);
        backend.poll();
        thread::sleep(Duration::from_millis(1));
    }
    assert!(!backend.cancelling);
}

fn ready(backend: &mut Backend) {
    settle(backend);
    assert_eq!(backend.error, None);
    assert!(backend.info.is_some());
}

fn fixture(files: &[(&str, &[u8])]) -> (TempDir, Backend) {
    let dir = tempdir().unwrap();
    let toc = write_fixture(&dir.path().join("game"), files).unwrap();
    let mut backend = Backend::new(source(dir.path(), toc));
    ready(&mut backend);
    (dir, backend)
}

fn choose(backend: &mut Backend, index: usize) -> Arc<Detail> {
    backend.select(backend.rows[index].id.clone());
    ready(backend);
    backend.detail.clone().unwrap()
}

fn raw(out: PathBuf) -> Export {
    Export {
        out,
        format: ExportFormat::Raw,
        surface: Surface::default(),
        selection: Selection::All,
    }
}

#[test]
fn setup_search_and_rebuild_use_current_source() {
    let dir = tempdir().unwrap();
    let game = dir.path().join("game");
    write_mixed_fixture(
        &game.join("hunter/sdf/pc/data"),
        &[
            ("icon/red.DDS", b"x"),
            ("audio/a.wem", b"x"),
            ("mesh.mmb", b"x"),
            ("walk.anim", b"x"),
            ("doc.mitem", b"x"),
            ("material.mmaterial", b"x"),
            ("meta.mp4", b"x"),
        ],
        &[("icon/blue.dds", b"x")],
    )
    .unwrap();
    let mut backend = Backend::new(Source {
        game_dir: Some(game),
        index_dir: Some(dir.path().join("cache")),
        ..Default::default()
    });
    assert_eq!(backend.job, Some(Job::Setup));
    ready(&mut backend);
    let info = backend.info.as_ref().unwrap();
    assert_eq!(info.index_action, IndexAction::Built);
    assert_eq!(
        info.report.capabilities.catalog_coverage,
        CatalogCoverage::Complete
    );
    assert_eq!(
        info.report
            .capabilities
            .total
            .as_ref()
            .unwrap()
            .available_entries,
        7
    );
    for (category, count) in [
        (Category::All, 8),
        (Category::Image, 2),
        (Category::Audio, 1),
        (Category::Model, 1),
        (Category::Animation, 1),
        (Category::Bv2, 1),
        (Category::Material, 1),
    ] {
        backend.search(
            Query {
                category,
                ..Default::default()
            },
            0,
        );
        ready(&mut backend);
        assert_eq!(backend.total, count);
        if category != Category::All {
            assert!(backend.rows.iter().all(|row| Category::of(row) == category));
        }
    }
    let query = Query {
        category: Category::Image,
        keywords: "ICON blue".into(),
        extensions: ".DDS\u{ff0c}tga".into(),
        availability: Some(Availability::Missing),
    };
    backend.search(query.clone(), 0);
    ready(&mut backend);
    assert_eq!(backend.total, 1);
    let missing = choose(&mut backend, 0);
    assert!(!missing.inspect.packages[0].present);
    assert!(matches!(&missing.preview, Preview::Unavailable(s) if s.contains("missing_package")));
    backend.search(
        Query {
            extensions: "tga".into(),
            ..query
        },
        0,
    );
    ready(&mut backend);
    assert!(backend.rows.is_empty());
    backend.retry();
    ready(&mut backend);
    assert_eq!(
        backend.info.as_ref().unwrap().index_action,
        IndexAction::Reused
    );
    backend.rebuild();
    ready(&mut backend);
    assert_eq!(
        backend.info.as_ref().unwrap().index_action,
        IndexAction::Rebuilt
    );
}

#[test]
fn latest_page_and_preview_win_and_a_new_toc_invalidates_identical_ids() {
    let names: Vec<_> = (0..PAGE_SIZE + 2)
        .map(|i| format!("doc/{i:03}.txt"))
        .collect();
    let files: Vec<_> = names
        .iter()
        .map(|n| (n.as_str(), b"old".as_slice()))
        .collect();
    let (dir, mut backend) = fixture(&files);
    assert_eq!(backend.rows.len(), PAGE_SIZE);
    for i in 0..100 {
        backend.search(
            Query {
                keywords: i.to_string(),
                ..Default::default()
            },
            0,
        );
    }
    backend.search(Query::default(), 1);
    ready(&mut backend);
    assert_eq!(
        (backend.page, backend.rows.len(), backend.total),
        (1, 2, PAGE_SIZE + 2)
    );
    backend.select(backend.rows[0].id.clone());
    let old = choose(&mut backend, 1);
    assert_eq!(old.inspect.item.id, backend.rows[1].id);
    assert!(Arc::ptr_eq(&old, &choose(&mut backend, 1)));
    let files: Vec<_> = names
        .iter()
        .map(|n| (n.as_str(), b"new".as_slice()))
        .collect();
    let next = write_fixture(&dir.path().join("next"), &files).unwrap();
    backend.select(backend.rows[0].id.clone());
    backend.open(Source {
        toc: Some(next),
        ..Default::default()
    });
    assert!(backend.info.is_none() && backend.rows.is_empty() && backend.detail.is_none());
    ready(&mut backend);
    backend.search(Query::default(), 1);
    ready(&mut backend);
    let new = choose(&mut backend, 1);
    assert_eq!(old.inspect.item.id, new.inspect.item.id);
    assert!(matches!(&new.preview, Preview::Text { text, .. } if text == "new"));
}

#[test]
fn switching_session_drops_cached_details_and_never_echoes_configuration() {
    let (dir, mut backend) = fixture(&[("demo.txt", b"test")]);
    let before = choose(&mut backend, 0);
    let path = dir.path().join("private-fixture.json");
    let synthetic = format!(
        r#"{{"aes_ofb_v37":{{"key":"{}","iv":"{}"}}}}"#,
        "11".repeat(24),
        "22".repeat(16)
    );
    fs::write(&path, synthetic).unwrap();
    backend.load_key(path.clone());
    assert!(backend.detail.is_none() && backend.rows.is_empty());
    ready(&mut backend);
    assert!(backend.key_loaded);
    assert!(!Arc::ptr_eq(&before, &choose(&mut backend, 0)));
    let configured = &backend.info.as_ref().unwrap().report;
    assert!(configured.keyfile_loaded && !configured.toc_parameters_verified);
    let index = fs::read(&configured.source.index_path).unwrap();
    for token in ["private-fixture", "aes_ofb_v37", &"11".repeat(24)] {
        assert!(!index.windows(token.len()).any(|w| w == token.as_bytes()));
    }
    fs::write(&path, b"private-fixture-invalid").unwrap();
    backend.retry();
    ready(&mut backend);
    assert!(backend.key_loaded);
    backend.unload_key();
    ready(&mut backend);
    assert!(!backend.key_loaded);
    assert_eq!(
        backend.info.as_ref().unwrap().index_action,
        IndexAction::Reused
    );
    backend.load_key(path);
    settle(&mut backend);
    let message = backend.error.as_ref().unwrap();
    assert!(message.contains("keyfile_invalid") && !message.contains("private-fixture"));
    assert!(!backend.key_loaded && backend.rows.is_empty() && backend.info.is_none());
    backend.retry();
    ready(&mut backend);
    assert!(!backend.key_loaded);
}

fn wide_dds() -> Vec<u8> {
    let mut bytes = vec![0u8; 128];
    bytes[..4].copy_from_slice(b"DDS ");
    for (at, n) in [
        (4, 124u32),
        (8, 0x1007),
        (12, 1),
        (16, 4096),
        (76, 32),
        (80, 0x41),
        (88, 32),
        (92, 0xff),
        (96, 0xff00),
        (100, 0xff0000),
        (104, 0xff000000),
        (108, 0x1000),
    ] {
        bytes[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }
    bytes.extend([9, 17, 43, 139].repeat(4096));
    bytes
}

#[test]
fn cached_thumbnail_is_bounded_and_independent_of_original() {
    let dds = wide_dds();
    let (_dir, mut backend) = fixture(&[
        ("wide.dds", &dds),
        ("a.txt", b"a"),
        ("b.txt", b"b"),
        ("c.txt", b"c"),
        ("d.txt", b"d"),
    ]);
    let thumb = choose(&mut backend, 0);
    let Preview::Image { texture, rgba } = &thumb.preview else {
        panic!("{thumb:?}")
    };
    assert_eq!((texture.width, rgba.width, rgba.height), (4096, 2048, 1));
    assert_eq!(rgba.pixels[..4], [9, 17, 43, 139]);
    assert!(!texture.format.is_empty());
    let id = &thumb.inspect.item.id;
    backend.original(id.clone(), 2048);
    assert!(backend.error.as_ref().unwrap().contains("2048"));
    assert!(Arc::ptr_eq(&thumb, backend.detail.as_ref().unwrap()));
    backend.original(id.clone(), 4096);
    ready(&mut backend);
    assert!(matches!(&backend.detail.as_ref().unwrap().preview,
        Preview::Image { rgba, .. } if rgba.width == 4096 && rgba.pixels == dds[128..]));
    assert!(Arc::ptr_eq(&thumb, &choose(&mut backend, 0)));
    for i in 1..=4 {
        choose(&mut backend, i);
    }
    assert!(!Arc::ptr_eq(&thumb, &choose(&mut backend, 0)));
}

#[test]
fn document_and_text_previews_preserve_unicode_within_budget() {
    let long = "\u{94b1}".repeat(20_000);
    let doc = format!("{{ name = \"{long}\" }}");
    let material =
        br#"{ Parent = F"p.mmaterial", textures = { { name = "Color", value = F"tex.dds" } } }"#;
    let (_dir, mut backend) = fixture(&[
        ("body.txt", long.as_bytes()),
        ("doc.mitem", doc.as_bytes()),
        ("a.mmaterial", material),
    ]);
    for i in 0..=1 {
        let detail = choose(&mut backend, i);
        let Preview::Text { text, .. } = &detail.preview else {
            panic!("{detail:?}")
        };
        assert!(text.contains("32 KiB") && !text.contains('\u{fffd}'));
        assert!(text.len() < 33 * 1024);
    }
    let detail = choose(&mut backend, 2);
    assert!(matches!(&detail.preview, Preview::Text { text, .. }
        if text.contains("Parent material  p.mmaterial") && text.contains("Color    tex.dds")));
}

#[test]
fn cancellation_drops_queued_export_before_any_write_and_allows_retry() {
    let (dir, mut backend) = fixture(&[("one.txt", b"one"), ("two.txt", b"two")]);
    let options = raw(dir.path().join("out"));
    // The selection reply has not been polled yet. The replacement export
    // must observe its own cancellation even if the preview has already ended.
    backend.select(backend.rows[0].id.clone());
    backend.export(options.clone(), ExportSettings::default());
    backend.cancel();
    assert!(backend.cancelling);
    ready(&mut backend);
    assert!(backend.report.as_ref().unwrap().cancelled);
    assert!(!options.out.exists());
    backend.export(options.clone(), ExportSettings::default());
    ready(&mut backend);
    let report = backend.report.as_ref().unwrap();
    assert_eq!((report.written, report.failed, report.bytes), (2, 0, 6));
    assert!(!report.cancelled);
    assert_eq!(fs::read(options.out.join("one.txt")).unwrap(), b"one");
}

#[test]
fn conversions_run_in_worker_and_keep_independent_failure_counts() {
    let dds = wide_dds();
    let audio = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\x02\0\x10\0data\x04\0\0\0\x01\0\x02\0";
    let (dir, mut backend) = fixture(&[
        ("wide.dds", &dds),
        ("doc.mitem", b"{ quality = 3 }"),
        ("audio.wem", audio),
        (
            "material.mmaterial",
            br#"{ textures = { { name = "Color", value = F"wide.dds" } } }"#,
        ),
    ]);
    let sample = choose(&mut backend, 2);
    assert!(matches!(&sample.preview, Preview::Text { text, .. } if text.contains("48000")));
    for (row, format) in [
        (0, ExportFormat::Image(OutputFormat::Png)),
        (0, ExportFormat::Image(OutputFormat::Dds)),
        (0, ExportFormat::Image(OutputFormat::Tiff)),
        (0, ExportFormat::Image(OutputFormat::Tga)),
        (1, ExportFormat::Decompile),
        (1, ExportFormat::Bv2Json),
        (2, ExportFormat::Sound(SoundFormat::Wav)),
        (2, ExportFormat::Sound(SoundFormat::Flac)),
        (3, ExportFormat::Material(OutputFormat::Png)),
    ] {
        let mut options = raw(dir.path().join("out"));
        options.selection = Selection::Targets(vec![backend.rows[row].id.clone()]);
        options.format = format;
        backend.export(options, ExportSettings::default());
        ready(&mut backend);
        let report = backend.report.as_ref().unwrap();
        assert_eq!(
            (report.written, report.failed),
            (1, 0),
            "{format:?} {report:?}"
        );
        assert!(report.bytes > 0);
    }
    let mut options = raw(dir.path().join("out"));
    options.format = ExportFormat::Image(OutputFormat::Png);
    backend.export(
        options,
        ExportSettings {
            keep_raw: true,
            ..Default::default()
        },
    );
    ready(&mut backend);
    let report = backend.report.as_ref().unwrap();
    assert_eq!(
        (report.written, report.failed, report.failures.len()),
        (5, 3, 3)
    );
}
