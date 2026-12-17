//! Full CLI calls using only freshly synthesized input. No installation or
//! user cache is consulted by these tests.
mod conversions;

use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use td2_archive::synthesis::write_fixture;
use tempfile::{TempDir, tempdir};

struct Fixture {
    base: TempDir,
    game: PathBuf,
    toc: PathBuf,
    index: PathBuf,
    work: PathBuf,
}

fn dds() -> Vec<u8> {
    let mut data = vec![0; 128];
    data[..4].copy_from_slice(b"DDS ");
    for (offset, n) in [
        (4, 124u32),
        (8, 0x1007),
        (12, 1),
        (16, 2),
        (76, 32),
        (80, 0x41),
        (88, 32),
        (92, 255),
        (96, 0xff00),
        (100, 0xff0000),
        (104, 0xff000000),
        (108, 0x1000),
    ] {
        data[offset..offset + 4].copy_from_slice(&n.to_le_bytes());
    }
    data.extend_from_slice(&[255, 0, 0, 255, 0, 255, 0, 128]);
    data
}

impl Fixture {
    fn new() -> Self {
        Self::with_files(&[
            ("Text/Alpha.txt", b"abc"),
            ("Text/Beta.TXT", "\u{4f60}\u{597d}".as_bytes()),
            ("raw/blob.bin", &[0xff, 0xfe, 0]),
            ("icons/sample.dds", &dds()),
        ])
    }

    fn with_files(files: &[(&str, &[u8])]) -> Self {
        let base = tempdir().unwrap();
        let game = base.path().join("demo game \u{6d4b}\u{8bd5}");
        let work = base.path().join("unrelated working directory");
        let index = base.path().join("cache");
        fs::create_dir(&work).unwrap();
        let toc = write_fixture(&game.join("hunter/sdf/pc/data"), files).unwrap();
        Self {
            base,
            game,
            toc,
            index,
            work,
        }
    }

    fn cli(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_td2-extract"));
        cmd.current_dir(&self.work)
            .env_remove("TD2_GAME_DIR")
            .env_remove("TD2_KEYFILE")
            .arg("--index-dir")
            .arg(&self.index);
        cmd
    }

    fn run(&self, args: &[&str], expected: i32) -> Value {
        let out = self
            .cli()
            .arg("--toc")
            .arg(&self.toc)
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        decode(out, expected)
    }

    fn build(&self) {
        let result = self.run(&["index"], 0);
        assert_eq!(result["result"]["total"]["entries"], 4);
        assert_eq!(result["result"]["scan"]["complete"], true);
    }

    fn out(&self) -> PathBuf {
        self.base.path().join("output")
    }
}

fn decode(out: Output, code: i32) -> Value {
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(code), "{stdout} / {stderr}");
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    let value: Value = serde_json::from_str(&stdout).unwrap();
    assert!(value.is_object());
    assert_eq!(value["ok"], code == 0);
    assert_eq!(value["schema"], 1);
    if code != 0 {
        assert!(value["error"]["code"].is_string());
    }
    for line in stderr.lines() {
        let event: Value = serde_json::from_str(line).unwrap();
        assert_eq!(event["event"], "progress");
    }
    value
}

#[test]
fn json_help_errors_and_source_precedence() {
    let fixture = Fixture::new();
    for args in [["--help", "--json"], ["--json", "--version"]] {
        let result = decode(fixture.cli().args(args).output().unwrap(), 0);
        assert!(
            result["result"]["text"]
                .as_str()
                .unwrap()
                .contains("td2-extract")
        );
    }
    decode(
        fixture
            .cli()
            .args(["--json", "search", "--help"])
            .output()
            .unwrap(),
        0,
    );
    decode(
        fixture.cli().args(["--bogus", "--json"]).output().unwrap(),
        2,
    );
    decode(
        fixture.cli().args(["--json", "inspect"]).output().unwrap(),
        2,
    );
    decode(
        fixture
            .cli()
            .args(["--json", "--toc"])
            .arg(&fixture.toc)
            .arg("--game-dir")
            .arg(&fixture.game)
            .arg("doctor")
            .output()
            .unwrap(),
        2,
    );
    let env = decode(
        fixture
            .cli()
            .env("TD2_GAME_DIR", &fixture.game)
            .args(["--json", "doctor"])
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(env["result"]["source"]["discovery"], "environment");
    assert_eq!(env["result"]["index_status"], "index_missing");
    let explicit = decode(
        fixture
            .cli()
            .env("TD2_GAME_DIR", &fixture.work)
            .arg("doctor")
            .arg("--game-dir")
            .arg(&fixture.game)
            .arg("--json")
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(explicit["result"]["source"]["discovery"], "game_dir");
    assert!(!fixture.index.exists());
    assert_eq!(fixture.run(&["stats"], 3)["error"]["code"], "index_missing");
}

#[test]
fn setup_uses_relative_source_and_user_cache_then_reuses_without_writing() {
    let f = Fixture::new();
    let cache = f.base.path().join("user-cache");
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_td2-extract"))
            .current_dir(&f.work)
            .env_remove("TD2_KEYFILE")
            .env("TD2_GAME_DIR", "../demo game \u{6d4b}\u{8bd5}")
            .env("LOCALAPPDATA", &cache)
            .env("HOME", &cache)
            .env("XDG_CACHE_HOME", &cache)
            .args(args)
            .output()
            .unwrap()
    };
    let before = decode(invoke(&["doctor", "--json"]), 0);
    let capabilities = &before["result"]["capabilities"];
    assert_eq!(capabilities["catalog_coverage"], "unknown");
    assert!(capabilities["scan"].is_null() && capabilities["total"].is_null());
    assert!(!cache.exists());

    let setup = invoke(&["setup", "--json"]);
    assert!(String::from_utf8_lossy(&setup.stderr).contains(r#""stage":"index""#));
    let response = decode(setup, 0);
    assert_eq!(response["command"], "setup");
    let ready = &response["result"];
    assert_eq!(ready["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(ready["source"]["discovery"], "environment");
    assert_eq!(ready["previous_index_status"], "index_missing");
    assert_eq!(ready["index_action"], "built");
    assert_eq!(ready["index_status"], "ready");
    assert_eq!(ready["keyfile_loaded"], false);
    assert_eq!(ready["verified_marked_pages"], 0);
    assert_eq!(ready["capabilities"]["catalog_coverage"], "complete");
    assert_eq!(ready["capabilities"]["package_data_checked"], false);
    assert_eq!(ready["capabilities"]["total"]["available_entries"], 4);

    let index = Path::new(ready["source"]["index_path"].as_str().unwrap());
    assert!(
        index
            .canonicalize()
            .unwrap()
            .starts_with(cache.canonicalize().unwrap())
    );
    assert_eq!(&fs::read(index).unwrap()[..8], b"TD2IDX\0\x05");
    let timestamp = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1234567890);
    fs::File::options()
        .write(true)
        .open(index)
        .unwrap()
        .set_modified(timestamp)
        .unwrap();

    let reused = invoke(&["--quiet", "--json", "setup"]);
    assert!(reused.stderr.is_empty());
    let reused = decode(reused, 0);
    assert_eq!(reused["result"]["index_action"], "reused");
    assert_eq!(reused["result"]["previous_index_status"], "ready");
    let doctor = decode(invoke(&["--json", "doctor"]), 0);
    assert_eq!(doctor["result"]["capabilities"], ready["capabilities"]);
    assert_eq!(fs::metadata(index).unwrap().modified().unwrap(), timestamp);
    assert_eq!(fs::read_dir(index.parent().unwrap()).unwrap().count(), 1);
    let output = invoke(&["setup", "--quiet"]);
    assert!(output.status.success() && output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("complete root traversal") && text.contains("reused"));
    assert!(text.contains("eligible for read attempts") && text.contains("not checked by setup"));
}

#[test]
fn setup_reports_recovery_and_rejects_unsafe_or_invalid_sources() {
    let f = Fixture::new();
    td2_archive::synthesis::write_recovered_fixture(
        f.toc.parent().unwrap(),
        &[("demo.bin", b"text")],
    )
    .unwrap();
    let result = f.run(&["setup"], 0);
    let capabilities = &result["result"]["capabilities"];
    assert_eq!(capabilities["catalog_coverage"], "limited");
    assert_eq!(capabilities["scan"]["recovered"], true);
    assert_eq!(capabilities["scan"]["complete"], false);
    assert!(capabilities["total"]["entries"].as_u64().unwrap() > 0);
    assert_eq!(
        f.run(&["doctor"], 0)["result"]["capabilities"],
        *capabilities
    );

    let invalid = f
        .cli()
        .env("TD2_GAME_DIR", &f.game)
        .args(["--toc", "absent", "--json", "setup"])
        .output()
        .unwrap();
    assert_eq!(decode(invalid, 3)["error"]["code"], "source_unavailable");
    let cache = f.game.join("cache");
    let unsafe_path = Command::new(env!("CARGO_BIN_EXE_td2-extract"))
        .current_dir(&f.work)
        .env_remove("TD2_KEYFILE")
        .arg("--game-dir")
        .arg(&f.game)
        .args([
            "--index-dir",
            "../demo game \u{6d4b}\u{8bd5}/cache",
            "--json",
            "setup",
        ])
        .output()
        .unwrap();
    assert_eq!(decode(unsafe_path, 2)["error"]["code"], "unsafe_path");
    assert!(!cache.exists());
}

#[test]
fn filter_page_inspect_and_read_ranges() {
    let fixture = Fixture::new();
    fixture.build();
    let result = fixture.run(
        &[
            "search",
            "text",
            "--prefix",
            r"TEXT\",
            "--ext",
            ".TXT",
            "--exclude",
            "beta",
        ],
        0,
    );
    assert_eq!(result["result"]["total"], 1);
    let hit = &result["result"]["items"][0];
    assert_eq!(hit["path"], "Text/Alpha.txt");
    let id = hit["id"].as_str().unwrap();
    assert!(id.starts_with('@'));
    let inspect = fixture.run(&["inspect", id], 0);
    assert_eq!(inspect["result"]["chunks"][0]["package_id"], 0);
    assert_eq!(inspect["result"]["decoded_size"], 3);
    let page = fixture.run(
        &["search", "--ext", "TXT", "--limit", "1", "--offset", "1"],
        0,
    );
    assert_eq!(page["result"]["total"], 2);
    assert_eq!(page["result"]["items"][0]["path"], "Text/Beta.TXT");
    assert_eq!(
        fixture.run(&["read", id, "--format", "sha256"], 0)["result"]["data"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        fixture.run(
            &["read", "TEXT/alpha.txt", "--offset", "1", "--length", "1"],
            0
        )["result"]["data"],
        "62"
    );
    assert_eq!(
        fixture.run(&["read", "text/beta.txt", "--format", "utf8"], 0)["result"]["data"],
        "\u{4f60}\u{597d}"
    );
    assert_eq!(
        fixture.run(&["read", "raw/blob.bin", "--format", "utf8"], 2)["error"]["code"],
        "invalid_argument"
    );
    assert_eq!(
        fixture.run(&["read", id, "--offset", "4"], 2)["error"]["code"],
        "invalid_argument"
    );
    assert_eq!(
        fixture.run(&["inspect", "nothing"], 4)["error"]["code"],
        "not_found"
    );
    let human = fixture
        .cli()
        .arg("--toc")
        .arg(&fixture.toc)
        .args(["search", "alpha"])
        .output()
        .unwrap();
    assert!(human.status.success());
    assert!(
        String::from_utf8(human.stdout)
            .unwrap()
            .contains("Text/Alpha.txt")
    );
    assert!(!human.stderr.is_empty());
}

#[test]
fn export_manifest_collisions_partial_results_and_images() {
    let fixture = Fixture::new();
    fixture.build();
    let out = fixture.out();
    let dir = out.to_str().unwrap();
    let manifest = fixture.work.join("targets.txt");
    fs::write(
        &manifest,
        "\u{feff}Text/Alpha.txt\r\nraw/blob.bin\r\ntext/alpha.TXT\r\n",
    )
    .unwrap();
    let r = fixture.run(
        &[
            "extract",
            "--manifest",
            "targets.txt",
            "--raw",
            "--out",
            dir,
        ],
        0,
    );
    assert_eq!(r["result"]["written"], 2);
    assert_eq!(r["result"]["duplicates"], 1);
    assert_eq!(fs::read(out.join("raw/blob.bin")).unwrap(), [255, 254, 0]);
    fs::write(out.join("Text/Alpha.txt"), b"keep").unwrap();
    fs::write(&manifest, r#"["Text/Alpha.txt","unknown"]"#).unwrap();
    let r = fixture.run(&["extract", "--manifest", "targets.txt", "--out", dir], 5);
    assert_eq!(r["result"]["failed"], 1);
    assert_eq!(r["result"]["redirected"], 1);
    assert_eq!(fs::read(out.join("Text/Alpha.txt")).unwrap(), b"keep");
    let saved = r["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["error"].is_null())
        .unwrap();
    assert_eq!(
        fs::read(Path::new(saved["output"].as_str().unwrap())).unwrap(),
        b"abc"
    );
    for (format, magic) in [
        ("png", &b"\x89PNG"[..]),
        ("dds", b"DDS "),
        ("tiff", b"II"),
        ("tga", b""),
    ] {
        let r = fixture.run(
            &["extract", "--ext", "dds", "--image", format, "--out", dir],
            0,
        );
        assert_eq!(r["result"]["written"], 1);
        let b = fs::read(out.join(format!("icons/sample.{format}"))).unwrap();
        assert!(b.len() > 8 && b.starts_with(magic));
    }
    let stack = fixture.run(
        &[
            "extract",
            "icons/sample.dds",
            "--stack",
            "--image",
            "png",
            "--out",
            dir,
        ],
        0,
    );
    assert_eq!(stack["result"]["written"], 1);
    fixture.run(
        &[
            "extract",
            "icons/sample.dds",
            "--stack",
            "--layer",
            "1",
            "--image",
            "png",
            "--out",
            dir,
        ],
        2,
    );
    fixture.run(
        &[
            "extract",
            "icons/sample.dds",
            "--stack",
            "--image",
            "dds",
            "--out",
            dir,
        ],
        2,
    );
    let nested = fixture.game.join("not-allowed");
    fixture.run(&["extract", "--all", "--out", nested.to_str().unwrap()], 2);
    assert!(!nested.exists());
    fixture.run(&["extract", "--out", dir], 2);
    fixture.run(&["extract", "--all", "--prefix", "Text", "--out", dir], 2);
}

#[test]
fn stale_missing_package_corrupt_index_and_rebuild() {
    let fixture = Fixture::new();
    fixture.build();
    let package = fixture.toc.with_file_name("sdf-A-0000.sdfdata");
    fs::rename(package, fixture.work.join("absent")).unwrap();
    assert_eq!(fixture.run(&["stats"], 3)["error"]["code"], "index_stale");
    fixture.build();
    let stats = fixture.run(&["stats"], 0);
    assert_eq!(stats["result"]["total"]["missing_entries"], 4);
    assert_eq!(stats["result"]["packages"][0]["entries"], 4);
    assert_eq!(stats["result"]["referenced_missing_packages"], 1);
    assert_eq!(stats["result"]["unreferenced_missing_packages"], 0);
    assert_eq!(stats["result"]["total"]["available_entries"], 0);
    assert_eq!(stats["result"]["total"]["installed_entries"], 0);
    assert_eq!(
        fixture.run(&["search", "--availability", "missing"], 0)["result"]["total"],
        4
    );
    assert_eq!(
        fixture.run(&["read", "Text/Alpha.txt"], 4)["error"]["code"],
        "missing_package"
    );
    let db = fixture.index.join("catalog.td2idx");
    let mut bytes = fs::read(&db).unwrap();
    bytes[18] ^= 1;
    fs::write(&db, bytes).unwrap();
    assert_eq!(fixture.run(&["stats"], 3)["error"]["code"], "index_invalid");
    fixture.build();
    assert_eq!(
        fixture.run(&["doctor"], 0)["result"]["index_status"],
        "ready"
    );
    write_fixture(fixture.toc.parent().unwrap(), &[("new.txt", b"new")]).unwrap();
    assert_eq!(fixture.run(&["stats"], 3)["error"]["code"], "index_stale");
}

#[test]
fn marked_page_queries_distinguish_installation_and_encoding() {
    let f = Fixture::new();
    td2_archive::synthesis::write_marked_fixture(f.toc.parent().unwrap()).unwrap();
    let built = f.run(&["index"], 0);
    assert_eq!(built["result"]["total"]["unsupported_pages"], 1);
    let selected = f.run(
        &[
            "stats",
            "--ext",
            "bin",
            "--prefix",
            "Sample/",
            "--descriptor",
            "direct",
        ],
        0,
    );
    let result = &selected["result"];
    assert_eq!(result["filtered"], true);
    assert_eq!(result["total"]["installed_unsupported_entries"], 1);
    assert_eq!(result["by_extension"]["bin"]["unsupported_pages"], 1);
    assert_eq!(
        result["by_extension"]["bin"]["missing_unsupported_entries"],
        0
    );
    let zero = f.run(&["stats", "--path-state", "inferred"], 0);
    assert_eq!(zero["result"]["total"]["entries"], 0);
    assert_eq!(zero["result"]["scan"]["entries"], 1);
    let query = f.run(&["search", "--availability", "installed-unsupported"], 0);
    let hit = &query["result"]["items"][0];
    assert_eq!(hit["unsupported_pages"], 1);
    assert_eq!(hit["descriptor_partial"], false);
    assert_eq!(hit["descriptor_inferred"], false);
    assert!(hit["path_inferred"].as_array().unwrap().is_empty());
    let id = hit["id"].as_str().unwrap();
    let info = f.run(&["inspect", id], 0);
    let chunk = &info["result"]["unsupported_chunks"][0];
    assert_eq!(chunk["package_id"], 0);
    assert_eq!(chunk["chunk_index"], 1);
    assert_eq!(chunk["page_indices"], serde_json::json!([1]));
    let err = f.run(&["read", id, "--length", "1"], 4);
    assert_eq!(err["error"]["code"], "unsupported_encoding");
    assert!(
        err["error"]["message"]
            .as_str()
            .unwrap()
            .contains("package 0, chunk 1, page 1")
    );
    let out = f.out();
    let exported = f.run(
        &["extract", "--ext", "bin", "--out", out.to_str().unwrap()],
        5,
    );
    assert_eq!(
        exported["result"]["items"][0]["error"]["code"],
        "unsupported_encoding"
    );
    assert_eq!(exported["result"]["items"][0]["unsupported_pages"], 1);
    assert!(!out.join("sample/a.bin").exists());
    fs::rename(
        f.toc.with_file_name("sdf-A-0000.sdfdata"),
        f.work.join("absent"),
    )
    .unwrap();
    f.run(&["index"], 0);
    let stats = f.run(&["stats"], 0);
    let total = &stats["result"]["total"];
    assert_eq!(total["installed_unsupported_entries"], 0);
    assert_eq!(total["missing_unsupported_entries"], 1);
    assert_eq!(total["missing_entries"], 1);
    assert_eq!(total["unsupported_entries"], 1);
    for (availability, expected) in [
        ("installed-unsupported", 0),
        ("missing-unsupported", 1),
        ("unsupported", 1),
        ("available", 0),
        ("installed", 0),
        ("missing", 1),
    ] {
        let result = f.run(
            &["search", "--availability", availability, "--limit", "0"],
            0,
        );
        assert_eq!(result["result"]["total"], expected, "{availability}");
    }
}

#[test]
fn old_index_tag_requires_a_rebuild_without_losing_the_old_file() {
    let f = Fixture::new();
    f.build();
    let db = f.index.join("catalog.td2idx");
    let mut data = fs::read(&db).unwrap();
    assert_eq!(&data[..8], b"TD2IDX\0\x05");
    for version in [3, 4, 6] {
        data[7] = version;
        fs::write(&db, &data).unwrap();
        assert_eq!(
            f.run(&["doctor"], 0)["result"]["index_status"],
            "index_invalid"
        );
        let err = f.run(&["stats"], 3);
        assert_eq!(err["error"]["code"], "index_invalid");
        assert_eq!(f.run(&["setup"], 3)["error"]["code"], "index_invalid");
        assert_eq!(fs::read(&db).unwrap(), data);
        f.build();
        assert_eq!(f.run(&["stats"], 0)["result"]["filtered"], false);
    }
}

#[test]
fn stats_summary_only_omits_the_per_package_table() {
    let f = Fixture::new();
    f.build();
    let mut full = f.run(&["stats", "--ext", "txt"], 0);
    let short = f.run(&["stats", "--summary", "--ext", "txt"], 0);
    let packages = full["result"]
        .as_object_mut()
        .unwrap()
        .remove("packages")
        .unwrap();
    assert_eq!(packages[0]["entries"], 2);
    assert_eq!(short, full);
    assert_eq!(short["result"]["scan"]["entries"], 4);
    assert_eq!(short["result"]["total"]["entries"], 2);
    assert_eq!(short["result"]["by_extension"]["txt"]["entries"], 2);
    assert_eq!(short["result"]["referenced_missing_packages"], 0);
}

// Only synthetic values are used. The marker must stay out of diagnostics,
// stored catalogs and side files, in both JSON and human output.
const MARKER: &str = "SENSITIVE_TEST_LABEL";
const SETTINGS: &str = "SENSITIVE_TEST_LABEL local.json";

fn check_private(bytes: &[u8]) {
    let normalized = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    assert!(!normalized.contains(&MARKER.to_ascii_lowercase()));
    for (byte, count) in [(0xabu8, 24), (0xcdu8, 16), (0xefu8, 24)] {
        assert!(!normalized.contains(&format!("{byte:02x}").repeat(count)));
        assert!(!bytes.windows(count).any(|w| w.iter().all(|&b| b == byte)));
    }
}

fn synthetic_config(key_byte: u8, iv_byte: u8) -> String {
    serde_json::json!({
        "aes_ofb_v37": {
            "key": format!("{key_byte:02x}").repeat(24),
            "iv": format!("{iv_byte:02x}").repeat(16)
        }
    })
    .to_string()
}

impl Fixture {
    fn configured(encoded_toc: bool) -> Self {
        let f = Self::new();
        let parameters = td2_archive::V37Parameters::new(&[0xab; 24], &[0xcd; 16]);
        td2_archive::synthesis::write_v37_fixture(
            f.toc.parent().unwrap(),
            encoded_toc.then_some(&parameters),
            &parameters,
        )
        .unwrap();
        fs::write(f.work.join(SETTINGS), synthetic_config(0xab, 0xcd)).unwrap();
        f
    }

    fn invocation(&self, args: &[&str], env: Option<&str>) -> Output {
        let mut cmd = self.cli();
        if let Some(path) = env {
            cmd.env("TD2_KEYFILE", path);
        }
        let out = cmd.arg("--toc").arg(&self.toc).args(args).output().unwrap();
        check_private(&out.stdout);
        check_private(&out.stderr);
        out
    }

    fn configured_json(&self, args: &[&str], expected: i32) -> Value {
        let mut args = args.to_vec();
        args.push("--json");
        decode(self.invocation(&args, Some(SETTINGS)), expected)
    }
}

#[test]
fn setup_keeps_configuration_explicit_private_and_separate() {
    let f = Fixture::configured(false);
    let plain = f.run(&["setup"], 0);
    let counts = &plain["result"]["capabilities"]["total"];
    assert_eq!(counts["installed_marked_entries"], 1);
    assert_eq!(counts["installed_unsupported_entries"], 1);
    assert_eq!(counts["available_entries"], 0);
    let raw = fs::read(f.index.join("catalog.td2idx")).unwrap();
    let configured = decode(
        f.invocation(&["setup", "--json", "--keyfile", SETTINGS], Some("missing")),
        0,
    );
    assert_eq!(configured["result"]["index_action"], "built");
    assert_eq!(configured["result"]["keyfile_loaded"], true);
    assert_eq!(configured["result"]["toc_parameters_verified"], false);
    assert_eq!(configured["result"]["verified_marked_pages"], 0);
    let counts = &configured["result"]["capabilities"]["total"];
    assert_eq!(counts["installed_marked_entries"], 1);
    assert_eq!(counts["installed_unsupported_entries"], 0);
    assert_eq!(counts["available_entries"], 1);
    let db = f.index.join("catalog-v37.td2idx");
    let bytes = fs::read(&db).unwrap();
    check_private(&bytes);
    assert_eq!(
        f.configured_json(&["setup"], 0)["result"]["index_action"],
        "reused"
    );
    assert_eq!(
        f.configured_json(&["--keyfile", MARKER, "setup"], 1)["error"]["code"],
        "keyfile_io"
    );
    fs::write(f.work.join(SETTINGS), b"{}").unwrap();
    assert_eq!(
        f.configured_json(&["setup"], 2)["error"]["code"],
        "keyfile_invalid"
    );
    assert_eq!(fs::read(&db).unwrap(), bytes);
    assert_eq!(fs::read(f.index.join("catalog.td2idx")).unwrap(), raw);
    assert_eq!(fs::read(f.work.join(SETTINGS)).unwrap(), b"{}");
}

#[test]
fn v37_configured_catalog_read_and_export_verify_different_things() {
    let f = Fixture::configured(true);
    let d = f.configured_json(&["doctor"], 0);
    assert_eq!(d["result"]["keyfile_loaded"], true);
    assert_eq!(d["result"]["toc_parameters_verified"], true);
    assert_eq!(d["result"]["verified_marked_pages"], 0);
    assert_eq!(d["result"]["index_status"], "index_missing");
    assert!(!f.index.exists());
    let human = f.invocation(
        &["doctor", "--keyfile", SETTINGS, "--quiet"],
        Some("missing"),
    );
    assert!(human.status.success() && human.stderr.is_empty());
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(text.contains("verified against the TOC") && text.contains("not checked by doctor"));

    let indexed = f.configured_json(&["index"], 0);
    let index = f.index.join("catalog-v37.td2idx");
    assert_eq!(
        Path::new(indexed["result"]["path"].as_str().unwrap()),
        index
    );
    let stored = fs::read(&index).unwrap();
    check_private(&stored);
    assert!(!f.index.join("catalog.td2idx").exists());
    assert_eq!(indexed["result"]["total"]["marked_entries"], 1);
    assert_eq!(indexed["result"]["total"]["unsupported_pages"], 0);
    let summary = f.configured_json(&["stats", "--summary", "--availability", "marked"], 0);
    let mut full = f.configured_json(&["stats", "--availability", "marked"], 0);
    full["result"].as_object_mut().unwrap().remove("packages");
    assert_eq!(summary, full);
    assert_eq!(summary["result"]["keyfile_loaded"], true);
    assert_eq!(summary["result"]["toc_parameters_verified"], true);
    assert_eq!(summary["result"]["total"]["installed_marked_entries"], 1);
    assert_eq!(summary["result"]["total"]["available_entries"], 1);
    let search = f.configured_json(&["search", "--availability", "installed-marked"], 0);
    let hit = &search["result"]["items"][0];
    assert_eq!(hit["marked_pages"], 1);
    assert_eq!(hit["available"], true);
    let id = hit["id"].as_str().unwrap();
    let detail = f.configured_json(&["inspect", id], 0);
    assert_eq!(
        detail["result"]["marked_chunks"][0]["page_indices"],
        serde_json::json!([1])
    );
    assert_eq!(
        detail["result"]["unsupported_chunks"],
        serde_json::json!([])
    );
    let read = f.configured_json(&["read", id, "--offset", "65536", "--length", "3"], 0);
    assert_eq!(read["result"]["data"], "004141");
    assert_eq!(read["result"]["verified_marked_pages"], 1);
    let exported = f.configured_json(&["extract", id, "--raw", "--out", "out"], 0);
    assert_eq!(exported["result"]["items"][0]["verified_marked_pages"], 1);
    let bytes = fs::read(f.work.join("out/sample/a.bin")).unwrap();
    assert_eq!(bytes.len(), 131073);
    assert_eq!(bytes[0], b'X');
    assert!(bytes[1..65537].iter().all(|b| *b == 0));
    assert!(bytes[65537..].iter().all(|b| *b == b'A'));

    fs::write(f.work.join(SETTINGS), synthetic_config(0xef, 0xcd)).unwrap();
    for action in ["doctor", "stats", "index", "setup"] {
        let err = f.configured_json(&[action], 4);
        assert_eq!(err["error"]["code"], "parameter_mismatch");
        assert_eq!(fs::read(&index).unwrap(), stored);
    }
    assert_eq!(fs::read_dir(&f.index).unwrap().count(), 1);
}

#[test]
fn v37_plain_toc_does_not_verify_pages_or_share_the_default_index() {
    let f = Fixture::configured(false);
    let plain = f.run(&["index"], 0);
    assert_eq!(plain["result"]["total"]["unsupported_pages"], 1);
    let db = f.index.join("catalog.td2idx");
    let original = fs::read(&db).unwrap();
    assert_eq!(
        f.configured_json(&["stats"], 3)["error"]["code"],
        "index_missing"
    );
    f.configured_json(&["index"], 0);
    let d = f.configured_json(&["doctor"], 0);
    assert_eq!(d["result"]["index_status"], "ready");
    assert_eq!(d["result"]["keyfile_loaded"], true);
    assert_eq!(d["result"]["toc_parameters_verified"], false);
    assert_eq!(d["result"]["verified_marked_pages"], 0);
    assert_eq!(
        f.run(&["read", "sample/a.bin"], 4)["error"]["code"],
        "unsupported_encoding"
    );
    assert_eq!(
        f.configured_json(&["read", "sample/a.bin"], 0)["result"]["verified_marked_pages"],
        1
    );
    fs::write(f.work.join(SETTINGS), synthetic_config(0xef, 0xcd)).unwrap();
    let err = f.configured_json(&["read", "sample/a.bin", "--length", "1"], 4);
    assert_eq!(err["error"]["code"], "parameter_mismatch");
    let failed = f.configured_json(&["extract", "--all", "--out", "out"], 5);
    assert_eq!(failed["error"]["code"], "partial_failure");
    assert_eq!(
        failed["result"]["items"][0]["error"]["code"],
        "parameter_mismatch"
    );
    assert!(!f.work.join("out/sample/a.bin").exists());
    assert_eq!(fs::read(db).unwrap(), original);
    assert_eq!(fs::read_dir(&f.index).unwrap().count(), 2);
}

#[test]
fn configuration_is_explicit_private_and_never_falls_back() {
    let f = Fixture::new();
    let path = f.work.join(SETTINGS);
    let config = synthetic_config(0xab, 0xcd);
    fs::write(&path, &config).unwrap();
    fs::write(f.work.join("external-keys.json"), &config).unwrap();
    let no_config = f
        .cli()
        .env("EXTERNAL_KEYFILE", SETTINGS)
        .arg("--toc")
        .arg(&f.toc)
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    assert_eq!(decode(no_config, 0)["result"]["keyfile_loaded"], false);
    let missing = f.configured_json(&["--keyfile", MARKER, "doctor"], 1);
    assert_eq!(missing["error"]["code"], "keyfile_io");
    let direct = f.invocation(&["--keyfile", SETTINGS, "doctor", "--json"], None);
    assert_eq!(decode(direct, 0)["result"]["keyfile_loaded"], true);
    let unknown = format!("--key={MARKER}");
    let second_flag = format!("--keyfile={MARKER}");
    for args in [
        vec!["doctor", &unknown],
        vec!["doctor", "--keyfile", SETTINGS, "--keyfile", MARKER],
        vec!["--keyfile", SETTINGS, "doctor", &second_flag],
        vec!["search", "--limit", MARKER],
    ] {
        let human = f.invocation(&args, None);
        assert_eq!(human.status.code(), Some(2));
        assert!(human.stdout.is_empty() && !human.stderr.is_empty());
        let err = f.configured_json(&args, 2);
        assert_eq!(err["error"]["code"], "invalid_argument");
    }
    for invalid in [
        format!(r#"{{"{MARKER}":"{MARKER}"}}"#),
        format!(r#"{{"aes_ofb_v37":"{MARKER}"}}"#),
        synthetic_config(0, 0),
        MARKER.repeat(8192),
    ] {
        fs::write(&path, invalid).unwrap();
        let err = f.configured_json(&["index"], 2);
        assert_eq!(err["error"]["code"], "keyfile_invalid");
        let human = f.invocation(&["doctor"], Some(SETTINGS));
        assert_eq!(human.status.code(), Some(2));
        assert!(human.stdout.is_empty() && !human.stderr.is_empty());
    }
    assert!(!f.index.exists());
    fs::write(&path, &config).unwrap();
    for args in [
        vec!["extract", "--manifest", SETTINGS, "--out", "out"],
        vec!["extract", "--all", "--out", SETTINGS],
        vec!["path-evidence", "--reference-toc", SETTINGS],
    ] {
        let err = f.configured_json(&args, 2);
        assert_eq!(err["error"]["code"], "invalid_argument");
    }
    f.build();
    let err = f.invocation(
        &["extract", "--manifest", SETTINGS, "--out", "out", "--json"],
        None,
    );
    assert_eq!(decode(err, 2)["error"]["code"], "invalid_argument");
    assert_eq!(fs::read_to_string(path).unwrap(), config);
}

#[test]
fn keyfile_does_not_double_as_a_source_or_cache_path() {
    let f = Fixture::new();
    let path = f.work.join(SETTINGS);
    fs::write(&path, synthetic_config(0xab, 0)).unwrap();
    let checked = f.configured_json(&["doctor"], 0);
    assert_eq!(checked["result"]["keyfile_loaded"], true);
    for arg in ["--toc", "--index-dir", "--game-dir"] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_td2-extract"));
        cmd.current_dir(&f.work)
            .env_remove("TD2_GAME_DIR")
            .env("TD2_KEYFILE", &path)
            .args(["--json", arg, SETTINGS, "doctor"]);
        if arg == "--index-dir" {
            cmd.arg("--toc").arg(&f.toc);
        }
        let out = cmd.output().unwrap();
        check_private(&out.stdout);
        check_private(&out.stderr);
        assert_eq!(decode(out, 2)["error"]["code"], "invalid_argument");
    }
    assert!(!f.index.exists());
}

#[test]
fn directory_hints_skip_complete_configured_catalogs() {
    let f = Fixture::configured(true);
    f.configured_json(&["index"], 0);
    let reference = write_fixture(
        &f.base.path().join("hint-example"),
        &[("example/a.bin", b"demo")],
    )
    .unwrap();
    let response = f.configured_json(
        &[
            "path-evidence",
            "--directory-hints",
            "--reference-toc",
            reference.to_str().unwrap(),
            "--limit",
            "0",
        ],
        0,
    );
    let summary = &response["result"]["directory_hints"];
    assert_eq!(summary["files_read"], 0);
    assert_eq!(summary["groups"], serde_json::json!([]));
    assert_eq!(response["result"]["total"], 0);
}
