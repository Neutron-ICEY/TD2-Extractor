#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod binary;
mod juice;
mod render;

use serde::Serialize;
use thiserror::Error;

/// Upper limit for one logical resource, before parsing.
pub const MAX_INPUT_BYTES: usize = 32 * 1024 * 1024;
const MAX_DEPTH: usize = 28;
const MAX_NODES: usize = 131_072;
const MAX_STRING: usize = 1024 * 1024;

#[derive(Debug, Error)]
pub enum BvError {
    #[error("unsupported binary value or juice data at byte {offset}: {reason}")]
    Unsupported { offset: usize, reason: &'static str },
    #[error("unsupported binary slot tag {tag} at byte {offset}")]
    Slot { offset: usize, tag: u32 },
    #[error("invalid value at byte {offset}: {reason}")]
    Invalid { offset: usize, reason: &'static str },
    #[error("truncated value at byte {offset}: need {needed} bytes, found {remaining}")]
    Truncated {
        offset: usize,
        needed: usize,
        remaining: usize,
    },
    #[error("invalid material: {0}")]
    Material(&'static str),
    #[error("value limit exceeded: {0}")]
    Limit(&'static str),
}

impl BvError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unsupported { .. } | Self::Slot { .. } => "bv2_unsupported",
            Self::Invalid { .. } | Self::Material(_) => "bv2_invalid",
            Self::Truncated { .. } => "bv2_truncated",
            Self::Limit(_) => "bv2_limit",
        }
    }
}

pub type Result<T> = std::result::Result<T, BvError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Bv2,
    Bvm,
    Juice,
}

#[derive(Clone, Debug, Serialize)]
pub struct Document {
    pub format: Format,
    pub root: Value,
    /// Original compact codes, including unreferenced strings and slots.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binary: Option<BinaryTables>,
    /// Original UTF-8 for text input. Preserves trivia and numeric spelling.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BinaryTables {
    pub version: u32,
    /// Root code after sign extension, with its original payload width.
    pub root_code: u32,
    pub root_width: u8,
    pub flagged_slots: u32,
    pub strings: Vec<Symbol>,
    /// Recovered 32-bit word patterns and original compact payload widths.
    /// The low bits of each word retain the original payload exactly.
    pub words: Vec<u32>,
    pub word_widths: Vec<u8>,
    pub tags: Vec<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Symbol {
    pub text: String,
    /// Low bit of the string length descriptor.
    pub flagged: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Value {
    /// A type-only declaration in a list with no assigned value.
    Unassigned,
    Null,
    Bool(bool),
    Integer(i64),
    Float(f64),
    /// One word stored out of line. The signedness is not implied.
    Bits32(String),
    /// Two little-endian words represented as one 16-digit hex string.
    Bits64(String),
    /// A 32-digit hex identifier. Retains original case on text input.
    Uid(String),
    /// Four-word identifier from slot tag 24, kept distinct from tag 22.
    Uid24(String),
    /// An identifier explicitly marked with #& in text.
    UidRef(String),
    IntegerVector(Vec<i32>),
    FloatVector(Vec<f32>),
    String(String),
    Symbol(String),
    File(String),
    Table(Table),
    /// Complete text tables separated by NUL in layer resources.
    Sections(Vec<Value>),
}

/// A binary table can contain both positional items and explicitly keyed fields.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Table {
    pub items: Vec<Value>,
    pub fields: Vec<Field>,
}

/// Keys can be integers and identifiers as well as text. Field order and repeated
/// keys are significant. Juice declarations can have names, attributes and a base.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Field {
    pub key: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declaration: Option<Box<Declaration>>,
    pub value: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Declaration {
    pub arguments: Vec<Value>,
    pub attributes: Vec<Field>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct TextureSlot {
    pub slot: String,
    pub path: String,
}

impl Value {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Symbol(s) | Self::String(s) | Self::File(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_table(&self) -> Option<&Table> {
        match self {
            Self::Table(table) => Some(table),
            _ => None,
        }
    }

    /// Find the first field with exactly this name. Use Table::fields for all matches.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.as_table()?
            .fields
            .iter()
            .find(|f| f.key.as_str() == Some(name))
            .map(|f| &f.value)
    }
}

impl Document {
    /// Check for material-shaped top-level fields. Does not resolve inherited slots.
    pub fn is_material(&self) -> bool {
        self.texture_tables().any(|(_, table)| table.is_some())
            || self
                .root
                .get("shaderFile")
                .and_then(Value::as_str)
                .is_some()
            || self.parent_material().is_some_and(|p| {
                p.rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("mmaterial"))
            })
    }

    pub fn parent_material(&self) -> Option<&str> {
        self.root.get("Parent")?.as_str()
    }

    /// Locally declared, readable bindings. Preserves order, explicit empty
    /// paths and duplicate slots. For export use [Self::checked_texture_slots].
    pub fn texture_slots(&self) -> Vec<TextureSlot> {
        self.bindings().filter_map(Result::ok).collect()
    }

    /// Reject malformed bindings and ambiguous parent declarations rather than
    /// reporting a successful partial material. Never follows a reference.
    pub fn checked_texture_slots(&self) -> Result<Vec<TextureSlot>> {
        if !self.is_material() {
            return Err(BvError::Material("no material structure"));
        }
        if let Some(parent) = unique_field(&self.root, "Parent")?
            && !matches!(parent, Value::Null)
            && parent.as_str().is_none()
        {
            return Err(BvError::Material("expected a parent path or null"));
        }
        self.bindings().collect()
    }

    fn texture_tables(&self) -> impl Iterator<Item = (Layout, Option<&Table>)> {
        self.root
            .as_table()
            .into_iter()
            .flat_map(|table| &table.fields)
            .filter_map(|f| {
                let layout = match f.key.as_str()? {
                    "textures" => Layout::Named,
                    "Textures" => Layout::Indexed,
                    _ => return None,
                };
                Some((layout, f.value.as_table()))
            })
    }

    fn bindings(&self) -> impl Iterator<Item = Result<TextureSlot>> {
        self.texture_tables().flat_map(|(layout, table)| {
            let invalid = table
                .is_none()
                .then_some(Err(BvError::Material("expected a texture table")));
            invalid
                .into_iter()
                .chain(table.into_iter().flat_map(move |t| {
                    t.items
                        .iter()
                        .chain(t.fields.iter().map(|f| &f.value))
                        .map(move |binding| layout.slot(binding))
                }))
        })
    }

    /// Direct file values, includes and path-like plain strings, in traversal order.
    /// These are references, never validated filesystem destinations.
    pub fn resource_paths(&self) -> Vec<&str> {
        let mut paths = Vec::new();
        self.visit(|v| match v {
            Value::File(p) if !p.is_empty() => paths.push(p.as_str()),
            Value::String(p) | Value::Symbol(p) if looks_like_path(p) => paths.push(p.as_str()),
            _ => {}
        });
        paths
    }

    /// 128-bit identifiers including keys, declaration attributes and nested values.
    pub fn resource_ids(&self) -> Vec<&str> {
        let mut ids = Vec::new();
        self.visit(|v| {
            if let Value::Uid(id) | Value::Uid24(id) | Value::UidRef(id) = v {
                ids.push(id.as_str());
            }
        });
        ids
    }

    fn visit<'a>(&'a self, mut visit: impl FnMut(&'a Value)) {
        fn walk<'a>(value: &'a Value, visit: &mut impl FnMut(&'a Value)) {
            visit(value);
            if let Value::Sections(sections) = value {
                for section in sections {
                    walk(section, visit);
                }
            }
            if let Value::Table(table) = value {
                for child in &table.items {
                    walk(child, visit);
                }
                for field in &table.fields {
                    walk(&field.key, visit);
                    if let Some(decl) = &field.declaration {
                        for arg in &decl.arguments {
                            walk(arg, visit);
                        }
                        for attr in &decl.attributes {
                            walk(&attr.key, visit);
                            walk(&attr.value, visit);
                        }
                    }
                    walk(&field.value, visit);
                }
            }
        }
        walk(&self.root, &mut visit);
    }
}

fn unique_field<'a>(value: &'a Value, key: &str) -> Result<Option<&'a Value>> {
    let table = value
        .as_table()
        .ok_or(BvError::Material("expected a table"))?;
    let mut fields = table.fields.iter().filter(|f| f.key.as_str() == Some(key));
    let first = fields.next();
    if fields.next().is_some() {
        return Err(BvError::Material("duplicate binding field or parent"));
    }
    Ok(first.map(|f| &f.value))
}

#[derive(Clone, Copy)]
enum Layout {
    Named,
    Indexed,
}

impl Layout {
    fn slot(self, binding: &Value) -> Result<TextureSlot> {
        let (slot, path_field) = match self {
            Self::Named => {
                let name = unique_field(binding, "name")?
                    .and_then(Value::as_str)
                    .ok_or(BvError::Material("missing or invalid texture slot name"))?;
                (name.to_owned(), "value")
            }
            Self::Indexed => {
                let Some(Value::Integer(index)) = unique_field(binding, "index")? else {
                    return Err(BvError::Material("missing or invalid texture slot index"));
                };
                (index.to_string(), "texture")
            }
        };
        let path = match unique_field(binding, path_field)? {
            Some(Value::Null) => "",
            other => other
                .and_then(Value::as_str)
                .ok_or(BvError::Material("missing or invalid texture path"))?,
        };
        Ok(TextureSlot {
            slot,
            path: path.to_owned(),
        })
    }
}

fn looks_like_path(s: &str) -> bool {
    let Some((stem, ext)) = s.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty()
        && !s.contains(['\n', '\r', '"', '=', '<', '>'])
        && !ext.is_empty()
        && ext.len() <= 64
        && ext.as_bytes()[0].is_ascii_alphabetic()
        && ext.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && (stem.contains(['/', '\\']) || !stem.contains(' '))
}

/// Dispatch by content. No dependency, include or parent is opened.
pub fn parse(bytes: &[u8]) -> Result<Document> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(BvError::Limit("input exceeds 32 MiB"));
    }
    if bytes.is_empty() || bytes[0] == 0xff {
        binary::parse(bytes)
    } else {
        juice::parse(bytes)
    }
}
