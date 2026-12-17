//! Explicit local configuration. No environment lookup, serialization or debug output.
use crate::{Catalog, Doctor, Error, IndexReport, Installation, Result, SetupReport, Source, Task};
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor, value::MapAccessDeserializer};
use std::{fmt, fs::File, io::Read, marker::PhantomData, path::Path};
use td2_archive::{Archive, V37Parameters};
use zeroize::Zeroizing;

const MAX_BYTES: usize = 64 * 1024;
const INVALID: Error =
    Error::KeyFileInvalid("expected a v37 JSON object with fixed-length hexadecimal fields");
const TOO_LARGE: Error = Error::KeyFileInvalid("file exceeds 64 KiB");

/// A reusable, in-memory archive configuration. The default delegates to the
/// unconfigured v5 workflow. This library never reads TD2_KEYFILE implicitly.
///
/// A file-backed session reads its input exactly once. Create a new session
/// to use changed inputs. Opening an encoded TOC validates it again even
/// when a configured index already exists. Plain TOCs do not check inputs.
///
/// ```no_run
/// use std::path::Path;
/// use td2_core::{Catalog, Session, Source, Task};
///
/// fn open_local(file: &Path, source: &Source, task: &Task<'_>) -> td2_core::Result<Catalog> {
///     let session = Session::from_key_file(file)?;
///     let installation = session.discover(source)?;
///     session.open(&installation, task)
/// }
/// ```
#[derive(Clone, Default)]
pub struct Session {
    parameters: Option<V37Parameters>,
}

// Derived structs can also consume positional arrays. Require named object
// fields at both levels and reject duplicate names before decoding any bytes.
fn object<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<T, D::Error> {
    struct Object<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<T> {
        type Value = T;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a JSON object")
        }
        fn visit_map<M: MapAccess<'de>>(self, m: M) -> std::result::Result<T, M::Error> {
            T::deserialize(MapAccessDeserializer::new(m))
        }
    }
    d.deserialize_map(Object(PhantomData))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Document<'a> {
    #[serde(borrow, deserialize_with = "object")]
    aes_ofb_v37: Fields<'a>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Fields<'a> {
    key: &'a str,
    iv: &'a str,
}

fn decode<const N: usize>(input: &str) -> Result<Zeroizing<[u8; N]>> {
    if input.len() != N * 2 || !input.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(INVALID);
    }
    let mut out = Zeroizing::new([0; N]);
    for (i, value) in out.iter_mut().enumerate() {
        *value = u8::from_str_radix(&input[2 * i..2 * i + 2], 16).map_err(|_| INVALID)?;
    }
    Ok(out)
}

fn validate_path(path: &Path) -> Result<()> {
    #[cfg(windows)]
    if let Some(std::path::Component::Prefix(p)) = path.components().next()
        && !matches!(
            p.kind(),
            std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
        )
    {
        return Err(Error::KeyFileInvalid("expected a local file"));
    }
    if path.file_name().is_some_and(|name| {
        name.eq_ignore_ascii_case("catalog.td2idx")
            || name.eq_ignore_ascii_case("catalog-v37.td2idx")
    }) {
        return Err(Error::KeyFileInvalid(
            "expected a file separate from the index",
        ));
    }
    Ok(())
}

impl Session {
    /// Read once. The path and raw JSON are never retained by the session.
    pub fn from_key_file(path: &Path) -> Result<Self> {
        validate_path(path)?;
        let path = path.canonicalize().map_err(|_| Error::KeyFileIo)?;
        validate_path(&path)?;
        let metadata = path.metadata().map_err(|_| Error::KeyFileIo)?;
        if !metadata.is_file() {
            return Err(Error::KeyFileIo);
        }
        if metadata.len() > MAX_BYTES as u64 {
            return Err(TOO_LARGE);
        }
        let mut file = File::open(path).map_err(|_| Error::KeyFileIo)?;
        let mut bytes = Zeroizing::new(vec![0u8; MAX_BYTES + 1]);
        let mut used = 0;
        while used <= MAX_BYTES {
            let n = file
                .read(&mut bytes[used..])
                .map_err(|_| Error::KeyFileIo)?;
            if n == 0 {
                break;
            }
            used += n;
        }
        Self::from_json(&bytes[..used])
    }

    /// Parse borrowed UTF-8 bytes. Callers own and should clear their input buffer.
    /// Syntax and field sizes alone do not establish archive compatibility.
    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(TOO_LARGE);
        }
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let text = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
        let mut decoder = serde_json::Deserializer::from_str(text);
        let document: Document<'_> = object(&mut decoder).map_err(|_| INVALID)?;
        decoder.end().map_err(|_| INVALID)?;
        let fields = document.aes_ofb_v37;
        let key = decode(fields.key)?;
        let iv = decode(fields.iv)?;
        if key.iter().chain(iv.iter()).all(|&b| b == 0) {
            return Err(Error::KeyFileInvalid(
                "replace the v37 template placeholders",
            ));
        }
        Ok(Self {
            parameters: Some(V37Parameters::new(&key, &iv)),
        })
    }

    pub fn keyfile_loaded(&self) -> bool {
        self.parameters.is_some()
    }

    pub(crate) fn index_name(&self) -> &'static str {
        if self.keyfile_loaded() {
            "catalog-v37.td2idx"
        } else {
            "catalog.td2idx"
        }
    }

    pub(crate) fn archive(&self, toc: &Path) -> Result<Archive> {
        Ok(match &self.parameters {
            Some(parameters) => Archive::open_with_parameters(toc, parameters)?,
            None => Archive::open(toc)?,
        })
    }

    pub fn discover(&self, source: &Source) -> Result<Installation> {
        let mut installation = crate::discover(source)?;
        installation.index_path.set_file_name(self.index_name());
        Ok(installation)
    }

    pub fn diagnose(&self, source: &Source, task: &Task<'_>) -> Result<Doctor> {
        crate::source::diagnose_in(self, source, task)
    }

    /// Reuse a current index, create a missing one, or refresh a validated stale one.
    /// Never reads package contents or falls back to another configuration.
    pub fn setup(&self, source: &Source, task: &Task<'_>) -> Result<SetupReport> {
        crate::source::setup_in(self, source, task)
    }

    fn installation(&self, source: &Installation) -> Installation {
        let mut installation = source.clone();
        installation.index_path.set_file_name(self.index_name());
        installation
    }

    pub fn build_index(&self, source: &Installation, task: &Task<'_>) -> Result<IndexReport> {
        crate::catalog::build_in(self, &self.installation(source), task)
    }

    pub fn open(&self, source: &Installation, task: &Task<'_>) -> Result<Catalog> {
        task.emit("open", 0, None, "steps")?;
        let source = self.installation(source);
        let archive = self.archive(&source.toc)?;
        crate::catalog::verify_parameters(&archive, task)?;
        Catalog::load(&source, archive, task)
    }
}
