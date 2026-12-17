use crate::{Bone, Error, JointBinding, Mesh, Model, Result, check, geometry::Layout, skeleton};
use std::sync::Arc;

const MAX_BONES: usize = 4096;
const MAX_MESHES: usize = 4096;
const MAX_LODS: usize = 8;
const MAX_VERTICES: usize = 2_000_000;
const MAX_INDICES: usize = 12_000_000;

pub(crate) struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (data, rest) = self
            .rest
            .split_at_checked(n)
            .ok_or(Error::Truncated("record"))?;
        self.rest = rest;
        Ok(data)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?
            .try_into()
            .map_err(|_| Error::Truncated("field"))
    }
    pub(crate) fn byte(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }
    pub(crate) fn short(&mut self) -> Result<usize> {
        Ok(u16::from_le_bytes(self.array()?) as usize)
    }
    pub(crate) fn word(&mut self) -> Result<usize> {
        Ok(u32::from_le_bytes(self.array()?) as usize)
    }
    pub(crate) fn float(&mut self) -> Result<f32> {
        let value = f32::from_le_bytes(self.array()?);
        if !value.is_finite() {
            return Err(Error::Invalid("non-finite number"));
        }
        Ok(value)
    }
    pub(crate) fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut values = [0.; N];
        for v in &mut values {
            *v = self.float()?;
        }
        Ok(values)
    }
    fn name(&mut self) -> Result<String> {
        let n = self.short()?;
        if n > 1024 {
            return Err(Error::Limit("name length"));
        }
        let text = std::str::from_utf8(self.take(n)?).map_err(|_| Error::Invalid("UTF-8 name"))?;
        if text.contains('\0') {
            return Err(Error::Invalid("embedded NUL in name"));
        }
        Ok(text.to_owned())
    }
}

fn read_bones(r: &mut Reader<'_>, cancelled: &dyn Fn() -> bool) -> Result<Vec<Bone>> {
    let count = r.word()?;
    if count > MAX_BONES {
        return Err(Error::Limit("bones"));
    }
    let mut bones = Vec::with_capacity(count);
    for _ in 0..count {
        check(cancelled)?;
        let name = r.name()?;
        let local = r.floats()?;
        let parent = match i16::from_le_bytes(r.array()?) {
            -1 => None,
            p if p >= 0 => Some(p as usize),
            _ => return Err(Error::Invalid("negative joint parent")),
        };
        bones.push(skeleton::bone(name, local, parent, &bones)?);
    }
    Ok(bones)
}

fn read_palette(
    r: &mut Reader<'_>,
    bones: &mut [Bone],
    bound: &mut [bool],
) -> Result<Arc<[JointBinding]>> {
    let count = r.short()?;
    if count > bones.len() {
        return Err(Error::Invalid("joint palette size"));
    }
    let mut palette = Vec::with_capacity(count);
    let mut seen = vec![false; bones.len()];
    for _ in 0..count {
        let matrix = r.floats()?;
        let joint = u16::from_le_bytes(r.array()?);
        let index = usize::from(joint);
        let bone = bones
            .get_mut(index)
            .ok_or(Error::Invalid("palette joint index"))?;
        if seen[index] {
            return Err(Error::Invalid("duplicate palette joint"));
        }
        skeleton::check_affine(&matrix)?;
        if !bound[index] {
            bone.inverse_bind = matrix;
        }
        seen[index] = true;
        bound[index] = true;
        palette.push((joint, matrix));
    }
    Ok(palette.into())
}

pub(crate) struct Level {
    pub vertices: usize,
    pub indices: usize,
    first_vertex: Option<usize>,
    first_index: usize,
    base: usize,
    secondary: usize,
    indices_start: usize,
    start: usize,
    len: usize,
}

impl Level {
    fn read(r: &mut Reader<'_>, version: u8) -> Result<Self> {
        let vertices = r.word()?;
        // v9 carries a legacy field in this slot. Its values do not
        // address either physical stream, so rely on explicit byte offsets.
        let first_vertex = match version {
            9 => {
                r.word()?;
                None
            }
            10 | 11 => Some(r.word()?),
            _ => None,
        };
        let indices = r.word()?;
        let first_index = r.word()?;
        let base = r.word()?;
        let secondary = r.word()?;
        let indices_start = r.word()?;
        let start = r.word()?;
        let len = r.word()?;
        if version >= 11 {
            r.float()?;
        }
        if vertices == 0 || indices == 0 || !indices.is_multiple_of(3) {
            return Err(Error::Invalid("triangle or vertex count"));
        }
        Ok(Self {
            vertices,
            indices,
            first_vertex,
            first_index,
            base,
            secondary,
            indices_start,
            start,
            len,
        })
    }

    /// The three stream offsets are relative to a mesh-wide buffer. Only
    /// start is absolute. Each stored level can have inter-stream padding.
    pub(crate) fn streams<'a>(&self, bytes: &'a [u8], layout: &Layout) -> Result<[&'a [u8]; 3]> {
        let end = self
            .start
            .checked_add(self.len)
            .ok_or(Error::Invalid("level overflow"))?;
        let chunk = bytes
            .get(self.start..end)
            .ok_or(Error::Truncated("level"))?;
        let [a, b] = layout.strides;
        let width = layout.index_width;
        if self
            .first_vertex
            .is_some_and(|v| v.checked_mul(a) != Some(self.base))
            || self.first_index.checked_mul(width) != Some(self.indices_start)
        {
            return Err(Error::Invalid(
                "stream offsets disagree with element offsets",
            ));
        }
        let s = self
            .secondary
            .checked_sub(self.base)
            .ok_or(Error::Invalid("secondary stream offset"))?;
        let i = self
            .indices_start
            .checked_sub(self.base)
            .ok_or(Error::Invalid("index stream offset"))?;
        let (vertices, indices) = chunk
            .split_at_checked(i)
            .ok_or(Error::Invalid("index stream outside level"))?;
        let (positions, attributes) = vertices
            .split_at_checked(s)
            .ok_or(Error::Invalid("secondary stream outside vertices"))?;
        // Align to the next stream's element size. Build the next block
        // on a primary stream boundary, including after the last triangle.
        let position_len = self
            .vertices
            .checked_mul(a)
            .ok_or(Error::Limit("position bytes"))?;
        let index_len = self
            .indices
            .checked_mul(width)
            .ok_or(Error::Limit("index bytes"))?;
        let primary = positions
            .get(..position_len)
            .ok_or(Error::Invalid("primary stream length"))?;
        let triangles = indices
            .get(..index_len)
            .ok_or(Error::Invalid("index stream length"))?;
        if self.vertices.checked_mul(b) != Some(attributes.len())
            || positions.len() - position_len >= b
            || !self.secondary.is_multiple_of(b)
            || indices.len() - index_len >= a
            || !self.len.is_multiple_of(a)
        {
            return Err(Error::Invalid("stream alignment or length"));
        }
        Ok([primary, attributes, triangles])
    }
}

struct Record {
    name: String,
    palette: Arc<[JointBinding]>,
    levels: Vec<Level>,
    layout: Layout,
}

#[derive(Default)]
struct Totals {
    vertices: usize,
    indices: usize,
    spans: Vec<(usize, usize)>,
}

impl Totals {
    fn add(&mut self, level: &Level, file_size: usize) -> Result<()> {
        if level.vertices > MAX_VERTICES - self.vertices
            || level.indices > MAX_INDICES - self.indices
        {
            return Err(Error::Limit("total vertex or index count"));
        }
        self.vertices += level.vertices;
        self.indices += level.indices;
        let end = level
            .start
            .checked_add(level.len)
            .ok_or(Error::Invalid("level offset overflow"))?;
        if end > file_size {
            return Err(Error::Truncated("geometry payload"));
        }
        self.spans.push((level.start, end));
        Ok(())
    }

    fn validate(&mut self, header: usize, base_end: usize, file_size: usize) -> Result<()> {
        self.spans.sort_unstable();
        let mut previous = header;
        let mut boundary = base_end == header;
        for &(start, end) in &self.spans {
            if start != previous || end <= start {
                return Err(Error::Invalid("overlapping or disjoint levels"));
            }
            boundary |= end == base_end;
            previous = end;
        }
        if !boundary || previous != file_size {
            return Err(Error::Invalid("chunk boundary or trailing bytes"));
        }
        Ok(())
    }
}

fn record(
    r: &mut Reader<'_>,
    version: u8,
    bones: &mut [Bone],
    bound: &mut [bool],
) -> Result<Record> {
    let name = r.name()?;
    r.floats::<12>()?; // Bounds and radii.
    if matches!(version, 10 | 11) {
        r.byte()?;
    }
    r.byte()?; // Mesh flags.
    let mut layout = Layout::read(r)?;
    let palette = read_palette(r, bones, bound)?;
    let count = usize::from(r.byte()?);
    if count == 0 || count > MAX_LODS {
        return Err(Error::Unsupported("level count"));
    }
    r.word()?; // Runtime selection table. File levels are enumerated directly.
    let mut levels = Vec::with_capacity(count);
    for _ in 0..count {
        levels.push(Level::read(r, version)?);
    }
    let metrics = if version >= 12 { r.byte()? } else { 1 };
    for _ in 0..metrics {
        r.float()?;
    }
    layout.finish(r, palette.len())?;
    let expected = [r.word()?, r.word()?, r.word()?];
    let mut totals = [0usize; 3];
    for level in levels.iter().rev() {
        if level.base != totals[2] {
            return Err(Error::Invalid("level buffer origin"));
        }
        for (sum, value) in totals
            .iter_mut()
            .zip([level.vertices, level.indices, level.len])
        {
            *sum = sum.checked_add(value).ok_or(Error::Limit("mesh counts"))?;
        }
    }
    if totals != expected {
        return Err(Error::Invalid("mesh totals"));
    }
    Ok(Record {
        name,
        palette,
        levels,
        layout,
    })
}

pub(crate) fn decode(bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<Model> {
    let mut r = Reader::new(bytes);
    if r.take(3)? != b"MMB" {
        return Err(Error::Unsupported("expected MMB signature"));
    }
    let version = r.byte()?;
    if !(9..=12).contains(&version) {
        return Err(Error::Version(version));
    }
    let base_end = r.word()?;
    if base_end > bytes.len() {
        return Err(Error::Truncated("base chunk"));
    }
    let mut bones = read_bones(&mut r, cancelled)?;
    let mut bound = vec![false; bones.len()];
    let count = r.word()?;
    if count > MAX_MESHES {
        return Err(Error::Limit("meshes"));
    }
    if count == 0 && bones.is_empty() {
        return Err(Error::Invalid("empty model"));
    }
    let mut records = Vec::with_capacity(count);
    let mut totals = Totals::default();
    for _ in 0..count {
        check(cancelled)?;
        let mesh = record(&mut r, version, &mut bones, &mut bound)?;
        for level in &mesh.levels {
            totals.add(level, bytes.len())?;
        }
        records.push(mesh);
    }
    totals.validate(bytes.len() - r.rest.len(), base_end, bytes.len())?;
    let mut meshes: Vec<Mesh> = Vec::with_capacity(totals.spans.len());
    for rec in records {
        for (index, level) in rec.levels.into_iter().enumerate() {
            check(cancelled)?;
            let mut mesh = rec.layout.decode(bytes, &level, &rec.palette, cancelled)?;
            mesh.name = rec.name.clone();
            mesh.lod = index as u32;
            meshes.push(mesh);
        }
    }
    check(cancelled)?;
    Ok(Model {
        version,
        bones,
        meshes,
    })
}
