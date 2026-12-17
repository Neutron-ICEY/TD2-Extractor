//! Single-file outputs share one little-endian buffer. Each accessor and PNG
//! gets its own aligned view. Data URIs never use filenames from an archive.

use super::SceneFormat;
use crate::{Error, Result, Task};
use serde_json::{Value, json};
use std::io::Write;

const BUFFER_LIMIT: usize = 512 * 1024 * 1024;
const JSON_LIMIT: usize = 64 * 1024 * 1024;
const MAX_VIEWS: usize = 131_072;
const FLOAT: u32 = 5126;
const U8: u32 = 5121;
const U16: u32 = 5123;
const U32: u32 = 5125;
const ARRAY: u32 = 34962;
const ELEMENTS: u32 = 34963;

#[derive(Default)]
pub(super) struct Buffer {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Buffer {
    fn view(&mut self, size: usize, target: Option<u32>) -> Result<usize> {
        let start = self.data.len().next_multiple_of(4);
        let end = start
            .checked_add(size)
            .filter(|&n| n <= BUFFER_LIMIT)
            .ok_or(Error::Scene("binary buffer exceeds 512 MiB"))?;
        if size == 0 || self.views.len() >= MAX_VIEWS {
            return Err(Error::Scene("empty or excessive buffer views"));
        }
        self.data
            .try_reserve(end - self.data.len())
            .map_err(|_| Error::Scene("binary buffer allocation"))?;
        self.data.resize(start, 0);
        let mut view = json!({"buffer":0,"byteOffset":start,"byteLength":size});
        if let Some(target) = target {
            view["target"] = json!(target);
        }
        self.views.push(view);
        Ok(self.views.len() - 1)
    }

    fn accessor(
        &mut self,
        count: usize,
        width: usize,
        component: u32,
        target: Option<u32>,
    ) -> Result<usize> {
        let kind = match width {
            1 => "SCALAR",
            2 => "VEC2",
            3 => "VEC3",
            4 => "VEC4",
            16 => "MAT4",
            _ => return Err(Error::Scene("unsupported accessor width")),
        };
        let size = count
            .checked_mul(
                width
                    * match component {
                        U8 => 1,
                        U16 => 2,
                        _ => 4,
                    },
            )
            .ok_or(Error::Scene("accessor size overflow"))?;
        let view = self.view(size, target)?;
        self.accessors
            .push(json!({"bufferView":view,"componentType":component,"count":count,"type":kind}));
        Ok(self.accessors.len() - 1)
    }

    pub fn floats<const N: usize>(
        &mut self,
        values: impl ExactSizeIterator<Item = [f32; N]>,
        attribute: bool,
        bounds: bool,
        task: &Task<'_>,
    ) -> Result<usize> {
        let index = self.accessor(values.len(), N, FLOAT, attribute.then_some(ARRAY))?;
        let mut min = [f32::INFINITY; N];
        let mut max = [f32::NEG_INFINITY; N];
        let mut last = None;
        for (i, value) in values.enumerate() {
            if i % 16384 == 0 {
                task.cancel.check()?;
            }
            if N == 1 && bounds {
                if value[0] < 0.0 || last.is_some_and(|v| v >= value[0]) {
                    return Err(Error::Scene(
                        "animation times must be nonnegative and increasing",
                    ));
                }
                last = Some(value[0]);
            }
            for (j, f) in value.into_iter().enumerate() {
                if !f.is_finite() {
                    return Err(Error::Scene("non-finite accessor value"));
                }
                if bounds {
                    min[j] = min[j].min(f);
                    max[j] = max[j].max(f);
                }
                self.data.extend_from_slice(&f.to_le_bytes());
            }
        }
        if bounds {
            self.accessors[index]["min"] = json!(min.as_slice());
            self.accessors[index]["max"] = json!(max.as_slice());
        }
        Ok(index)
    }

    pub fn indices(&mut self, values: &[u32], count: usize, task: &Task<'_>) -> Result<usize> {
        if !values.len().is_multiple_of(3) {
            return Err(Error::Scene("incomplete triangle"));
        }
        let index = self.accessor(values.len(), 1, U32, Some(ELEMENTS))?;
        for (i, &value) in values.iter().enumerate() {
            if i % 16384 == 0 {
                task.cancel.check()?;
            }
            if value == u32::MAX || value as usize >= count {
                return Err(Error::Scene("invalid vertex index"));
            }
            self.data.extend_from_slice(&value.to_le_bytes());
        }
        Ok(index)
    }

    pub fn bytes4(&mut self, values: &[[u8; 4]], task: &Task<'_>) -> Result<usize> {
        let index = self.accessor(values.len(), 4, U8, Some(ARRAY))?;
        for block in values.chunks(16384) {
            task.cancel.check()?;
            self.data.extend_from_slice(block.as_flattened());
        }
        Ok(index)
    }

    pub fn joints(
        &mut self,
        values: impl ExactSizeIterator<Item = [u16; 4]>,
        task: &Task<'_>,
    ) -> Result<usize> {
        let index = self.accessor(values.len(), 4, U16, Some(ARRAY))?;
        for (i, ids) in values.enumerate() {
            if i % 16384 == 0 {
                task.cancel.check()?;
            }
            for id in ids {
                self.data.extend_from_slice(&id.to_le_bytes());
            }
        }
        Ok(index)
    }

    pub fn image(&mut self, png: &[u8]) -> Result<usize> {
        let index = self.view(png.len(), None)?;
        self.data.extend_from_slice(png);
        Ok(index)
    }

    pub fn finish(
        self,
        mut document: Value,
        format: SceneFormat,
        writer: &mut impl Write,
        task: &Task<'_>,
    ) -> Result<()> {
        if !self.views.is_empty() {
            document["bufferViews"] = Value::Array(self.views);
        }
        if !self.accessors.is_empty() {
            document["accessors"] = Value::Array(self.accessors);
        }
        if format == SceneFormat::Glb && !self.data.is_empty() {
            document["buffers"] = json!([{"byteLength":self.data.len()}]);
        }
        task.cancel.check()?;
        let mut json = serde_json::to_vec(&document).map_err(std::io::Error::other)?;
        if json.len() > JSON_LIMIT {
            return Err(Error::Scene("JSON metadata exceeds 64 MiB"));
        }
        let bytes = self.data.len();
        task.emit("scene_write", 0, Some(bytes as u64), "bytes")?;
        match format {
            SceneFormat::Glb => {
                json.resize(json.len().next_multiple_of(4), b' ');
                let padded = bytes.next_multiple_of(4);
                let size = 20 + json.len() + if bytes > 0 { 8 + padded } else { 0 };
                writer.write_all(b"glTF")?;
                writer.write_all(&2_u32.to_le_bytes())?;
                writer.write_all(&(size as u32).to_le_bytes())?;
                writer.write_all(&(json.len() as u32).to_le_bytes())?;
                writer.write_all(b"JSON")?;
                writer.write_all(&json)?;
                if bytes > 0 {
                    writer.write_all(&(padded as u32).to_le_bytes())?;
                    writer.write_all(b"BIN\0")?;
                    payload(writer, &self.data, false, task)?;
                    writer.write_all(&[0; 3][..padded - bytes])?;
                }
            }
            SceneFormat::Gltf => {
                if bytes > 0 {
                    // Serialize the final property separately so the base64 data never
                    // needs a second, larger in-memory copy or a URI placeholder.
                    if json.pop() != Some(b'}') {
                        return Err(Error::Scene("invalid JSON root"));
                    }
                    writer.write_all(&json)?;
                    write!(
                        writer,
                        ",\"buffers\":[{{\"byteLength\":{bytes},\"uri\":\"data:application/octet-stream;base64,"
                    )?;
                    payload(writer, &self.data, true, task)?;
                    writer.write_all(b"\"}]}")?;
                } else {
                    writer.write_all(&json)?;
                }
                writeln!(writer)?;
            }
        }
        task.cancel.check()
    }
}

fn payload(writer: &mut impl Write, data: &[u8], encode: bool, task: &Task<'_>) -> Result<()> {
    const CHUNK: usize = 3 * 16384;
    let mut out = Vec::with_capacity(CHUNK / 3 * 4);
    let mut done = 0;
    for block in data.chunks(CHUNK) {
        task.cancel.check()?;
        if encode {
            out.clear();
            base64(block, &mut out);
            writer.write_all(&out)?;
        } else {
            writer.write_all(block)?;
        }
        done += block.len();
        if done == data.len() || done.is_multiple_of(CHUNK * 32) {
            task.emit("scene_write", done as u64, Some(data.len() as u64), "bytes")?;
        }
    }
    Ok(())
}

fn base64(input: &[u8], out: &mut Vec<u8>) {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for group in input.chunks(3) {
        let a = group[0];
        let b = group.get(1).copied().unwrap_or(0);
        let c = group.get(2).copied().unwrap_or(0);
        out.push(ALPHABET[(a >> 2) as usize]);
        out.push(ALPHABET[(((a & 3) << 4) | (b >> 4)) as usize]);
        out.push(if group.len() > 1 {
            ALPHABET[(((b & 15) << 2) | (c >> 6)) as usize]
        } else {
            b'='
        });
        out.push(if group.len() > 2 {
            ALPHABET[(c & 63) as usize]
        } else {
            b'='
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_padding_and_full_alphabet() {
        for (s, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            let mut out = Vec::new();
            base64(s.as_bytes(), &mut out);
            assert_eq!(out, encoded.as_bytes());
        }
        let mut out = Vec::new();
        base64(&[251, 255, 254], &mut out);
        assert_eq!(out, b"+//+");
    }

    #[test]
    fn reject_nonfinite_bad_times_and_invalid_indices() {
        let task = Task::default();
        let mut buffer = Buffer::default();
        assert!(
            buffer
                .floats([[0.0, f32::NAN, 1.0]].into_iter(), true, true, &task)
                .is_err()
        );
        assert!(
            buffer
                .floats([[0.0], [0.0]].into_iter(), false, true, &task)
                .is_err()
        );
        assert!(buffer.indices(&[0, 1, 3], 3, &task).is_err());
    }
}
