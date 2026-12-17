use crate::{
    Error, JointBinding, Mesh, Result, check,
    mmb::{Level, Reader},
};
use std::sync::Arc;

enum Uv {
    Packed { offset: usize, divisor: f32 },
    Float { offset: usize },
}

impl Uv {
    fn read(&self, attrs: &[u8]) -> Result<[f32; 2]> {
        match *self {
            Self::Float { offset } => Reader::new(&attrs[offset..]).floats(),
            Self::Packed { offset, divisor } => {
                let mut r = Reader::new(&attrs[offset..]);
                Ok([
                    i16::from_le_bytes(r.array()?),
                    i16::from_le_bytes(r.array()?),
                ]
                .map(|v| f32::from(v) / divisor))
            }
        }
    }
}

/// Only observed declarations are accepted. Byte offsets are accumulated
/// independently per stream, including attributes omitted from the API.
#[derive(Default)]
pub(crate) struct Layout {
    pub strides: [usize; 2],
    pub index_width: usize,
    position: Option<u16>,
    normal: Option<(usize, u16)>,
    uv: Vec<Uv>,
    colors: Vec<usize>,
    joint: Option<usize>,
    weight: Option<usize>,
    influences: usize,
}

impl Layout {
    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self> {
        let count = r.short()?;
        if count > 32 {
            return Err(Error::Limit("vertex attributes"));
        }
        let mut layout = Self::default();
        let mut seen = Vec::with_capacity(count);
        for _ in 0..count {
            let fmt = u16::from_le_bytes(r.array()?);
            let kind = r.byte()?;
            let selector = r.byte()?;
            let stream = usize::from(selector >> 7);
            let channel = usize::from(selector & 127);
            let offset = layout.strides[stream];
            if seen.contains(&(kind, channel)) {
                return Err(Error::Invalid("duplicate vertex attribute"));
            }
            seen.push((kind, channel));
            let width = match (stream, kind, channel, fmt) {
                (0, 0, 0, 11 | 6) if offset == 0 => {
                    layout.position = Some(fmt);
                    if fmt == 11 { 8 } else { 12 }
                }
                (0, 2, 0, 14) => {
                    layout.weight = Some(offset);
                    4
                }
                (0, 3, 0, 15) => {
                    layout.joint = Some(offset);
                    4
                }
                (1, 4, 0, 14 | 61 | 6) => {
                    layout.normal = Some((offset, fmt));
                    if fmt == 6 { 12 } else { 4 }
                }
                (1, 7, 0..=7, 19) if channel == layout.uv.len() => {
                    layout.uv.push(Uv::Packed {
                        offset,
                        divisor: 0.,
                    });
                    4
                }
                (1, 7, 0..=7, 8) if channel == layout.uv.len() => {
                    layout.uv.push(Uv::Float { offset });
                    8
                }
                (1, 8, 0..=2, 14) if channel == layout.colors.len() => {
                    layout.colors.push(offset);
                    4
                }
                (1, 5, 0, 14 | 61) => 4,
                (1, 5, 0, 5) => 16,
                _ => return Err(Error::Unsupported("vertex attribute format or stream")),
            };
            layout.strides[stream] += width;
        }
        if layout.position.is_none() || layout.strides[1] == 0 {
            return Err(Error::Unsupported("expected two streams with positions"));
        }
        Ok(layout)
    }

    pub(crate) fn finish(&mut self, r: &mut Reader<'_>, palette_len: usize) -> Result<()> {
        self.influences = r.word()?;
        match (self.influences, self.joint, self.weight, palette_len) {
            (0, None, None, 0) | (1, Some(_), None, 1..) | (2..=4, Some(_), Some(_), 1..) => (),
            _ => return Err(Error::Unsupported("joint and weight declarations")),
        }
        if usize::from(r.byte()?) != self.uv.len() {
            return Err(Error::Invalid("UV scale count"));
        }
        for uv in &mut self.uv {
            let value = r.float()?;
            match uv {
                Uv::Packed { divisor, .. } if value >= 1. => *divisor = value,
                Uv::Float { .. } if value == 0. => (),
                _ => return Err(Error::Invalid("UV divisor")),
            }
        }
        if [r.short()?, r.short()?] != self.strides {
            return Err(Error::Invalid("vertex strides"));
        }
        self.index_width = match r.word()? {
            0 => 2,
            1 => 4,
            _ => return Err(Error::Unsupported("index type")),
        };
        Ok(())
    }

    fn position(&self, vertex: &[u8]) -> Result<[f32; 3]> {
        let mut r = Reader::new(vertex);
        if self.position == Some(6) {
            return r.floats();
        }
        let mut packed = [0i16; 4];
        for value in &mut packed {
            *value = i16::from_le_bytes(r.array()?);
        }
        let [x, y, z, scale] = packed;
        if scale <= 0 {
            return Err(Error::Invalid("packed position scale"));
        }
        Ok([x, y, z].map(|v| f32::from(v) * f32::from(scale) / 32767.))
    }

    fn skin(&self, vertex: &[u8], palette: &[JointBinding], mesh: &mut Mesh) -> Result<()> {
        let Some(offset) = self.joint else {
            return Ok(());
        };
        let source = &vertex[offset..offset + 4];
        let raw_weights = match self.weight {
            None => &[255, 0, 0, 0][..],
            Some(i) => &vertex[i..i + 4],
        };
        if raw_weights.iter().map(|&v| u16::from(v)).sum::<u16>() != 255 {
            return Err(Error::Invalid("quantized skin weight sum"));
        }
        let mut joints = [0; 8];
        let mut weights = [0.; 8];
        let mut active = 0;
        for (&joint, &w) in source.iter().zip(raw_weights) {
            // Unused lanes may contain previous influences after quantization.
            if w == 0 {
                continue;
            }
            let &(index, _) = palette
                .get(usize::from(joint))
                .ok_or(Error::Invalid("vertex palette index"))?;
            if joints[..active].contains(&index) {
                return Err(Error::Invalid("duplicate nonzero influence"));
            }
            joints[active] = index;
            weights[active] = f32::from(w) / 255.;
            active += 1;
        }
        if active > self.influences {
            return Err(Error::Invalid("too many influences"));
        }
        mesh.joints.push(joints);
        mesh.weights.push(weights);
        Ok(())
    }

    pub(crate) fn decode(
        &self,
        bytes: &[u8],
        level: &Level,
        palette: &Arc<[JointBinding]>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Mesh> {
        let [primary, secondary, indices] = level.streams(bytes, self)?;
        let vertices = level.vertices;
        let skin_count = if self.joint.is_some() { vertices } else { 0 };
        let mut mesh = Mesh {
            name: String::new(),
            lod: 0,
            material: None,
            palette: Arc::clone(palette),
            colors: self
                .colors
                .iter()
                .map(|_| Vec::with_capacity(vertices))
                .collect(),
            positions: Vec::with_capacity(vertices),
            normals: Vec::with_capacity(if self.normal.is_some() { vertices } else { 0 }),
            uvs: self
                .uv
                .iter()
                .map(|_| Vec::with_capacity(vertices))
                .collect(),
            indices: Vec::with_capacity(level.indices),
            joints: Vec::with_capacity(skin_count),
            weights: Vec::with_capacity(skin_count),
        };
        let a = primary.chunks_exact(self.strides[0]);
        let b = secondary.chunks_exact(self.strides[1]);
        for (n, (vertex, attrs)) in a.zip(b).enumerate() {
            if n.is_multiple_of(1024) {
                check(cancelled)?;
            }
            mesh.positions.push(self.position(vertex)?);
            if let Some((offset, format)) = self.normal
                && let Some(value) = normal(&attrs[offset..], format)?
            {
                mesh.normals.push(value);
            }
            for (channel, uv) in self.uv.iter().zip(&mut mesh.uvs) {
                uv.push(channel.read(attrs)?);
            }
            for (&offset, channel) in self.colors.iter().zip(&mut mesh.colors) {
                channel.push(Reader::new(&attrs[offset..]).array()?);
            }
            self.skin(vertex, palette, &mut mesh)?;
        }
        // A zero vector has no defined direction. A partially populated
        // accessor would misalign the following normals with their vertices.
        // Read all records before discarding this channel so that a zero
        // never masks a subsequent non-finite component.
        if mesh.normals.len() != vertices {
            mesh.normals = Vec::new();
        }
        let mut r = Reader::new(indices);
        for i in 0..level.indices {
            if i.is_multiple_of(4096) {
                check(cancelled)?;
            }
            let index = if self.index_width == 2 {
                r.short()?
            } else {
                r.word()?
            };
            if index >= vertices {
                return Err(Error::Invalid("triangle index out of bounds"));
            }
            mesh.indices.push(index as u32);
        }
        Ok(mesh)
    }
}

fn normal(bytes: &[u8], format: u16) -> Result<Option<[f32; 3]>> {
    let mut r = Reader::new(bytes);
    let v = match format {
        6 => r.floats()?,
        14 => r.array::<3>()?.map(|x| f32::from(x) * 2. / 255. - 1.),
        61 => r.array::<3>()?.map(|x| f32::from(x as i8) / 127.),
        _ => return Err(Error::Unsupported("normal encoding")),
    };
    if v == [0.; 3] {
        return Ok(None);
    }
    let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !length.is_finite() || length <= f32::EPSILON {
        return Err(Error::Invalid("invalid normal magnitude"));
    }
    Ok(Some(v.map(|x| x / length)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_normals_distinguish_missing_and_invalid() {
        assert!(normal(&[0; 12], 6).unwrap().is_none());
        let mut bytes = [0; 12];
        bytes[..4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(matches!(normal(&bytes, 6), Err(Error::Invalid(_))));
        bytes[..4].copy_from_slice(&2f32.to_le_bytes());
        assert_eq!(normal(&bytes, 6).unwrap(), Some([1., 0., 0.]));
    }

    #[test]
    fn mixed_uv_channels_follow_color_streams() {
        let attrs = [
            7, 0, 11, 0, 0, 0, 14, 0, 8, 128, 14, 0, 8, 129, 14, 0, 8, 130, 61, 0, 4, 128, 19, 0,
            7, 128, 8, 0, 7, 129,
        ];
        let mut layout = Layout::read(&mut Reader::new(&attrs)).unwrap();
        let mut tail = vec![0, 0, 0, 0, 2];
        tail.extend(4096f32.to_le_bytes());
        tail.extend(0f32.to_le_bytes());
        tail.extend([8, 0, 28, 0, 0, 0, 0, 0]);
        layout.finish(&mut Reader::new(&tail), 0).unwrap();
        let mut attrs = vec![0; 16];
        attrs.extend(4096i16.to_le_bytes());
        attrs.extend((-2048i16).to_le_bytes());
        attrs.extend(250f32.to_le_bytes());
        attrs.extend((-120.5f32).to_le_bytes());
        assert_eq!(layout.uv[0].read(&attrs).unwrap(), [1., -0.5]);
        assert_eq!(layout.uv[1].read(&attrs).unwrap(), [250., -120.5]);
        attrs[20..24].copy_from_slice(&f32::INFINITY.to_le_bytes());
        assert!(matches!(layout.uv[1].read(&attrs), Err(Error::Invalid(_))));
        tail[5..9].fill(0);
        assert!(matches!(
            layout.finish(&mut Reader::new(&tail), 0),
            Err(Error::Invalid(_))
        ));
    }
}
