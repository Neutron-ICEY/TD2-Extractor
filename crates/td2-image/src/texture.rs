use std::borrow::Cow;

use dds::header::{
    Caps2, DdsFlags, Dx9PixelFormat, Header, ParseOptions, PixelFormatFlags, RawHeader,
    ResourceDimension,
};
use dds::{DataLayout, DataRegion, Format, HeaderError, PixelInfo, SurfaceDescriptor};

use crate::{
    Container, MAX_INPUT_BYTES, Surface, TextureError as Error, TextureInfo, require_len, reserve,
    stf,
};

pub(crate) struct Texture<'a> {
    pub info: TextureInfo,
    pub header: Header,
    pub format: Option<Format>,
    pub mapping: ChannelMap,
    layout: DataLayout,
    storage: Storage<'a>,
}

pub(crate) enum ChannelMap {
    Native,
    LuminanceAlpha,
    Red,
}

enum Storage<'a> {
    Dds {
        file: &'a [u8],
        body: &'a [u8],
        row_pitch: Option<usize>,
    },
    // Indexed by DDS mip level. Each slice includes the entire volume at that level.
    Stf(Vec<&'a [u8]>),
}

impl<'a> Texture<'a> {
    pub fn parse(input: &'a [u8]) -> Result<Self, Error> {
        if input.len() > MAX_INPUT_BYTES {
            return Err(Error::Limit(format!(
                "input exceeds {MAX_INPUT_BYTES} bytes"
            )));
        }
        require_len(input, 4)?;
        let (container, header, layout, storage, trailing_bytes) = if input.starts_with(b"STF\x02")
        {
            let header = stf::parse_header(input)?;
            let layout = checked_layout(&header)?;
            let levels = stf::levels(input, &layout)?;
            (Container::Stf2, header, layout, Storage::Stf(levels), 0)
        } else {
            let (container, file) = if input.starts_with(b"DDS ") {
                (Container::Dds, input)
            } else if input.get(32..36) == Some(b"DDS ") {
                (Container::PrefixedDds, &input[32..])
            } else {
                return Err(Error::Unsupported("expected DDS or STF version 2".into()));
            };

            require_len(file, 128)?;
            let mut body = &file[4..];
            let raw = RawHeader::read(&mut body).map_err(|e| {
                if e.kind() == std::io::ErrorKind::UnexpectedEof {
                    Error::Truncated {
                        expected: 148,
                        actual: file.len() as u64,
                    }
                } else {
                    Error::Invalid(e.to_string())
                }
            })?;
            let mut header =
                Header::from_raw(&raw, &ParseOptions::default()).map_err(|err| match err {
                    HeaderError::InvalidDxgiFormat(_) => Error::Unsupported(err.to_string()),
                    _ => Error::Invalid(err.to_string()),
                })?;
            // A legacy writer can set DDSD_DEPTH but omit DDSCAPS2_VOLUME.
            // Accept that layout only if the complete depth stack fits exactly.
            let mut depth_only = false;
            if let Header::Dx9(dx) = &mut header
                && dx.depth.is_some_and(|depth| depth > 1)
                && !dx.is_cube_map()
                && !dx.is_volume()
            {
                dx.caps2.insert(Caps2::VOLUME);
                depth_only = true;
            }
            let layout = checked_layout(&header)?;
            let row_pitch = padded_pitch(&raw, &layout)?;
            let body_len = match row_pitch {
                Some(pitch) => pitch as u64 * header.height() as u64,
                None => layout.data_len(),
            };
            let total = (file.len() - body.len()) as u64 + body_len;
            if total > MAX_INPUT_BYTES as u64 {
                return Err(Error::Limit(format!("DDS requires {total} bytes")));
            }
            require_len(file, total)?;
            if depth_only && total != file.len() as u64 {
                return Err(Error::Invalid("ambiguous legacy volume length".into()));
            }
            (
                container,
                header,
                layout,
                Storage::Dds {
                    file,
                    body,
                    row_pitch,
                },
                file.len() - total as usize,
            )
        };

        let format = Format::from_header(&header).ok();
        // dds maps legacy luminance to R or RG. Preserve the declared
        // luminance/alpha semantics separately from a typed red channel.
        let luminance = header.dx9().and_then(|dx9| match &dx9.pixel_format {
            Dx9PixelFormat::Mask(mask) if mask.flags.contains(PixelFormatFlags::LUMINANCE) => {
                match format {
                    Some(Format::R8_UNORM) => Some("L8"),
                    Some(Format::R16_UNORM) => Some("L16"),
                    Some(Format::R8G8_UNORM)
                        if mask.flags.contains(PixelFormatFlags::ALPHAPIXELS)
                            && mask.r_bit_mask == 0xff
                            && mask.a_bit_mask == 0xff00 =>
                    {
                        Some("L8A8")
                    }
                    _ => None,
                }
            }
            _ => None,
        });
        let mapping = match (luminance, format) {
            (Some("L8A8"), _) => ChannelMap::LuminanceAlpha,
            (
                None,
                Some(
                    Format::R8_UNORM
                    | Format::R8_SNORM
                    | Format::R16_UNORM
                    | Format::R16_SNORM
                    | Format::R16_FLOAT
                    | Format::R32_FLOAT,
                ),
            ) => ChannelMap::Red,
            _ => ChannelMap::Native,
        };
        let name = if let Some(label) = luminance {
            label.to_owned()
        } else if let Some(dx10) = header.dx10() {
            format!("{:?}", dx10.dxgi_format)
        } else if let Some(format) = format {
            format!("{format:?}")
        } else {
            return Err(Error::Unsupported("unknown legacy DDS pixel mask".into()));
        };
        let info = TextureInfo {
            container,
            format: name,
            width: header.width(),
            height: header.height(),
            depth: layout.volume().map_or(1, |volume| volume.main().depth()),
            layers: layout.texture_array().map_or(1, |array| array.len() as u32),
            mip_levels: header.mipmap_count().get() as u8,
            is_cube: header.is_cube_map(),
            is_srgb: header.is_srgb(),
            alpha_mode: format!("{:?}", header.alpha_mode()).to_ascii_lowercase(),
            can_decode: format.is_some(),
            trailing_bytes,
        };
        Ok(Self {
            info,
            header,
            format,
            mapping,
            layout,
            storage,
        })
    }

    pub fn surface(&self, at: Surface) -> Result<SurfaceDescriptor, Error> {
        match self.layout {
            DataLayout::Texture(tex) if at.layer == 0 && at.depth == 0 => tex.get(at.mip),
            DataLayout::TextureArray(array) if at.depth == 0 => {
                array.get(at.layer as usize).and_then(|tex| tex.get(at.mip))
            }
            DataLayout::Volume(volume) if at.layer == 0 => volume
                .get(at.mip)
                .and_then(|mip| mip.get_depth_slice(at.depth)),
            _ => None,
        }
        .ok_or_else(|| Error::Invalid(format!("surface out of range: {at:?}")))
    }

    pub fn data(&self, at: Surface, desc: SurfaceDescriptor) -> Result<Cow<'a, [u8]>, Error> {
        let start = desc.data_offset() as usize;
        let end = desc.data_end() as usize;
        let pixels = match &self.storage {
            Storage::Dds {
                body,
                row_pitch: None,
                ..
            } => Cow::Borrowed(&body[start..end]),
            Storage::Dds {
                body,
                row_pitch: Some(pitch),
                ..
            } => {
                let row_size = (end - start) / desc.height() as usize;
                let mut tight = reserve(end - start)?;
                for row in body.chunks_exact(*pitch).take(desc.height() as usize) {
                    tight.extend_from_slice(&row[..row_size]);
                }
                Cow::Owned(tight)
            }
            Storage::Stf(levels) => {
                let len = desc.data_len() as usize;
                let offset = at.depth as usize * len;
                Cow::Borrowed(&levels[at.mip as usize][offset..offset + len])
            }
        };
        Ok(pixels)
    }

    pub fn to_dds(&self) -> Result<Vec<u8>, Error> {
        match &self.storage {
            Storage::Dds { file, .. } => {
                let mut out = reserve(file.len())?;
                out.extend_from_slice(file);
                Ok(out)
            }
            Storage::Stf(levels) => {
                let mut out =
                    reserve(4 + self.header.byte_len() + self.layout.data_len() as usize)?;
                self.header
                    .write(&mut out)
                    .map_err(|e| Error::Codec(e.to_string()))?;
                for bytes in levels {
                    out.extend_from_slice(bytes);
                }
                Ok(out)
            }
        }
    }
}

fn checked_layout(header: &Header) -> Result<DataLayout, Error> {
    let depth = if header.is_volume() {
        header.depth().unwrap_or(0)
    } else {
        1
    };
    let longest = header.width().max(header.height()).max(depth);
    if header.width() == 0 || header.height() == 0 || depth == 0 || header.array_size() == 0 {
        return Err(Error::Invalid(
            "zero texture dimension or array length".into(),
        ));
    }
    if longest > u16::MAX as u32 || header.array_size() > u16::MAX as u32 {
        return Err(Error::Limit(
            "dimension or array length exceeds 65535".into(),
        ));
    }
    if header.mipmap_count().get() > u32::BITS - longest.leading_zeros() {
        return Err(Error::Invalid("mip count exceeds the full chain".into()));
    }
    if header
        .dx10()
        .is_some_and(|dx| dx.resource_dimension == ResourceDimension::Texture1D && dx.height != 1)
    {
        return Err(Error::Invalid("1D texture height must be one".into()));
    }
    let pixel = PixelInfo::from_header(header).map_err(|e| Error::Unsupported(e.to_string()))?;
    let layout =
        DataLayout::from_header_with(header, pixel).map_err(|e| Error::Invalid(e.to_string()))?;
    if layout.data_len() == 0 {
        return Err(Error::Invalid("empty texture layout".into()));
    }
    if layout.data_len() > MAX_INPUT_BYTES as u64 {
        return Err(Error::Limit(format!(
            "payload requires {} bytes",
            layout.data_len()
        )));
    }
    Ok(layout)
}

fn padded_pitch(raw: &RawHeader, layout: &DataLayout) -> Result<Option<usize>, Error> {
    let PixelInfo::Fixed { bytes_per_pixel } = layout.pixel_info() else {
        return Ok(None);
    };
    let row = raw.width * u32::from(bytes_per_pixel);
    let pitch = raw.pitch_or_linear_size;
    if !raw.flags.contains(DdsFlags::PITCH) || pitch == row {
        return Ok(None);
    }
    if pitch < row {
        return Err(Error::Invalid(
            "DDS pitch is smaller than a scanline".into(),
        ));
    }
    // The header only describes the first mip's pitch. Guessing the alignment
    // rule for lower levels could move the start of every subsequent face.
    if !layout.texture().is_some_and(|tex| tex.mipmaps() == 1) {
        return Err(Error::Unsupported(
            "row padding across multiple surfaces".into(),
        ));
    }
    Ok(Some(pitch as usize))
}
