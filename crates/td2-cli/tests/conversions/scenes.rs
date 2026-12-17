//! Integration with synthetic inputs shared with the standalone decoders.
#[path = "../../../td2-model/tests/common/mod.rs"]
mod model;
#[path = "../../../td2-animation/tests/common/mod.rs"]
mod motion;

use super::{
    Cancellation, Catalog, Error, Export, ExportFormat, Selection, Source, Task, Value, bytes, dds,
    discover, fixture, fs,
};
use serde_json::json;
use td2_core::SceneFormat;

const GRAPH: &[u8] = br#"{
    nodesById = {
      [13] = { type = "prefab:MeshSkinned", MeshName = "triangle", ModelFile = F"demo/test.mmb", ShaderFile = F"paint.mshader" },
      [41] = { type = "native:Constant", valueType = "texture", value = F"texture.dds" },
      [44] = { type = "native:Constant", valueType = "texture", value = F"extra.dds" },
    },
    connectionsById = { [0] = 41 0 13 9133, [1] = 44 0 13 9101 },
}"#;

const SHADER: &[u8] = b"MR_Sampler2D Color : MR_Texture0 {\n} <pinId = 133>;\nMR_Sampler2D Mask : MR_Texture1 {\n} <pinId = 101>;\n";

fn glb(bytes: &[u8]) -> (Value, &[u8]) {
    let size =
        |start: usize| u32::from_le_bytes(bytes[start..start + 4].try_into().unwrap()) as usize;
    assert_eq!(&bytes[..4], b"glTF");
    assert_eq!(size(4), 2);
    assert_eq!(size(8), bytes.len());
    let end = 20 + size(12);
    assert!(end.is_multiple_of(4));
    assert_eq!(&bytes[16..20], b"JSON");
    let doc: Value = serde_json::from_slice(&bytes[20..end]).unwrap();
    assert_eq!(doc["asset"]["version"], "2.0");
    assert!(doc["buffers"][0].get("uri").is_none());
    let n = doc["buffers"][0]["byteLength"].as_u64().unwrap() as usize;
    assert_eq!(size(end), n.next_multiple_of(4));
    assert_eq!(&bytes[end + 4..end + 8], b"BIN\0");
    assert_eq!(bytes.len(), end + 8 + size(end));
    assert!(bytes[end + 8 + n..].iter().all(|&b| b == 0));
    for view in doc["bufferViews"].as_array().unwrap() {
        let start = view["byteOffset"].as_u64().unwrap() as usize;
        let length = view["byteLength"].as_u64().unwrap() as usize;
        assert!(start.is_multiple_of(4) && start + length <= n);
    }
    (doc, &bytes[end + 8..end + 8 + n])
}

fn floats(doc: &Value, data: &[u8], index: &Value) -> Vec<f32> {
    let accessor = &doc["accessors"][index.as_u64().unwrap() as usize];
    let view = &doc["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize];
    let start = view["byteOffset"].as_u64().unwrap() as usize;
    let n = view["byteLength"].as_u64().unwrap() as usize;
    assert_eq!(accessor["componentType"], 5126);
    data[start..start + n]
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(f32::from_le_bytes)
        .collect()
}

#[test]
fn model_with_animation_and_graph_has_checked_bindings_and_portable_textures() {
    let m = model::triangle();
    let c = motion::clip();
    let f = fixture(&[
        ("demo/test.mmb", &m),
        ("turn.anim", &c),
        ("objects/test.mgraphobject", GRAPH),
        ("paint.mshader", SHADER),
        ("texture.dds", &dds()),
        ("extra.dds", &dds()),
    ]);
    let inspect = f.run(&["inspect", "demo/test.mmb", "--model"], 0);
    assert_eq!(inspect["result"]["model"]["bones"], 1);
    assert_eq!(inspect["result"]["model"]["lods"][0]["triangles"], 1);
    let read = f.run(&["inspect", "turn.anim", "--animation"], 0);
    assert_eq!(read["result"]["animation"]["frame_count"], 2);
    let run = || {
        f.run(
            &[
                "extract",
                "demo/test.mmb",
                "--model",
                "glb",
                "--with-animation",
                "turn.anim",
                "--textures",
                "--raw",
                "-o",
                "out",
            ],
            0,
        )
    };
    let r = run();
    let items = &r["result"]["items"];
    assert_eq!(items[0]["kind"], "model");
    assert_eq!(items[0]["format"], "glb");
    assert_eq!(
        items[0]["scene"]["model_reference"]["target"]["id"],
        items[0]["id"]
    );
    assert_eq!(items[0]["scene"]["images"], 1);
    assert_eq!(
        items[0]["scene"]["materials"][0]["slots"][1]["sampler"],
        "Mask"
    );
    assert_eq!(bytes(&items[1]), m);
    let encoded = bytes(&items[0]);
    let (doc, data) = glb(&encoded);
    assert_eq!(doc["skins"][0]["joints"], json!([0]));
    assert_eq!(doc["nodes"][1]["skin"], 0);
    assert_eq!(doc["nodes"][0]["name"], "root");
    assert!(doc["nodes"][0].get("matrix").is_none());
    let inverse = floats(&doc, data, &doc["skins"][0]["inverseBindMatrices"]);
    assert_eq!(
        inverse,
        (0..16)
            .map(|i| if i % 5 == 0 { 1. } else { 0. })
            .collect::<Vec<_>>()
    );
    let attrs = &doc["meshes"][0]["primitives"][0]["attributes"];
    assert_eq!(
        floats(&doc, data, &attrs["POSITION"]),
        [0., 0., 0., 1., 0., 0., 0., 1., 0.]
    );
    assert_eq!(
        floats(&doc, data, &attrs["WEIGHTS_0"]),
        [1., 0., 0., 0.].repeat(3)
    );
    let anim = &doc["animations"][0];
    assert_eq!(anim["channels"][0]["target"]["node"], 0);
    assert_eq!(floats(&doc, data, &anim["samplers"][0]["input"]), [0., 0.5]);
    assert_eq!(
        floats(&doc, data, &anim["samplers"][0]["output"]),
        [0., 0., 0., 0.5, 0., 0.]
    );
    assert_eq!(
        floats(&doc, data, &anim["samplers"][1]["output"]),
        [0., 0., 0., 1., 0., 0., 1., 0.]
    );
    assert_eq!(
        doc["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]["index"],
        0
    );
    let view = doc["images"][0]["bufferView"].as_u64().unwrap() as usize;
    let start = doc["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize;
    assert_eq!(&data[start..start + 8], b"\x89PNG\r\n\x1a\n");
    let again = run();
    assert_eq!(again["result"]["items"][0]["redirected"], true);
    assert_eq!(encoded, bytes(&again["result"]["items"][0]));
}

#[test]
fn animation_alone_or_with_model_uses_one_data_uri_and_direct_id_probe() {
    let f = fixture(&[
        ("odd.bin", &motion::clip()),
        ("mesh.mmb", &model::triangle()),
    ]);
    let listing = f.run(&["search", "--ext", "bin"], 0);
    let id = listing["result"]["items"][0]["id"].as_str().unwrap();
    for paired in [false, true] {
        let mut args = vec!["extract", id, "--animation", "gltf", "-o", "out"];
        if paired {
            args.extend(["--skeleton", "mesh.mmb"]);
        }
        let r = f.run(&args, 0);
        let item = &r["result"]["items"][0];
        assert_eq!(item["kind"], "animation");
        let doc: Value = serde_json::from_slice(&bytes(item)).unwrap();
        assert!(
            doc["buffers"][0]["uri"]
                .as_str()
                .unwrap()
                .starts_with("data:application/octet-stream;base64,")
        );
        assert_eq!(
            doc["animations"][0]["channels"].as_array().unwrap().len(),
            2
        );
        assert_eq!(doc.get("skins").is_some(), paired);
        assert_eq!(doc.get("meshes").is_some(), paired);
    }
    assert_eq!(fs::read_dir(f.work.join("out")).unwrap().count(), 2);
}

#[test]
fn mismatched_graph_is_not_applied_and_wrong_bone_or_lod_keeps_raw() {
    let mut motion = motion::clip();
    let pos = motion.windows(4).position(|b| b == b"root").unwrap();
    motion[pos..pos + 4].copy_from_slice(b"head");
    let triangle = model::triangle();
    let f = fixture(&[
        ("demo/test.mmb", &triangle),
        ("second.mmb", &triangle),
        ("wrong.anim", &motion),
        ("objects/other.mgraphobject", GRAPH),
    ]);
    let partial = f.run(
        &[
            "extract",
            "second.mmb",
            "--model",
            "glb",
            "--graph",
            "objects/other.mgraphobject",
            "-o",
            "g",
        ],
        5,
    );
    let item = &partial["result"]["items"][0];
    assert_eq!(item["error"]["code"], "scene_incomplete");
    assert!(glb(&bytes(item)).0.get("materials").is_none());
    assert!(
        item["scene"]["issues"][0]["message"]
            .as_str()
            .unwrap()
            .contains("different model")
    );
    for (flags, code) in [
        (["--with-animation", "wrong.anim"], "animation_mismatch"),
        (["--lod", "5"], "scene_invalid"),
        (["--with-animation", "missing.anim"], "not_found"),
    ] {
        let mut args = vec![
            "extract",
            "second.mmb",
            "--model",
            "glb",
            "--raw",
            "-o",
            "raw",
        ];
        args.extend(flags);
        let r = f.run(&args, 5);
        let items = &r["result"]["items"];
        assert_eq!(items[0]["error"]["code"], code);
        assert!(items[0]["output"].is_null());
        assert_eq!(bytes(&items[1]), triangle);
    }
}

#[test]
fn parts_remain_separate_from_the_bound_skeleton() {
    let f = fixture(&[
        ("test.mmb", &model::triangle()),
        ("turn.anim", &motion::clip_with_part()),
    ]);
    let r = f.run(
        &[
            "extract",
            "turn.anim",
            "--animation",
            "glb",
            "--skeleton",
            "test.mmb",
            "-o",
            "out",
        ],
        0,
    );
    let item = &r["result"]["items"][0];
    assert_eq!(item["scene"]["animation"]["parts"], 1);
    assert_eq!(item["scene"]["animation"]["part_tracks"], 1);
    let data = bytes(item);
    let (doc, _) = glb(&data);
    assert_eq!(doc["skins"][0]["joints"], json!([0]));
    assert_eq!(doc["scenes"][0]["nodes"], json!([0, 1, 2]));
    assert_eq!(doc["nodes"][2]["extras"]["attachment"], "root");
    assert_eq!(doc["nodes"][2]["extras"]["labels"], json!(["crate"]));
    assert_eq!(doc["nodes"][2]["children"], json!([3]));
    assert_eq!(doc["nodes"][3]["name"], "prop");
    assert_eq!(doc["animations"][0]["channels"][2]["target"]["node"], 3);
}

#[test]
fn scene_cancellation_checks_before_publishing() {
    let f = fixture(&[
        ("example.mmb", &model::triangle()),
        ("turn.anim", &motion::clip()),
    ]);
    let source = discover(&Source {
        toc: Some(f.toc.clone()),
        index_dir: Some(f.index.clone()),
        ..Source::default()
    })
    .unwrap();
    let cat = Catalog::open(&source, &Task::default()).unwrap();
    assert_eq!(
        cat.model("example.mmb", &Task::default())
            .unwrap()
            .bones
            .len(),
        1
    );
    assert_eq!(
        cat.animation("turn.anim", &Task::default())
            .unwrap()
            .tracks
            .len(),
        1
    );
    for stage in [
        "model_decode",
        "graph_index",
        "scene_geometry",
        "scene_write",
    ] {
        let cancel = Cancellation::default();
        let task = Task {
            cancel: cancel.clone(),
            progress: &|p| {
                if p.stage == stage && (stage != "scene_write" || p.done != 0) {
                    cancel.cancel();
                }
            },
        };
        let options = Export {
            selection: Selection::Targets(vec!["example.mmb".into()]),
            out: f.out(),
            format: ExportFormat::Model(SceneFormat::Gltf),
            surface: Default::default(),
        };
        assert!(matches!(
            cat.extract(&options, &task),
            Err(Error::Cancelled)
        ));
        assert_eq!(fs::read_dir(f.out()).unwrap().count(), 0);
    }
}

#[test]
fn implicit_graph_ambiguity_and_missing_textures_retain_geometry() {
    let f = fixture(&[
        ("demo/test.mmb", &model::triangle()),
        ("a/test.mgraphobject", GRAPH),
        ("b/test.mgraphobject", GRAPH),
        ("paint.mshader", SHADER),
    ]);
    let r = f.run(
        &["extract", "demo/test.mmb", "--model", "glb", "-o", "out"],
        0,
    );
    let item = &r["result"]["items"][0];
    assert_eq!(item["scene"]["graph_candidates"], 2);
    assert!(item["scene"]["graph"].is_null());
    assert!(glb(&bytes(item)).0.get("materials").is_none());
    let r = f.run(
        &[
            "extract",
            "demo/test.mmb",
            "--model",
            "glb",
            "--graph",
            "a/test.mgraphobject",
            "--textures",
            "-o",
            "out",
        ],
        5,
    );
    let item = &r["result"]["items"][0];
    assert_eq!(item["error"]["code"], "scene_incomplete");
    let material = &item["scene"]["materials"][0];
    assert_eq!(material["slots"][0]["error"]["code"], "not_found");
    let doc = glb(&bytes(item)).0;
    assert_eq!(
        doc["materials"][0]["extras"]["slots"][0]["path"],
        "texture.dds"
    );
    assert!(doc.get("images").is_none());
    assert_eq!(
        doc["materials"][0]["pbrMetallicRoughness"]["metallicFactor"],
        0.0
    );
}

#[test]
fn invalid_scene_options_and_bad_inputs() {
    let f = fixture(&[("bad.mmb", b"MMB"), ("bad.anim", b"ANIM")]);
    for extra in [
        &["--model", "glb", "--animation", "gltf"][..],
        &["--model", "glb", "--image", "png"],
        &["--animation", "glb", "--graph", "g"],
        &["--animation", "glb", "--textures"],
        &["--model", "glb", "--skeleton", "s"],
        &["--model", "glb", "--mip", "2"],
        &["--with-animation", "a"],
        &["--lod", "0"],
    ] {
        let mut args = vec!["extract", "--all", "-o", "bad"];
        args.extend(extra);
        assert_eq!(f.run(&args, 2)["error"]["code"], "invalid_argument");
    }
    assert!(!f.work.join("bad").exists());
    for (input, kind) in [("bad.mmb", "--model"), ("bad.anim", "--animation")] {
        let result = f.run(&["extract", input, kind, "glb", "--raw", "-o", "result"], 5);
        assert_eq!(result["result"]["failed"], 1);
        assert_eq!(result["result"]["written"], 1);
        assert_eq!(result["result"]["items"][1]["kind"], "raw");
    }
}
