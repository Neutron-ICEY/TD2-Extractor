//! glTF 2.0 §§3.5–3.11. Joint nodes occupy the first N indices in source
//! order. Never insert a mesh, non-joint root or dummy bone into that range.

use super::{SceneFormat, SceneReport, binary::Buffer};
use crate::{Animation, Bone, Error, Mesh, Model, Result, Task};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
};

pub(crate) struct Scene<'a> {
    pub model: Option<&'a Model>,
    pub meshes: Vec<&'a Mesh>,
    pub animation: Option<&'a Animation>,
    pub mapping: Vec<usize>,
    pub images: Vec<Vec<u8>>,
}

fn unit<const N: usize>(v: [f32; N]) -> [f32; N] {
    // Zero or non-finite vectors yield non-finite results, rejected by the
    // accessor or node checks before any document is written.
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.map(|x| x / len)
}

fn node(
    name: &str,
    t: Option<[f32; 3]>,
    r: Option<[f32; 4]>,
    s: Option<[f32; 3]>,
) -> Result<Value> {
    let mut node = json!({"name": name});
    if let Some(t) = t {
        if !t.iter().all(|x| x.is_finite()) {
            return Err(Error::Scene("invalid node translation"));
        }
        node["translation"] = json!(t);
    }
    if let Some(r) = r {
        let q = unit(r);
        if !q.iter().all(|x| x.is_finite()) {
            return Err(Error::Scene("invalid node rotation"));
        }
        node["rotation"] = json!(q);
    }
    if let Some(s) = s {
        if !s.iter().all(|x| x.is_finite()) {
            return Err(Error::Scene("invalid node scale"));
        }
        node["scale"] = json!(s);
    }
    Ok(node)
}

fn hierarchy(nodes: &mut [Value], parents: &[Option<usize>]) -> Result<Vec<usize>> {
    let mut children = vec![Vec::new(); nodes.len()];
    let mut roots = Vec::new();
    for (i, parent) in parents.iter().enumerate() {
        if let Some(p) = parent {
            children
                .get_mut(*p)
                .ok_or(Error::Scene("parent index"))?
                .push(i);
        } else {
            roots.push(i);
        }
    }
    let mut pending = roots.clone();
    let mut reached = 0;
    while let Some(i) = pending.pop() {
        reached += 1;
        if !children[i].is_empty() {
            pending.extend_from_slice(&children[i]);
            nodes[i]["children"] = json!(children[i]);
        }
    }
    if reached != nodes.len() {
        return Err(Error::Scene("cycle in node hierarchy"));
    }
    Ok(roots)
}

// Keep source-specific palette differences exactly, including small changes
// between two meshes sharing the same joint names. The global joint order is
// fixed, so two palettes can share a skin if their effective matrices match.
type MatrixChanges = Vec<(u16, [u32; 16])>;

fn changes(mesh: &Mesh, bones: &[Bone]) -> Result<MatrixChanges> {
    let mut result = Vec::new();
    for &(i, matrix) in mesh.palette.iter() {
        let base = bones
            .get(usize::from(i))
            .ok_or(Error::Scene("palette index"))?;
        let bits = matrix.map(f32::to_bits);
        if bits != base.inverse_bind.map(f32::to_bits) {
            result.push((i, bits));
        }
    }
    result.sort_unstable_by_key(|&(i, _)| i);
    Ok(result)
}

fn skin(
    buffer: &mut Buffer,
    bones: &[Bone],
    changes: &MatrixChanges,
    root: usize,
    task: &Task<'_>,
) -> Result<Value> {
    if bones.is_empty() {
        return Err(Error::Scene("skin has no joints"));
    }
    let mut values: Vec<_> = bones.iter().map(|b| b.inverse_bind).collect();
    for &(i, matrix) in changes {
        values[usize::from(i)] = matrix.map(f32::from_bits);
    }
    if values
        .iter()
        .any(|m| m[3] != 0.0 || m[7] != 0.0 || m[11] != 0.0 || m[15] != 1.0)
    {
        return Err(Error::Scene("non-affine inverse bind matrix"));
    }
    let matrices = buffer.floats(values.into_iter(), false, false, task)?;
    Ok(
        json!({"joints":(0..bones.len()).collect::<Vec<_>>(),"skeleton":root,"inverseBindMatrices":matrices}),
    )
}

fn influences(
    buffer: &mut Buffer,
    attrs: &mut Value,
    mesh: &Mesh,
    bones: usize,
    task: &Task<'_>,
) -> Result<()> {
    if mesh.weights.is_empty() && mesh.joints.is_empty() {
        return Ok(());
    }
    let count = mesh.positions.len();
    if mesh.weights.len() != count || mesh.joints.len() != count {
        return Err(Error::Scene("skin attribute count"));
    }
    let mut sets = 1;
    for (i, (ids, weights)) in mesh.joints.iter().zip(&mesh.weights).enumerate() {
        if i % 16384 == 0 {
            task.cancel.check()?;
        }
        let sum = weights.iter().sum::<f32>();
        if !sum.is_finite() || sum <= 0.0 {
            return Err(Error::Scene("invalid weight sum"));
        }
        for (k, &w) in weights.iter().enumerate() {
            if w == 0.0 {
                continue;
            }
            if w < 0.0
                || ids[k] as usize >= bones
                || (0..k).any(|j| ids[j] == ids[k] && weights[j] > 0.0)
            {
                return Err(Error::Scene("invalid or repeated joint influence"));
            }
            if k >= 4 {
                sets = 2;
            }
        }
    }
    for set in 0..sets {
        let first = 4 * set;
        let joints = mesh.joints.iter().zip(&mesh.weights).map(|(ids, w)| {
            std::array::from_fn(|k| {
                if w[first + k] == 0.0 {
                    0
                } else {
                    ids[first + k]
                }
            })
        });
        let weights = mesh.weights.iter().map(|w| {
            let sum = w.iter().sum::<f32>();
            std::array::from_fn::<_, 4, _>(|k| w[first + k] / sum)
        });
        attrs[format!("JOINTS_{set}")] = json!(buffer.joints(joints, task)?);
        attrs[format!("WEIGHTS_{set}")] = json!(buffer.floats(weights, true, false, task)?);
    }
    Ok(())
}

fn geometry(
    buffer: &mut Buffer,
    mesh: &Mesh,
    bones: usize,
    material: Option<usize>,
    task: &Task<'_>,
) -> Result<Value> {
    let count = mesh.positions.len();
    let mut attrs =
        json!({"POSITION":buffer.floats(mesh.positions.iter().copied(),true,true,task)?});
    if !mesh.normals.is_empty() {
        if mesh.normals.len() != count {
            return Err(Error::Scene("normal count"));
        }
        attrs["NORMAL"] =
            json!(buffer.floats(mesh.normals.iter().copied().map(unit), true, false, task)?);
    }
    for (i, uvs) in mesh.uvs.iter().enumerate() {
        if uvs.len() != count {
            return Err(Error::Scene("texture coordinate count"));
        }
        attrs[format!("TEXCOORD_{i}")] =
            json!(buffer.floats(uvs.iter().copied(), true, false, task)?);
    }
    for (i, colors) in mesh.colors.iter().enumerate() {
        if colors.len() != count {
            return Err(Error::Scene("vertex color count"));
        }
        // These bytes may be masks. Do not multiply the glTF base color by them.
        attrs[format!("_TD2_COLOR_{i}")] = json!(buffer.bytes4(colors, task)?);
    }
    influences(buffer, &mut attrs, mesh, bones, task)?;
    let mut primitive =
        json!({"mode":4,"attributes":attrs,"indices":buffer.indices(&mesh.indices,count,task)?});
    if let Some(index) = material {
        primitive["material"] = json!(index);
    }
    Ok(json!({"name":mesh.name,"extras":{"lod":mesh.lod},"primitives":[primitive]}))
}

fn materials(
    buffer: &mut Buffer,
    doc: &mut Value,
    report: &SceneReport,
    images: Vec<Vec<u8>>,
    task: &Task<'_>,
) -> Result<()> {
    if !images.is_empty() {
        let mut views = Vec::new();
        let mut textures = Vec::new();
        for (i, png) in images.into_iter().enumerate() {
            task.cancel.check()?;
            views.push(json!({"mimeType":"image/png","bufferView":buffer.image(&png)?}));
            textures.push(json!({"source":i}));
        }
        doc["images"] = Value::Array(views);
        doc["textures"] = Value::Array(textures);
    }
    let mut items = Vec::new();
    for m in &report.materials {
        let slots = m.slots.iter().map(|s| json!({
            "pin":s.pin, "source":s.source_node, "sampler":s.sampler, "path":s.dependency.path,
            "id":s.dependency.target.as_ref().map(|i|&i.id), "resolution":s.dependency.resolution
        })).collect::<Vec<_>>();
        let mut mat = json!({
            "name": m.mesh,
            "pbrMetallicRoughness": {"metallicFactor":0.0, "roughnessFactor":1.0},
            "extras":{
                "node":m.node, "model":m.model_file, "shader":m.shader.path, "slots":slots,
                "shaderId":m.shader.target.as_ref().map(|i|&i.id),
                "graph":report.graph.as_ref().and_then(|g|g.target.as_ref()).map(|i|&i.path),
                "graphId":report.graph.as_ref().and_then(|g|g.target.as_ref()).map(|i|&i.id)
            }
        });
        if let Some(i) = m.slots.iter().find_map(|s| s.image) {
            mat["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index":i});
        }
        items.push(mat);
    }
    if !items.is_empty() {
        doc["materials"] = Value::Array(items);
    }
    Ok(())
}

struct Samplers<'a, 'b> {
    clip: &'a Animation,
    buffer: &'a mut Buffer,
    task: &'a Task<'b>,
    times: HashMap<usize, usize>,
    samplers: Vec<Value>,
    channels: Vec<Value>,
    hold_duration: bool,
}

impl Samplers<'_, '_> {
    fn channel<const N: usize>(
        &mut self,
        node: usize,
        path: &str,
        values: &[[f32; N]],
    ) -> Result<()> {
        if values.is_empty() {
            return Ok(());
        }
        let frames = self.clip.frame_count as usize;
        if values.len() != 1 && values.len() != frames {
            return Err(Error::Scene("inconsistent keyframe count"));
        }
        // A fully constant clip still has its source duration. Hold one channel
        // to the end, without manufacturing motion or expanding every track.
        let count = if self.hold_duration && self.channels.is_empty() {
            2
        } else {
            values.len()
        };
        let input = if let Some(input) = self.times.get(&count) {
            *input
        } else {
            let times = (0..count).map(|i| {
                [if count == 2 && self.hold_duration && i == 1 {
                    self.clip.duration
                } else {
                    self.clip.time(i)
                }]
            });
            let index = self.buffer.floats(times, false, true, self.task)?;
            self.times.insert(count, index);
            index
        };
        let keys = (0..count).map(|i| {
            let v = values[i.min(values.len() - 1)];
            if path == "rotation" { unit(v) } else { v }
        });
        let output = self.buffer.floats(keys, false, false, self.task)?;
        self.channels
            .push(json!({"sampler":self.samplers.len(),"target":{"node":node,"path":path}}));
        self.samplers
            .push(json!({"input":input,"output":output,"interpolation":"LINEAR"}));
        Ok(())
    }
}

fn all_tracks(clip: &Animation) -> impl Iterator<Item = &crate::Track> {
    clip.tracks
        .iter()
        .chain(clip.part_tracks.iter().flat_map(|part| &part.tracks))
}

fn animation(
    buffer: &mut Buffer,
    clip: &Animation,
    mapping: &[usize],
    task: &Task<'_>,
) -> Result<(Value, usize)> {
    if mapping.len() != all_tracks(clip).count()
        || mapping.iter().collect::<HashSet<_>>().len() != mapping.len()
    {
        return Err(Error::Scene("duplicate or missing track targets"));
    }
    let hold_duration = clip.duration > 0.0
        && all_tracks(clip)
            .all(|t| t.translations.len() <= 1 && t.rotations.len() <= 1 && t.scales.len() <= 1);
    let mut s = Samplers {
        clip,
        buffer,
        task,
        times: HashMap::new(),
        samplers: Vec::new(),
        channels: Vec::new(),
        hold_duration,
    };
    let total = Some(mapping.len() as u64);
    for (i, (&node, t)) in mapping.iter().zip(all_tracks(clip)).enumerate() {
        task.emit("scene_animation", i as u64, total, "tracks")?;
        s.channel(node, "translation", &t.translations)?;
        s.channel(node, "rotation", &t.rotations)?;
        s.channel(node, "scale", &t.scales)?;
    }
    task.emit("scene_animation", mapping.len() as u64, total, "tracks")?;
    let count = s.channels.len();
    if count == 0 {
        return Err(Error::Scene("clip contains no transform keys"));
    }
    Ok((
        json!({"name":clip.name,"channels":s.channels,"samplers":s.samplers}),
        count,
    ))
}

pub(crate) fn write(
    scene: Scene<'_>,
    report: &mut SceneReport,
    format: SceneFormat,
    writer: &mut impl Write,
    task: &Task<'_>,
) -> Result<()> {
    let mut buffer = Buffer::default();
    let mut doc = json!({"asset":{"version":"2.0","generator":concat!("TD2 Extractor ",env!("CARGO_PKG_VERSION"))},"scene":0});
    let mut nodes = Vec::new();
    let mut parents = Vec::new();
    let bones = scene.model.map(|m| m.bones.as_slice()).unwrap_or_default();
    if scene.model.is_some() {
        for b in bones {
            nodes.push(node(
                &b.name,
                Some(b.translation),
                Some(b.rotation),
                Some(b.scale),
            )?);
            parents.push(b.parent);
        }
    } else if let Some(clip) = scene.animation {
        let mut names = HashSet::new();
        for track in &clip.tracks {
            if track.name.is_empty() || !names.insert(&track.name) {
                return Err(Error::Scene("unnamed or duplicate animation node"));
            }
            nodes.push(node(
                &track.name,
                track.translations.first().copied(),
                track.rotations.first().copied(),
                track.scales.first().copied(),
            )?);
            parents.push(track.parent);
        }
    }
    let mut roots = hierarchy(&mut nodes, &parents)?;
    let mut skins = Vec::new();
    let mut palette_indices = HashMap::new();
    if scene.meshes.iter().any(|m| !m.joints.is_empty()) {
        if roots.len() > 1 {
            let parent = nodes.len();
            nodes.push(json!({"name":"Skeleton","children":roots}));
            roots = vec![parent];
        }
        if roots.is_empty() {
            return Err(Error::Scene("missing skeleton root"));
        }
        report.joints = bones.len();
    }
    report.images = scene.images.len();
    materials(&mut buffer, &mut doc, report, scene.images, task)?;
    let mut meshes = Vec::new();
    let total = scene.meshes.len() as u64;
    for (i, mesh) in scene.meshes.into_iter().enumerate() {
        task.emit("scene_geometry", i as u64, Some(total), "meshes")?;
        let material = report.materials.iter().position(|m| m.mesh == mesh.name);
        meshes.push(geometry(&mut buffer, mesh, bones.len(), material, task)?);
        let mut node = json!({"mesh":i, "name":mesh.name});
        if !mesh.joints.is_empty() {
            let key = changes(mesh, bones)?;
            let index = match palette_indices.entry(key) {
                std::collections::hash_map::Entry::Occupied(e) => *e.get(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let index = skins.len();
                    skins.push(skin(&mut buffer, bones, e.key(), roots[0], task)?);
                    e.insert(index);
                    index
                }
            };
            node["skin"] = json!(index);
        }
        roots.push(nodes.len());
        nodes.push(node);
    }
    if !skins.is_empty() {
        report.skins = skins.len();
        doc["skins"] = Value::Array(skins);
    }
    if !meshes.is_empty() {
        task.emit("scene_geometry", total, Some(total), "meshes")?;
        report.meshes = meshes.len();
        doc["meshes"] = Value::Array(meshes);
    }
    if let Some(clip) = scene.animation {
        let mut mapping = if scene.model.is_some() {
            scene.mapping
        } else {
            (0..clip.tracks.len()).collect()
        };
        for (i, part) in clip.part_tracks.iter().enumerate() {
            task.cancel.check()?;
            // Part parents are local to the group. An attachment label alone
            // is not a verified transform or a binding to the model.
            let root = nodes.len();
            roots.push(root);
            nodes.push(json!({"name": format!("Part {i}"),"extras":{
                "attachment":part.attachment,"labels":part.labels
            }}));
            let first = nodes.len();
            let mut children = vec![Vec::new(); part.tracks.len() + 1];
            for (k, track) in part.tracks.iter().enumerate() {
                let parent = match track.parent {
                    None => 0,
                    Some(p) if p < k => p + 1,
                    _ => return Err(Error::Scene("invalid part parent")),
                };
                children[parent].push(first + k);
                mapping.push(first + k);
                nodes.push(node(
                    &track.name,
                    track.translations.first().copied(),
                    track.rotations.first().copied(),
                    track.scales.first().copied(),
                )?);
            }
            for (node, list) in nodes[root..].iter_mut().zip(children) {
                if !list.is_empty() {
                    node["children"] = json!(list);
                }
            }
        }
        let (anim, count) = animation(&mut buffer, clip, &mapping, task)?;
        report.channels = count;
        doc["animations"] = Value::Array(vec![anim]);
    }
    if roots.is_empty() {
        return Err(Error::Scene("empty scene"));
    }
    doc["nodes"] = Value::Array(nodes);
    doc["scenes"] = json!([{"nodes":roots}]);
    buffer.finish(doc, format, writer, task)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_mesh_bind_matrices_and_raw_color_bytes_round_trip() {
        let identity = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let bone = Bone {
            name: "root".into(),
            parent: None,
            translation: [0.; 3],
            rotation: [0., 0., 0., 1.],
            scale: [1.; 3],
            inverse_bind: identity,
        };
        let mesh = Mesh {
            name: "a".into(),
            lod: 0,
            positions: vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]],
            normals: vec![],
            uvs: vec![],
            colors: vec![vec![[1, 127, 254, 255]; 3]],
            palette: vec![(0, identity)].into(),
            indices: vec![0, 1, 2],
            joints: vec![[0; 8]; 3],
            weights: vec![[1., 0., 0., 0., 0., 0., 0., 0.]; 3],
            material: None,
        };
        let mut changed = identity;
        changed[12] = 0.00001;
        let varied = Mesh {
            name: "b".into(),
            palette: vec![(0, changed)].into(),
            ..mesh.clone()
        };
        let model = Model {
            version: 12,
            bones: vec![bone],
            meshes: vec![mesh, varied.clone(), varied],
        };
        let scene = Scene {
            model: Some(&model),
            meshes: model.meshes.iter().collect(),
            animation: None,
            mapping: Vec::new(),
            images: vec![],
        };
        let mut report = SceneReport::default();
        let mut data = Vec::new();
        write(
            scene,
            &mut report,
            SceneFormat::Glb,
            &mut data,
            &Task::default(),
        )
        .unwrap();
        assert_eq!(report.joints, 1);
        assert_eq!(report.skins, 2);
        let n = u32::from_le_bytes(data[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&data[20..20 + n]).unwrap();
        let payload = &data[28 + n..];
        let offset = |index: &Value| {
            let acc = &doc["accessors"][index.as_u64().unwrap() as usize];
            doc["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize]["byteOffset"]
                .as_u64()
                .unwrap() as usize
        };
        assert_eq!(doc["nodes"][1]["skin"], 0);
        assert_eq!(doc["nodes"][2]["skin"], 1);
        assert_eq!(doc["nodes"][3]["skin"], 1);
        let matrix = offset(&doc["skins"][1]["inverseBindMatrices"]);
        assert_eq!(
            &payload[matrix + 48..matrix + 52],
            &changed[12].to_le_bytes()
        );
        let attrs = &doc["meshes"][0]["primitives"][0]["attributes"];
        assert!(attrs.get("COLOR_0").is_none());
        let color = offset(&attrs["_TD2_COLOR_0"]);
        assert_eq!(&payload[color..color + 4], &[1, 127, 254, 255]);
    }

    #[test]
    fn rejects_bad_hierarchies_including_disconnected_cycles() {
        let mut nodes = vec![json!({}); 3];
        assert!(hierarchy(&mut nodes, &[None, Some(2), Some(1)]).is_err());
        assert!(hierarchy(&mut nodes, &[Some(3), None, None]).is_err());
        assert_eq!(
            hierarchy(&mut nodes, &[Some(2), None, None]).unwrap(),
            [1, 2]
        );
        assert_eq!(nodes[2]["children"], json!([0]));
    }
}
