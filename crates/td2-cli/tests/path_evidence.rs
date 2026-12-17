use serde_json::Value;
use std::{fs, process::Command};
use td2_archive::synthesis::{write_fixture, write_recovered_fixture};

#[test]
fn evidence_keeps_ids_and_original_paths_in_json_and_human_output() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    let toc = write_recovered_fixture(
        &game.join("hunter/sdf/pc/data"),
        &[
            ("items/a.bin", b"one"),
            ("items/b.bin", b"two"),
            ("items/c-MASKING.bin", b"three"),
            ("items/d.bin", b"four"),
        ],
    )
    .unwrap();
    write_fixture(
        &game.join("hunter/sdf_streaming/pc/test/data"),
        &[
            ("area/set/items/a.bin", b"one"),
            ("area/set/items/b.bin", b"two"),
            ("area/set/items/c-MASKING.bin", b"three"),
        ],
    )
    .unwrap();
    let cache = dir.path().join("cache");
    let run = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_td2-extract"));
        let out = cmd
            .current_dir(dir.path())
            .env_remove("TD2_GAME_DIR")
            .env_remove("TD2_KEYFILE")
            .arg("--toc")
            .arg(&toc)
            .arg("--index-dir")
            .arg(&cache)
            .arg("--quiet")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let indexed: Value = serde_json::from_str(&run(&["--json", "index"])).unwrap();
    let scan = &indexed["result"]["scan"];
    assert_eq!(scan["recovered"], true);
    assert_eq!(scan["skipped_bytes"], b"MASKING".len());
    let index = cache.join("catalog.td2idx");
    let before = fs::read(&index).unwrap();
    for (level, n) in [("direct", 2), ("subtree", 1), ("masked", 1)] {
        let out = run(&[
            "--json",
            "path-evidence",
            "--candidate-prefix",
            "area/set/items/",
            "--evidence",
            level,
            "--availability",
            "available",
        ]);
        let value: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["command"], "path-evidence");
        assert_eq!(value["result"]["total"], n);
        let item = &value["result"]["items"][0];
        assert_eq!(item["path_complete"], false);
        assert_eq!(item["subtree"], scan["skipped_bytes"]);
        assert!(item["path"].as_str().unwrap().starts_with("set/items/"));
        assert!(
            item["candidate_path"]
                .as_str()
                .unwrap()
                .starts_with("area/set/items/")
        );
        let id = item["id"].as_str().unwrap();
        let original: Value = serde_json::from_str(&run(&["--json", "inspect", id])).unwrap();
        assert_eq!(original["result"]["path"], item["path"]);
        assert_eq!(original["result"]["available"], item["available"]);
        assert_eq!(original["result"]["path_gaps"], item["path_gaps"]);
        if level == "masked" {
            assert_eq!(item["reference"]["content"], "equal");
        }
    }
    let out = run(&["path-evidence", "--evidence", "masked"]);
    assert!(out.contains("Masked") && out.contains("area/set/items/c-MASKING.bin"));
    assert_eq!(fs::read(index).unwrap(), before);
}

#[test]
fn directory_hints_are_opt_in_unfiltered_and_independent_of_pagination() {
    let dir = tempfile::tempdir().unwrap();
    let toc = write_recovered_fixture(
        &dir.path().join("game/hunter/sdf/pc/data"),
        &[
            (
                "alpha.dbMASKING",
                b"x\0area/set/catalog/MASKING/Group/alpha\0",
            ),
            (
                "bravo.dbMASKING",
                b"y\0area/set/catalog/MASKING/Group/bravo\0",
            ),
            ("catalog/MASKING/group/alpha/a.dat", b"1"),
            ("catalog/MASKING/group/alpha/b.dat", b"2"),
            ("catalog/MASKING/group/bravo/a.dat", b"3"),
            ("catalog/MASKING/group/bravo/b.dat", b"4"),
            ("ref/a.bin", b"one"),
            ("ref/b.bin", b"two"),
        ],
    )
    .unwrap();
    let reference = write_fixture(
        &dir.path().join("reference"),
        &[
            ("area/set/ref/a.bin", b"one"),
            ("area/set/ref/b.bin", b"two"),
        ],
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_td2-extract"))
            .current_dir(dir.path())
            .env_remove("TD2_GAME_DIR")
            .env_remove("TD2_KEYFILE")
            .arg("--toc")
            .arg(&toc)
            .args(["--index-dir", "cache", "--quiet"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    run(&["index"]);
    let mut argv = vec![
        "--json",
        "path-evidence",
        "--reference-toc",
        reference.to_str().unwrap(),
        "--limit",
        "0",
        "--prefix",
        "none/",
    ];
    let before: Value = serde_json::from_str(&run(&argv)).unwrap();
    assert!(before["result"].get("directory_hints").is_none());
    argv.push("--directory-hints");
    let mut after: Value = serde_json::from_str(&run(&argv)).unwrap();
    let hints = after["result"]
        .as_object_mut()
        .unwrap()
        .remove("directory_hints")
        .unwrap();
    assert_eq!(after, before);
    assert_eq!(hints["matched_entries"], 4, "{hints}");
    assert_eq!(hints["groups"][0]["source_offset"], 2);
    assert_eq!(hints["groups"][0]["case_differences"], 2);
    assert!(hints["groups"][0].get("candidate_path").is_none());
    let human = run(&argv[1..]);
    assert!(
        human.contains("Directory hints") && human.contains("area/set/catalog/MASKING/Group/alpha")
    );
    assert!(human.contains("0 matches") && human.contains("remaining gaps"));
}
