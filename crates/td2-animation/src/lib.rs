//! Offline decoding of the main skeletal animation in supported TD2 ANIM files.
#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

mod acl;
mod legacy;

/// Caps both caller-side reads and in-memory parsing.
pub const MAX_INPUT_BYTES: usize = 64 << 20;
const MAX_BONES: usize = 4096;
const MAX_FRAMES: usize = 1_000_000;
const MAX_BONE_FRAMES: usize = 4_194_304;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("invalid ANIM: {0}")]
    Invalid(&'static str),
    #[error("unsupported ANIM: {0}")]
    Unsupported(&'static str),
    #[error("animation exceeds resource limits")]
    Limit,
    #[error("animation and skeleton do not match: {0}")]
    Mismatch(&'static str),
    #[error("cancelled")]
    Cancelled,
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Invalid(_) => "invalid_animation",
            Self::Unsupported(_) => "unsupported_animation",
            Self::Limit => "animation_limit",
            Self::Mismatch(_) => "animation_mismatch",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Local, absolute TRS in source space. Component counts are 0 (not keyed),
/// 1 (constant), or Animation::frame_count. Quaternion order is x, y, z, w.
#[derive(Debug, Clone, Default)]
pub struct Track {
    pub name: String,
    pub parent: Option<usize>,
    pub translations: Vec<[f32; 3]>,
    pub rotations: Vec<[f32; 4]>,
    pub scales: Vec<[f32; 3]>,
}

/// Independent scene-node animation. The optional association and labels
/// preserve source metadata without implying a model or bone connection.
#[derive(Debug, Clone)]
pub struct Part {
    pub attachment: Option<String>,
    pub labels: Vec<String>,
    /// Parent indices are relative to this part.
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone)]
pub struct Animation {
    pub version: u32,
    pub frame_rate: f32,
    pub frame_count: u32,
    /// Duration in seconds.
    pub duration: f32,
    /// Stem of the first embedded resource path. Never used as a filesystem path.
    pub name: String,
    pub tracks: Vec<Track>,
    /// Ancillary data counted for disclosure. Not baked into main skeletal motion.
    pub parts: u32,
    pub part_tracks: Vec<Part>,
    pub ik_effectors: u32,
    pub ik_curves: u32,
    pub markers: u32,
}

impl Animation {
    /// Time in seconds for a zero-based frame. Clamp at the declared end time.
    pub fn time(&self, frame: usize) -> f32 {
        if frame >= self.frame_count.saturating_sub(1) as usize {
            self.duration
        } else {
            frame as f32 / self.frame_rate
        }
    }

    /// Map each track to a distinct bone, allowing extra bones on the model.
    /// Both names and all direct parent relations (including roots) must match.
    pub fn bind<'a>(
        &self,
        bones: impl IntoIterator<Item = (&'a str, Option<usize>)>,
    ) -> Result<Vec<usize>, Error> {
        let mut indices = HashMap::new();
        for (i, (name, parent)) in bones.into_iter().enumerate() {
            if name.is_empty() || indices.insert(name, (i, parent)).is_some() {
                return Err(Error::Mismatch("missing or duplicate bone name"));
            }
        }
        let mut seen = HashSet::new();
        let mut mapping = Vec::with_capacity(self.tracks.len());
        for track in &self.tracks {
            let &(i, _) = indices
                .get(track.name.as_str())
                .ok_or(Error::Mismatch("missing bone"))?;
            if !seen.insert(i) {
                return Err(Error::Mismatch("duplicate track"));
            }
            mapping.push(i);
        }
        for (i, track) in self.tracks.iter().enumerate() {
            let parent = match track.parent {
                Some(p) if p < i => Some(mapping[p]),
                Some(_) => return Err(Error::Mismatch("invalid track hierarchy")),
                None => None,
            };
            if indices[track.name.as_str()].1 != parent {
                return Err(Error::Mismatch("different parent or root"));
            }
        }
        Ok(mapping)
    }
}

fn check(cancelled: &dyn Fn() -> bool) -> Result<(), Error> {
    if cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

fn valid(condition: bool, reason: &'static str) -> Result<(), Error> {
    if condition {
        Ok(())
    } else {
        Err(Error::Invalid(reason))
    }
}

fn normalized(mut q: [f32; 4]) -> Result<[f32; 4], Error> {
    let n = q.iter().map(|x| x * x).sum::<f32>();
    valid((n - 1.0).abs() < 0.005, "invalid quaternion")?;
    let inv = n.sqrt().recip();
    for v in &mut q {
        *v *= inv;
    }
    Ok(q)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (data, tail) = self
            .0
            .split_at_checked(n)
            .ok_or(Error::Invalid("truncated record"))?;
        self.0 = tail;
        Ok(data)
    }

    fn tag(&mut self, tag: &[u8; 4]) -> Result<(), Error> {
        valid(self.take(4)? == tag, "unexpected section tag")
    }

    fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn count(&mut self) -> Result<usize, Error> {
        Ok(self.u32()? as usize)
    }

    fn f32(&mut self) -> Result<f32, Error> {
        let value = f32::from_bits(self.u32()?);
        valid(value.is_finite(), "non-finite number")?;
        Ok(value)
    }

    fn string(&mut self) -> Result<&'a str, Error> {
        let n = self
            .0
            .iter()
            .take(4096)
            .position(|x| *x == 0)
            .ok_or(Error::Invalid("unterminated or oversized string"))?;
        let s = std::str::from_utf8(&self.take(n + 1)?[..n])
            .map_err(|_| Error::Invalid("invalid UTF-8"))?;
        valid(
            !s.is_empty() && !s.chars().any(char::is_control),
            "invalid name",
        )?;
        Ok(s)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Static,
    Fixed,
    Packed,
    Float,
    Acl,
}

struct Clip<'a> {
    version: u32,
    frames: usize,
    rate: f32,
    encoding: Encoding,
    cancelled: &'a dyn Fn() -> bool,
    budget: usize,
}

impl Clip<'_> {
    fn decode_tracks(&mut self, reader: &mut Reader<'_>) -> Result<Vec<Track>, Error> {
        check(self.cancelled)?;
        let n = reader.count()?;
        valid(n != 0, "empty track list")?;
        if n > MAX_BONES {
            return Err(Error::Limit);
        }
        self.budget = self
            .budget
            .checked_sub(n.checked_mul(self.frames).ok_or(Error::Limit)?)
            .ok_or(Error::Limit)?;
        let layout = if self.encoding == Encoding::Acl {
            None
        } else {
            Some(legacy::Layout::read(reader, self.version)?)
        };
        let names_size = reader.count()?;
        reader.tag(b"TYPE")?;
        if !reader.take(n)?.iter().all(|v| matches!(v, 4 | 5)) {
            return Err(Error::Unsupported("track type"));
        }
        reader.tag(b"PRNT")?;
        let mut tracks = Vec::with_capacity(n);
        for i in 0..n {
            let p = reader.u16()?;
            let parent = (p != u16::MAX).then_some(p as usize);
            valid(parent.is_none_or(|index| index < i), "invalid parent order")?;
            tracks.push(Track {
                parent,
                ..Track::default()
            });
        }
        if let Some(layout) = layout {
            layout.decode(reader, self, &mut tracks)?;
        } else {
            acl::decode(reader, self, &mut tracks)?;
        }
        reader.tag(b"NAME")?;
        let mut strings = Reader(reader.take(names_size)?);
        let mut unique = HashSet::new();
        for track in &mut tracks {
            check(self.cancelled)?;
            let name = strings.string()?;
            valid(
                !track.translations.is_empty()
                    || !track.rotations.is_empty()
                    || !track.scales.is_empty(),
                "track has no channels",
            )?;
            valid(unique.insert(name), "duplicate track name")?;
            track.name = name.into();
            // The two signs represent the same rotation. Keep adjacent keys on
            // one hemisphere even when the stored largest component changes.
            for i in 1..track.rotations.len() {
                let a = track.rotations[i - 1];
                let b = &mut track.rotations[i];
                if a.iter().zip(b.iter()).map(|(x, y)| x * y).sum::<f32>() < 0.0 {
                    *b = b.map(|x| -x);
                }
            }
        }
        valid(strings.0.is_empty(), "wrong name table size")?;
        Ok(tracks)
    }
}

pub fn parse(bytes: &[u8]) -> Result<Animation, Error> {
    parse_with_cancel(bytes, &|| false)
}

pub fn parse_with_cancel(bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<Animation, Error> {
    check(cancelled)?;
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(Error::Limit);
    }
    let mut r = Reader(bytes);
    r.tag(b"ANIM")?;
    let version = r.u32()?;
    if !matches!(version, 7 | 10 | 12..=15 | 17) {
        return Err(Error::Unsupported("version"));
    }
    let frame_rate = r.f32()?;
    let duration = r.f32()?;
    let frame_count = r.u32()?;
    let frames = frame_count as usize;
    if frames > MAX_FRAMES {
        return Err(Error::Limit);
    }
    valid(
        frames > 0 && frame_rate > 0.0 && duration >= 0.0,
        "invalid timeline",
    )?;
    let span = duration * frame_rate;
    valid(
        if frames == 1 {
            duration == 0.0
        } else {
            duration > 0.0 && (span - (frames - 1) as f32).abs() <= (frames as f32 * 5e-7).max(1e-4)
        },
        "inconsistent timeline",
    )?;
    r.take(4)?; // This field does not match the serialized length.
    let encoding = if version == 7 {
        if frames != 1 {
            return Err(Error::Unsupported("dynamic v7"));
        }
        Encoding::Static
    } else {
        match (version, [r.u32()?, r.u32()?, r.u32()?]) {
            (10 | 12, [1, 0, 1]) => Encoding::Fixed,
            (13..=15 | 17, [1, 2, 1]) => Encoding::Packed,
            (13 | 14, [0, 0, 1]) => Encoding::Float,
            (17, [2, 5, 2]) => Encoding::Acl,
            _ => return Err(Error::Unsupported("track encoding")),
        }
    };
    let mut clip = Clip {
        version,
        encoding,
        frames,
        rate: frame_rate,
        cancelled,
        budget: MAX_BONE_FRAMES,
    };
    let tracks = clip.decode_tracks(&mut r)?;
    r.tag(b"PART")?;
    let parts = r.u32()?;
    if parts > 256 {
        return Err(Error::Limit);
    }
    let mut part_tracks = Vec::with_capacity(parts as usize);
    for _ in 0..parts {
        let size = r.count()?;
        let mut meta = Reader(r.take(size.checked_add(4).ok_or(Error::Limit)?)?);
        let attachment = if meta.0.first() == Some(&0) {
            meta.take(1)?;
            None
        } else {
            Some(meta.string()?.to_owned())
        };
        let count = meta.count()?;
        if count > MAX_BONES {
            return Err(Error::Limit);
        }
        let mut labels = Vec::with_capacity(count);
        for _ in 0..count {
            labels.push(meta.string()?.to_owned());
        }
        valid(meta.0.is_empty(), "invalid part metadata length")?;
        r.tag(b"PTTP")?;
        let tracks = clip.decode_tracks(&mut r)?;
        part_tracks.push(Part {
            attachment,
            labels,
            tracks,
        });
    }
    r.tag(b"IKEF")?;
    let ik_effectors = r.u32()?;
    r.tag(b"IKEA")?;
    let ik_curves = r.count()?;
    if ik_effectors as usize > MAX_BONES || ik_curves > MAX_BONES {
        return Err(Error::Limit);
    }
    for _ in 0..ik_effectors {
        r.take(12)?;
        let count = r.count()?;
        r.take(count.checked_mul(20).ok_or(Error::Limit)?)?;
    }
    r.take(ik_curves.checked_mul(frames * 4).ok_or(Error::Limit)?)?;
    if version >= 14 {
        r.tag(b"EVCH")?;
        if r.u32()? != 0 {
            return Err(Error::Unsupported("event channels"));
        }
    }
    let path_size = r.count()?;
    let paths = r.take(path_size)?;
    valid(paths.last() == Some(&0), "bad path table")?;
    let path = Reader(paths).string()?;
    let leaf = path.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = match leaf.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.eq_ignore_ascii_case("anim") => stem.into(),
        _ => return Err(Error::Invalid("bad animation name")),
    };
    let markers = if version >= 15 { r.u32()? } else { 0 };
    if markers as usize > MAX_BONES {
        return Err(Error::Limit);
    }
    for _ in 0..markers {
        if version >= 17 {
            r.string()?;
        }
        let count = r.count()?;
        if count > MAX_FRAMES {
            return Err(Error::Limit);
        }
        r.take(count * 8)?;
        let mut from = Reader(r.take(count * 2)?);
        let mut to = Reader(r.take(count * 2)?);
        for i in 0..count {
            if i % 4096 == 0 {
                check(cancelled)?;
            }
            let start = from.u16()?;
            let end = to.u16()?;
            valid(
                start <= end && (end as usize) < frames,
                "invalid marker frame span",
            )?;
        }
    }
    valid(r.0.is_empty(), "unexpected trailing data")?;
    check(cancelled)?;
    Ok(Animation {
        version,
        frame_rate,
        frame_count,
        duration,
        name,
        tracks,
        parts,
        part_tracks,
        ik_effectors,
        ik_curves: ik_curves as u32,
        markers,
    })
}
