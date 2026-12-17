#![forbid(unsafe_code)]
//! Bounded decoder for offline Snowdrop MMB resources. See the crate README
//! for supported versions, attribute layouts and evidence limits.

mod geometry;
mod mmb;
mod skeleton;

use serde::Serialize;
use std::sync::Arc;
use thiserror::Error;

/// Maximum size of a complete, reassembled model file.
pub const MAX_INPUT_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Model {
    pub version: u8,
    pub bones: Vec<Bone>,
    /// One entry per source mesh and stored level, in source order.
    pub meshes: Vec<Mesh>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bone {
    pub name: String,
    /// Parent in the same model. Parents precede their children.
    pub parent: Option<usize>,
    /// Local transformation relative to the parent, in source coordinates.
    pub translation: [f32; 3],
    /// Unit quaternion (x, y, z, w).
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
    /// First column-major inverse bind transform seen, or the inverse
    /// accumulated rest transform for unreferenced bones. Each mesh's
    /// own palette takes precedence for joints in that palette.
    pub inverse_bind: [f32; 16],
}

/// A model-wide joint index and its column-major mesh inverse bind matrix.
pub type JointBinding = (u16, [f32; 16]);

fn serialize_palette<S: serde::Serializer>(
    palette: &[JointBinding],
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    palette.serialize(serializer)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Mesh {
    pub name: String,
    /// Zero is the first (most detailed) stored level for this mesh.
    pub lod: u32,
    pub positions: Vec<[f32; 3]>,
    /// Unit vectors or an empty channel if absent or a direction is zero.
    pub normals: Vec<[f32; 3]>,
    /// Channels in ascending order. A model without UVs has no channels.
    pub uvs: Vec<Vec<[f32; 2]>>,
    /// Kind 8 streams, in source order and with no shader or color interpretation.
    pub colors: Vec<Vec<[u8; 4]>>,
    /// Ordered source bindings, shared between the levels of one mesh.
    /// Use these exact matrices for this mesh, even for joints that are
    /// also referenced elsewhere with a different inverse bind matrix.
    #[serde(serialize_with = "serialize_palette")]
    pub palette: Arc<[JointBinding]>,
    /// Triangle list with indices local to this level.
    pub indices: Vec<u32>,
    /// Indices into Model::bones. Joints and weights are both empty for
    /// unskinned meshes. Inactive lanes are zero.
    pub joints: Vec<[u16; 8]>,
    pub weights: Vec<[f32; 8]>,
    /// Set by a graph resolver, if present. The MMB stores a mesh name
    /// rather than a material resource path.
    pub material: Option<String>,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("unsupported MMB version {0}")]
    Version(u8),
    #[error("unsupported model layout: {0}")]
    Unsupported(&'static str),
    #[error("invalid model: {0}")]
    Invalid(&'static str),
    #[error("truncated model: {0}")]
    Truncated(&'static str),
    #[error("model exceeds limit: {0}")]
    Limit(&'static str),
    #[error("model decoding cancelled")]
    Cancelled,
}

impl Error {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Version(_) | Self::Unsupported(_) => "model_unsupported",
            Self::Invalid(_) => "model_invalid",
            Self::Truncated(_) => "model_truncated",
            Self::Limit(_) => "model_limit",
            Self::Cancelled => "cancelled",
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Validate a complete MMB and decode all its meshes and stored levels.
pub fn parse(bytes: &[u8]) -> Result<Model> {
    parse_with_cancel(bytes, &|| false)
}

/// Like [parse], polling cancellation between records and within long streams.
/// Invalid or interrupted inputs return no partial model.
pub fn parse_with_cancel(bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<Model> {
    check(cancelled)?;
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(Error::Limit("file size"));
    }
    mmb::decode(bytes, cancelled)
}

fn check(cancelled: &dyn Fn() -> bool) -> Result<()> {
    if cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
