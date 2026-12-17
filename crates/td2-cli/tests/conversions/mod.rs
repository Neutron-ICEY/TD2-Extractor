//! End-to-end conversions from synthetic TOCs and logical resources.
mod audio;
mod masks;
mod scenes;

use super::{Fixture, Path, Value, dds, fs, write_fixture};
use td2_archive::synthesis::write_recovered_fixture;
use td2_core::{
    Cancellation, Catalog, Error, Export, ExportFormat, OutputFormat, Selection, Source, Task,
    discover,
};

// Minimal version 4 writer. Emit tables in dependency order and use plain
// UTF-8 strings for keys and file-reference codes for the values.
fn material(parent: Option<&str>, bindings: &[(&str, &str)]) -> Vec<u8> {
    fn number(out: &mut Vec<u8>, n: usize) {
        if n < 32 {
            out.push((n << 2) as u8);
        } else {
            out.push(3);
            out.extend((n as u32).to_le_bytes());
        }
    }

    let mut strings = vec!["textures", "name", "value", "Parent"];
    let mut words = Vec::new();
    for &(slot, path) in bindings {
        let code = strings.len() * 8;
        strings.extend([slot, path]);
        words.extend([0, 2, 10, 18, code + 2, code + 14]);
    }
    words.extend([bindings.len(), 0]);
    words.extend((0..bindings.len()).map(|i| 15 + 4 * i));
    let textures = 15 + 4 * bindings.len();
    if let Some(name) = parent {
        words.extend([0, 2, 2, 26, textures, strings.len() * 8 + 6]);
        strings.push(name);
    } else {
        words.extend([0, 1, 2, textures]);
    }
    let slots = bindings.len() + 2;
    let mut bytes = b"\xffBV2".to_vec();
    for n in [4, strings.len(), slots, 0, words.len(), textures + 4] {
        number(&mut bytes, n);
    }
    for name in &strings {
        number(&mut bytes, name.len() * 2);
    }
    for name in strings {
        bytes.extend(name.as_bytes());
        bytes.push(0);
    }
    for n in words {
        number(&mut bytes, n);
    }
    bytes.resize(bytes.len() + slots, 0);
    bytes
}

fn fixture(files: &[(&str, &[u8])]) -> Fixture {
    let f = Fixture::with_files(files);
    f.run(&["setup"], 0);
    f
}

fn bytes(item: &Value) -> Vec<u8> {
    let data = fs::read(item["output"].as_str().unwrap()).unwrap();
    assert_eq!(item["bytes"], data.len());
    data
}

fn receipt(item: &Value) -> &Value {
    let path = Path::new(item["output"].as_str().unwrap());
    let data = fs::read(path).unwrap();
    let json: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(json, item["material"]);
    let mut total = data.len();
    for slot in json["slots"].as_array().unwrap() {
        if let Some(name) = slot["output"].as_str() {
            assert_eq!(Path::new(name).parent(), path.parent());
            assert_eq!(slot["sha256"].as_str().unwrap().len(), 64);
            if slot["reused"] == false {
                total += bytes(slot).len();
            }
        } else {
            assert!(slot["sha256"].is_null());
        }
    }
    assert_eq!(item["bytes"], total);
    &item["material"]
}

#[test]
fn binary_document_text_tree_and_raw_are_separate_outcomes() {
    let source = material(None, &[("tint", "demo/leaf.dds")]);
    let invalid = b"\xffBV2";
    let f = fixture(&[("a.mmaterial", &source), ("b.mmaterial", invalid)]);
    for (option, kind, suffix) in [
        ("--decompile", "decompile", "txt"),
        ("--bv2-json", "bv2_json", "json"),
    ] {
        let r = f.run(&["extract", "--all", option, "--raw", "--out", suffix], 5);
        assert_eq!(r["error"]["code"], "partial_failure");
        let result = &r["result"];
        assert_eq!(result["written"], 3);
        assert_eq!(result["failed"], 1);
        let items = &result["items"];
        assert_eq!(items[0]["kind"], kind);
        let data = bytes(&items[0]);
        if suffix == "txt" {
            assert!(String::from_utf8(data).unwrap().contains("demo/leaf.dds"));
        } else {
            let doc: Value = serde_json::from_slice(&data).unwrap();
            assert_eq!(doc["format"], "bv2");
            assert_eq!(doc["binary"]["version"], 4);
            assert_eq!(doc["root"]["type"], "table");
            assert_eq!(
                doc["root"]["value"]["fields"][0]["key"]["value"],
                "textures"
            );
        }
        assert_eq!(items[1]["kind"], "raw");
        assert_eq!(bytes(&items[1]), source);
        assert_eq!(items[2]["error"]["code"], "bv2_truncated");
        assert!(items[2]["output"].is_null());
        assert_eq!(bytes(&items[3]), invalid);
        assert!(
            !f.work
                .join(suffix)
                .join(format!("b.mmaterial.{suffix}"))
                .exists()
        );
    }
}

#[test]
fn textures_are_grouped_with_ordered_inherited_repeated_empty_and_colliding_slots() {
    let leaf = material(
        Some("base.mmaterial"),
        &[("A", "one/leaf.dds"), ("A", "two/leaf.dds"), ("none", "")],
    );
    let base = material(None, &[("Another", r"ONE\LEAF.dds")]);
    let mut other = dds();
    other[128] = 33;
    let f = fixture(&[
        ("base.mmaterial", &base),
        ("one/leaf.dds", &dds()),
        ("skins/sample.mmaterial", &leaf),
        ("two/leaf.dds", &other),
    ]);
    let digest = f.run(&["read", "one/leaf.dds", "--format", "sha256"], 0);
    for format in ["png", "dds", "tiff", "tga"] {
        let run = || {
            f.run(
                &[
                    "extract",
                    "skins/sample.mmaterial",
                    "--material",
                    "--image",
                    format,
                    "-o",
                    format,
                ],
                0,
            )
        };
        let r = run();
        let item = &r["result"]["items"][0];
        assert_eq!(item["kind"], "material");
        let path = Path::new(item["output"].as_str().unwrap());
        let id = item["id"].as_str().unwrap().trim_start_matches('@');
        assert!(path.ends_with(format!("skins/sample~{id}/material.json")));
        let report = receipt(item);
        assert_eq!(report["image"], format);
        assert_eq!(report["local_slots"], 3);
        assert_eq!(report["local_empty"], false);
        assert_eq!(report["written"], 2);
        assert_eq!(report["failed"], 0);
        assert_eq!(report["empty"], false);
        assert_eq!(report["parents"][0]["resolution"], "indexed");
        let slots = &report["slots"];
        assert_eq!(slots.as_array().unwrap().len(), 4);
        assert_eq!(slots[0]["slot"], "A");
        assert_eq!(slots[1]["slot"], "A");
        assert_eq!(slots[1]["redirected"], true);
        assert_eq!(slots[2]["empty"], true);
        assert_eq!(slots[3]["reused"], true);
        assert_eq!(slots[3]["bytes"], 0);
        assert_eq!(
            slots[3]["declared_by"],
            report["parents"][0]["target"]["id"]
        );
        assert_eq!(slots[0]["output"], slots[3]["output"]);
        assert_eq!(slots[0]["sha256"], slots[3]["sha256"]);
        assert_ne!(slots[0]["sha256"], slots[1]["sha256"]);
        let data = bytes(&slots[0]);
        match format {
            "dds" => {
                assert_eq!(data, dds());
                assert_eq!(bytes(&slots[1]), other);
                assert_eq!(digest["result"]["data"], slots[0]["sha256"]);
            }
            "png" => assert!(data.starts_with(b"\x89PNG")),
            "tiff" => assert!(data.starts_with(b"II")),
            _ => assert_eq!(&data[12..16], &[2, 0, 1, 0]),
        }
        fs::write(path, b"user data").unwrap();
        let next = run();
        let saved = &next["result"]["items"][0];
        assert_eq!(saved["redirected"], true);
        assert_ne!(saved["output"], item["output"]);
        assert_eq!(receipt(saved)["slots"][0]["redirected"], true);
        assert_eq!(fs::read(path).unwrap(), b"user data");
    }
}

#[test]
fn empty_material_and_partial_failures_are_distinct_and_unsafe_references_are_blocked() {
    let bad = material(
        Some("loop.mmaterial"),
        &[
            ("missing", "missing.dds"),
            ("ambiguous", "dup.dds"),
            ("unsafe", "../../escape.dds"),
            ("unsafe", "x:alternate"),
            ("bad", "corrupt.dds"),
            ("ok", "ok.dds"),
        ],
    );
    let f = fixture(&[
        ("corrupt.dds", b"bad"),
        ("dup.dds", &dds()),
        ("DUP.dds", &dds()),
        ("empty.mmaterial", &material(None, &[])),
        ("loop.mmaterial", &bad),
        ("ok.dds", &dds()),
    ]);
    let r = f.run(
        &[
            "extract",
            "--ext",
            "mmaterial",
            "--material",
            "--image",
            "png",
            "-o",
            "res",
        ],
        5,
    );
    let result = &r["result"];
    assert_eq!(result["written"], 1);
    assert_eq!(result["failed"], 1);
    let empty = receipt(&result["items"][0]);
    assert_eq!(empty["empty"], true);
    assert_eq!(empty["local_empty"], true);
    assert_eq!(empty["written"], 0);
    assert!(empty["slots"].as_array().unwrap().is_empty());
    let partial = &result["items"][1];
    assert_eq!(partial["error"]["code"], "material_incomplete");
    let report = receipt(partial);
    assert_eq!(report["empty"], false);
    assert_eq!(report["written"], 1);
    assert_eq!(report["failed"], 6);
    assert_eq!(report["parents"][0]["error"]["code"], "material_invalid");
    let slots = &report["slots"];
    for (i, code) in [
        "not_found",
        "ambiguous_target",
        "unsafe_path",
        "unsafe_path",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(slots[i]["error"]["code"], code);
        assert!(slots[i]["output"].is_null());
    }
    assert_eq!(slots[1]["candidate_count"], 2);
    assert_eq!(slots[1]["candidate_ids"].as_array().unwrap().len(), 2);
    assert!(
        slots[4]["error"]["code"]
            .as_str()
            .unwrap()
            .starts_with("image_")
    );
    assert!(bytes(&slots[5]).starts_with(b"\x89PNG"));
    assert!(!f.work.join("escape.png").exists());
}

#[test]
fn local_empty_can_inherit_textures_and_missing_packages_keep_a_target_id() {
    let f = Fixture::new();
    let base = material(None, &[("inherited", "ok.dds")]);
    let child = material(Some("base.mmaterial"), &[("empty", "")]);
    let missing = material(Some("base.mmaterial"), &[("missing", "uninstalled.dds")]);
    td2_archive::synthesis::write_mixed_fixture(
        f.toc.parent().unwrap(),
        &[
            ("base.mmaterial", &base),
            ("child.mmaterial", &child),
            ("missing.mmaterial", &missing),
            ("ok.dds", &dds()),
        ],
        &[("uninstalled.dds", &dds())],
    )
    .unwrap();
    let setup = f.run(&["setup"], 0);
    assert_eq!(setup["result"]["archive"]["missing_packages"], 1);
    assert_eq!(
        setup["result"]["capabilities"]["catalog_coverage"],
        "complete"
    );
    let r = f.run(
        &[
            "extract",
            "child.mmaterial",
            "missing.mmaterial",
            "--material",
            "--image",
            "dds",
            "-o",
            "res",
        ],
        5,
    );
    let items = &r["result"]["items"];
    let inherited = receipt(&items[0]);
    assert_eq!(inherited["local_slots"], 1);
    assert_eq!(inherited["local_empty"], true);
    assert_eq!(inherited["empty"], false);
    assert_eq!(inherited["written"], 1);
    assert_eq!(bytes(&inherited["slots"][1]), dds());
    let failed = receipt(&items[1]);
    let slot = &failed["slots"][0];
    assert_eq!(slot["target"]["installed"], false);
    assert_eq!(slot["target"]["available"], false);
    assert!(slot["target"]["id"].is_string());
    assert_eq!(slot["error"]["code"], "missing_package");
    assert!(slot["output"].is_null());
    assert_eq!(failed["failed"], 1);
    assert_eq!(bytes(&failed["slots"][1]), dds());
    assert_ne!(
        failed["slots"][1]["output"],
        inherited["slots"][1]["output"]
    );
}

#[test]
fn references_use_main_ids_and_never_change_index_or_normal_lookup() {
    let f = Fixture::new();
    let reference_name = "area/set/test/a.dds";
    let second = "area/set/test/b.dds";
    let inferred = "area/set/test/c.dds";
    let masked = "area/set/test/d-MASKING.dds";
    let doc = material(
        None,
        &[
            ("direct", reference_name),
            ("subtree", inferred),
            ("masked", masked),
        ],
    );
    let mut other = dds();
    other[129] = 63;
    write_recovered_fixture(
        f.toc.parent().unwrap(),
        &[
            ("skin.mmaterial", &doc),
            ("test/a.dds", &dds()),
            ("test/b.dds", &other),
            ("test/c.dds", &dds()),
            ("test/d-MASKING.dds", &dds()),
        ],
    )
    .unwrap();
    let reference = write_fixture(
        &f.work.join("reference"),
        &[(reference_name, &dds()), (second, &other), (masked, &dds())],
    )
    .unwrap();
    let setup = f.run(&["setup"], 0);
    assert_eq!(
        setup["result"]["capabilities"]["catalog_coverage"],
        "limited"
    );
    let index = f.index.join("catalog.td2idx");
    let before = fs::read(&index).unwrap();
    let run = |reference: &str, code| {
        f.run(
            &[
                "extract",
                "--ext",
                "mmaterial",
                "--material",
                "--image",
                "dds",
                "--reference-toc",
                reference,
                "-o",
                "out",
            ],
            code,
        )
    };
    let r = run(reference.to_str().unwrap(), 0);
    let report = receipt(&r["result"]["items"][0]);
    let slots = &report["slots"];
    assert_eq!(slots[0]["reference"]["content"], "equal");
    assert_eq!(slots[0]["resolution"], "direct");
    assert_eq!(slots[1]["resolution"], "subtree");
    assert_eq!(slots[1]["candidate_path"], inferred);
    assert_eq!(slots[1]["target"]["path"], "set/test/c.dds");
    assert_eq!(slots[1]["target"]["path_complete"], false);
    assert_eq!(bytes(&slots[1]), dds());
    assert_eq!(slots[2]["resolution"], "masked");
    assert_eq!(slots[2]["candidate_path"], masked);
    assert_eq!(slots[2]["reference"]["content"], "equal");
    assert!(slots[2]["target"]["path"].as_str().unwrap().contains('?'));
    let name = format!("{}.dds", slots[2]["target"]["id"].as_str().unwrap());
    assert!(Path::new(slots[2]["output"].as_str().unwrap()).ends_with(name));
    assert_eq!(bytes(&slots[2]), dds());
    let unavailable = run("absent.sdftoc", 5);
    let report = receipt(&unavailable["result"]["items"][0]);
    assert_eq!(report["written"], 0);
    assert!(report["evidence_error"].is_object());
    assert_eq!(
        f.run(&["inspect", inferred], 4)["error"]["code"],
        "not_found"
    );
    assert_eq!(fs::read(index).unwrap(), before);
}

#[test]
fn juice_source_and_indexed_bindings_survive_a_malformed_parent() {
    let source = r#"// keep this comment
{ Parent = F"parent.mmaterial", Textures = { { index = 0, texture = F"leaf.dds" }, { index = 2, texture = null } } }
"#;
    let malformed = br#"{ textures = { { name = "bad" } } }"#;
    let f = fixture(&[
        ("child.mmaterial", source.as_bytes()),
        ("leaf.dds", &dds()),
        ("parent.mmaterial", malformed),
    ]);
    let export = |args: &[&str], code| {
        let mut options = vec!["extract", "child.mmaterial", "-o", "out"];
        options.extend_from_slice(args);
        f.run(&options, code)
    };
    let result = export(&["--decompile"], 0);
    assert_eq!(bytes(&result["result"]["items"][0]), source.as_bytes());
    let result = export(&["--bv2-json"], 0);
    let doc: Value = serde_json::from_slice(&bytes(&result["result"]["items"][0])).unwrap();
    assert_eq!(doc["source"], source);
    assert_eq!(doc["format"], "juice");
    let result = export(&["--material", "--image", "dds", "--raw"], 5);
    let items = &result["result"]["items"];
    let report = receipt(&items[0]);
    assert_eq!(report["local_slots"], 2);
    assert_eq!(report["parents"][0]["error"]["code"], "bv2_invalid");
    assert_eq!(report["slots"][0]["slot"], "0");
    assert_eq!(bytes(&report["slots"][0]), dds());
    assert_eq!(report["slots"][1]["slot"], "2");
    assert_eq!(report["slots"][1]["empty"], true);
    assert_eq!(bytes(&items[1]), source.as_bytes());
}

#[test]
fn cancellation_during_material_work_keeps_only_published_files() {
    let f = fixture(&[
        (
            "test.mmaterial",
            &material(None, &[("one", "a.dds"), ("two", "b.dds")]),
        ),
        ("a.dds", &dds()),
        ("b.dds", &dds()),
    ]);
    let source = discover(&Source {
        toc: Some(f.toc.clone()),
        index_dir: Some(f.index.clone()),
        ..Source::default()
    })
    .unwrap();
    let cat = Catalog::open(&source, &Task::default()).unwrap();
    let target = "test.mmaterial";
    assert_eq!(
        cat.document(target, &Task::default())
            .unwrap()
            .texture_slots()
            .len(),
        2
    );
    for (stage, n) in [("material_index", 0), ("material_slots", 1)] {
        let cancel = Cancellation::default();
        let task = Task {
            cancel: cancel.clone(),
            progress: &|event| {
                if event.stage == stage && event.done == n {
                    cancel.cancel();
                }
            },
        };
        let options = Export {
            selection: Selection::Targets(vec![target.to_owned()]),
            out: f.out(),
            format: ExportFormat::Material(OutputFormat::Png),
            surface: Default::default(),
        };
        assert!(matches!(
            cat.extract(&options, &task),
            Err(Error::Cancelled)
        ));
        let mut dirs = fs::read_dir(f.out()).unwrap();
        if n == 0 {
            assert!(dirs.next().is_none());
        } else {
            let dir = dirs.next().unwrap().unwrap().path();
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
            assert!(dir.join("a.png").is_file());
        }
    }
}

#[test]
fn conversion_options_are_validated_before_output() {
    let f = Fixture::new();
    f.run(&["setup"], 0);
    for extra in [
        &["--material"][..],
        &["--image", "png", "--material", "--stack"],
        &["--image", "png", "--decompile"],
        &["--image", "png", "--sound", "wav"],
        &["--decompile", "--bv2-json"],
        &["--sound", "flac", "--mip", "2"],
        &["--reference-toc", "other.sdftoc"],
    ] {
        let mut args = vec!["extract", "--all", "-o", "rejected"];
        args.extend(extra);
        let r = f.run(&args, 2);
        assert_eq!(r["error"]["code"], "invalid_argument");
    }
    assert!(!f.work.join("rejected").exists());
}
