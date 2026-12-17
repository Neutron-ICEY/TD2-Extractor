#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod raster;
mod stf;
mod texture;

use std::io::Write;

use raster::Selection;
use serde::Serialize;
use texture::Texture;
use thiserror::Error;

/// Maximum size of one assembled entry, including its header.
pub const MAX_INPUT_BYTES: usize = 512 * 1024 * 1024;
/// Maximum size of the pixel buffer for a surface or a whole strip.
pub const MAX_RASTER_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Container {
    Dds,
    PrefixedDds,
    Stf2,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct TextureInfo {
    pub container: Container,
    pub format: String,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    /// For cubes this counts the stored faces, including all cubes in an array.
    pub layers: u32,
    /// Includes the largest mip at level zero.
    pub mip_levels: u8,
    pub is_cube: bool,
    /// True only when the header explicitly indicates sRGB.
    pub is_srgb: bool,
    pub alpha_mode: String,
    /// Some layouts can be extracted as DDS but have no raster decoder.
    pub can_decode: bool,
    /// Bytes after the declared DDS surfaces. These are retained in DDS output.
    pub trailing_bytes: usize,
}

/// Zero-based selection. Only the selected 2D surface is decoded.
#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct Surface {
    pub layer: u32,
    pub mip: u8,
    /// Slice within a volume at the selected mip level.
    pub depth: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    Dds,
    Png,
    Tiff,
    Tga,
}

/// Tightly packed, straight-alpha RGBA8 pixels, starting at the top left.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Rgba {
    /// Encode the current pixels without decoding the source again.
    pub fn write_png(&self, writer: impl Write) -> Result<(), TextureError> {
        raster::write_png(self, writer)
    }
}

#[derive(Debug, Error)]
pub enum TextureError {
    #[error("unsupported texture: {0}")]
    Unsupported(String),
    #[error("invalid texture: {0}")]
    Invalid(String),
    #[error("truncated texture: expected at least {expected} bytes, found {actual}")]
    Truncated { expected: u64, actual: u64 },
    #[error("texture exceeds limit: {0}")]
    Limit(String),
    #[error("texture codec failed: {0}")]
    Codec(String),
}

impl TextureError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unsupported(_) => "image_unsupported",
            Self::Invalid(_) => "image_invalid",
            Self::Truncated { .. } => "image_truncated",
            Self::Limit(_) => "image_limit",
            Self::Codec(_) => "image_codec",
        }
    }
}

fn require_len(bytes: &[u8], expected: u64) -> Result<(), TextureError> {
    let actual = bytes.len() as u64;
    if actual < expected {
        Err(TextureError::Truncated { expected, actual })
    } else {
        Ok(())
    }
}

fn reserve(size: usize) -> Result<Vec<u8>, TextureError> {
    let mut out = Vec::new();
    out.try_reserve_exact(size)
        .map_err(|_| TextureError::Limit(format!("cannot allocate {size} bytes")))?;
    Ok(out)
}

/// Validate the complete entry, including the payload length, without decoding.
pub fn probe(input: &[u8]) -> Result<TextureInfo, TextureError> {
    Ok(Texture::parse(input)?.info)
}

/// Decode one mip, array element, cube face or volume slice for display.
pub fn decode(input: &[u8], surface: Surface) -> Result<Rgba, TextureError> {
    raster::decode(&Texture::parse(input)?, Selection::One(surface))
}

/// Export all surfaces to DDS, or a single chosen surface to a raster format.
/// DDS requires the default selection and preserves the encoded pixel data.
pub fn encode(
    input: &[u8],
    format: OutputFormat,
    surface: Surface,
) -> Result<Vec<u8>, TextureError> {
    let texture = Texture::parse(input)?;
    if format == OutputFormat::Dds {
        if surface != Surface::default() {
            return Err(TextureError::Invalid(
                "DDS export includes all surfaces and requires the default selection".into(),
            ));
        }
        texture.to_dds()
    } else {
        raster::encode(&texture, Selection::One(surface), format)
    }
}

/// Stack every layer, cube face or volume slice at one mip, top to bottom.
/// The complete strip must fit the same raster limits as a single surface.
pub fn encode_strip(input: &[u8], format: OutputFormat, mip: u8) -> Result<Vec<u8>, TextureError> {
    if format == OutputFormat::Dds {
        return Err(TextureError::Invalid(
            "DDS export already includes every surface".into(),
        ));
    }
    raster::encode(&Texture::parse(input)?, Selection::Strip(mip), format)
}
