use std::{
    fs,
    path::{Path, PathBuf},
};
use td2_archive::synthesis::{write_fixture, write_recovered_fixture};
use td2_core::{
    Catalog, Error, Filter, Page, Source, Task, build_index, discover,
    evidence::{ContentCheck, EvidenceLevel, EvidenceQuery, SubtreeStatus},
};

fn main_toc(dir: &Path, files: &[(&str, &[u8])]) -> (Catalog, PathBuf) {
    let toc = write_recovered_fixture(&dir.join("game/hunter/sdf/pc/data"), files).unwrap();
    let src = discover(&Source {
        toc: Some(toc),
        index_dir: Some(dir.join("cache")),
        ..Source::default()
    })
    .unwrap();
    let task = Task::default();
    let report = build_index(&src, &task).unwrap();
    assert!(report.scan.recovered);
    (Catalog::open(&src, &task).unwrap(), src.index_path)
}

fn items() -> EvidenceQuery {
    EvidenceQuery {
        filter: Filter {
            prefix: Some("set/items/".to_owned()),
            ..Filter::default()
        },
        ..EvidenceQuery::default()
    }
}

#[test]
fn exact_evidence_is_separate_reusable_and_does_not_change_targets() {
    let dir = tempfile::tempdir().unwrap();
    let (cat, index) = main_toc(
        dir.path(),
        &[
            ("items/a.bin", b"one"),
            ("items/b.bin", b"two"),
            ("items/c.bin", b"three"),
        ],
    );
    let before = fs::read(&index).unwrap();
    let toc = write_fixture(
        &dir.path().join("game/hunter/sdf_streaming/pc/example/data"),
        &[
            ("region/set/items/a.bin", b"one"),
            ("region/set/items/b.bin", b"two"),
        ],
    )
    .unwrap();
    let task = Task::default();
    let tree = cat.path_evidence(&[], &task).unwrap();
    let mut query = items();
    let r = tree.search(&query, &task).unwrap();
    assert_eq!(r.references.len(), 1);
    assert_eq!(r.subtrees[0].status, SubtreeStatus::Candidate);
    assert_eq!(r.subtrees[0].prefixes[0].content_matches, 2);
    assert_eq!(r.total, 3);
    assert_eq!(r.items[0].evidence, EvidenceLevel::Direct);
    let witness = r.items[0].reference.as_ref().unwrap();
    assert_eq!(witness.toc_sha256, r.references[0].toc_sha256);
    assert_eq!(witness.content, ContentCheck::Equal);
    let inferred = &r.items[2];
    assert_eq!(inferred.evidence, EvidenceLevel::Subtree);
    assert_eq!(inferred.item.path, "set/items/c.bin");
    assert!(
        inferred.item.available && !inferred.item.path_complete && inferred.reference.is_none()
    );
    assert_eq!(
        inferred.candidate_path.as_deref(),
        Some("region/set/items/c.bin")
    );
    assert!(matches!(
        cat.lookup(inferred.candidate_path.as_ref().unwrap(), &task),
        Err(Error::NotFound(_))
    ));
    assert_eq!(
        cat.lookup(&inferred.item.id, &task).unwrap().path,
        inferred.item.path
    );
    let mut all = Vec::new();
    tree.visit_candidates(&query.filter, &task, |e, p, l| {
        all.push((e.locator, p.to_owned(), l));
        Ok(())
    })
    .unwrap();
    assert_eq!(all.len(), 3);
    assert!(all.windows(2).all(|w| w[0].0 < w[1].0));
    assert_eq!(all[2].1, inferred.candidate_path.clone().unwrap());
    query.candidate_prefix = Some("REGION\\set".into());
    query.evidence = Some(EvidenceLevel::Direct);
    query.page = Page {
        offset: 1,
        limit: 1,
    };
    let x = tree.search(&query, &task).unwrap();
    assert_eq!((x.total, x.items.len()), (2, 1));
    assert_eq!(x.items[0].item.id, r.items[1].item.id);
    query.page.limit = 0;
    query.evidence = Some(EvidenceLevel::Subtree);
    let x = tree.search(&query, &task).unwrap();
    assert_eq!((x.total, x.items.len()), (1, 0));
    let x = cat
        .path_evidence(&[toc.clone(), toc], &task)
        .unwrap()
        .search(&items(), &task)
        .unwrap();
    assert_eq!(x.references.len(), 1);
    assert_eq!(x.total, 3);
    assert_eq!(fs::read(index).unwrap(), before);
}

#[test]
fn duplicate_content_stems_ambiguous_names_and_unverified_sources_are_not_proof() {
    let dir = tempfile::tempdir().unwrap();
    let (cat, _) = main_toc(
        dir.path(),
        &[
            ("items/a.bin", b"abc"),
            ("items/a.ext", b"xyz"),
            ("items/b.bin", b"def"),
            ("items/c.bin", b"abc"),
        ],
    );
    let task = Task::default();
    let check = |files: &[(&str, &[u8])]| {
        let toc = write_fixture(&dir.path().join("independent"), files).unwrap();
        cat.path_evidence(&[toc], &task)
            .unwrap()
            .search(&items(), &task)
            .unwrap()
    };
    let a = ("r/set/items/a.bin", b"abc".as_slice());
    let b = ("r/set/items/b.bin", b"def".as_slice());
    let x = check(&[a, ("r/set/items/a.ext", b"xyz")]);
    assert_eq!(x.subtrees[0].status, SubtreeStatus::Insufficient);
    let x = check(&[a, ("r/set/items/c.bin", b"abc")]);
    assert_eq!(x.subtrees[0].status, SubtreeStatus::Insufficient);
    let x = check(&[a, ("x/set/items/a.bin", b"abc"), b]);
    assert_eq!(x.subtrees[0].ambiguous, 1);
    assert_eq!(x.total, 0);
    let x = check(&[a, a, b]);
    assert_eq!(x.subtrees[0].ambiguous, 1);
    assert_eq!(x.total, 0);
    let x = check(&[a, ("z/set/items/b.bin", b"def")]);
    assert_eq!(x.subtrees[0].status, SubtreeStatus::ConflictingPrefixes);
    let x = check(&[a, ("r/set/items/b.bin", b"wow")]);
    assert_eq!(x.subtrees[0].status, SubtreeStatus::ContentConflict);
    assert_eq!(x.total, 0);
    let x = check(&[a, ("r/set/items/b.bin", b"longer")]);
    assert_eq!(x.subtrees[0].size_mismatches, 1);
    assert_eq!(x.total, 0);
    let x = check(&[a, ("r/set/ITEMS/b.bin", b"def")]);
    assert_eq!(x.subtrees[0].status, SubtreeStatus::Insufficient);
    let x = check(&[a, b, ("r/set/items/c.bin", b"bad")]);
    assert_eq!(
        x.items[3].reference.as_ref().unwrap().content,
        ContentCheck::Different
    );
    assert!(x.items[3].candidate_path.is_none());
    let main = dir.path().join("game/hunter/sdf/pc/data/sdf.sdftoc");
    assert!(matches!(
        cat.path_evidence(&[main], &task),
        Err(Error::Invalid(_))
    ));
    let incomplete = write_recovered_fixture(&dir.path().join("incomplete"), &[]).unwrap();
    assert!(matches!(
        cat.path_evidence(&[incomplete], &task),
        Err(Error::Invalid(_))
    ));
    task.cancel.cancel();
    assert!(matches!(
        cat.path_evidence(&[], &task),
        Err(Error::Cancelled)
    ));
}

#[test]
fn mask_requires_unambiguous_bytes_and_all_replicas() {
    let dir = tempfile::tempdir().unwrap();
    let task = Task::default();
    let (catalog, _) = main_toc(
        dir.path(),
        &[
            ("items/a.bin", b"one"),
            ("items/b.bin", b"two"),
            ("items/c-MASKING.bin", b"value"),
        ],
    );
    let raw = catalog
        .search(&items().filter, Page::default(), &task)
        .unwrap();
    assert_eq!(raw.items.len(), 3);
    assert!(!raw.items[2].path_gaps.is_empty(), "{:?}", raw.items[2]);
    let masked_name = "r/set/items/c-MASKING.bin";
    let a = ("r/set/items/a.bin", b"one".as_slice());
    let b = ("r/set/items/b.bin", b"two".as_slice());
    let c = (masked_name, b"value".as_slice());
    let first = write_fixture(&dir.path().join("one"), &[a, b, c]).unwrap();
    let second = write_fixture(&dir.path().join("two"), &[c]).unwrap();
    let mut query = items();
    query.evidence = Some(EvidenceLevel::Masked);
    let run = || {
        catalog
            .path_evidence(&[first.clone(), second.clone()], &task)
            .unwrap()
            .search(&query, &task)
            .unwrap()
    };
    let r = run();
    assert_eq!((r.total, r.masked.verified), (1, 1));
    let m = &r.items[0];
    assert_eq!(m.evidence, EvidenceLevel::Masked);
    assert_eq!(m.item.path_gaps, raw.items[2].path_gaps);
    assert!(!m.item.path_complete);
    assert_eq!(m.item.path, raw.items[2].path);
    assert_eq!(m.candidate_path.as_deref(), Some(masked_name));
    assert_eq!(m.reference.as_ref().unwrap().occurrences, 2);
    write_fixture(second.parent().unwrap(), &[(masked_name, b"WRONG")]).unwrap();
    let r = run();
    assert_eq!((r.total, r.masked.content_conflicts), (0, 1));
    write_fixture(second.parent().unwrap(), &[(masked_name, b"other length")]).unwrap();
    let r = run();
    assert_eq!((r.total, r.masked.size_mismatches), (0, 1));
    write_fixture(second.parent().unwrap(), &[c]).unwrap();
    fs::remove_file(second.with_file_name("sdf-A-0000.sdfdata")).unwrap();
    let r = run();
    assert_eq!((r.total, r.masked.unavailable), (0, 1));
    let mut alternate = masked_name.to_owned();
    let pos = 2 + raw.items[2].path_gaps[0] as usize;
    alternate.replace_range(pos..pos + 1, "X");
    write_fixture(second.parent().unwrap(), &[(&alternate, c.1)]).unwrap();
    let r = run();
    assert_eq!(r.total, 0);
    assert_eq!(r.masked.ambiguous_references, 2);
}

#[test]
fn cancellation_during_an_evidence_scan_or_callback_is_propagated() {
    let dir = tempfile::tempdir().unwrap();
    let (cat, _) = main_toc(
        dir.path(),
        &[("items/a.bin", b"one"), ("items/b.bin", b"two")],
    );
    let reference = write_fixture(
        &dir.path().join("other"),
        &[
            ("r/set/items/a.bin", b"one"),
            ("r/set/items/b.bin", b"two"),
            ("r/unknown.dat", b"???"),
        ],
    )
    .unwrap();
    for stage in [
        "reference_tocs",
        "compare_paths",
        "check_anchors",
        "match_gaps",
    ] {
        let cancel = td2_core::Cancellation::default();
        let task = Task {
            cancel: cancel.clone(),
            progress: &|p| {
                if p.stage == stage {
                    cancel.cancel()
                }
            },
        };
        assert!(matches!(
            cat.path_evidence(std::slice::from_ref(&reference), &task),
            Err(Error::Cancelled)
        ));
    }
    let task = Task::default();
    let evidence = cat.path_evidence(&[reference], &task).unwrap();
    let mut n = 0;
    let result = evidence.visit_candidates(&Filter::default(), &task, |_, _, _| {
        n += 1;
        Err(Error::Cancelled)
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(n, 1);
}

#[test]
fn a_complete_name_must_not_claim_two_masked_targets_or_reverse_aliases() {
    let dir = tempfile::tempdir().unwrap();
    let (cat, _) = main_toc(
        dir.path(),
        &[
            ("items/a.bin", b"one"),
            ("items/b.bin", b"two"),
            ("items/c-MASKING.bin", b"same"),
            ("items/c-MASKING.bin", b"same"),
            ("v/set/items/a.bin", b"one"),
        ],
    );
    let task = Task::default();
    let a = ("r/set/items/a.bin", b"one".as_slice());
    let b = ("r/set/items/b.bin", b"two".as_slice());
    let c = ("r/set/items/c-MASKING.bin", b"same".as_slice());
    let source = write_fixture(&dir.path().join("other"), &[a, b, c]).unwrap();
    let overlay = cat
        .path_evidence(std::slice::from_ref(&source), &task)
        .unwrap();
    let report = overlay.search(&items(), &task).unwrap();
    assert_eq!(report.masked.verified, 0);
    assert_eq!(report.masked.ambiguous_references, 1);
    assert_eq!(report.total, 2);
    write_fixture(
        source.parent().unwrap(),
        &[a, b, ("r/set/v/set/items/a.bin", b"one")],
    )
    .unwrap();
    let report = cat
        .path_evidence(&[source], &task)
        .unwrap()
        .search(&items(), &task)
        .unwrap();
    assert_eq!(report.subtrees[0].ambiguous, 2);
    assert_eq!(report.total, 0);
    let mut calls = 0;
    let result = overlay.visit_candidates(&Filter::default(), &task, |_, _, _| {
        calls += 1;
        task.cancel.cancel();
        Ok(())
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(calls, 1);
}

#[test]
fn a_byte_equal_masked_name_cannot_cross_a_visible_neighbor() {
    let dir = tempfile::tempdir().unwrap();
    let (cat, _) = main_toc(
        dir.path(),
        &[
            ("items/a.bin", b"one"),
            ("items/b.bin", b"two"),
            ("items/c-M000001.bin", b"before"),
            ("items/c-MASKING.bin", b"value"),
            ("items/c-ZZZZZZZ.bin", b"after"),
        ],
    );
    let task = Task::default();
    let original = cat.search(&items().filter, Page::default(), &task).unwrap();
    assert!(
        original.items[2].path_gaps.is_empty(),
        "{:?}",
        original.items[2]
    );
    let masked = &original.items[3];
    let mut name = "r/set/items/c-MASKING.bin".to_owned();
    let i = 2 + masked.path_gaps[0] as usize;
    name.replace_range(i..i + 1, "!");
    assert!(
        name.as_str() < "r/set/items/c-M000001.bin",
        "{name} {masked:?}"
    );
    let source = write_fixture(
        &dir.path().join("other"),
        &[
            ("r/set/items/a.bin", b"one"),
            ("r/set/items/b.bin", b"two"),
            (&name, b"value"),
        ],
    )
    .unwrap();
    let report = cat
        .path_evidence(&[source], &task)
        .unwrap()
        .search(&items(), &task)
        .unwrap();
    assert_eq!(report.masked.verified, 0);
    assert_eq!(report.masked.order_conflicts, 1);
}

#[test]
fn directory_hints_require_independent_siblings_and_preserve_raw_masks() {
    let dir = tempfile::tempdir().unwrap();
    let task = Task::default();
    let a = b"x\0area/set/catalog/MASKING/Group/alpha\0".as_slice();
    let b = b"y\0area/set/catalog/MASKING/Group/bravo\0".as_slice();
    let refs = write_fixture(
        &dir.path().join("ref"),
        &[
            ("area/set/ref/a.bin", b"one"),
            ("area/set/ref/b.bin", b"two"),
        ],
    )
    .unwrap();
    let check = |a: &[u8], b: &[u8]| {
        let (catalog, index) = main_toc(
            dir.path(),
            &[
                ("alpha.dbMASKING", a),
                ("bravo.dbMASKING", b),
                ("catalog/MASKING/group/alpha/a.dbMASKING", b"1"),
                ("catalog/MASKING/group/alpha/b.dat", b"2"),
                ("catalog/MASKING/group/bravo/a.dbMASKING", b"3"),
                ("catalog/MASKING/group/bravo/b.dat", b"4"),
                ("ref/a.bin", b"one"),
                ("ref/b.bin", b"two"),
            ],
        );
        let original = fs::read(&index).unwrap();
        let overlay = catalog
            .path_evidence(std::slice::from_ref(&refs), &task)
            .unwrap();
        let before = overlay.search(&Default::default(), &task).unwrap();
        let hints = overlay.directory_hints(&task).unwrap();
        assert_eq!(
            serde_json::to_value(&before).unwrap(),
            serde_json::to_value(overlay.search(&Default::default(), &task).unwrap()).unwrap()
        );
        assert_eq!(fs::read(index).unwrap(), original);
        let cancelled = Task::default();
        cancelled.cancel.cancel();
        assert!(matches!(
            overlay.directory_hints(&cancelled),
            Err(Error::Cancelled)
        ));
        hints
    };
    let h = check(a, b);
    assert_eq!(h.matched_entries, 4, "{h:?}");
    assert_eq!(h.groups.len(), 2);
    assert_eq!(h.files_read, 2);
    assert_eq!(h.decoded_bytes, (a.len() + b.len()) as u64);
    let g = &h.groups[0];
    assert!(g.target_mask.contains('?'));
    assert_eq!(g.source_offset, 2);
    assert_eq!(g.source_directory, "area/set/catalog/MASKING/Group/alpha");
    assert_eq!(g.case_differences, 2);
    assert_eq!(g.entries, 2);
    assert_eq!(g.remaining_gaps.get(&0), Some(&1));
    assert_eq!(g.remaining_gaps.len(), 2);
    assert_eq!(check(a, &vec![0; 2 * 1024 * 1024 + 1]).oversized, 1);
    assert_eq!(check(a, a).matched_entries, 0);
    assert_eq!(check(a, &[a, b].concat()).matched_entries, 0);
    assert_eq!(
        check(a, b"y\0other/set/catalog/MASKING/Group/bravo\0").matched_entries,
        0
    );
}

#[test]
fn directory_sources_have_a_hard_limit_before_any_reads() {
    let temp = tempfile::tempdir().unwrap();
    let names: Vec<_> = (0..40).map(|i| format!("word{i:02}.dbMASKING")).collect();
    let mut files: Vec<_> = names
        .iter()
        .map(|name| (name.as_str(), b"z".as_slice()))
        .collect();
    files.extend([
        ("ref/a.bin", b"one".as_slice()),
        ("ref/b.bin", b"two".as_slice()),
    ]);
    let (c, _) = main_toc(temp.path(), &files);
    let toc = write_fixture(
        &temp.path().join("ref"),
        &[
            ("area/set/ref/a.bin", b"one"),
            ("area/set/ref/b.bin", b"two"),
        ],
    )
    .unwrap();
    let task = Task::default();
    let hints = c
        .path_evidence(&[toc], &task)
        .unwrap()
        .directory_hints(&task)
        .unwrap();
    assert!(hints.budget_exceeded, "{hints:?}");
    assert_eq!(hints.files_read, 0);
    assert!(hints.groups.is_empty());
}
