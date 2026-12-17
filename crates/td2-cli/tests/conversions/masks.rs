//! No independent reference file supplies the texture name in these tests.
//! The synthetic DEFLATE dictionary also erases the extension dot.
use super::{Fixture, Path, Value, bytes, dds, fs, material, receipt, write_fixture};
use td2_archive::synthesis::write_recovered_fixture_with_dictionary;

const NAME: &str = "area/set/maps/green-light-MASKING.dds";
const ALIAS: &str = "area/set/maps/green-light-MXSXING.dds";
const BAD: &str = "area/set/maps/other-light-MASKING.dds";
const KEY: &str = "maps/green-light-MASKING.dds";

fn setup(bindings: &[(&str, &str)], duplicate: bool) -> Fixture {
    let f = Fixture::new();
    let data = dds();
    let doc = material(None, bindings);
    let mut records = vec![
        ("anchors/a.bin", &b"one"[..]),
        ("anchors/b.bin", &b"two"[..]),
        (KEY, &data),
        ("maps/other-light-MASKING.dds", b"not DDS"),
        ("source.mmaterial", &doc),
    ];
    if duplicate {
        records.push((KEY, &data));
    }
    write_recovered_fixture_with_dictionary(f.toc.parent().unwrap(), &records, b"MASKING.")
        .unwrap();
    f.run(&["setup"], 0);
    f
}

fn extract(f: &Fixture, extra: &[(&str, &[u8])], status: i32) -> Value {
    let mut reference = vec![
        ("area/set/anchors/a.bin", &b"one"[..]),
        ("area/set/anchors/b.bin", &b"two"[..]),
    ];
    reference.extend_from_slice(extra);
    let toc = write_fixture(&f.work.join("independent"), &reference).unwrap();
    let result = f.run(
        &[
            "extract",
            "--ext",
            "mmaterial",
            "--material",
            "--image",
            "dds",
            "--reference-toc",
            toc.to_str().unwrap(),
            "-o",
            "out",
        ],
        status,
    );
    receipt(&result["result"]["items"][0])["slots"].clone()
}

#[test]
fn direct_declaration_requires_valid_dds_and_keeps_incomplete_path_separate() {
    let f = setup(
        &[
            ("leaf", NAME),
            ("again", NAME),
            ("bad", BAD),
            ("wrong folder", "area/set/data/green-light-MASKING.dds"),
        ],
        false,
    );
    let index = f.index.join("catalog.td2idx");
    let before = fs::read(&index).unwrap();
    let slots = extract(&f, &[], 5);
    let ok = &slots[0];
    assert_eq!(ok["resolution"], "material_mask", "{slots}");
    assert_eq!(ok["candidate_path"], NAME);
    assert_eq!(ok["mask_evidence"]["dds_validated"], true);
    assert_eq!(ok["mask_evidence"]["anchors"], 2);
    assert_eq!(ok["mask_evidence"]["content_matches"], 2);
    assert_eq!(ok["mask_evidence"]["prefix"], "area/");
    assert!(ok["reference"].is_null());
    assert!(ok["target"]["path"].as_str().unwrap().ends_with("?dds"));
    assert_eq!(ok["target"]["path_complete"], false);
    let name = format!("{}.dds", ok["target"]["id"].as_str().unwrap());
    assert!(Path::new(ok["output"].as_str().unwrap()).ends_with(name));
    assert_eq!(bytes(ok), dds());
    assert_eq!(slots[1]["reused"], true);
    assert_eq!(slots[1]["mask_evidence"]["dds_validated"], true);
    assert_eq!(slots[2]["mask_evidence"]["dds_validated"], false);
    assert!(slots[2]["output"].is_null());
    assert!(slots[2]["error"].is_object());
    assert_eq!(slots[3]["error"]["code"], "not_found");
    assert_eq!(f.run(&["inspect", NAME], 4)["error"]["code"], "not_found");
    assert_eq!(fs::read(index).unwrap(), before);
}

#[test]
fn ambiguity_in_either_direction_and_conflicting_external_copies_block_export() {
    let f = setup(&[("one", NAME), ("two", ALIAS)], false);
    let slots = extract(&f, &[], 5);
    for slot in slots.as_array().unwrap() {
        assert_eq!(slot["error"]["code"], "ambiguous_target", "{slots}");
        assert_eq!(slot["candidate_count"], 1);
        assert!(slot["output"].is_null());
    }
    let f = setup(&[("one", NAME)], true);
    let slots = extract(&f, &[], 5);
    assert_eq!(slots[0]["error"]["code"], "ambiguous_target", "{slots}");
    assert_eq!(slots[0]["candidate_count"], 2);
    let f = setup(&[("one", NAME)], false);
    let mut conflicting = dds();
    conflicting[128] ^= 1;
    let slots = extract(&f, &[(NAME, &conflicting)], 5);
    assert_eq!(slots[0]["error"]["code"], "not_found");
    assert!(slots[0]["output"].is_null());
    let slots = extract(&f, &[(NAME, &dds()), (NAME, &dds())], 5);
    assert_eq!(slots[0]["error"]["code"], "not_found");
    assert!(slots[0]["output"].is_null());
}
