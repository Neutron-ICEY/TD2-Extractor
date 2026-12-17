//! The public scene report is intentionally separate from the decoded model.
//! Batch receipts contain counts and references, never vertex or keyframe data.

mod binary;
mod gltf;
pub(crate) use gltf::{Scene, write};

use crate::{Animation, Dependency, Error, ExportFormat, Failure, Model, Result};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SceneFormat {
    Glb,
    Gltf,
}

#[derive(Debug, Clone, Default)]
pub struct SceneOptions {
    /// Zero-based level. None selects level zero.
    pub lod: Option<u32>,
    /// Indexed path or @id of one clip to bind to each selected model.
    pub with_animation: Option<String>,
    /// Indexed path or @id of a model to bind to each selected clip.
    pub skeleton: Option<String>,
    /// Explicit graph object. Otherwise try a unique same-stem candidate.
    pub graph: Option<String>,
    /// Embed unambiguous, directly wired Color inputs as 2D PNG.
    pub textures: bool,
}

impl SceneOptions {
    pub(crate) fn validate(&self, format: ExportFormat, references: bool) -> Result<()> {
        let model = matches!(format, ExportFormat::Model(_));
        let animation = matches!(format, ExportFormat::Animation(_));
        if (self.skeleton.is_some() && !animation) || (self.with_animation.is_some() && !model) {
            return Err(Error::Invalid(
                "--skeleton requires --animation and --with-animation requires --model".into(),
            ));
        }
        if !model
            && self.skeleton.is_none()
            && (self.lod.is_some()
                || self.graph.is_some()
                || self.textures
                || (animation && references))
        {
            return Err(Error::Invalid(
                "These options require --model or --animation with --skeleton".into(),
            ));
        }
        for target in [&self.with_animation, &self.skeleton, &self.graph]
            .into_iter()
            .flatten()
        {
            if target.trim().is_empty() {
                return Err(Error::Invalid("Expected an indexed path or @id".into()));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Default, Serialize)]
pub struct LodInfo {
    pub level: u32,
    pub meshes: usize,
    pub skinned: usize,
    /// Meshes in this level without a usable normal stream.
    pub missing_normals: usize,
    pub vertices: usize,
    pub triangles: usize,
}

#[derive(Debug, Serialize)]
pub struct ModelInfo {
    pub version: u8,
    pub bones: usize,
    /// Total number of mesh levels across all LODs.
    pub meshes: usize,
    pub lods: Vec<LodInfo>,
}

impl From<&Model> for ModelInfo {
    fn from(model: &Model) -> Self {
        let mut levels = BTreeMap::new();
        for mesh in &model.meshes {
            let lod = levels.entry(mesh.lod).or_insert_with(|| LodInfo {
                level: mesh.lod,
                ..LodInfo::default()
            });
            lod.meshes += 1;
            lod.skinned += usize::from(!mesh.joints.is_empty());
            lod.missing_normals += usize::from(mesh.normals.is_empty());
            lod.vertices += mesh.positions.len();
            lod.triangles += mesh.indices.len() / 3;
        }
        Self {
            version: model.version,
            bones: model.bones.len(),
            meshes: model.meshes.len(),
            lods: levels.into_values().collect(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct AnimationInfo {
    pub version: u32,
    pub name: String,
    pub tracks: usize,
    pub frame_count: u32,
    pub frame_rate: f32,
    pub duration: f32,
    pub parts: u32,
    pub part_tracks: usize,
    pub ik_effectors: u32,
    pub ik_curves: u32,
    pub markers: u32,
}

impl From<&Animation> for AnimationInfo {
    fn from(clip: &Animation) -> Self {
        Self {
            version: clip.version,
            name: clip.name.clone(),
            tracks: clip.tracks.len(),
            frame_count: clip.frame_count,
            frame_rate: clip.frame_rate,
            duration: clip.duration,
            parts: clip.parts,
            part_tracks: clip.part_tracks.iter().map(|p| p.tracks.len()).sum(),
            ik_effectors: clip.ik_effectors,
            ik_curves: clip.ik_curves,
            markers: clip.markers,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SceneSlot {
    pub source_node: i32,
    pub pin: i32,
    /// None if the shader does not declare a matching sampler.
    pub sampler: Option<String>,
    #[serde(flatten)]
    pub dependency: Dependency,
    /// Index in the glTF images array. None for reference-only slots.
    pub image: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct MeshMaterial {
    pub mesh: String,
    pub node: i32,
    pub model_file: String,
    pub shader: Dependency,
    pub slots: Vec<SceneSlot>,
}

#[derive(Debug, Default, Serialize)]
pub struct SceneReport {
    pub toc_sha256: String,
    pub model: Option<ModelInfo>,
    pub animation: Option<AnimationInfo>,
    /// Explicit animation or model requested in addition to the main item.
    pub companion: Option<Dependency>,
    pub lod: Option<u32>,
    pub missing_at_lod: Vec<String>,
    pub meshes: usize,
    pub joints: usize,
    pub skins: usize,
    pub channels: usize,
    pub graph: Option<Dependency>,
    pub graph_candidates: usize,
    pub model_reference: Option<Dependency>,
    pub materials: Vec<MeshMaterial>,
    pub unbound_meshes: Vec<String>,
    pub images: usize,
    pub issues: Vec<Failure>,
}
