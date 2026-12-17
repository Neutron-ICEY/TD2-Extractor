//! STF v2 layout as documented in the public Snowdrop format specification.
//! Keep the encoded blocks borrowed; the DDS writer only reorders mip ranges.

use dds::header::{Dx10Header, DxgiFormat as Dxgi, Header};
use dds::{DataLayout, DataRegion};

use crate::{TextureError as Error, require_len};

const HEADER_LEN: usize = 76;

pub fn parse_header(input: &[u8]) -> Result<Header, Error> {
    require_len(input, HEADER_LEN as u64)?;
    let desc = u64::from_le_bytes(input[4..12].try_into().unwrap());
    let format = dxgi_format(desc as u8)?;
    let dimension = (desc >> 8) & 3;
    let width = ((desc >> 10) & 0x7fff) as u32;
    let height = ((desc >> 25) & 0x7fff) as u32;
    let slices = (((desc >> 40) & 0x7ff) as u32).max(1);
    let mut count = ((desc >> 56) & 15) as u32;
    let extra = ((desc >> 60) & 3) as usize;
    if extra != 0 {
        let pos = 8 + extra * 4;
        let word = u32::from_le_bytes(input[pos..pos + 4].try_into().unwrap());
        count += (word >> 23) & 15;
    }
    if count == 0 || width == 0 || height == 0 {
        return Err(Error::Invalid("empty STF dimensions or mip chain".into()));
    }
    // The single-volume layout does not establish the order of array or cube faces.
    let header = match dimension {
        0 | 1 if slices == 1 => Dx10Header::new_image(width, height, format),
        2 => Dx10Header::new_volume(width, height, slices, format),
        _ => return Err(Error::Unsupported("STF array or cube layout".into())),
    };
    Ok(Header::from(header).with_mipmap_count(count))
}

pub fn levels<'a>(input: &'a [u8], layout: &DataLayout) -> Result<Vec<&'a [u8]>, Error> {
    let sizes: Vec<_> = match layout {
        DataLayout::Texture(tex) => tex.iter_mips().map(|m| m.data_len() as usize).collect(),
        DataLayout::Volume(volume) => volume.iter_mips().map(|m| m.data_len() as usize).collect(),
        _ => return Err(Error::Unsupported("STF array or cube layout".into())),
    };
    let mut offset = HEADER_LEN;
    let mut levels = Vec::with_capacity(sizes.len());
    for len in sizes.into_iter().rev() {
        // Only large mip levels start on 16-byte boundaries relative to the body.
        if len >= 4096 {
            offset = HEADER_LEN + (offset - HEADER_LEN).next_multiple_of(16);
        }
        let end = offset + len;
        require_len(input, end as u64)?;
        levels.push(&input[offset..end]);
        offset = end;
    }
    if offset != input.len() {
        return Err(Error::Invalid("unaccounted bytes in STF mip chain".into()));
    }
    levels.reverse();
    Ok(levels)
}

fn dxgi_format(code: u8) -> Result<Dxgi, Error> {
    Ok(match code {
        0x03 => Dxgi::B8G8R8A8_UNORM_SRGB,
        0x04 => Dxgi::B8G8R8A8_UNORM,
        0x05 => Dxgi::R32G32B32A32_FLOAT,
        0x06 => Dxgi::R32G32B32_FLOAT,
        0x07 => Dxgi::R16G16B16A16_FLOAT,
        0x08 => Dxgi::R32G32_FLOAT,
        0x09 => Dxgi::R32G32_UINT,
        0x0a => Dxgi::R16G16B16A16_UNORM,
        0x0b => Dxgi::R16G16B16A16_SNORM,
        0x0c => Dxgi::R16G16B16A16_SINT,
        0x0d => Dxgi::R8G8B8A8_UNORM_SRGB,
        0x0e => Dxgi::R8G8B8A8_UNORM,
        0x0f => Dxgi::R8G8B8A8_UINT,
        0x10 => Dxgi::R16G16_FLOAT,
        0x11 => Dxgi::R16G16_UNORM,
        0x12 => Dxgi::R16G16_UINT,
        0x13 => Dxgi::R16G16_SNORM,
        0x14 => Dxgi::R16G16_SINT,
        0x15 => Dxgi::R32_FLOAT,
        0x16 => Dxgi::D24_UNORM_S8_UINT,
        0x17 => Dxgi::R8G8_UNORM,
        0x19 => Dxgi::R16_UNORM,
        0x1b => Dxgi::R8_UNORM,
        0x1c => Dxgi::BC1_UNORM_SRGB,
        0x1d => Dxgi::BC1_UNORM,
        0x1e => Dxgi::BC2_UNORM_SRGB,
        0x1f => Dxgi::BC2_UNORM,
        0x20 => Dxgi::BC3_UNORM_SRGB,
        0x21 => Dxgi::BC3_UNORM,
        0x39 => Dxgi::R10G10B10A2_UNORM,
        0x41 => Dxgi::R16_SNORM,
        0x42 => Dxgi::R16_SINT,
        0x43 => Dxgi::R8_SNORM,
        0x44 => Dxgi::R8_SINT,
        0x45 => Dxgi::BC4_UNORM,
        0x46 => Dxgi::BC4_SNORM,
        0x47 => Dxgi::BC5_UNORM,
        0x48 => Dxgi::BC5_SNORM,
        0x49 => Dxgi::BC6H_UF16,
        0x4a => Dxgi::BC6H_SF16,
        0x4b => Dxgi::BC7_UNORM,
        0x4c => Dxgi::BC7_UNORM_SRGB,
        _ => return Err(Error::Unsupported(format!("STF format 0x{code:02x}"))),
    })
}
