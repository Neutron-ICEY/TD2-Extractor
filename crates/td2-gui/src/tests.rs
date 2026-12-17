use super::*;

fn parse(values: &[&str]) -> Result<Source, &'static str> {
    arguments(values.iter().map(OsString::from))
}

#[test]
fn startup_source_and_cache_are_independent() {
    let source = parse(&[
        "--index-dir",
        "\u{6d4b}\u{8bd5}\u{7f13}\u{5b58}",
        "--toc",
        "data/example.sdftoc",
    ])
    .unwrap();
    assert_eq!(
        source.index_dir,
        Some(PathBuf::from("\u{6d4b}\u{8bd5}\u{7f13}\u{5b58}"))
    );
    assert_eq!(source.toc, Some(PathBuf::from("data/example.sdftoc")));
    assert!(source.game_dir.is_none());
    assert!(parse(&["--game-dir", "Game"]).unwrap().game_dir.is_some());
    let source = parse(&[]).unwrap();
    assert!(source.toc.is_none() && source.game_dir.is_none() && source.index_dir.is_none());
}

#[test]
fn rejects_conflicts_empty_arguments_and_unrecognized_options_without_echo() {
    for invalid in [
        &["--game-dir", "Game", "--toc", "file"][..],
        &["--toc", "file", "--game-dir", "Game"],
        &["--index-dir", "a", "--index-dir", "b"],
        &["--game-dir", ""],
        &["--toc", "--game-dir"],
        &["--toc"],
        &["--keyfile", "ignored"],
    ] {
        assert_eq!(parse(invalid).unwrap_err(), USAGE);
    }
}

#[test]
fn display_paths_only_simplify_windows_disk_and_unc_prefixes() {
    for (source, shown) in [
        ("\\\\?\\C:\\\u{6e38}\u{620f}", "C:\\\u{6e38}\u{620f}"),
        (r"\\?\UNC\server\share\dir", r"\\server\share\dir"),
        (r"\\?\Volume{1}\dir", r"\\?\Volume{1}\dir"),
        (r"\\server\share", r"\\server\share"),
    ] {
        assert_eq!(display_path(std::path::Path::new(source)), shown);
    }
}

#[test]
fn readable_sizes_keep_binary_units_and_digit_groups() {
    assert_eq!(number(0), "0");
    assert_eq!(number(1_000_000), "1,000,000");
    assert_eq!(theme::size(123), "123 B");
    assert_eq!(theme::size(1536), "1.5 KiB");
    assert_eq!(theme::size(3 << 20), "3.0 MiB");
}

// Headless egui passes exercise real pointer dispatch without a desktop window.
#[cfg(windows)]
mod headless {
    use super::*;
    use eframe::egui::{Event, FontId, PointerButton, RawInput, Rect, Shape, Vec2};
    use std::time::Instant;

    fn ready(backend: &mut Backend) {
        let end = Instant::now() + Duration::from_secs(15);
        while backend.job.is_some() {
            assert!(Instant::now() < end);
            backend.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(backend.error.is_none(), "{:?}", backend.error);
    }

    fn paint(ctx: &Context, app: &mut App, size: Vec2, events: Vec<Event>) -> Vec<(String, Rect)> {
        let bounds = Rect::from_min_size(egui::Pos2::ZERO, size);
        let input = RawInput {
            screen_rect: Some(bounds),
            events,
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| app.render(ctx, None));
        output
            .shapes
            .into_iter()
            .filter_map(|clipped| {
                let Shape::Text(text) = clipped.shape else {
                    return None;
                };
                let rect = text.visual_bounding_rect();
                if !rect.intersects(clipped.clip_rect) {
                    return None;
                }
                Some((text.galley.text().to_owned(), rect))
            })
            .collect()
    }

    fn find(labels: &[(String, Rect)], name: &str) -> Rect {
        labels
            .iter()
            .find(|(text, _)| text == name)
            .unwrap_or_else(|| panic!("control {name} was not visible\n{labels:?}"))
            .1
    }

    fn click(ctx: &Context, app: &mut App, size: Vec2, target: Rect) {
        let pos = target.center();
        for pressed in [true, false] {
            paint(
                ctx,
                app,
                size,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    }

    fn fixture(files: &[(&str, &[u8])]) -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        let toc = td2_archive::synthesis::write_fixture(&dir.path().join("game"), files).unwrap();
        let mut app = App {
            backend: Backend::new(Source {
                toc: Some(toc),
                index_dir: Some(dir.path().join("cache")),
                ..Default::default()
            }),
            browser: Default::default(),
            details: Default::default(),
            export: Default::default(),
            closing: false,
        };
        ready(&mut app.backend);
        (dir, app)
    }

    fn check_controls(labels: &[(String, Rect)], size: Vec2, names: &[&str]) {
        let bounds = Rect::from_min_size(egui::Pos2::ZERO, size);
        for (i, &name) in names.iter().enumerate() {
            let rect = find(labels, name);
            assert!(
                bounds.contains_rect(rect),
                "{name} {rect:?} outside {bounds:?}"
            );
            for &other in &names[..i] {
                assert!(
                    !rect.intersects(find(labels, other)),
                    "{name} overlaps {other}"
                );
            }
        }
    }

    #[test]
    fn english_layout_and_unicode_paths_work_without_cjk_or_monospace_fonts() {
        let ctx = Context::default();
        let root = PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("Fonts");
        // Deliberately expose only the regular Latin UI face, even on a multilingual machine.
        theme::install_from(&ctx, |name| match name {
            "segoeui.ttf" | "arial.ttf" | "tahoma.ttf" => std::fs::read(root.join(name)).ok(),
            _ => None,
        })
        .unwrap();
        let (dir, mut app) = fixture(&[("doc/sample.txt", b"Sample")]);
        let size = vec2(880., 535.);
        app.backend.key_loaded = true;
        app.backend.total = 9_999_999;
        let totals = app
            .backend
            .info
            .as_mut()
            .unwrap()
            .report
            .capabilities
            .total
            .as_mut()
            .unwrap();
        totals.entries = 9_999_999;
        totals.available_entries = 7_999_999;
        totals.missing_entries = 1_500_000;
        totals.unsupported_entries = 500_000;
        paint(&ctx, &mut app, size, vec![]);
        let labels = paint(&ctx, &mut app, size, vec![]);
        for face in [FontId::proportional(14.), FontId::monospace(13.)] {
            ctx.fonts_mut(|fonts| {
                assert!(fonts.has_glyphs(
                    &face,
                    "Game Folder  Ctrl+F  0123456789  @abcdef  ·  ×  …  −  –"
                ));
                assert!(!fonts.has_glyphs(&face, "\u{4e2d}\u{6587}\u{8def}\u{5f84}"));
            });
        }
        check_controls(
            &labels,
            size,
            &[
                "Game Folder",
                "Open TOC",
                "Rebuild Index",
                "Unload Keyfile",
                "Coverage complete",
                "Available 7,999,999 / 9,999,999",
                "Missing 1,500,000",
                "Unsupported 500,000",
                "Search paths    Ctrl+F",
                "Extension",
                "All states",
                "Search",
                "All",
                "Images",
                "Materials",
                "Audio",
                "Models",
                "Animations",
                "BV2",
                "Reset",
                "Previous",
                "Next",
                "Preview",
                "Browse",
                "Export Selected",
            ],
        );
        click(&ctx, &mut app, size, find(&labels, "sample.txt"));
        ready(&mut app.backend);
        let selected = paint(&ctx, &mut app, size, vec![]);
        check_controls(
            &selected,
            size,
            &[
                "Preview",
                "Copy Path",
                "Copy ID",
                "Copy Text",
                "Sample",
                "Details",
            ],
        );
        let out = dir.path().join("test \u{5bfc}\u{51fa}");
        click(&ctx, &mut app, size, find(&selected, "Output folder"));
        paint(
            &ctx,
            &mut app,
            size,
            vec![Event::Paste(out.display().to_string())],
        );
        let filled = paint(&ctx, &mut app, size, vec![]);
        click(&ctx, &mut app, size, find(&filled, "Export Selected"));
        ready(&mut app.backend);
        assert_eq!(
            std::fs::read(out.join("doc/sample.txt")).unwrap(),
            b"Sample"
        );

        for (from, to, controls) in [
            (
                "Raw",
                "Model GLB",
                &["Animation", "Graph", "LOD", "Embed Textures"][..],
            ),
            ("Model GLB", "Material Bundle", &["Maps", "PNG"][..]),
        ] {
            let current = paint(&ctx, &mut app, size, vec![]);
            click(&ctx, &mut app, size, find(&current, from));
            let menu = paint(&ctx, &mut app, size, vec![]);
            click(&ctx, &mut app, size, find(&menu, to));
            let options = paint(&ctx, &mut app, size, vec![]);
            check_controls(
                &options,
                size,
                &[to, "Keep Raw", "Browse", "Export Selected", "Open Folder"],
            );
            check_controls(&options, size, controls);
        }
    }

    #[test]
    fn compact_and_normal_layouts_support_preview_and_page_changes() {
        let names: Vec<_> = (0..backend::PAGE_SIZE + 1)
            .map(|i| format!("doc/file{i}.txt"))
            .collect();
        let files: Vec<_> = names
            .iter()
            .map(|n| {
                (
                    n.as_str(),
                    "UTF-8 / \u{4e2d}\u{6587}\u{6837}\u{672c}".as_bytes(),
                )
            })
            .collect();
        let (dir, mut app) = fixture(&files);
        for size in [vec2(880., 535.), vec2(1280., 720.), vec2(1536., 864.)] {
            let ctx = Context::default();
            theme::install(&ctx).unwrap();
            paint(&ctx, &mut app, size, vec![]);
            let labels = paint(&ctx, &mut app, size, vec![]);
            assert!(ctx.fonts_mut(|f| f.has_glyphs(
                &FontId::proportional(14.),
                "Game Folder  Export Selected  Ctrl+F"
            )));
            let bounds = Rect::from_min_size(egui::Pos2::ZERO, size);
            for name in [
                "Load Keyfile",
                "Open TOC",
                "Search",
                "Reset",
                "Export Selected",
                "Browse",
                "Next",
                "Preview",
            ] {
                let rect = find(&labels, name);
                assert!(
                    bounds.contains_rect(rect),
                    "{name} {rect:?} outside {bounds:?}"
                );
            }
            assert!(
                labels
                    .iter()
                    .any(|(text, _)| text.starts_with("TOC folder  "))
            );
            assert!(labels.len() < backend::PAGE_SIZE);
            if size.x == 1280. {
                click(&ctx, &mut app, size, find(&labels, "file0.txt"));
                ready(&mut app.backend);
                assert_eq!(app.browser.count(), 1);
                let selected = paint(&ctx, &mut app, size, vec![]);
                find(&selected, "UTF-8 / \u{4e2d}\u{6587}\u{6837}\u{672c}");
                let target = dir.path().join("Unicode \u{5bfc}\u{51fa}");
                click(&ctx, &mut app, size, find(&selected, "Output folder"));
                paint(
                    &ctx,
                    &mut app,
                    size,
                    vec![Event::Paste(target.display().to_string())],
                );
                let filled = paint(&ctx, &mut app, size, vec![]);
                click(&ctx, &mut app, size, find(&filled, "Export Selected"));
                ready(&mut app.backend);
                assert_eq!(app.backend.report.as_ref().unwrap().written, 1);
                assert_eq!(
                    std::fs::read_to_string(target.join("doc/file0.txt")).unwrap(),
                    "UTF-8 / \u{4e2d}\u{6587}\u{6837}\u{672c}"
                );
                let complete = paint(&ctx, &mut app, size, vec![]);
                find(&complete, "Open Folder");
                click(&ctx, &mut app, size, find(&complete, "Next"));
                ready(&mut app.backend);
                assert_eq!(app.browser.count(), 0);
                assert_eq!(app.backend.page, 1);
                assert_eq!(app.backend.rows.len(), 1);
            }
        }
    }
}
