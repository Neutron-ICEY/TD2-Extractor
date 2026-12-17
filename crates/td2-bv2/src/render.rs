use std::io::{self, Write};

use crate::{Document, Field, Format, Value};

impl Document {
    /// Human-readable text. Juice uses its original source, including comments.
    pub fn write_text(&self, mut out: impl Write) -> io::Result<()> {
        if let Some(source) = &self.source {
            return out.write_all(source.as_bytes());
        }
        if let Some(binary) = &self.binary {
            let name = match self.format {
                Format::Bv2 => "BV2",
                Format::Bvm => "BVM",
                Format::Juice => "Juice",
            };
            writeln!(out, "{name} v{}", binary.version)?;
        }
        render(&self.root, &mut out, 0)?;
        writeln!(out)
    }
}

fn render(value: &Value, out: &mut impl Write, depth: usize) -> io::Result<()> {
    match value {
        Value::Unassigned => write!(out, "<unassigned>"),
        Value::Null => write!(out, "null"),
        Value::Bool(b) => write!(out, "{b}"),
        Value::Integer(n) => write!(out, "{n}"),
        Value::Float(n) => write!(out, "{n:?}"),
        Value::Bits32(n) | Value::Bits64(n) => write!(out, "0x{n}"),
        Value::Uid(id) => write!(out, "#{id}"),
        Value::Uid24(id) => write!(out, "uid24(#{id})"),
        Value::UidRef(id) => write!(out, "#&{id}"),
        Value::IntegerVector(v) => write!(out, "int{}{v:?}", v.len()),
        Value::FloatVector(v) => write!(out, "float{}{v:?}", v.len()),
        Value::String(s) => write!(out, "{s:?}"),
        Value::File(s) => write!(out, "file {s:?}"),
        Value::Symbol(s)
            if s.as_bytes()
                .first()
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && !matches!(s.as_str(), "true" | "false" | "null") =>
        {
            write!(out, "{s}")
        }
        Value::Symbol(s) => write!(out, "symbol {s:?}"),
        Value::Sections(sections) => {
            for (index, section) in sections.iter().enumerate() {
                if index > 0 {
                    out.write_all(b"\0")?;
                }
                render(section, out, depth)?;
            }
            Ok(())
        }
        Value::Table(t) if t.fields.is_empty() && t.items.is_empty() => write!(out, "{{}}"),
        Value::Table(t) => {
            let indent = "  ".repeat(depth);
            writeln!(out, "{{")?;
            for (i, item) in t.items.iter().enumerate() {
                write!(out, "{indent}  [{i}] = ")?;
                render(item, out, depth + 1)?;
                writeln!(out)?;
            }
            for Field { key, value, .. } in &t.fields {
                write!(out, "{indent}  ")?;
                render(key, out, depth + 1)?;
                write!(out, " = ")?;
                render(value, out, depth + 1)?;
                writeln!(out)?;
            }
            write!(out, "{indent}}}")
        }
    }
}
