use super::{Category, Detail, Preview, worker::message};
use std::{
    collections::VecDeque,
    io::{self, Cursor, Write},
    sync::Arc,
};
use td2_core::{Catalog, Document, Error, Item, ReadFormat, Result, Rgba, Surface, Task};

const SIDE: u32 = 2048;
const TEXT_LIMIT: usize = 32 * 1024;
const CACHE_ITEMS: usize = 4;

// This cache belongs to one open catalog. Each image holds at most 16 MiB of
// pixels. Failed reads are not cached, so a transient I/O failure can be retried.
#[derive(Default)]
pub(super) struct Cache(VecDeque<Arc<Detail>>);

impl Cache {
    pub fn select(&mut self, catalog: &Catalog, id: &str, task: &Task<'_>) -> Result<Arc<Detail>> {
        task.cancel.check()?;
        if let Some(pos) = self.0.iter().position(|d| d.inspect.item.id == id) {
            let hit = self.0.remove(pos).expect("cached position");
            self.0.push_front(hit.clone());
            return Ok(hit);
        }
        let inspect = catalog.inspect(id, task)?;
        let preview = match preview(catalog, &inspect.item, task) {
            Ok(preview) => preview,
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(error) => Preview::Unavailable(message(error.code())),
        };
        task.cancel.check()?;
        let detail = Arc::new(Detail { inspect, preview });
        if !matches!(detail.preview, Preview::Unavailable(_)) {
            self.0.push_front(detail.clone());
            self.0.truncate(CACHE_ITEMS);
        }
        Ok(detail)
    }
}

fn preview(catalog: &Catalog, item: &Item, task: &Task<'_>) -> Result<Preview> {
    if !item.installed {
        return Ok(Preview::Unavailable(message("missing_package")));
    }
    if item.unsupported {
        return Ok(Preview::Unavailable(message("unsupported_encoding")));
    }
    let id = item.id.as_str();
    match Category::of(item) {
        Category::Image => {
            let texture = catalog.texture_info(id, task)?;
            let mut surface = Surface::default();
            let mut longest = texture.width.max(texture.height);
            while longest > SIDE && surface.mip + 1 < texture.mip_levels {
                surface.mip += 1;
                longest /= 2;
            }
            let rgba = match catalog.preview(id, surface, task) {
                Ok(rgba) => fit(rgba, task)?,
                Err(Error::Image(e)) => {
                    return Ok(Preview::Unavailable(format!(
                        "{} × {}  ·  {}  ·  {}\n{}",
                        texture.width,
                        texture.height,
                        texture.format,
                        texture.mip_levels,
                        message(e.code())
                    )));
                }
                Err(error) => return Err(error),
            };
            Ok(Preview::Image { texture, rgba })
        }
        Category::Material | Category::Bv2 => document(&catalog.document(id, task)?),
        Category::Audio => {
            let info = catalog.audio_info(id, task)?;
            text("Audio", |out| {
                let container = format!("{:?}", info.container).to_ascii_uppercase();
                writeln!(out, "Container  {container}\nCodec  {}", info.codec)?;
                if let Some(n) = info.channels {
                    writeln!(out, "Channels  {n}")?;
                }
                if let Some(n) = info.sample_rate {
                    writeln!(out, "Sample rate  {n} Hz")?;
                }
                if let Some(n) = info.bits_per_sample {
                    writeln!(out, "Bit depth  {n} bits")?;
                }
                if let Some(n) = info.duration_ms {
                    writeln!(out, "Duration  {n} ms")?;
                }
                if let Some(n) = info.media_count {
                    writeln!(out, "Media files  {n}")?;
                }
                writeln!(
                    out,
                    "Conversion available  {}",
                    if info.can_decode { "Yes" } else { "No" }
                )
            })
        }
        Category::Model => {
            let info = catalog
                .inspect_model(id, task)?
                .model
                .expect("model inspection");
            text("Model", |out| {
                writeln!(
                    out,
                    "MMB v{}  ·  Bones  {}  ·  Mesh levels  {}",
                    info.version, info.bones, info.meshes
                )?;
                for lod in info.lods {
                    writeln!(
                        out,
                        "\nLOD {}  ·  Meshes  {}  ·  Skinned  {}",
                        lod.level, lod.meshes, lod.skinned
                    )?;
                    writeln!(
                        out,
                        "Vertices  {}  ·  Triangles  {}",
                        lod.vertices, lod.triangles
                    )?;
                    if lod.missing_normals != 0 {
                        writeln!(out, "Meshes without normals  {}", lod.missing_normals)?;
                    }
                }
                Ok(())
            })
        }
        Category::Animation => {
            let info = catalog
                .inspect_animation(id, task)?
                .animation
                .expect("animation inspection");
            text("Animation", |out| {
                writeln!(out, "ANIM v{}  ·  {}", info.version, info.name)?;
                writeln!(
                    out,
                    "Duration  {:.3} s\nFrames  {}\nFrame rate  {:.2} fps",
                    info.duration, info.frame_count, info.frame_rate
                )?;
                writeln!(
                    out,
                    "Main tracks  {}\nParts  {}\nPart tracks  {}",
                    info.tracks, info.parts, info.part_tracks
                )?;
                writeln!(
                    out,
                    "IK effectors  {}\nIK curves  {}\nMarkers  {}",
                    info.ik_effectors, info.ik_curves, info.markers
                )
            })
        }
        Category::All if item.category == "text" => utf8(catalog, item, task),
        Category::All if item.category == "other" => match catalog.document(id, task) {
            Ok(doc) => document(&doc),
            Err(Error::Bv2(_)) => Ok(unsupported()),
            Err(error) => Err(error),
        },
        Category::All => Ok(unsupported()),
    }
}

fn unsupported() -> Preview {
    Preview::Unavailable("Preview unavailable for this file type. Export it as Raw.".into())
}

// Use an existing mip when possible. Only scale already decoded RGBA when the
// source has no sufficiently small mip. The full source is unchanged for export.
fn fit(source: Rgba, task: &Task<'_>) -> Result<Rgba> {
    let longest = source.width.max(source.height);
    if longest <= SIDE {
        return Ok(source);
    }
    let scale = |n: u32| ((u64::from(n) * u64::from(SIDE) / u64::from(longest)) as u32).max(1);
    let width = scale(source.width);
    let height = scale(source.height);
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as usize {
        task.cancel.check()?;
        let row = y * source.height as usize / height as usize * source.width as usize;
        for x in 0..width as usize {
            let offset = (row + x * source.width as usize / width as usize) * 4;
            pixels.extend_from_slice(&source.pixels[offset..offset + 4]);
        }
    }
    Ok(Rgba {
        width,
        height,
        pixels,
    })
}

fn document(doc: &Document) -> Result<Preview> {
    let material = doc.is_material();
    let heading = if material { "Material" } else { "Document" };
    text(heading, |out| {
        if material {
            if let Some(parent) = doc.parent_material() {
                writeln!(out, "Parent material  {parent}")?;
            }
            match doc.checked_texture_slots() {
                Ok(slots) => {
                    writeln!(out, "Declared texture slots  {}", slots.len())?;
                    for slot in slots {
                        let path = if slot.path.is_empty() {
                            "(empty)"
                        } else {
                            &slot.path
                        };
                        writeln!(out, "{}    {}", slot.slot, path)?;
                    }
                }
                Err(e) => writeln!(
                    out,
                    "Could not resolve all texture references ({})",
                    e.code()
                )?,
            }
            writeln!(out)?;
        }
        doc.write_text(out)
    })
}

const TRUNCATED: &str = "\n… (first 32 KiB only)";

// Limit while writing, before allocating a potentially large rendered tree.
fn text(
    heading: &'static str,
    render: impl FnOnce(&mut Cursor<&mut [u8]>) -> io::Result<()>,
) -> Result<Preview> {
    let mut buffer = vec![0; TEXT_LIMIT];
    let mut out = Cursor::new(buffer.as_mut_slice());
    let cut = match render(&mut out) {
        Ok(()) => false,
        Err(e) if e.kind() == io::ErrorKind::WriteZero => true,
        Err(e) => return Err(e.into()),
    };
    let used = out.position() as usize;
    let bytes = &buffer[..used];
    let mut text = match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(e) => String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned(),
    };
    if cut {
        text.push_str(TRUNCATED);
    }
    Ok(Preview::Text { heading, text })
}

fn utf8(catalog: &Catalog, item: &Item, task: &Task<'_>) -> Result<Preview> {
    // Catalog::read requires a valid UTF-8 range. A cut through the last scalar
    // can leave at most three incomplete bytes.
    for trim in 0..=3 {
        let limit = (TEXT_LIMIT - trim) as u64;
        match catalog.read(&item.id, 0, Some(limit), ReadFormat::Utf8, task) {
            Ok(read) => {
                let mut text = read.data;
                if read.length < item.decoded_size {
                    text.push_str(TRUNCATED);
                }
                return Ok(Preview::Text {
                    heading: "Text",
                    text,
                });
            }
            Err(Error::Invalid(_)) if item.decoded_size > limit && trim < 3 => {}
            Err(Error::Invalid(_)) => {
                return Ok(Preview::Unavailable(
                    "This text could not be read as UTF-8.".into(),
                ));
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}
