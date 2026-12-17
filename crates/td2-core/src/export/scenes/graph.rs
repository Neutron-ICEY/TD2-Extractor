//! Resolve direct, top-level mesh inputs only. The graph pin identifies the
//! input. Its sampler name comes from that shader's own declaration, never a
//! guessed texture suffix or a global table of pin meanings.

use super::{Batch, Dependency, Entry, Error, Result, Scene, SceneReport, Task};
use crate::{Failure, MeshMaterial, OutputFormat, SceneSlot, Surface, catalog::normalize};
use std::collections::{HashMap, HashSet};
use td2_bv2::{Table, Value};

const MAX_SLOTS: usize = 4096;
const MAX_PNG_BYTES: usize = 256 * 1024 * 1024;

fn numbered(table: &Table) -> impl Iterator<Item = (i32, &Value)> {
    let items = table.items.iter().enumerate().map(|(i, v)| (i as i32, v));
    items.chain(table.fields.iter().filter_map(|f| {
        if let Value::Integer(n) = &f.key {
            Some((i32::try_from(*n).ok()?, &f.value))
        } else {
            None
        }
    }))
}

fn field<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    let mut found = v
        .as_table()?
        .fields
        .iter()
        .filter(|f| f.key.as_str() == Some(key));
    let first = found.next()?;
    if found.next().is_some() {
        None
    } else {
        Some(&first.value)
    }
}

fn string<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    field(v, key)?
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 4096)
}

fn inspect_graph(doc: &td2_bv2::Document, scene: &Scene<'_>) -> Result<Vec<MeshMaterial>> {
    let nodes = field(&doc.root, "nodesById")
        .and_then(Value::as_table)
        .ok_or(Error::Material("expected graph nodes"))?;
    let links = field(&doc.root, "connectionsById")
        .and_then(Value::as_table)
        .ok_or(Error::Material("expected graph connections"))?;
    let mut by_id = HashMap::new();
    let mut targets = HashMap::new();
    let mut materials = Vec::new();
    let meshes: HashSet<_> = scene.meshes.iter().map(|m| m.name.as_str()).collect();
    for (id, node) in numbered(nodes) {
        if by_id.insert(id, node).is_some() {
            return Err(Error::Material("duplicate graph node id"));
        }
        let (Some(name), Some(path), Some(shader)) = (
            string(node, "MeshName"),
            string(node, "ModelFile"),
            string(node, "ShaderFile"),
        ) else {
            continue;
        };
        if !meshes.contains(name) {
            continue;
        }
        if materials.len() == MAX_SLOTS {
            return Err(Error::Material("too many graph meshes"));
        }
        targets.insert(id, materials.len());
        materials.push(MeshMaterial {
            mesh: name.to_owned(),
            node: id,
            model_file: path.to_owned(),
            shader: Dependency {
                path: shader.to_owned(),
                ..Default::default()
            },
            slots: Vec::new(),
        });
    }
    let mut slots = 0;
    let mut inputs = HashSet::new();
    for (_, link) in numbered(links) {
        let Value::IntegerVector(edge) = link else {
            continue;
        };
        let &[source, output, dest, pin] = edge.as_slice() else {
            continue;
        };
        let Some(&index) = targets.get(&dest) else {
            continue;
        };
        if (9000..10000).contains(&pin) && !inputs.insert((dest, pin)) {
            return Err(Error::Material("duplicate graph texture input"));
        }
        if output != 0 {
            continue;
        }
        let Some(node) = by_id.get(&source) else {
            continue;
        };
        if string(node, "type") != Some("native:Constant")
            || string(node, "valueType") != Some("texture")
        {
            continue;
        }
        let Some(path) = string(node, "value") else {
            continue;
        };
        slots += 1;
        if slots > MAX_SLOTS {
            return Err(Error::Material("too many graph slots"));
        }
        materials[index].slots.push(SceneSlot {
            source_node: source,
            pin,
            sampler: None,
            dependency: Dependency {
                path: path.to_owned(),
                ..Default::default()
            },
            image: None,
        });
    }
    Ok(materials)
}

// Parse just the unambiguous declaration form of the sampler block. This never
// executes shader text, processes imports or opens external files.
fn samplers(bytes: &[u8]) -> Result<HashMap<i32, String>> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| Error::Material("expected a UTF-8 shader"))?;
    let mut result = HashMap::new();
    let mut current = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(body) = line.strip_prefix("MR_Sampler2D ") {
            current = body.split_once(':').and_then(|(name, slot)| {
                let name = name.trim();
                (!name.is_empty()
                    && name.len() <= 256
                    && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    && slot.trim().starts_with("MR_Texture")
                    && line.ends_with('{'))
                .then_some(name)
            });
        } else if let Some(body) = line.strip_prefix('}')
            && let Some(name) = current.take()
        {
            let Some(tags) = body
                .trim()
                .strip_prefix('<')
                .and_then(|s| s.strip_suffix(">;"))
            else {
                continue;
            };
            for tag in tags.split(',') {
                let Some((key, value)) = tag.split_once('=') else {
                    continue;
                };
                if key.trim() != "pinId" {
                    continue;
                }
                let Ok(pin) = value.trim().parse::<i32>() else {
                    continue;
                };
                if !(0..1000).contains(&pin) || result.insert(9000 + pin, name.to_owned()).is_some()
                {
                    return Err(Error::Material("invalid or repeated sampler pin"));
                }
            }
        }
    }
    Ok(result)
}

fn issue(dep: &mut Dependency, issues: &mut Vec<Failure>, error: Error) -> Result<()> {
    if matches!(error, Error::Cancelled) {
        return Err(error);
    }
    let failure: Failure = error.into();
    dep.error = Some(failure.clone());
    issues.push(failure);
    Ok(())
}

impl Batch<'_> {
    fn shader(&mut self, material: &mut MeshMaterial, task: &Task<'_>) -> Result<()> {
        let dep = &mut material.shader;
        let entry = self.references(task)?.resolve(dep, &[], task)?;
        let bytes = self.catalog.document_bytes(&entry, task)?;
        dep.verified_marked_pages = entry.unsupported_page_count();
        let names = samplers(&bytes)?;
        for slot in &mut material.slots {
            slot.sampler = names.get(&slot.pin).cloned();
        }
        Ok(())
    }

    fn colors(
        &mut self,
        scene: &mut Scene<'_>,
        report: &mut SceneReport,
        task: &Task<'_>,
    ) -> Result<()> {
        let names = report
            .materials
            .iter()
            .flat_map(|m| &m.slots)
            .map(|s| normalize(&s.dependency.path))
            .collect::<Vec<_>>();
        let mut images = HashMap::new();
        let mut bytes = 0;
        let total = report.materials.len() as u64;
        for (i, m) in report.materials.iter_mut().enumerate() {
            task.emit("scene_materials", i as u64, Some(total), "materials")?;
            if let Err(e) = self.shader(m, task) {
                issue(&mut m.shader, &mut report.issues, e)?;
            }
            let colors = m
                .slots
                .iter()
                .filter(|s| s.sampler.as_deref() == Some("Color"))
                .count();
            if self.settings.scene.textures && colors == 0 {
                report.issues.push(Failure {
                    code: "material_invalid",
                    message: format!("Mesh {:?} has no direct Color sampler", m.mesh),
                });
            }
            for slot in &mut m.slots {
                let dep = &mut slot.dependency;
                let attempt = (|| -> Result<()> {
                    let entry = self.references(task)?.resolve(dep, &names, task)?;
                    if !self.settings.scene.textures || slot.sampler.as_deref() != Some("Color") {
                        return Ok(());
                    }
                    if colors != 1 {
                        return Err(Error::Material("ambiguous Color input"));
                    }
                    if scene
                        .meshes
                        .iter()
                        .any(|mesh| mesh.name == m.mesh && mesh.uvs.is_empty())
                    {
                        return Err(Error::Material("mesh has no texture coordinates"));
                    }
                    if let Some(&index) = images.get(&entry.locator) {
                        slot.image = Some(index);
                    } else {
                        let image = self.catalog.image_bytes(&entry, task)?;
                        dep.verified_marked_pages = entry.unsupported_page_count();
                        if dep.mask_evidence.is_some() && !image.starts_with(b"DDS ") {
                            return Err(Error::Material("masked texture is not DDS"));
                        }
                        let info = td2_image::probe(&image)?;
                        if info.layers != 1 || info.depth > 1 || info.is_cube {
                            return Err(Error::Material("only 2D Color images can be embedded"));
                        }
                        task.cancel.check()?;
                        let png = td2_image::encode(&image, OutputFormat::Png, Surface::default())?;
                        if png.len() > MAX_PNG_BYTES - bytes {
                            return Err(Error::Material("embedded images exceed 256 MiB"));
                        }
                        bytes += png.len();
                        slot.image = Some(scene.images.len());
                        images.insert(entry.locator, scene.images.len());
                        scene.images.push(png);
                    }
                    if let Some(mask) = &mut dep.mask_evidence {
                        mask.dds_validated = true;
                    }
                    Ok(())
                })();
                if let Err(e) = attempt {
                    issue(dep, &mut report.issues, e)?;
                }
            }
        }
        task.emit("scene_materials", total, Some(total), "materials")
    }

    pub(super) fn link_materials(
        &mut self,
        model: &Entry,
        scene: &mut Scene<'_>,
        report: &mut SceneReport,
        task: &Task<'_>,
    ) -> Result<()> {
        let Some(graph) = self.find_graph(model, report, task)? else {
            return if self.settings.scene.textures {
                Err(Error::Material("no matching graph, specify --graph"))
            } else {
                Ok(())
            };
        };
        let bytes = self.catalog.document_bytes(&graph, task)?;
        if let Some(dep) = &mut report.graph {
            dep.verified_marked_pages = graph.unsupported_page_count();
        }
        let doc = td2_bv2::parse(&bytes)?;
        let candidates = inspect_graph(&doc, scene)?;
        let mut names = HashSet::new();
        let mut checked = HashSet::new();
        for material in &candidates {
            let key = normalize(&material.model_file);
            if checked.insert(key) {
                let dep = report.model_reference.insert(Dependency {
                    path: material.model_file.clone(),
                    ..Default::default()
                });
                let target = self.references(task)?.resolve(dep, &[], task)?;
                if target.locator != model.locator {
                    return Err(Error::Material("graph belongs to a different model"));
                }
            }
            if !names.insert(material.mesh.clone())
                || scene
                    .meshes
                    .iter()
                    .filter(|m| m.name == material.mesh)
                    .count()
                    != 1
            {
                return Err(Error::Material("ambiguous graph mesh name"));
            }
        }
        report.unbound_meshes = scene
            .meshes
            .iter()
            .filter(|m| !names.contains(&m.name))
            .map(|m| m.name.clone())
            .collect();
        report.materials = candidates;
        if report.materials.is_empty() {
            return Err(Error::Material(
                "graph has no direct shader for a selected mesh",
            ));
        }
        if !report.unbound_meshes.is_empty() {
            report.issues.push(
                Error::Material("graph has no direct shader for some selected meshes").into(),
            );
        }
        self.colors(scene, report, task)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_number_depends_on_shader() {
        let result = samplers(b"MR_Sampler2D Color : MR_Texture0 {\n} <pinId = 133>;\nMR_Sampler2D Normal : MR_Texture1 {\n} <label = \"normal\", pinId = 101>;\n").unwrap();
        assert_eq!(result[&9133], "Color");
        assert_eq!(result[&9101], "Normal");
        assert!(!result.contains_key(&9102));
    }
}
