use std::io::{Cursor, Write};

use bytemuck::{Pod, cast_slice, cast_slice_mut};
use dds::header::AlphaMode;
use dds::{ColorFormat, DecodingError, Format, ImageViewMut, Precision, Size};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use tiff::encoder::{TiffEncoder, TiffValue, colortype};
use tiff::tags::ExtraSamples;

use crate::{
    MAX_RASTER_BYTES, OutputFormat, Rgba, Surface, TextureError as Error, reserve,
    texture::{ChannelMap, Texture},
};

#[derive(Clone, Copy)]
pub(crate) enum Selection {
    One(Surface),
    Strip(u8),
}

pub fn decode(texture: &Texture<'_>, at: Selection) -> Result<Rgba, Error> {
    let (size, pixels) = render::<u8>(texture, at, 0)?;
    Ok(Rgba {
        width: size.width,
        height: size.height,
        pixels,
    })
}

pub fn write_png(rgba: &Rgba, writer: impl Write) -> Result<(), Error> {
    let size = Size::new(rgba.width, rgba.height);
    if rgba.width == 0
        || rgba.height == 0
        || ColorFormat::RGBA_U8.buffer_size(size) != Some(rgba.pixels.len())
    {
        return Err(Error::Invalid("inconsistent RGBA buffer size".into()));
    }
    if rgba.pixels.len() > MAX_RASTER_BYTES {
        return Err(Error::Limit("RGBA buffer is too large".into()));
    }
    PngEncoder::new(writer)
        .write_image(
            &rgba.pixels,
            rgba.width,
            rgba.height,
            ExtendedColorType::Rgba8,
        )
        .map_err(codec)
}

pub fn encode(
    texture: &Texture<'_>,
    at: Selection,
    output: OutputFormat,
) -> Result<Vec<u8>, Error> {
    let native = decoder(texture)?.precision();
    match output {
        OutputFormat::Tiff => match native {
            Precision::U8 => tiff::<colortype::RGB8>(texture, at),
            Precision::U16 => tiff::<colortype::RGB16>(texture, at),
            Precision::F32 => tiff::<colortype::RGB32Float>(texture, at),
        },
        OutputFormat::Png if native != Precision::U8 => {
            let (size, values) = render::<u16>(texture, at, 0)?;
            let mut out = Vec::new();
            PngEncoder::new(&mut out)
                .write_image(
                    cast_slice(&values),
                    size.width,
                    size.height,
                    ExtendedColorType::Rgba16,
                )
                .map_err(codec)?;
            Ok(out)
        }
        OutputFormat::Png => {
            let mut out = Vec::new();
            decode(texture, at)?.write_png(&mut out)?;
            Ok(out)
        }
        OutputFormat::Tga => {
            // A raw true-colour TGA is one header followed by BGRA scanlines.
            // Decode into the final buffer so a large image needs no second copy.
            const HEADER: usize = 18;
            let (size, mut out) = render::<u8>(texture, at, HEADER)?;
            out[2] = 2;
            out[12..14].copy_from_slice(&(size.width as u16).to_le_bytes());
            out[14..16].copy_from_slice(&(size.height as u16).to_le_bytes());
            out[16] = 32;
            out[17] = 0x28; // Top-left origin, eight alpha bits.
            for pixel in out[HEADER..].as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            Ok(out)
        }
        OutputFormat::Dds => unreachable!("DDS export never goes through pixel decoding"),
    }
}

fn tiff<C: colortype::ColorType>(texture: &Texture<'_>, at: Selection) -> Result<Vec<u8>, Error>
where
    C::Inner: Sample,
    [C::Inner]: TiffValue,
{
    let (size, values) = render::<C::Inner>(texture, at, 0)?;
    let mut out = reserve(std::mem::size_of_val(values.as_slice()) + 4096)?;
    let mut encoder = TiffEncoder::new(Cursor::new(&mut out)).map_err(codec)?;
    let mut image = encoder
        .new_image::<C>(size.width, size.height)
        .map_err(codec)?;
    // An untagged fourth sample is interpreted inconsistently by TIFF readers.
    image
        .extra_samples(&[ExtraSamples::UnassociatedAlpha])
        .map_err(codec)?;
    image.write_data(&values).map_err(codec)?;
    Ok(out)
}

fn codec(err: impl std::fmt::Display) -> Error {
    Error::Codec(err.to_string())
}

fn decoder(texture: &Texture<'_>) -> Result<Format, Error> {
    texture.format.ok_or_else(|| {
        Error::Unsupported(format!(
            "{} can only be exported as DDS",
            texture.info.format
        ))
    })
}

fn render<T: Sample>(
    texture: &Texture<'_>,
    at: Selection,
    prefix: usize,
) -> Result<(Size, Vec<T>), Error> {
    let format = decoder(texture)?;
    let first = match at {
        Selection::One(surface) => surface,
        Selection::Strip(mip) => Surface {
            mip,
            ..Default::default()
        },
    };
    let tile = texture.surface(first)?;
    let count = match at {
        Selection::One(_) => 1,
        Selection::Strip(mip) => texture.info.layers.max(texture.info.depth >> mip),
    };
    let height = tile
        .height()
        .checked_mul(count)
        .filter(|&h| h <= u16::MAX as u32)
        .ok_or_else(|| Error::Limit("strip height exceeds 65535".into()))?;
    let size = Size::new(tile.width(), height);
    let bytes = T::COLOR
        .buffer_size(size)
        .filter(|&n| n <= MAX_RASTER_BYTES)
        .ok_or_else(|| {
            Error::Limit(format!(
                "{}x{} {:?} exceeds {MAX_RASTER_BYTES} bytes",
                size.width,
                size.height,
                T::COLOR
            ))
        })?;
    let samples = bytes / size_of::<T>();
    let mut values = Vec::new();
    values
        .try_reserve_exact(prefix + samples)
        .map_err(|_| Error::Limit(format!("cannot allocate {bytes} bytes")))?;
    values.resize(prefix + samples, T::zeroed());
    let pixels = &mut values[prefix..];
    // Decode each face directly into its rows within the final raster.
    for (index, part) in pixels
        .chunks_exact_mut(samples / count as usize)
        .enumerate()
    {
        let mut surface = first;
        if texture.info.depth > 1 {
            surface.depth += index as u32;
        } else {
            surface.layer += index as u32;
        }
        let desc = if index == 0 {
            tile
        } else {
            texture.surface(surface)?
        };
        let data = texture.data(surface, desc)?;
        let view = ImageViewMut::new(cast_slice_mut(part), tile.size(), T::COLOR)
            .ok_or_else(|| Error::Invalid("invalid surface size".into()))?;
        dds::decode(&mut data.as_ref(), view, format, &Default::default()).map_err(
            |e| match e {
                DecodingError::MemoryLimitExceeded => Error::Limit(e.to_string()),
                _ => codec(e),
            },
        )?;
    }

    match texture.mapping {
        ChannelMap::Native => {}
        ChannelMap::LuminanceAlpha => {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                *pixel = [pixel[0], pixel[0], pixel[0], pixel[1]];
            }
        }
        ChannelMap::Red => {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel[1] = T::zeroed();
                pixel[2] = T::zeroed();
            }
        }
    }
    // dds handles DXT2 and DXT4 internally. For other explicit premultiplied
    // formats, output the unassociated alpha expected by raster readers.
    if texture.header.alpha_mode() == AlphaMode::Premultiplied
        && !matches!(
            format,
            Format::BC2_UNORM_PREMULTIPLIED_ALPHA | Format::BC3_UNORM_PREMULTIPLIED_ALPHA
        )
    {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let alpha = pixel[3];
            for c in &mut pixel[..3] {
                *c = c.straight(alpha);
            }
        }
    }
    Ok((size, values))
}

trait Sample: Pod {
    const COLOR: ColorFormat;
    fn straight(self, alpha: Self) -> Self;
}

impl Sample for u8 {
    const COLOR: ColorFormat = ColorFormat::RGBA_U8;
    fn straight(self, alpha: Self) -> Self {
        if alpha == 0 {
            return self;
        }
        let a = u32::from(alpha);
        ((u32::from(self) * 255 + a / 2) / a).min(255) as u8
    }
}

impl Sample for u16 {
    const COLOR: ColorFormat = ColorFormat::RGBA_U16;
    fn straight(self, alpha: Self) -> Self {
        if alpha == 0 {
            return self;
        }
        let a = u32::from(alpha);
        ((u32::from(self) * 65535 + a / 2) / a).min(65535) as u16
    }
}

impl Sample for f32 {
    const COLOR: ColorFormat = ColorFormat::RGBA_F32;
    fn straight(self, alpha: Self) -> Self {
        if alpha == 0.0 { self } else { self / alpha }
    }
}
